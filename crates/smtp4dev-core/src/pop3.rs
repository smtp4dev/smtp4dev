//! POP3 server with smtp4dev quirks plus RFC transaction semantics: no password
//! validation unless auth is required, deferred DELE committed on QUIT, working
//! RSET, TOP, APOP, SASL PLAIN/XOAUTH2, UIDL and dot-stuffed RETR/TOP.
use crate::config::{ServerOptions, TlsMode};
use crate::db::MessageDb;
use crate::runtime::{AbortOnDrop, AppState};
use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use md5::Md5;
use rustls::ServerConfig;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::{server::TlsStream, TlsAcceptor};

pub struct Pop3Server {
    listeners: Vec<TcpListener>,
    pub port: u16,
    opts: ServerOptions,
    tls: Option<Arc<ServerConfig>>,
    data_dir: Option<std::path::PathBuf>,
}

fn bind_listener(ip: IpAddr, port: u16, dual_stack: bool) -> Result<TcpListener> {
    let domain = match ip { IpAddr::V4(_) => socket2::Domain::IPV4, IpAddr::V6(_) => socket2::Domain::IPV6 };
    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    if ip.is_ipv6() { socket.set_only_v6(!dual_stack)?; }
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    socket.bind(&std::net::SocketAddr::new(ip, port).into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    Ok(TcpListener::from_std(socket.into())?)
}

async fn bind_pop3_listeners(opts: &ServerOptions, port: i32) -> Result<(Vec<TcpListener>, u16)> {
    let bind_addr = if let Some(b) = opts.bind_address.as_deref().filter(|s| !s.trim().is_empty()) {
        b.parse::<IpAddr>().map_err(|_| anyhow!("Invalid bind address: {b}"))?
    } else if opts.allow_remote_connections {
        if !opts.disable_ipv6 { IpAddr::V6(Ipv6Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::UNSPECIFIED) }
    } else {
        if !opts.disable_ipv6 { IpAddr::V6(Ipv6Addr::LOCALHOST) } else { IpAddr::V4(Ipv4Addr::LOCALHOST) }
    };
    let mut listeners = Vec::new();
    if opts.bind_address.is_none() && !opts.allow_remote_connections && !opts.disable_ipv6 {
        // ::1 is optional so that hosts without IPv6 still start.
        let l4 = bind_listener(IpAddr::V4(Ipv4Addr::LOCALHOST), port as u16, false)?;
        let p = l4.local_addr()?.port();
        listeners.push(l4);
        if let Ok(l6) = bind_listener(IpAddr::V6(Ipv6Addr::LOCALHOST), p, true) { listeners.push(l6); }
    } else {
        let dual = bind_addr.is_ipv6() && opts.bind_address.is_none() && opts.allow_remote_connections;
        listeners.push(bind_listener(bind_addr, port as u16, dual)?);
    }
    let p = listeners[0].local_addr()?.port();
    Ok((listeners, p))
}

impl Pop3Server {
    pub async fn bind(opts: &ServerOptions, port: i32, data_dir: Option<&std::path::Path>) -> Result<Self> {
        let (listeners, actual) = bind_pop3_listeners(opts, port).await?;
        let tls = if opts.pop3_tls_mode != TlsMode::None { Some(Arc::new(crate::smtp::build_tls_config_with_dir(opts, data_dir)?)) } else { None };
        Ok(Self { listeners, port: actual, opts: opts.clone(), tls, data_dir: data_dir.map(std::path::Path::to_path_buf) })
    }

    pub async fn run(self, state: Arc<AppState>, mut shutdown: watch::Receiver<bool>) {
        let mut joins = Vec::new();
        let opts = Arc::new(self.opts);
        let tls = self.tls.clone();
        let data_dir = self.data_dir.clone();
        for listener in self.listeners {
            let state = state.clone();
            let opts = opts.clone();
            let tls = tls.clone();
            let data_dir = data_dir.clone();
            joins.push(tokio::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((stream, _peer)) => {
                            let _ = stream.set_nodelay(true);
                            let state = state.clone();
                            let opts = opts.clone();
                            let tls = tls.clone();
                            let data_dir = data_dir.clone();
                            tokio::spawn(async move { let _ = handle(stream, opts, tls, data_dir, state).await; });
                        }
                        Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                    }
                }
            }));
        }
        let joins = AbortOnDrop(joins);
        let _ = shutdown.changed().await;
        // The ports must be free on return: a restart binds them again at once.
        joins.stop().await;
    }
}

enum Stream { Plain(TcpStream), Tls(Box<TlsStream<TcpStream>>) }

struct Pop3Io {
    stream: Option<Stream>,
    buf: Vec<u8>,
}

impl Pop3Io {
    fn stream_mut(&mut self) -> &mut Stream { self.stream.as_mut().expect("stream") }
    fn take(&mut self) -> Stream { self.stream.take().expect("stream") }
    fn set(&mut self, s: Stream) { self.stream = Some(s); }
    fn has_stream(&self) -> bool { self.stream.is_some() }

    async fn read_line(&mut self) -> Result<Option<String>> {
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=pos).collect();
                let text = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
                return Ok(Some(text));
            }
            let mut b = [0u8; 4096];
            let n = match self.stream_mut() {
                Stream::Plain(s) => tokio::time::timeout(std::time::Duration::from_secs(60 * 5), s.read(&mut b)).await.map_err(|_| anyhow!("timeout"))??,
                Stream::Tls(s) => tokio::time::timeout(std::time::Duration::from_secs(60 * 5), s.read(&mut b)).await.map_err(|_| anyhow!("timeout"))??,
            };
            if n == 0 { return Ok(None); }
            self.buf.extend_from_slice(&b[..n]);
        }
    }
    async fn write(&mut self, data: &[u8]) -> Result<()> {
        match self.stream_mut() {
            Stream::Plain(s) => s.write_all(data).await?,
            Stream::Tls(s) => s.write_all(data).await?,
        }
        Ok(())
    }
}

struct Pop3Session {
    io: Pop3Io,
    opts: Arc<ServerOptions>,
    data_dir: Option<std::path::PathBuf>,
    state: Arc<AppState>,
    username: String,
    authenticated: bool,
    is_secure: bool,
    apop_challenge: String,
    deleted: HashSet<usize>,
}

async fn handle(stream: TcpStream, opts: Arc<ServerOptions>, tls: Option<Arc<ServerConfig>>, data_dir: Option<std::path::PathBuf>, state: Arc<AppState>) -> Result<()> {
    let mut io = Pop3Io { stream: Some(Stream::Plain(stream)), buf: Vec::new() };
    let mut is_secure = false;
    if opts.pop3_tls_mode == TlsMode::ImplicitTls {
        let Some(cfg) = tls else { return Ok(()) };
        let plain = match io.take() { Stream::Plain(s) => s, _ => unreachable!() };
        match tokio::time::timeout(Duration::from_secs(15), TlsAcceptor::from(cfg).accept(plain)).await {
            Ok(Ok(s)) => { io.set(Stream::Tls(Box::new(s))); is_secure = true; }
            Ok(Err(_)) | Err(_) => return Ok(()),
        }
    }
    let apop_challenge = format!("{}.{}@{}", rand::random::<u32>(), chrono::Utc::now().timestamp_micros(), opts.host_name);
    let mut session = Pop3Session { io, opts, data_dir, state, username: String::new(), authenticated: false, is_secure, apop_challenge, deleted: HashSet::new() };
    session.io.write(format!("+OK smtp4dev POP3 server ready <{}>\r\n", session.apop_challenge).as_bytes()).await?;
    loop {
        let Some(line) = session.io.read_line().await? else { break };
        if line.is_empty() { continue; }
        let mut parts = line.splitn(2, ' ');
        let verb = parts.next().unwrap_or("").to_ascii_uppercase();
        let arg = parts.next().map(str::trim).filter(|s| !s.is_empty());
        if session.opts.pop3_secure_connection_required && !session.is_secure && matches!(verb.as_str(), "USER" | "PASS" | "APOP" | "AUTH") {
            session.io.write(b"-ERR Secure connection required\r\n").await?;
            continue;
        }
        let result = match verb.as_str() {
            "USER" => session.cmd_user(arg).await,
            "PASS" => session.cmd_pass(arg).await,
            "APOP" => session.cmd_apop(arg).await,
            "AUTH" => session.cmd_auth(arg).await,
            "STAT" => session.cmd_stat().await,
            "LIST" => session.cmd_list(arg).await,
            "UIDL" => session.cmd_uidl(arg).await,
            "RETR" => session.cmd_retr(arg).await,
            "TOP" => session.cmd_top(arg).await,
            "DELE" => session.cmd_dele(arg).await,
            "RSET" => {
                if !session.authenticated { session.io.write(b"-ERR Not authenticated\r\n").await }
                else { session.deleted.clear(); session.io.write(b"+OK Reset state\r\n").await }
            }
            "NOOP" => if session.authenticated { session.io.write(b"+OK\r\n").await } else { session.io.write(b"-ERR Not authenticated\r\n").await },
            "CAPA" => session.cmd_capa().await,
            "STLS" if session.opts.pop3_tls_mode == TlsMode::StartTls => session.cmd_stls().await,
            "QUIT" => {
                if session.authenticated && !session.deleted.is_empty() {
                    let msgs = session.messages().await?;
                    let ids: Vec<uuid::Uuid> = session.deleted.iter().filter_map(|idx| msgs.get(idx.saturating_sub(1)).map(|m| m.id)).collect();
                    if !ids.is_empty() {
                        let _ = session.state.db.run(move |db| db.delete_messages(&ids)).await;
                        session.state.notify("messageschanged", vec![serde_json::json!(session.mailbox_name())]);
                    }
                }
                let outcome = session.io.write(b"+OK Goodbye\r\n").await;
                if outcome.is_ok() { break; }
                outcome
            }
            _ => session.io.write(b"-ERR Unknown command\r\n").await,
        };
        // A failed STLS handshake consumes the TCP stream (rustls takes ownership),
        // so there is no socket left to send "-ERR" on. Close the connection
        // cleanly instead of trying to write through a missing stream.
        if !session.io.has_stream() { break; }
        if let Err(e) = result {
            let _ = session.io.write(format!("-ERR {e}\r\n").as_bytes()).await;
        }
    }
    Ok(())
}

/// GHSA-v26h-mjqm-x6cc: when authentication is required POP3 must verify the
/// password against the configured user, just like SMTP and IMAP. Without
/// authentication required, smtp4dev's historical single-mailbox behaviour
/// accepts any non-empty credentials.
fn validate_user_password(
    authentication_required: bool,
    users: &[crate::model::UserOptions],
    username: &str,
    password: &str,
) -> bool {
    if !authentication_required {
        return true;
    }
    users.iter().any(|u| u.username.eq_ignore_ascii_case(username) && crate::config::constant_time_str_eq(&u.password, password))
}

impl Pop3Session {
    fn mailbox_name(&self) -> String {
        if !self.opts.authentication_required { return "Default".into(); }
        self.opts.users.iter().find(|u| u.username.eq_ignore_ascii_case(&self.username)).map(|u| u.default_mailbox.clone()).unwrap_or_else(|| "Default".into())
    }
    async fn messages(&self) -> Result<Vec<MessageDb>> {
        let mailbox = self.mailbox_name();
        self.state.db.run(move |db| db.messages_in_mailbox_with_status(&mailbox, "INBOX")).await
    }
    async fn cmd_capa(&mut self) -> Result<()> {
        let mut caps = String::from("USER\r\nTOP\r\nUIDL\r\nSASL PLAIN XOAUTH2\r\nPIPELINING\r\nEXPIRE NEVER\r\nIMPLEMENTATION smtp4dev\r\n");
        if self.opts.pop3_tls_mode == TlsMode::StartTls { caps.push_str("STLS\r\n"); }
        self.io.write(format!("+OK Capability list follows\r\n{caps}.\r\n").as_bytes()).await
    }
    fn validate_user_password(&self, username: &str, password: &str) -> bool {
        validate_user_password(
            self.opts.authentication_required,
            self.opts.login_candidates(username),
            username,
            password,
        )
    }
    async fn cmd_user(&mut self, arg: Option<&str>) -> Result<()> {
        // USER is only valid before authentication (RFC 1939). The mailbox follows
        // the username, so changing it now would open another user's mail without
        // their password.
        if self.authenticated { return self.io.write(b"-ERR Already authenticated\r\n").await; }
        let Some(name) = arg.filter(|s| !s.is_empty()) else { return self.io.write(b"-ERR Missing username\r\n").await; };
        self.username = name.to_string();
        self.io.write(format!("+OK user {} accepted\r\n", name).as_bytes()).await
    }
    async fn cmd_pass(&mut self, arg: Option<&str>) -> Result<()> {
        let Some(password) = arg.filter(|s| !s.is_empty()) else { return self.io.write(b"-ERR Authentication failed\r\n").await; };
        if self.username.is_empty() { return self.io.write(b"-ERR Authentication failed\r\n").await; }
        if !self.validate_user_password(&self.username, password) { return self.io.write(b"-ERR Authentication failed\r\n").await; }
        self.authenticated = true;
        self.io.write(b"+OK Authentication successful\r\n").await
    }
    async fn cmd_apop(&mut self, arg: Option<&str>) -> Result<()> {
        if self.authenticated { return self.io.write(b"-ERR Already authenticated\r\n").await; }
        let Some(a) = arg else { return self.io.write(b"-ERR Invalid arguments\r\n").await; };
        let parts: Vec<&str> = a.split_whitespace().collect();
        if parts.len() != 2 { return self.io.write(b"-ERR Invalid arguments\r\n").await; }
        let user = parts[0];
        let supplied = parts[1];
        if !self.opts.authentication_required {
            self.username = user.to_string();
            self.authenticated = true;
            return self.io.write(b"+OK Authentication successful\r\n").await;
        }
        let Some(account) = self.opts.users.iter().find(|u| u.username.eq_ignore_ascii_case(user)) else {
            return self.io.write(b"-ERR Authentication failed\r\n").await;
        };
        use md5::Digest as _;
        let challenge = format!("{}{}", self.apop_challenge, account.password);
        let digest = format!("{:x}", Md5::digest(challenge.as_bytes()));
        if digest.eq_ignore_ascii_case(supplied) {
            self.username = user.to_string();
            self.authenticated = true;
            self.io.write(b"+OK Authentication successful\r\n").await
        } else {
            self.io.write(b"-ERR Authentication failed\r\n").await
        }
    }
    async fn cmd_auth(&mut self, arg: Option<&str>) -> Result<()> {
        if self.authenticated { return self.io.write(b"-ERR Already authenticated\r\n").await; }
        let Some(a) = arg else { return self.io.write(b"-ERR Missing authentication mechanism\r\n").await; };
        let mut parts = a.splitn(2, ' ');
        let mech = parts.next().unwrap_or("").to_ascii_uppercase();
        let initial = parts.next().map(str::trim).filter(|s| !s.is_empty());
        if !matches!(mech.as_str(), "PLAIN" | "XOAUTH2") {
            return self.io.write(b"-ERR Unsupported authentication mechanism\r\n").await;
        }
        let data = match initial {
            Some(d) => d.to_string(),
            None => {
                self.io.write(b"+ \r\n").await?;
                let Some(line) = self.io.read_line().await? else { return Ok(()); };
                if line.trim() == "*" { return self.io.write(b"-ERR Authentication cancelled\r\n").await; }
                line
            }
        };
        let Ok(decoded_bytes) = base64::engine::general_purpose::STANDARD.decode(data.chars().filter(|c| !c.is_whitespace()).collect::<String>()) else {
            return self.io.write(b"-ERR Authentication failed\r\n").await;
        };
        let decoded = String::from_utf8_lossy(&decoded_bytes);
        let result = match mech.as_str() {
            "PLAIN" => {
                let fields: Vec<&str> = decoded.split('\0').collect();
                if fields.len() == 3 && self.validate_user_password(fields[1], fields[2]) {
                    Ok(fields[1].to_string())
                } else { Err(()) }
            }
            "XOAUTH2" => {
                let fields: Vec<&str> = decoded.split('\u{1}').collect();
                let user = fields.first().and_then(|p| p.strip_prefix("user=")).unwrap_or("");
                let token = fields.get(1).and_then(|p| p.strip_prefix("auth=Bearer ")).unwrap_or("");
                if user.is_empty() || token.is_empty() {
                    Err(())
                } else if let Some(authority) = self.opts.oauth2_authority.as_deref().filter(|s| !s.trim().is_empty()) {
                    let validation = crate::oauth2::validate_token(token, authority, self.opts.oauth2_audience.as_deref().unwrap_or(""), self.opts.oauth2_issuer.as_deref().unwrap_or(""));
                    if validation.is_valid && validation.subject.as_deref().map(|s| s.eq_ignore_ascii_case(user)).unwrap_or(false)
                        && self.opts.users.iter().any(|u| u.username.eq_ignore_ascii_case(user)) {
                        Ok(user.to_string())
                    } else { Err(()) }
                } else if !self.opts.authentication_required {
                    Ok(user.to_string())
                } else { Err(()) }
            }
            _ => Err(()),
        };
        match result {
            Ok(user) => {
                self.username = user;
                self.authenticated = true;
                self.io.write(b"+OK Authentication successful\r\n").await
            }
            Err(()) => self.io.write(b"-ERR Authentication failed\r\n").await,
        }
    }
    async fn cmd_stat(&mut self) -> Result<()> {
        if !self.authenticated { return self.io.write(b"-ERR Not authenticated\r\n").await; }
        let msgs = self.messages().await?;
        let visible: Vec<&MessageDb> = msgs.iter().enumerate().filter(|(i, _)| !self.deleted.contains(&(i + 1))).map(|(_, m)| m).collect();
        let total: usize = visible.iter().map(|m| m.data.len()).sum();
        self.io.write(format!("+OK {} {}\r\n", visible.len(), total).as_bytes()).await
    }
    async fn cmd_list(&mut self, arg: Option<&str>) -> Result<()> {
        if !self.authenticated { return self.io.write(b"-ERR Not authenticated\r\n").await; }
        let msgs = self.messages().await?;
        match arg {
            None => {
                let visible_count = msgs.iter().enumerate().filter(|(i, _)| !self.deleted.contains(&(i + 1))).count();
                let mut out = format!("+OK {} messages:\r\n", visible_count);
                for (i, m) in msgs.iter().enumerate() {
                    if self.deleted.contains(&(i + 1)) { continue; }
                    out.push_str(&format!("{} {}\r\n", i + 1, m.data.len()));
                }
                out.push_str(".\r\n");
                self.io.write(out.as_bytes()).await
            }
            Some(a) => {
                let id: usize = a.parse().unwrap_or(0);
                if id >= 1 && id <= msgs.len() && !self.deleted.contains(&id) { self.io.write(format!("+OK {} {}\r\n", id, msgs[id - 1].data.len()).as_bytes()).await }
                else { self.io.write(b"-ERR no such message\r\n").await }
            }
        }
    }
    async fn cmd_uidl(&mut self, arg: Option<&str>) -> Result<()> {
        if !self.authenticated { return self.io.write(b"-ERR Not authenticated\r\n").await; }
        let msgs = self.messages().await?;
        let uid = |m: &MessageDb| format!("{}-{}", m.id.simple(), m.data.len());
        match arg {
            None => {
                let visible_count = msgs.iter().enumerate().filter(|(i, _)| !self.deleted.contains(&(i + 1))).count();
                let mut out = format!("+OK {} messages\r\n", visible_count);
                for (i, m) in msgs.iter().enumerate() {
                    if self.deleted.contains(&(i + 1)) { continue; }
                    out.push_str(&format!("{} {}\r\n", i + 1, uid(m)));
                }
                out.push_str(".\r\n");
                self.io.write(out.as_bytes()).await
            }
            Some(a) => {
                let id: usize = a.parse().unwrap_or(0);
                if id >= 1 && id <= msgs.len() && !self.deleted.contains(&id) { self.io.write(format!("+OK {} {}\r\n", id, uid(&msgs[id - 1])).as_bytes()).await }
                else { self.io.write(b"-ERR no such message\r\n").await }
            }
        }
    }
    fn append_dot_stuffed(&self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 16);
        let mut at_line_start = true;
        for &b in data {
            if at_line_start && b == b'.' { out.push(b'.'); }
            out.push(b);
            at_line_start = b == b'\n';
        }
        if !data.is_empty() && !data.ends_with(b"\r\n") { out.extend_from_slice(b"\r\n"); }
        out.extend_from_slice(b".\r\n");
        out
    }
    async fn cmd_retr(&mut self, arg: Option<&str>) -> Result<()> {
        if !self.authenticated { return self.io.write(b"-ERR Not authenticated\r\n").await; }
        let Some(a) = arg else { return self.io.write(b"-ERR Invalid message id\r\n").await; };
        let Ok(id) = a.parse::<usize>() else { return self.io.write(b"-ERR Invalid message id\r\n").await; };
        let msgs = self.messages().await?;
        if id < 1 || id > msgs.len() || self.deleted.contains(&id) { return self.io.write(b"-ERR No such message\r\n").await; }
        let data = &msgs[id - 1].data;
        self.io.write(format!("+OK {} octets\r\n", data.len()).as_bytes()).await?;
        let out = self.append_dot_stuffed(data);
        self.io.write(&out).await
    }
    async fn cmd_top(&mut self, arg: Option<&str>) -> Result<()> {
        if !self.authenticated { return self.io.write(b"-ERR Not authenticated\r\n").await; }
        let Some(a) = arg else { return self.io.write(b"-ERR Invalid arguments\r\n").await; };
        let mut parts = a.split_whitespace();
        let (Some(id_arg), Some(lines_arg), None) = (parts.next(), parts.next(), parts.next()) else {
            return self.io.write(b"-ERR Invalid arguments\r\n").await;
        };
        let Ok(id) = id_arg.parse::<usize>() else { return self.io.write(b"-ERR Invalid message id\r\n").await; };
        let Ok(line_count) = lines_arg.parse::<usize>() else { return self.io.write(b"-ERR Invalid line count\r\n").await; };
        let msgs = self.messages().await?;
        if id < 1 || id > msgs.len() || self.deleted.contains(&id) { return self.io.write(b"-ERR No such message\r\n").await; }
        let data = &msgs[id - 1].data;
        let (header_end, body_start) = if let Some(p) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            (p + 4, p + 4)
        } else if let Some(p) = data.windows(2).position(|w| w == b"\n\n") {
            (p + 2, p + 2)
        } else {
            (data.len(), data.len())
        };
        let mut end = body_start;
        let mut remaining = line_count;
        while remaining > 0 && end < data.len() {
            if let Some(rel) = data[end..].iter().position(|b| *b == b'\n') {
                end += rel + 1;
            } else {
                end = data.len();
            }
            remaining -= 1;
        }
        let selected = &data[..end.max(header_end)];
        self.io.write(b"+OK top of message follows\r\n").await?;
        let out = self.append_dot_stuffed(selected);
        self.io.write(&out).await
    }
    async fn cmd_dele(&mut self, arg: Option<&str>) -> Result<()> {
        if !self.authenticated { return self.io.write(b"-ERR Not authenticated\r\n").await; }
        let Some(a) = arg else { return self.io.write(b"-ERR Invalid message id\r\n").await; };
        let Ok(id) = a.parse::<usize>() else { return self.io.write(b"-ERR Invalid message id\r\n").await; };
        let msgs = self.messages().await?;
        if id < 1 || id > msgs.len() { return self.io.write(b"-ERR No such message\r\n").await; }
        if self.deleted.contains(&id) { return self.io.write(b"-ERR Message already deleted\r\n").await; }
        self.deleted.insert(id);
        self.io.write(format!("+OK message {} deleted\r\n", id).as_bytes()).await
    }
    async fn cmd_stls(&mut self) -> Result<()> {
        if self.is_secure { return self.io.write(b"-ERR TLS handshake failed\r\n").await; }
        let Some(tls) = (match self.opts.pop3_tls_mode {
            TlsMode::StartTls => crate::smtp::build_tls_config_with_dir(&self.opts, self.data_dir.as_deref()).ok().map(Arc::new),
            _ => None,
        }) else { return self.io.write(b"-ERR TLS certificate unavailable\r\n").await; };
        self.io.write(b"+OK Begin TLS negotiation\r\n").await?;
        let plain = match self.io.take() { Stream::Plain(s) => s, _ => unreachable!() };
        match tokio::time::timeout(Duration::from_secs(15), TlsAcceptor::from(tls).accept(plain)).await {
            Ok(Ok(s)) => { self.io.set(Stream::Tls(Box::new(s))); self.is_secure = true; Ok(()) }
            Ok(Err(e)) => {
                self.state.log.warn("Rnwood.Smtp4dev.Server.Pop3Server", format!("POP3 TLS handshake failed: {e}"));
                Err(anyhow!("POP3 TLS handshake failed: {e}"))
            }
            Err(_) => Err(anyhow!("POP3 TLS handshake timed out")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn users() -> Vec<crate::model::UserOptions> {
        vec![
            crate::model::UserOptions {
                username: "userA".into(),
                password: "secretA".into(),
                default_mailbox: "MailboxA".into(),
                is_admin: false,
            },
            crate::model::UserOptions {
                username: "userB".into(),
                password: "secretB".into(),
                default_mailbox: "MailboxB".into(),
                is_admin: false,
            },
        ]
    }

    #[test]
    fn pass_command_rejects_wrong_password_for_existing_user() {
        let users = users();
        // GHSA-v26h-mjqm-x6cc regression: USER <victim> + PASS <anything> must fail.
        assert!(!validate_user_password(true, &users, "userB", "TOTALLY-WRONG-PASSWORD"));
        assert!(!validate_user_password(true, &users, "userB", "secretA"));
        assert!(!validate_user_password(true, &users, "nobody", "secretB"));
        assert!(!validate_user_password(true, &users, "userB", ""));
        // Correct credentials still authenticate; usernames are case-insensitive.
        assert!(validate_user_password(true, &users, "userB", "secretB"));
        assert!(validate_user_password(true, &users, "USERB", "secretB"));
    }

    #[test]
    fn pass_command_allows_any_credentials_when_authentication_is_optional() {
        let users = users();
        assert!(validate_user_password(false, &users, "userB", "anything"));
        assert!(validate_user_password(false, &users, "nobody", "anything"));
    }
}
