//! SMTP server implementing the Rnwood.SmtpServer wire behaviour and smtp4dev host hooks.
use crate::config::{ServerOptions, TlsMode};
use crate::db::{NewMessage, SessionDb, SpamUpdate};
use crate::mime;
use crate::model::*;
use crate::relay;
use crate::runtime::{AbortOnDrop, AppState};
use crate::scripting::{AuthResult, CredentialAction, HookAction, ScriptSmtpResponse};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use chrono::Utc;
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use regex::Regex;
use sha1::Sha1;
use sha2::Sha256;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use serde_json::{json, Value};
use socket2::{Domain, Protocol, Socket, Type};
use std::io::Cursor;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::{server::TlsStream, TlsAcceptor};
use uuid::Uuid;

pub struct SmtpServer {
    listeners: Vec<TcpListener>,
    pub port: u16,
    pub bound_desc: String,
    inner: Arc<SmtpInner>,
}

struct SmtpInner {
    opts: ServerOptions,
    tls: Option<Arc<ServerConfig>>,
}

fn bind_listener(ip: IpAddr, port: u16, dual_stack: bool) -> Result<TcpListener> {
    let domain = match ip {
        IpAddr::V4(_) => Domain::IPV4,
        IpAddr::V6(_) => Domain::IPV6,
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    if ip.is_ipv6() {
        socket.set_only_v6(!dual_stack)?;
    }
    // On Windows SO_REUSEADDR permits another process to bind the same port;
    // only enable quick-restart reuse on Unix.
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    let addr = SocketAddr::new(ip, port);
    socket.bind(&addr.into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    let std_listener: std::net::TcpListener = socket.into();
    Ok(TcpListener::from_std(std_listener)?)
}

async fn bind_smtp_listeners(opts: &ServerOptions) -> Result<(Vec<TcpListener>, u16, String)> {
    let bind_addr = if let Some(b) = opts.bind_address.as_deref().filter(|s| !s.trim().is_empty()) {
        b.parse::<IpAddr>().map_err(|_| anyhow!("Invalid bind address: {b}"))?
    } else if opts.allow_remote_connections {
        if !opts.disable_ipv6 { IpAddr::V6(Ipv6Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::UNSPECIFIED) }
    } else {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    };
    let mut listeners = Vec::new();
    if opts.bind_address.is_none() && !opts.allow_remote_connections && !opts.disable_ipv6 {
        // ::1 is optional so that hosts without IPv6 still start.
        let l4 = bind_listener(IpAddr::V4(Ipv4Addr::LOCALHOST), opts.port as u16, false)?;
        let port = l4.local_addr()?.port();
        listeners.push(l4);
        if let Ok(l6) = bind_listener(IpAddr::V6(Ipv6Addr::LOCALHOST), port, true) { listeners.push(l6); }
    } else {
        let dual = bind_addr.is_ipv6() && opts.bind_address.is_none() && opts.allow_remote_connections;
        let l = bind_listener(bind_addr, opts.port as u16, dual)?;
        let port = l.local_addr()?.port();
        listeners.push(l);
        return Ok((listeners, port, format!("{bind_addr}")));
    }
    let port = listeners[0].local_addr()?.port();
    Ok((listeners, port, "loopback".into()))
}

impl SmtpServer {
    pub async fn bind(opts: &ServerOptions, data_dir: Option<&std::path::Path>) -> Result<Self> {
        let (listeners, port, desc) = bind_smtp_listeners(opts).await?;
        let tls = if opts.tls_mode != TlsMode::None { Some(Arc::new(build_tls_config_with_dir(opts, data_dir)?)) } else { None };
        let inner = Arc::new(SmtpInner { opts: opts.clone(), tls });
        Ok(Self { listeners, port, bound_desc: desc, inner })
    }

    pub async fn run(self, state: Arc<AppState>, mut shutdown: watch::Receiver<bool>) {
        let mut joins = Vec::new();
        for listener in self.listeners {
            let inner = self.inner.clone();
            let state = state.clone();
            joins.push(tokio::spawn(async move { accept_loop(listener, inner, state).await; }));
        }
        let joins = AbortOnDrop(joins);
        let _ = shutdown.changed().await;
        // The ports must be free on return: a restart binds them again at once.
        joins.stop().await;
    }
}

async fn accept_loop(listener: TcpListener, inner: Arc<SmtpInner>, state: Arc<AppState>) {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let _ = stream.set_nodelay(true);
                let inner = inner.clone();
                let state = state.clone();
                tokio::spawn(async move {
                    let _ = connection_task(stream, peer, inner, state).await;
                });
            }
            Err(e) => { tokio::time::sleep(Duration::from_millis(50)).await; let _ = e; }
        }
    }
}

pub fn build_tls_config(opts: &ServerOptions) -> Result<ServerConfig> {
    build_tls_config_with_dir(opts, None)
}

pub fn build_tls_config_with_dir(opts: &ServerOptions, data_dir: Option<&std::path::Path>) -> Result<ServerConfig> {
    let loaded = load_or_generate_certificate(opts, data_dir)?;
    crate::tls::build_server_config(opts, loaded.certs, loaded.key, Vec::new())
}

fn load_or_generate_certificate(opts: &ServerOptions, data_dir: Option<&std::path::Path>) -> Result<crate::certstore::LoadedCertificate> {
    let thumbprint = opts.tls_certificate_store_thumbprint.as_deref().unwrap_or("").trim();
    if !thumbprint.is_empty() {
        return crate::certstore::load_store(Some(thumbprint), None, "My", "LocalMachine")
            .map_err(|_| anyhow!("No certificate found on local machine for thumbprint {thumbprint}"));
    }
    let cert_path = opts.tls_certificate.as_deref().unwrap_or("").trim();
    if !cert_path.is_empty() {
        let cert_bytes = std::fs::read(cert_path).with_context(|| format!("Reading TLS certificate {cert_path}"))?;
        let key_path = opts.tls_certificate_private_key.as_deref().unwrap_or("").trim();
        if !key_path.is_empty() {
            let key_bytes = std::fs::read(key_path).with_context(|| format!("Reading TLS private key {key_path}"))?;
            if cert_bytes.starts_with(b"-----BEGIN") {
                return crate::certstore::load_pem(&cert_bytes, Some(&key_bytes));
            }
            let key = rustls_pemfile::private_key(&mut Cursor::new(&key_bytes))?
                .ok_or_else(|| anyhow!("Certificate at '{cert_path}' has no private key."))?;
            return Ok(crate::certstore::LoadedCertificate { certs: vec![CertificateDer::from(cert_bytes)], key });
        }
        if cert_bytes.starts_with(b"-----BEGIN") {
            return crate::certstore::load_pem(&cert_bytes, None)
                .map_err(|_| anyhow!("Certificate at '{cert_path}' has no private key."));
        }
        // PKCS#12/PFX files are not X.509 certificates; try the certificate parser first.
        if x509_parser::parse_x509_certificate(&cert_bytes).is_ok() {
            bail!("Certificate at '{cert_path}' has no private key.");
        }
        return crate::certstore::load_pfx(&cert_bytes, &opts.tls_certificate_password);
    }
    // Self-signed certificate generated and reused per hostname, mirroring CertificateHelper.
    // Store it in the configured data directory (never the process working directory).
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let data_dir = data_dir.map(std::path::Path::to_path_buf).unwrap_or(cwd);
    let hostname = opts.host_name.clone();
    let pfx = data_dir.join("selfsigned-certificate.pfx");
    if pfx.is_file() {
        if let Ok(bytes) = std::fs::read(&pfx) {
            if let Ok(loaded) = crate::certstore::load_pfx(&bytes, "") {
                if let Some(first) = loaded.certs.first() {
                    if self_signed_matches(first.as_ref(), &hostname) {
                        return Ok(loaded);
                    }
                }
            }
        }
    }
    // Also accept DER/PEM self-signed certificate pairs written by earlier Rust builds.
    let cer = data_dir.join("selfsigned-certificate.cer");
    let keyfile = data_dir.join("selfsigned-certificate.key");
    if cer.is_file() && keyfile.is_file() {
        if let (Ok(cert_bytes), Ok(key_bytes)) = (std::fs::read(&cer), std::fs::read(&keyfile)) {
            let loaded = if cert_bytes.starts_with(b"-----BEGIN") {
                crate::certstore::load_pem(&cert_bytes, Some(&key_bytes))
            } else {
                rustls_pemfile::private_key(&mut Cursor::new(&key_bytes))
                    .ok()
                    .flatten()
                    .map(|key| crate::certstore::LoadedCertificate { certs: vec![CertificateDer::from(cert_bytes.clone())], key })
                    .ok_or_else(|| anyhow!("Self-signed private key file contains no private key"))
            };
            if let Ok(loaded) = loaded {
                if let Some(first) = loaded.certs.first() {
                    if self_signed_matches(first.as_ref(), &hostname) {
                        if !pfx.exists() {
                            let key_der = loaded.key.secret_der().to_vec();
                            if let Ok(pfx_bytes) = crate::certstore::write_pfx(first.as_ref(), &key_der) {
                                crate::fsutil::write_atomic_private(&pfx, &pfx_bytes)
                                    .with_context(|| format!("Writing self-signed certificate {}", pfx.display()))?;
                            }
                        }
                        return Ok(loaded);
                    }
                }
            }
        }
    }
    let certified = rcgen::generate_simple_self_signed(vec![hostname.clone()]).map_err(|e| anyhow!("Generating self-signed certificate failed: {e}"))?;
    let cert_der: CertificateDer<'static> = certified.cert.der().clone();
    let key_der = certified.signing_key.serialize_der();
    let key_pem = certified.signing_key.serialize_pem();
    crate::fsutil::write_atomic_private(&cer, certified.cert.der().as_ref())
        .with_context(|| format!("Writing self-signed certificate {}", cer.display()))?;
    crate::fsutil::write_atomic_private(&keyfile, key_pem.as_bytes())
        .with_context(|| format!("Writing self-signed private key {}", keyfile.display()))?;
    if let Ok(pfx_bytes) = crate::certstore::write_pfx(cert_der.as_ref(), &key_der) {
        crate::fsutil::write_atomic_private(&pfx, &pfx_bytes)
            .with_context(|| format!("Writing self-signed PKCS#12 {}", pfx.display()))?;
    }
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));
    Ok(crate::certstore::LoadedCertificate { certs: vec![cert_der], key })
}

fn self_signed_matches(cert_der: &[u8], hostname: &str) -> bool {
    let Ok((_, cert)) = x509_parser::parse_x509_certificate(cert_der) else { return false; };
    if cert.subject().to_string() != format!("CN={hostname}") {
        return false;
    }
    let now = chrono::Utc::now().timestamp();
    if cert.validity().not_after.timestamp() < now + 30 * 86400 {
        return false;
    }
    let mut san_match = false;
    for ext in cert.extensions() {
        if let x509_parser::extensions::ParsedExtension::SubjectAlternativeName(san) = ext.parsed_extension() {
            for name in &san.general_names {
                if let x509_parser::extensions::GeneralName::DNSName(dns) = name {
                    if dns.eq_ignore_ascii_case(hostname) {
                        san_match = true;
                    }
                }
            }
        }
    }
    san_match
}

// ---------------------------------------------------------------------------
// Connection stream helper
// ---------------------------------------------------------------------------

enum SmtpStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl SmtpStream {
    async fn read_chunk(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            SmtpStream::Plain(s) => s.read(buf).await,
            SmtpStream::Tls(s) => s.read(buf).await,
        }
    }
    async fn write_all(&mut self, data: &[u8]) -> std::io::Result<()> {
        match self {
            SmtpStream::Plain(s) => s.write_all(data).await,
            SmtpStream::Tls(s) => s.write_all(data).await,
        }
    }
    async fn shutdown(&mut self) {
        match self {
            SmtpStream::Plain(s) => { let _ = s.shutdown().await; }
            SmtpStream::Tls(s) => { let _ = s.shutdown().await; }
        }
    }
}

struct Wire {
    stream: Option<SmtpStream>,
    buf: Vec<u8>,
    last_line_had_bare_lf: bool,
}

impl Wire {
    fn new(stream: SmtpStream) -> Self { Self { stream: Some(stream), buf: Vec::new(), last_line_had_bare_lf: false } }
    fn stream_mut(&mut self) -> &mut SmtpStream { self.stream.as_mut().expect("wire stream") }
    fn take_stream(&mut self) -> SmtpStream { self.stream.take().expect("wire stream") }
    fn set_stream(&mut self, stream: SmtpStream) { self.stream = Some(stream); }
    async fn shutdown(&mut self) {
        if let Some(stream) = self.stream.as_mut() { stream.shutdown().await; }
    }

    async fn read_line_bytes(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let line_with_ending: Vec<u8> = self.buf.drain(..=pos).collect();
                let before_lf = if line_with_ending.len() >= 2 { line_with_ending[line_with_ending.len() - 2] } else { 0 };
                self.last_line_had_bare_lf = before_lf != b'\r';
                let mut data: Vec<u8> = line_with_ending[..line_with_ending.len() - 1].iter().copied().filter(|b| *b != b'\r').collect();
                if data.len() > 64 * 1024 { bail!("Line too long"); }
                data.shrink_to_fit();
                return Ok(data);
            }
            if self.buf.len() > 64 * 1024 { bail!("Line too long"); }
            let mut chunk = [0u8; 4096];
            let n = tokio::time::timeout(Duration::from_secs(30), self.stream_mut().read_chunk(&mut chunk)).await.map_err(|_| anyhow!("Connection read timeout"))??;
            if n == 0 { bail!("Connection closed unexpectedly"); }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    async fn read_exact_bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(n.min(64 * 1024 * 1024));
        while out.len() < n {
            if !self.buf.is_empty() {
                let take = (n - out.len()).min(self.buf.len());
                out.extend_from_slice(&self.buf[..take]);
                self.buf.drain(..take);
                continue;
            }
            let mut chunk = [0u8; 8192];
            let want = (n - out.len()).min(chunk.len());
            let got = tokio::time::timeout(Duration::from_secs(30), self.stream_mut().read_chunk(&mut chunk[..want])).await.map_err(|_| anyhow!("Connection read timeout"))??;
            if got == 0 { bail!("Connection closed unexpectedly"); }
            out.extend_from_slice(&chunk[..got]);
        }
        Ok(out)
    }

    async fn read_line(&mut self) -> Result<String> {
        let data = self.read_line_bytes().await?;
        match String::from_utf8(data.clone()) {
            Ok(s) => Ok(s),
            Err(_) => {
                // Fallback encoding iso-8859-1
                let (s, _, _) = encoding_rs::WINDOWS_1252.decode(&data);
                Ok(s.into_owned())
            }
        }
    }

    async fn write_line(&mut self, text: &str) -> Result<()> {
        self.stream_mut().write_all(format!("{text}\r\n").as_bytes()).await?;
        Ok(())
    }
}

#[derive(Clone)]
struct SessionState {
    id: Uuid,
    db: SessionDb,
    authenticated: bool,
    credential_username: Option<String>,
    credential_kind: Option<String>,
    client_name: Option<String>,
    secure: bool,
    log: String,
    completed_normally: bool,
    auth_failed_once: bool,
}

impl SessionState {
    fn append_log(&mut self, line: &str) {
        self.log.push_str(line.trim_end());
        self.log.push_str("\r\n");
    }
    fn client_address(&self) -> String { self.db.client_address.clone().unwrap_or_default() }
    fn as_api_session(&self) -> Value {
        json!({
            "id": self.id,
            "clientAddress": self.db.client_address,
            "clientName": self.client_name,
            "errorType": self.db.session_error_type.map(session_error_type_name),
            "startDate": self.db.start_date,
            "error": self.db.session_error,
            "warnings": []
        })
    }
}

fn session_error_type_name(v: i32) -> &'static str {
    match v { 1 => "NetworkError", 2 => "UnexpectedException", 3 => "ServerShutdown", _ => "None" }
}

struct InFlight {
    from: String,
    recipients: Vec<String>,
    received_date: chrono::DateTime<Utc>,
    data: Vec<u8>,
    declared_size: Option<i64>,
    eight_bit: Option<bool>,
    secure: bool,
    has_bare_lf: bool,
    dsn_ret: Option<String>,
    dsn_envid: Option<String>,
    dsn_notify: Vec<String>,
}

struct Conn {
    wire: Wire,
    inner: Arc<SmtpInner>,
    state: Arc<AppState>,
    session: SessionState,
    message: Option<InFlight>,
    bad_commands: i32,
    closed: bool,
}

enum VerbError {
    /// SmtpServerException with response (caught and written)
    Response(u16, String),
    /// Drop connection immediately (disconnect script)
    Disconnect,
    /// Fatal protocol/network error
    Fatal(anyhow::Error),
}

impl From<anyhow::Error> for VerbError {
    fn from(e: anyhow::Error) -> Self { VerbError::Fatal(e) }
}

async fn connection_task(stream: TcpStream, peer: SocketAddr, inner: Arc<SmtpInner>, state: Arc<AppState>) -> Result<()> {
    let start = Utc::now();
    let db_session = SessionDb {
        id: Uuid::new_v4(),
        start_date: start,
        client_address: Some(peer.ip().to_string()),
        client_name: None,
        log: Some(String::new()),
        number_of_messages: 0,
        session_error_type: Some(0),
        ..Default::default()
    };
    let session_id = db_session.id;
    let keep_sessions = inner.opts.number_of_sessions_to_keep;
    let insert_session = db_session.clone();
    let _ = state.db.run(move |db| db.insert_session(&insert_session, keep_sessions)).await;

    let mut session = SessionState {
        id: session_id,
        db: db_session,
        authenticated: false,
        credential_username: None,
        credential_kind: None,
        client_name: None,
        secure: false,
        log: String::new(),
        completed_normally: false,
        auth_failed_once: false,
    };
    state.log.info_detailed(
        "Rnwood.Smtp4dev.Server.Smtp4devServer",
        format!("SMTP session started. ClientAddress: \"{}\"", peer.ip()),
        format!("SMTP session started. ClientAddress: {}", peer.ip()),
    );
    state.notify("sessionupdated", vec![json!(session_id)]);

    let mut wire = Wire::new(SmtpStream::Plain(stream));
    if inner.opts.tls_mode == TlsMode::ImplicitTls {
        let Some(tls) = inner.tls.clone() else { return Ok(()) };
        let acceptor = TlsAcceptor::from(tls);
        let tcp = match wire.take_stream() { SmtpStream::Plain(s) => s, SmtpStream::Tls(_) => unreachable!() };
        match tokio::time::timeout(Duration::from_secs(15), acceptor.accept(tcp)).await {
            Ok(Ok(tls_stream)) => {
                wire.set_stream(SmtpStream::Tls(Box::new(tls_stream)));
                session.secure = true;
                session.db.client_address = Some(peer.ip().to_string());
            }
            Ok(Err(e)) => {
                state.log.warn("Rnwood.Smtp4dev.Server.Smtp4devServer", format!("SMTP implicit TLS handshake failed: {e}"));
                finalize_session(&state, &mut session, Some(e.to_string()), Some(1), keep_sessions).await;
                return Ok(());
            }
            Err(_) => {
                finalize_session(&state, &mut session, Some("TLS handshake timed out".into()), Some(1), keep_sessions).await;
                return Ok(());
            }
        }
    }

    let mut conn = Conn { wire, inner, state: state.clone(), session, message: None, bad_commands: 0, closed: false };
    let greeting = format!("{} smtp4dev ready", conn.inner.opts.host_name);
    if let Err(e) = conn.write_response(220, &greeting).await {
        finalize_session(&conn.state, &mut conn.session, Some(e.to_string()), Some(1), keep_sessions).await;
        return Ok(());
    }
    if conn.inner.opts.tls_mode == TlsMode::ImplicitTls { conn.session.secure = true; }

    let mut failure: Option<(String, i32)> = None;
    while !conn.closed {
        let line = match conn.wire.read_line().await {
            Ok(l) => l,
            Err(e) => {
                if !conn.session.completed_normally { failure = Some((e.to_string(), 1)); }
                break;
            }
        };
        conn.session.append_log(&line);
        let cmd = SmtpCommand::parse(&line);
        // CommandValidationExpression runs for every command line.
        let sh = conn.state.scripting_host().await;
        if sh.has_validate_command() {
            let session_json = conn.session.as_api_session();
            let command_json = json!({
                "verb": cmd.verb,
                "argumentsText": cmd.arguments,
                "isValid": cmd.is_valid,
                "isEmpty": true,
                "text": line
            });
            match sh.validate_command_async(command_json, session_json).await {
                HookAction::Accept => {}
                HookAction::Response(resp) => {
                    if let Err(e) = conn.write_response(resp.code, &resp.message).await {
                        failure = Some((e.to_string(), 1));
                        break;
                    }
                    continue;
                }
                HookAction::Disconnect => {
                    failure = Some(("Closed by scripting expression".into(), 1));
                    break;
                }
            }
        }
        let mut bad = false;
        if cmd.is_valid {
            match conn.process_command(&cmd).await {
                Ok(recognized) => { bad = !recognized; }
                Err(VerbError::Response(code, msg)) => {
                    if let Err(e) = conn.write_response(code, &msg).await { failure = Some((e.to_string(), 1)); break; }
                }
                Err(VerbError::Disconnect) => {
                    failure = Some(("Closed by scripting expression".into(), 1));
                    break;
                }
                Err(VerbError::Fatal(e)) => { failure = Some((e.to_string(), 2)); break; }
            }
        } else if !cmd.is_empty {
            bad = true;
        }
        if bad {
            conn.bad_commands += 1;
            if conn.bad_commands >= 10 {
                let _ = conn.write_response(221, "Too many bad commands. Bye!").await;
                conn.closed = true;
            } else if let Err(e) = conn.write_response(500, "Command unrecognised").await {
                failure = Some((e.to_string(), 1));
                break;
            }
        } else {
            conn.bad_commands = 0;
        }
    }
    conn.wire.shutdown().await;
    let (err, err_type) = match failure {
        Some((m, t)) => (Some(m), Some(t)),
        None => (conn.session.db.session_error.clone(), conn.session.db.session_error_type),
    };
    finalize_session(&state, &mut conn.session, err, err_type, keep_sessions).await;
    Ok(())
}

async fn finalize_session(state: &AppState, session: &mut SessionState, error: Option<String>, error_type: Option<i32>, keep_sessions: i32) {
    session.db.client_name = session.client_name.clone();
    session.db.log = Some(session.log.clone());
    session.db.end_date = Some(Utc::now());
    session.db.session_error = error;
    // The reference SMTP library stores the non-nullable SessionErrorType enum
    // (0 == None) for every session, so the API serializes "None" normally.
    session.db.session_error_type = Some(error_type.unwrap_or(0));
    session.db.has_bare_line_feed = false;
    let session_snapshot = session.db.clone();
    let _ = state.db.run(move |db| db.update_session(&session_snapshot)).await;
    let _ = state.db.run(move |db| db.trim_sessions(keep_sessions)).await;
    let client = session.db.client_address.clone().unwrap_or_default();
    let now = Utc::now();
    let duration_ms = (now - session.db.start_date).num_microseconds().unwrap_or(0) as f64 / 1000.0;
    state.log.info_detailed(
        "Rnwood.Smtp4dev.Server.Smtp4devServer",
        format!("SMTP session completed. ClientAddress: \"{client}\", MessageCount: {}, Duration: {duration_ms:.4}ms", session.db.number_of_messages),
        format!("SMTP session completed. ClientAddress: {client}, MessageCount: {}, Duration: {duration_ms:.4}ms", session.db.number_of_messages),
    );
    state.notify("sessionupdated", vec![json!(session.id)]);
    state.notify("sessionschanged", vec![]);
}

impl Conn {
    async fn write_response(&mut self, code: u16, message: &str) -> Result<()> {
        let lines: Vec<&str> = message.split("\r\n").collect();
        let mut out = String::new();
        let single = lines.len() == 1;
        for (idx, line) in lines.iter().enumerate() {
            let decorated;
            let line = if single && !line.is_empty() && (code < 300 || code >= 400)
                && !line.as_bytes().first().map(|b| b.is_ascii_digit()).unwrap_or(false) {
                decorated = format!("{} {}", enhanced_status_for(code), line);
                decorated.as_str()
            } else {
                *line
            };
            if idx + 1 == lines.len() {
                if line.is_empty() { out.push_str(&format!("{code}")); }
                else { out.push_str(&format!("{code} {line}")); }
            } else {
                out.push_str(&format!("{code}-{line}"));
            }
            out.push_str("\r\n");
        }
        let trimmed = out.trim_end();
        self.session.append_log(trimmed);
        self.wire.stream_mut().write_all(out.as_bytes()).await?;
        Ok(())
    }

    async fn reject(&mut self, code: u16, message: &str) -> Result<()> {
        self.write_response(code, message).await
    }

    fn ehlo_keywords(&self) -> Vec<String> {
        let o = &self.inner.opts;
        let mut kw = Vec::new();
        kw.push("8BITMIME".into());
        match o.max_message_size {
            Some(m) if m >= 0 => kw.push(format!("SIZE={m}")),
            _ => kw.push("SIZE".into()),
        }
        kw.push("SMTPUTF8".into());
        kw.push("PIPELINING".into());
        kw.push("CHUNKING".into());
        kw.push("DSN".into());
        kw.push("ENHANCEDSTATUSCODES".into());
        if !self.session.secure && o.tls_mode == TlsMode::StartTls {
            kw.push("STARTTLS".into());
        }
        let auth = self.enabled_auth_mechanisms();
        if !auth.is_empty() {
            kw.push(format!("AUTH={}", auth.join(" ")));
            kw.push(format!("AUTH {}", auth.join(" ")));
        }
        kw
    }

    fn enabled_auth_mechanisms(&self) -> Vec<String> {
        let raw = if self.session.secure { &self.inner.opts.smtp_enabled_auth_types_when_secure_connection } else { &self.inner.opts.smtp_enabled_auth_types_when_not_secure_connection };
        let enabled: Vec<String> = raw.split(',').map(|s| s.trim().to_ascii_uppercase()).filter(|s| !s.is_empty()).collect();
        ["SCRAM-SHA-256", "SCRAM-SHA-1", "CRAM-MD5", "PLAIN", "LOGIN", "XOAUTH2", "ANONYMOUS"].iter().filter(|m| enabled.iter().any(|e| e.eq_ignore_ascii_case(m))).map(|s| s.to_string()).collect()
    }

    async fn read_auth_line(&mut self) -> Result<Option<String>> {
        let line = self.wire.read_line().await?;
        self.session.append_log(&line);
        if line == "*" { return Ok(Some("*".into())); }
        Ok(Some(line))
    }

    async fn process_command(&mut self, cmd: &SmtpCommand) -> std::result::Result<bool, VerbError> {
        let verb_upper = cmd.verb.to_ascii_uppercase();
        match verb_upper.as_str() {
            "HELO" => {
                if self.session.client_name.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
                    self.write_response(503, "You already said HELO").await?;
                } else {
                    self.session.client_name = Some(cmd.arguments.clone());
                    self.write_response(250, "Nice to meet you").await?;
                }
            }
            "EHLO" => {
                self.session.client_name = Some(cmd.arguments.clone());
                let mut msg = String::from("Nice to meet you.");
                for k in self.ehlo_keywords() { msg.push_str("\r\n"); msg.push_str(&k); }
                self.write_response(250, &msg).await?;
            }
            "QUIT" => {
                self.write_response(221, "Goodbye").await?;
                self.session.completed_normally = true;
                self.closed = true;
                self.wire.shutdown().await;
            }
            "NOOP" => self.write_response(250, "Successfully did nothing").await?,
            "RSET" => { self.message = None; self.write_response(250, "Rset completed").await?; }
            "MAIL" => self.mail_verb(cmd).await?,
            "RCPT" => self.rcpt_verb(cmd).await?,
            "DATA" => self.data_verb().await?,
            "BDAT" => self.bdat_verb(cmd).await?,
            "VRFY" => self.write_response(252, "Cannot VRFY user, but will accept message").await?,
            "EXPN" => self.write_response(502, "Command not implemented").await?,
            "HELP" => self.write_response(214, "HELO EHLO MAIL RCPT DATA BDAT RSET NOOP QUIT STARTTLS AUTH VRFY EXPN HELP").await?,
            "STARTTLS" => {
                if self.inner.opts.tls_mode != TlsMode::StartTls {
                    return Ok(false);
                }
                self.starttls_verb().await?
            }
            "AUTH" => self.auth_verb(cmd).await?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    async fn mail_verb(&mut self, cmd: &SmtpCommand) -> std::result::Result<(), VerbError> {
        let sub = SmtpCommand::parse(&cmd.arguments);
        if !sub.verb.eq_ignore_ascii_case("FROM") {
            self.write_response(504, &format!("Subcommand {} not implemented", sub.verb)).await?;
            return Ok(());
        }
        if self.message.is_some() {
            self.write_response(503, "You already told me who the message was from").await?;
            return Ok(());
        }
        if sub.arguments.is_empty() {
            self.write_response(501, "Must specify from address or <>").await?;
            return Ok(());
        }
        let args = split_arguments(&sub.arguments);
        let Some(first) = args.first() else { self.write_response(501, "Must specify from address or <>").await?; return Ok(()); };
        if !first.starts_with('<') || !first.ends_with('>') || first.len() < 2 {
            self.write_response(501, "Must specify from address <address> or <>").await?;
            return Ok(());
        }
        let from = first[1..first.len() - 1].to_string();
        // Host hook OnMessageStart.
        if self.inner.opts.secure_connection_required && !self.session.secure {
            return Err(VerbError::Response(451, "Secure connection required".into()));
        }
        if self.inner.opts.authentication_required && !self.session.authenticated {
            return Err(VerbError::Response(530, "Authentication is required".into()));
        }
        let mut inflight = InFlight {
            from,
            recipients: Vec::new(),
            received_date: Utc::now(),
            data: Vec::new(),
            declared_size: None,
            eight_bit: None,
            secure: self.session.secure,
            has_bare_lf: false,
            dsn_ret: None,
            dsn_envid: None,
            dsn_notify: Vec::new(),
        };
        let mut param_error: Option<(u16, String)> = None;
        for token in args.iter().skip(1) {
            if token.is_empty() { continue; }
            let (key, value) = match token.split_once('=') { Some((k, v)) => (k, if v.is_empty() { None } else { Some(v) }), None => (token.as_str(), None) };
            match key.to_ascii_uppercase().as_str() {
                "SIZE" => match value.and_then(|v| v.parse::<i64>().ok()) {
                    // SIZE=0 is valid (RFC 1870) but declares nothing to enforce.
                    Some(size) if size >= 0 => inflight.declared_size = Some(size).filter(|s| *s > 0),
                    _ => { param_error = Some((501, "Bad message size specified".into())); }
                },
                "BODY" => match value.map(|v| v.to_ascii_uppercase()) {
                    Some(v) if v == "8BITMIME" => inflight.eight_bit = Some(true),
                    Some(v) if v == "7BIT" => inflight.eight_bit = Some(false),
                    _ => { param_error = Some((501, "BODY parameter value invalid - must be either 7BIT or 8BITMIME".into())); }
                },
                "SMTPUTF8" => inflight.eight_bit = Some(true),
                "RET" => match value.map(|v| v.to_ascii_uppercase()) {
                    Some(v) if v == "FULL" || v == "HDRS" => inflight.dsn_ret = Some(v),
                    _ => { param_error = Some((501, "RET parameter value invalid - must be FULL or HDRS".into())); }
                },
                "ENVID" => inflight.dsn_envid = value.map(str::to_string),
                "AUTH" => {
                    if value.is_none() {
                        param_error = Some((501, "AUTH parameter must have a value or <>".into()));
                    }
                }
                other => {
                    if param_error.is_none() { param_error = Some((501, format!("Parameter {other} is not recognised"))); }
                }
            }
            if param_error.is_some() { break; }
        }
        if let Some((c, m)) = param_error {
            self.message = None;
            return Err(VerbError::Response(c, m));
        }
        if let (Some(declared), Some(max)) = (inflight.declared_size, self.inner.opts.max_message_size.filter(|m| *m > 0)) {
            if declared > max {
                self.message = None;
                return Err(VerbError::Response(552, "Message exceeds fixed size limit".into()));
            }
        }
        self.message = Some(inflight);
        self.write_response(250, "New message started").await?;
        Ok(())
    }

    async fn rcpt_verb(&mut self, cmd: &SmtpCommand) -> std::result::Result<(), VerbError> {
        let sub = SmtpCommand::parse(&cmd.arguments);
        if !sub.verb.eq_ignore_ascii_case("TO") {
            self.write_response(504, &format!("Subcommand {} not implemented", sub.verb)).await?;
            return Ok(());
        }
        if self.message.is_none() {
            self.write_response(503, "No current message").await?;
            return Ok(());
        }
        let arg = sub.arguments.clone();
        let args = split_arguments(&arg);
        let Some(first) = args.first() else { self.write_response(501, "Must specify to address <address>").await?; return Ok(()); };
        if first == "<>" || !first.starts_with('<') || !first.ends_with('>') || first.len() < 2 {
            self.write_response(501, "Must specify to address <address>").await?;
            return Ok(());
        }
        let mut param_error: Option<(u16, String)> = None;
        let mut notify: Vec<String> = Vec::new();
        for token in args.iter().skip(1) {
            if token.is_empty() { continue; }
            let (key, value) = match token.split_once('=') { Some((k, v)) => (k, if v.is_empty() { None } else { Some(v) }), None => (token.as_str(), None) };
            match key.to_ascii_uppercase().as_str() {
                "NOTIFY" => {
                    let Some(val) = value else { param_error = Some((501, "NOTIFY parameter must have a value".into())); break; };
                    for part in val.split(',') {
                        if !matches!(part.to_ascii_uppercase().as_str(), "NEVER" | "SUCCESS" | "FAILURE" | "DELAY") {
                            param_error = Some((501, "NOTIFY parameter value invalid".into()));
                            break;
                        }
                        notify.push(part.to_ascii_uppercase());
                    }
                    if param_error.is_some() { break; }
                }
                "ORCPT" => {
                    if value.is_none() { param_error = Some((501, "ORCPT parameter must have a value".into())); break; }
                }
                other => { param_error = Some((501, format!("Parameter {other} is not recognised"))); break; }
            }
        }
        if let Some((c, m)) = param_error { return Err(VerbError::Response(c, m)); }
        let address = first[1..first.len() - 1].to_string();
        // RecipientValidationExpression hook.
        let sh = self.state.scripting_host().await;
        if !sh.recipient_validation_expression.trim().is_empty() {
            let session_json = self.session.as_api_session();
            match sh.validate_recipient_async(&address, session_json).await {
                HookAction::Accept => {}
                HookAction::Response(resp) => return Err(VerbError::Response(resp.code, resp.message)),
                HookAction::Disconnect => return Err(VerbError::Disconnect),
            }
        }
        if let Some(m) = &mut self.message {
            m.recipients.push(address);
            m.dsn_notify.extend(notify);
        }
        self.write_response(250, "Recipient accepted").await?;
        Ok(())
    }

    async fn data_verb(&mut self) -> std::result::Result<(), VerbError> {
        let Some(mut inflight) = self.message.take() else {
            self.write_response(503, "Bad sequence of commands").await?;
            return Ok(());
        };
        inflight.secure = self.session.secure;
        inflight.has_bare_lf = false;
        let max_size = self.inner.opts.max_message_size;
        self.write_response(354, "End message with period").await?;
        self.session.append_log("[message data omitted]");
        let mut first_line = true;
        let mut message_size: i64 = 0;
        let mut exceeded = false;
        let mut lines: Vec<Vec<u8>> = Vec::new();
        loop {
            let mut data = match self.wire.read_line_bytes().await {
                Ok(d) => d,
                Err(e) => { return Err(VerbError::Fatal(e)); }
            };
            if data == b"." { break; }
            if data.first() == Some(&b'.') { data.remove(0); }
            if self.wire.last_line_had_bare_lf { inflight.has_bare_lf = true; }
            let additional = data.len() as i64 + if first_line { 0 } else { 2 };
            if let Some(max) = max_size.filter(|m| *m > 0) {
                if additional > max - message_size { exceeded = true; break; }
            }
            if !first_line { message_size += 2; }
            message_size += data.len() as i64;
            lines.push(data);
            first_line = false;
        }
        if exceeded {
            self.write_response(552, "Message exceeds fixed size limit").await?;
            self.closed = true;
            return Ok(());
        }
        let mut raw = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            if idx > 0 { raw.extend_from_slice(b"\r\n"); }
            raw.extend_from_slice(line);
        }
        inflight.data = raw;
        self.accept_inflight(inflight).await
    }

    async fn bdat_verb(&mut self, cmd: &SmtpCommand) -> std::result::Result<(), VerbError> {
        if self.message.is_none() {
            self.write_response(503, "Bad sequence of commands").await?;
            return Ok(());
        }
        let parts: Vec<&str> = cmd.arguments.split_whitespace().collect();
        if parts.is_empty() || parts.len() > 2 {
            self.write_response(501, "Invalid BDAT command").await?;
            return Ok(());
        }
        let Ok(size) = parts[0].parse::<usize>() else {
            self.write_response(501, "Invalid chunk size").await?;
            return Ok(());
        };
        let last = match parts.get(1) {
            Some(v) if v.eq_ignore_ascii_case("LAST") => true,
            Some(_) => { self.write_response(501, "Invalid BDAT command").await?; return Ok(()); }
            None => false,
        };
        let current_len = self.message.as_ref().map(|m| m.data.len()).unwrap_or(0);
        if let Some(max) = self.inner.opts.max_message_size.filter(|m| *m > 0) {
            if current_len as i64 + size as i64 > max {
                self.write_response(552, "Message exceeds fixed size limit").await?;
                self.closed = true;
                return Ok(());
            }
        }
        let chunk = match self.wire.read_exact_bytes(size).await {
            Ok(c) => c,
            Err(e) => return Err(VerbError::Fatal(e)),
        };
        self.session.append_log(&format!("[BDAT chunk {} bytes omitted]", chunk.len()));
        let bare_lf = chunk.iter().enumerate().any(|(i, b)| *b == b'\n' && (i == 0 || chunk[i - 1] != b'\r'));
        if let Some(m) = &mut self.message {
            m.data.extend_from_slice(&chunk);
            if bare_lf { m.has_bare_lf = true; }
            m.secure = self.session.secure;
        }
        if last {
            let inflight = self.message.take().expect("inflight message");
            self.accept_inflight(inflight).await
        } else {
            self.write_response(250, "Chunk received").await?;
            Ok(())
        }
    }

    async fn accept_inflight(&mut self, inflight: InFlight) -> std::result::Result<(), VerbError> {
        // Optional MessageValidationExpression before acceptance.
        let converted = mime::convert_message(&inflight.data, Some(&inflight.from), &inflight.recipients, &inflight.recipients, inflight.secure, inflight.eight_bit.unwrap_or(false), inflight.has_bare_lf, inflight.received_date)
            .map_err(|e| VerbError::Fatal(e.into()))?;
        let sh = self.state.scripting_host().await;
        if sh.has_validate_message() {
            let id = converted.id;
            let temp_db = db_message_from_new(&converted, id);
            let api_message = mime::build_message_dto(&temp_db);
            let session_json = self.session.as_api_session();
            match sh.validate_message_async(serde_json::to_value(&api_message).unwrap_or(Value::Null), session_json).await {
                HookAction::Accept => {}
                HookAction::Response(resp) => {
                    self.message = None;
                    return Err(VerbError::Response(resp.code, resp.message));
                }
                HookAction::Disconnect => {
                    self.message = None;
                    return Err(VerbError::Disconnect);
                }
            }
        }
        self.write_response(250, "Mail accepted").await?;
        self.message = None;
        let client = self.session.db.client_address.clone().unwrap_or_default();
        let recipients_joined = inflight.recipients.join(", ");
        let secure_display = if inflight.secure { "True" } else { "False" };
        let secure_formatted = if inflight.secure { "true" } else { "false" };
        // Reference session data count includes the final CRLF line terminator.
        let declared_size = inflight.data.len() + 2;
        self.state.log.info_detailed(
            "Rnwood.Smtp4dev.Server.Smtp4devServer",
            format!("SMTP message received. ClientAddress: \"{client}\", From: \"{}\", To: \"{recipients_joined}\", SecureConnection: {secure_display}, DeclaredSize: {declared_size}", inflight.from),
            format!("SMTP message received. ClientAddress: {client}, From: {}, To: {recipients_joined}, SecureConnection: {secure_formatted}, DeclaredSize: {declared_size}", inflight.from),
        );
        self.commit_message(inflight, converted).await.map_err(VerbError::Fatal)?;
        Ok(())
    }

    async fn commit_message(&mut self, inflight: InFlight, converted: NewMessage) -> Result<()> {
        self.session.db.number_of_messages += 1;
        if inflight.has_bare_lf { self.session.db.has_bare_line_feed = true; }
        let groups = self.target_mailboxes(&inflight, &converted).await;
        if groups.is_empty() {
            self.state.log.warn("Rnwood.Smtp4dev.Server.Smtp4devServer", "Message delivery failed - no matching mailboxes");
            return Ok(());
        }
        for (mailbox_name, recipients) in groups {
            let recipient_json = serde_json::to_string(&recipients).unwrap_or_else(|_| "[]".into());
            self.state.log.info_detailed(
                "Rnwood.Smtp4dev.Server.Smtp4devServer",
                format!("Processing received message for mailbox '\"{mailbox_name}\"' for recipients '{recipient_json}'"),
                format!("Processing received message for mailbox '{mailbox_name}' for recipients '{recipient_json}'"),
            );
            let mailbox_name_db = mailbox_name.clone();
            let mailbox = self.state.db.run(move |db| db.ensure_mailbox_and_folders(&mailbox_name_db)).await?;
            let inbox_name_db = mailbox_name.clone();
            let inbox = self.state.db.run(move |db| db.ensure_folder(&inbox_name_db, "INBOX")).await?;
            let mut msg = mime::convert_message(&inflight.data, Some(&inflight.from), &inflight.recipients, &recipients, inflight.secure, inflight.eight_bit.unwrap_or(false), inflight.has_bare_lf, inflight.received_date)?;
            msg.mailbox_id = mailbox.id;
            msg.mailbox_folder_id = Some(inbox.id);
            msg.session_id = Some(self.session.id);
            msg.is_unread = true;
            msg.analysis_status = Some("pending".into());
            // automatic relay before insertion (like ProcessMessage)
            let relay_opts = self.state.relay_options().await;
            let mut relay_error: Option<String> = None;
            let mut relayed: Vec<relay::RelayedRecipient> = Vec::new();
            if relay_opts.is_enabled() {
                let temp_db = db_message_from_new(&msg, msg.id);
                let api_message = mime::build_message_dto(&temp_db);
                let session_json = self.session.as_api_session();
                let sh = self.state.scripting_host().await;
                let mut targets: Vec<String> = Vec::new();
                for r in inflight.recipients.iter() {
                    let normalized = r.trim().trim_start_matches('<').trim_end_matches('>').to_string();
                    if relay_opts.automatic_emails.iter().any(|a| a.eq_ignore_ascii_case(&normalized)) {
                        targets.push(normalized);
                    }
                    let api_val = serde_json::to_value(&api_message).unwrap_or(Value::Null);
                    for extra in sh.get_auto_relay_recipients_async(api_val, r, session_json.clone()).await {
                        targets.push(extra.trim().trim_start_matches('<').trim_end_matches('>').to_string());
                    }
                }
                targets.sort_by_key(|s| s.to_ascii_lowercase());
                targets.dedup_by_key(|s| s.to_ascii_lowercase());
                let (relayed_res, errors) = relay::relay_captured_message(&relay_opts, &msg.data, &relay_opts.sender_address, &targets).await;
                relayed = relayed_res;
                if !errors.is_empty() {
                    relay_error = Some(errors.into_iter().map(|(a, e)| format!("{a}: {e}")).collect::<Vec<_>>().join("\n"));
                }
            }
            msg.relay_error = relay_error;
            let keep_messages = self.inner.opts.number_of_messages_to_keep;
            let inserted = self.state.db.run(move |db| db.insert_message(msg, keep_messages)).await?;
            for r in &relayed {
                let relay_id = inserted.id;
                let email = r.email.clone();
                let _ = self.state.db.run(move |db| db.add_relay(relay_id, &email)).await;
            }
            self.state.notify("messageschanged", vec![json!(mailbox_name)]);
            self.state.log.info_detailed(
                "Rnwood.Smtp4dev.Server.Smtp4devServer",
                format!("Message processing completed. MessageId: {}, Mailbox: \"{mailbox_name}\", ImapUid: {}", inserted.id, inserted.imap_uid),
                format!("Message processing completed. MessageId: \"{}\", Mailbox: {mailbox_name}, ImapUid: {}", inserted.id, inserted.imap_uid),
            );
            self.state.analysis_queue.enqueue(inserted.id, false);
            self.state.deliver_to_stdout_if_needed(&mailbox_name, &inserted.data).await;
        }
        Ok(())
    }

    async fn target_mailboxes(&self, inflight: &InFlight, converted: &NewMessage) -> Vec<(String, Vec<String>)> {
        let opts = &self.inner.opts;
        let authenticated_username = if self.session.authenticated && matches!(self.session.credential_kind.as_deref(), Some("USERNAME_PASSWORD") | Some("CRAMMD5") | Some("USERNAME_ACESSTOKEN")) {
            self.session.credential_username.clone()
        } else { None };
        let user_default_mailbox = authenticated_username.as_ref().and_then(|u| opts.users.iter().find(|x| x.username.eq_ignore_ascii_case(u)).map(|x| x.default_mailbox.clone()));
        let mut groups: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        if opts.deliver_messages_to_users_default_mailbox {
            if let Some(uname) = authenticated_username.as_ref().filter(|u| !u.trim().is_empty()) {
                let user_mb = opts.users.iter().find(|x| x.username.eq_ignore_ascii_case(uname)).map(|x| x.default_mailbox.clone()).unwrap_or_else(|| "Default".into());
                if !user_mb.eq_ignore_ascii_case("Default") && opts.mailboxes.iter().any(|m| m.name.eq_ignore_ascii_case(&user_mb)) {
                    groups.insert(user_mb, inflight.recipients.clone());
                    return groups.into_iter().collect();
                }
                groups.insert("Default".into(), inflight.recipients.clone());
                return groups.into_iter().collect();
            }
        }
        let need_headers = opts.mailboxes.iter().any(|m| !m.header_filters.is_empty());
        let mut headers = std::collections::HashMap::<String, String>::new();
        if need_headers {
            if let Ok(parsed) = mailparse::parse_mail(&inflight.data) {
                for h in &parsed.headers {
                    let key = h.get_key().to_ascii_lowercase();
                    if !headers.contains_key(&key) { headers.insert(key, h.get_value()); }
                }
            }
        }
        let mut candidates = opts.mailboxes.clone();
        candidates.push(MailboxOptions { name: "Default".into(), recipients: "*".into(), ..Default::default() });
        for recipient in &inflight.recipients {
            if let Some(mb) = find_mailbox_for_recipient(recipient, &candidates, self.session.client_name.as_deref().unwrap_or(""), &self.session.client_address(), &headers, authenticated_username.as_deref(), user_default_mailbox.as_deref()) {
                groups.entry(mb.name.clone()).or_default().push(recipient.clone());
            } else {
                self.state.log.warn("Rnwood.Smtp4dev.Server.Smtp4devServer", format!("Message delivery failed - recipient '{}' does not match any mailbox", recipient));
            }
        }
        if groups.iter().any(|(_, r)| r.len() != inflight.recipients.len()) && false {
            // no-op: reference logs warnings per unmatched recipient
        }
        let _ = converted;
        groups.into_iter().collect()
    }

    async fn starttls_verb(&mut self) -> std::result::Result<(), VerbError> {
        if self.inner.opts.tls_mode != TlsMode::StartTls {
            self.write_response(502, "TLS configuration error - no certificate").await?;
            return Ok(());
        }
        let Some(tls) = self.inner.tls.clone() else { self.write_response(502, "TLS configuration error - no certificate").await?; return Ok(()); };
        self.write_response(220, "Ready to start TLS").await?;
        let tcp = match self.wire.take_stream() {
            SmtpStream::Plain(s) => s,
            SmtpStream::Tls(_) => return Err(VerbError::Fatal(anyhow!("Connection is already secure"))),
        };
        let acceptor = TlsAcceptor::from(tls);
        match tokio::time::timeout(Duration::from_secs(15), acceptor.accept(tcp)).await {
            Ok(Ok(s)) => {
                self.wire.set_stream(SmtpStream::Tls(Box::new(s)));
                self.wire.buf.clear();
                self.session.secure = true;
                Ok(())
            }
            Ok(Err(e)) => Err(VerbError::Fatal(anyhow!("TLS handshake failed: {e}"))),
            Err(_) => Err(VerbError::Fatal(anyhow!("TLS handshake timed out"))),
        }
    }

    async fn auth_verb(&mut self, cmd: &SmtpCommand) -> std::result::Result<(), VerbError> {
        if cmd.arguments.trim().is_empty() {
            self.write_response(501, "Must specify AUTH mechanism as a parameter").await?;
            return Ok(());
        }
        if self.session.authenticated {
            self.write_response(503, "Already authenticated").await?;
            return Ok(());
        }
        let mut parts = cmd.arguments.splitn(2, ' ');
        let mech = parts.next().unwrap_or("").trim().to_ascii_uppercase();
        let initial = parts.next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if !matches!(mech.as_str(), "PLAIN" | "LOGIN" | "CRAM-MD5" | "XOAUTH2" | "SCRAM-SHA-256" | "SCRAM-SHA-1" | "ANONYMOUS") {
            self.write_response(504, "Specified AUTH mechanism not supported").await?;
            return Ok(());
        }
        if !self.enabled_auth_mechanisms().iter().any(|m| m == &mech) {
            self.write_response(535, "Specified AUTH mechanism not allowed right now (might require secure connection etc)").await?;
            return Ok(());
        }
        if mech == "ANONYMOUS" {
            self.session.authenticated = true;
            self.session.credential_kind = Some("ANONYMOUS".into());
            self.write_response(235, "Authenticated OK").await?;
            return Ok(());
        }
        let creds: Result<(String, String, String, Value), (u16, String)> = match mech.as_str() {
            "PLAIN" => self.auth_plain(initial).await,
            "LOGIN" => self.auth_login(initial).await,
            "CRAM-MD5" => self.auth_cram(initial).await,
            "XOAUTH2" => self.auth_xoauth2(initial).await,
            "SCRAM-SHA-256" | "SCRAM-SHA-1" => self.auth_scram(&mech, initial).await,
            _ => Err((504, "Specified AUTH mechanism not supported".into())),
        };
        match creds {
            Ok((kind, username, password, cred_json)) => {
                match self.validate_credentials(username.clone(), password.clone(), kind.clone(), cred_json).await {
                    Ok(AuthResult::Success) => {
                        self.session.authenticated = true;
                        self.session.credential_username = Some(username);
                        self.session.credential_kind = Some(kind);
                        self.write_response(235, "Authenticated OK").await?;
                    }
                    Ok(AuthResult::Failure | AuthResult::TemporaryFailure) => {
                        self.write_response(535, "Authentication failure").await?;
                    }
                    Err(e) => return Err(e),
                }
                Ok(())
            }
            Err((code, msg)) => {
                if code == 501 && msg == "__ABORT__" { self.write_response(501, "Authentication aborted").await?; }
                else { self.write_response(code, &msg).await?; }
                Ok(())
            }
        }
    }

    async fn auth_plain(&mut self, initial: Option<String>) -> std::result::Result<(String, String, String, Value), (u16, String)> {
        let data = match initial.filter(|d| !d.is_empty()) {
            Some(d) => d,
            None => {
                if let Err(e) = self.write_response(334, "").await { return Err((421, e.to_string())); }
                match self.read_auth_line().await {
                    Ok(Some(l)) if l == "*" => return Err((501, "__ABORT__".into())),
                    Ok(Some(l)) if l.is_empty() => return Err((535, "Missing auth data".into())),
                    Ok(Some(l)) => l,
                    _ => return Err((421, "Connection closed".into())),
                }
            }
        };
        let decoded = decode_b64(&data).map_err(|_| (535, "Bad Base64 data".into()))?;
        let parts: Vec<&str> = decoded.split('\0').collect();
        if parts.len() != 3 { return Err((535, "Auth data in incorrect format".into())); }
        let username = parts[1].to_string();
        let password = parts[2].to_string();
        let json = json!({"type": "USERNAME_PASSWORD", "username": username, "password": password});
        Ok(("USERNAME_PASSWORD".into(), username, password, json))
    }

    async fn auth_login(&mut self, initial: Option<String>) -> std::result::Result<(String, String, String, Value), (u16, String)> {
        let username = match initial {
            Some(d) if !d.is_empty() => decode_b64(&d).map_err(|_| (535, "Bad Base64 data".into()))?,
            _ => {
                if let Err(e) = self.write_response(334, &b64(b"Username:")).await { return Err((421, e.to_string())); }
                let line = match self.read_auth_line().await { Ok(Some(l)) => l, _ => return Err((421, "Connection closed".into())) };
                if line == "*" { return Err((501, "__ABORT__".into())); }
                decode_b64(&line).map_err(|_| (535, "Bad Base64 data".into()))?
            }
        };
        if let Err(e) = self.write_response(334, &b64(b"Password:")).await { return Err((421, e.to_string())); }
        let line = match self.read_auth_line().await { Ok(Some(l)) => l, _ => return Err((421, "Connection closed".into())) };
        if line == "*" { return Err((501, "__ABORT__".into())); }
        let password = decode_b64(&line).map_err(|_| (535, "Bad Base64 data".into()))?;
        let json = json!({"type": "USERNAME_PASSWORD", "username": username, "password": password});
        Ok(("USERNAME_PASSWORD".into(), username, password, json))
    }

    async fn auth_cram(&mut self, _initial: Option<String>) -> std::result::Result<(String, String, String, Value), (u16, String)> {
        let challenge = format!("{}.{}@{}", rand::random::<u16>() % 32768, Utc::now().timestamp_micros(), self.inner.opts.host_name);
        if let Err(e) = self.write_response(334, &b64(challenge.as_bytes())).await { return Err((421, e.to_string())); }
        let line = match self.read_auth_line().await { Ok(Some(l)) => l, _ => return Err((421, "Connection closed".into())) };
        if line == "*" { return Err((501, "__ABORT__".into())); }
        let decoded = decode_b64(&line).map_err(|_| (535, "Bad Base64 data".into()))?;
        let parts: Vec<&str> = decoded.split(' ').collect();
        if parts.len() != 2 { return Err((535, "Response in incorrect format - should be USERNAME RESPONSE".into())); }
        let username = parts[0].to_string();
        let response = parts[1].to_string();
        let json = json!({"type": "CRAMMD5", "username": username, "challenge": challenge, "challengeResponse": response});
        Ok(("CRAMMD5".into(), username, response, json))
    }

    async fn auth_scram(&mut self, mech: &str, initial: Option<String>) -> std::result::Result<(String, String, String, Value), (u16, String)> {
        let first_b64 = match initial.filter(|d| !d.is_empty()) {
            Some(d) => d,
            None => {
                if let Err(e) = self.write_response(334, "").await { return Err((421, e.to_string())); }
                match self.read_auth_line().await {
                    Ok(Some(l)) if l == "*" => return Err((501, "__ABORT__".into())),
                    Ok(Some(l)) if l.is_empty() => return Err((535, "Missing auth data".into())),
                    Ok(Some(l)) => l,
                    _ => return Err((421, "Connection closed".into())),
                }
            }
        };
        let first_msg = decode_b64(&first_b64).map_err(|_| (535, "Bad Base64 data".into()))?;
        let first_bare = if first_msg.starts_with("n,,") { first_msg[3..].to_string() } else if first_msg.starts_with("y,,") { first_msg[3..].to_string() } else { first_msg.clone() };
        let attrs = parse_scram_attrs(&first_bare);
        let username = attrs.get("n").cloned().unwrap_or_default().replace("=2C", ",").replace("=3D", "=");
        let client_nonce = attrs.get("r").cloned().unwrap_or_default();
        if username.is_empty() || client_nonce.is_empty() { return Err((535, "Auth data in incorrect format".into())); }
        let server_nonce = format!("{}{}", client_nonce, base64::engine::general_purpose::STANDARD_NO_PAD.encode(rand::random::<[u8; 12]>()));
        let salt = rand::random::<[u8; 16]>();
        let iterations = 4096u32;
        let server_first = format!("r={},s={},i={}", server_nonce, base64::engine::general_purpose::STANDARD.encode(salt), iterations);
        if let Err(e) = self.write_response(334, &b64(server_first.as_bytes())).await { return Err((421, e.to_string())); }
        let final_line = match self.read_auth_line().await {
            Ok(Some(l)) if l == "*" => return Err((501, "__ABORT__".into())),
            Ok(Some(l)) if !l.is_empty() => l,
            _ => return Err((421, "Connection closed".into())),
        };
        let final_msg = decode_b64(&final_line).map_err(|_| (535, "Bad Base64 data".into()))?;
        let proof_pos = final_msg.rfind(",p=").ok_or((535, "Auth data in incorrect format".into()))?;
        let client_final_without_proof = final_msg[..proof_pos].to_string();
        let proof_b64 = final_msg[proof_pos + 3..].to_string();
        let final_attrs = parse_scram_attrs(&final_msg);
        if final_attrs.get("r").map(|s| s.as_str()) != Some(server_nonce.as_str()) {
            return Err((535, "Authentication failure".into()));
        }
        let auth_message = format!("{},{},{}", first_bare, server_first, client_final_without_proof);
        let cred_json = json!({
            "type": mech,
            "username": username,
            "mechanism": mech,
            "salt": base64::engine::general_purpose::STANDARD.encode(salt),
            "iterations": iterations,
            "clientFirstBare": first_bare,
            "serverFirst": server_first,
            "clientFinalWithoutProof": client_final_without_proof,
            "proof": proof_b64,
            "authMessage": auth_message,
        });
        Ok((mech.to_string(), username, proof_b64, cred_json))
    }

    async fn auth_xoauth2(&mut self, initial: Option<String>) -> std::result::Result<(String, String, String, Value), (u16, String)> {
        let data = match initial.filter(|d| !d.is_empty()) {
            Some(d) => d,
            None => {
                if let Err(e) = self.write_response(334, "").await { return Err((421, e.to_string())); }
                match self.read_auth_line().await {
                    Ok(Some(l)) if l == "*" => return Err((501, "__ABORT__".into())),
                    Ok(Some(l)) if l.is_empty() => return Err((535, "Missing auth data".into())),
                    Ok(Some(l)) => l,
                    _ => return Err((421, "Connection closed".into())),
                }
            }
        };
        let decoded = decode_b64(&data).map_err(|_| (535, "Bad Base64 data".into()))?;
        let parts: Vec<&str> = decoded.split('\u{1}').collect();
        if parts.len() != 4 { return Err((535, "Auth data in incorrect format".into())); }
        let Some(username) = parts[0].strip_prefix("user=").filter(|s| !s.is_empty()) else { return Err((535, "Auth data in incorrect format".into())); };
        let Some(token) = parts[1].strip_prefix("auth=Bearer ").filter(|s| !s.is_empty()) else { return Err((535, "Auth data in incorrect format".into())); };
        let json = json!({"type": "USERNAME_ACESSTOKEN", "username": username, "accessToken": token});
        Ok(("USERNAME_ACESSTOKEN".into(), username.to_string(), token.to_string(), json))
    }

    async fn validate_credentials(&mut self, username: String, password: String, kind: String, cred_json: Value) -> std::result::Result<AuthResult, VerbError> {
        let session_json = self.session.as_api_session();
        let sh = self.state.scripting_host().await;
        match sh.validate_credentials_async(cred_json.clone(), session_json).await {
            CredentialAction::NoScript => {}
            CredentialAction::Result(r) => return Ok(r),
            CredentialAction::Response(resp) => return Err(VerbError::Response(resp.code, resp.message)),
            CredentialAction::Disconnect => return Err(VerbError::Disconnect),
        }
        if self.inner.opts.smtp_allow_any_credentials { return Ok(AuthResult::Success); }
        match kind.as_str() {
            "USERNAME_PASSWORD" | "CRAMMD5" => {
                let Some(user) = self.inner.opts.users.iter().find(|u| u.username.eq_ignore_ascii_case(&username)) else { return Ok(AuthResult::Failure); };
                if kind == "CRAMMD5" {
                    let challenge = cred_json.get("challenge").and_then(Value::as_str).unwrap_or("");
                    type HmacMd5 = Hmac<Md5>;
                    let Ok(mut mac) = HmacMd5::new_from_slice(user.password.as_bytes()) else { return Ok(AuthResult::Failure); };
                    mac.update(challenge.as_bytes());
                    let digest = mac.finalize().into_bytes();
                    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                    if hex.eq_ignore_ascii_case(&password) { Ok(AuthResult::Success) } else { Ok(AuthResult::Failure) }
                } else if crate::config::constant_time_str_eq(&user.password, &password) { Ok(AuthResult::Success) } else { Ok(AuthResult::Failure) }
            }
            "SCRAM-SHA-256" | "SCRAM-SHA-1" => {
                let Some(user) = self.inner.opts.users.iter().find(|u| u.username.eq_ignore_ascii_case(&username)) else { return Ok(AuthResult::Failure); };
                let salt = base64::engine::general_purpose::STANDARD.decode(cred_json.get("salt").and_then(Value::as_str).unwrap_or("")).unwrap_or_default();
                let iterations = cred_json.get("iterations").and_then(Value::as_u64).unwrap_or(4096) as u32;
                let auth_message = cred_json.get("authMessage").and_then(Value::as_str).unwrap_or("");
                let proof_b64 = password.as_str();
                let client_first_bare = cred_json.get("clientFirstBare").and_then(Value::as_str).unwrap_or("");
                let server_first = cred_json.get("serverFirst").and_then(Value::as_str).unwrap_or("");
                let client_final_without_proof = cred_json.get("clientFinalWithoutProof").and_then(Value::as_str).unwrap_or("");
                let server_nonce = parse_scram_attrs(server_first).get("r").cloned().unwrap_or_default();
                let is_sha256 = kind == "SCRAM-SHA-256";
                let salted = if is_sha256 { pbkdf2_sha256(user.password.as_bytes(), &salt, iterations, 32) } else { pbkdf2_sha1(user.password.as_bytes(), &salt, iterations, 20) };
                let client_key = if is_sha256 { hmac_sha256(&salted, b"Client Key") } else { hmac_sha1(&salted, b"Client Key") };
                let stored_key = if is_sha256 { Sha256::digest(&client_key).to_vec() } else { Sha1::digest(&client_key).to_vec() };
                let client_sig = if is_sha256 { hmac_sha256(&stored_key, auth_message.as_bytes()) } else { hmac_sha1(&stored_key, auth_message.as_bytes()) };
                let expected_proof: Vec<u8> = client_key.iter().zip(client_sig.iter()).map(|(a, b)| a ^ b).collect();
                let expected_b64 = base64::engine::general_purpose::STANDARD.encode(&expected_proof);
                let server_key = if is_sha256 { hmac_sha256(&salted, b"Server Key") } else { hmac_sha1(&salted, b"Server Key") };
                let server_sig = if is_sha256 { hmac_sha256(&server_key, auth_message.as_bytes()) } else { hmac_sha1(&server_key, auth_message.as_bytes()) };
                let server_final = format!("v={}", base64::engine::general_purpose::STANDARD.encode(&server_sig));
                if expected_b64 == proof_b64 {
                    // Send SCRAM server-final challenge and consume the client's empty response.
                    if let Err(e) = self.write_response(334, &b64(server_final.as_bytes())).await { return Err(VerbError::Fatal(e)); }
                    match self.read_auth_line().await {
                        Ok(Some(l)) if l == "*" => return Ok(AuthResult::Failure),
                        Ok(Some(_)) | Ok(None) | Err(_) => {}
                    }
                    Ok(AuthResult::Success)
                } else {
                    Ok(AuthResult::Failure)
                }
            }
            "USERNAME_ACESSTOKEN" => {
                let Some(authority) = self.inner.opts.oauth2_authority.as_deref().filter(|a| !a.trim().is_empty()) else {
                    self.state.log.warn("Smtp4devServer", format!("SMTP OAuth2 authentication failed - OAuth2Authority not configured. Username: {username}, ClientAddress: {}", self.session.db.client_address.clone().unwrap_or_default()));
                    return Ok(AuthResult::Failure);
                };
                let audience = self.inner.opts.oauth2_audience.as_deref().unwrap_or("");
                let issuer = self.inner.opts.oauth2_issuer.as_deref().unwrap_or("");
                let validation = crate::oauth2::validate_token(&password, authority, audience, issuer);
                if validation.is_valid {
                    let subject = validation.subject.unwrap_or_default();
                    if subject.eq_ignore_ascii_case(&username) {
                        if self.inner.opts.users.iter().any(|u| u.username.eq_ignore_ascii_case(&username)) {
                            self.state.log.info("Smtp4devServer", format!("SMTP OAuth2 authentication successful. Username: {username}, Subject: {subject}, ClientAddress: {}", self.session.db.client_address.clone().unwrap_or_default()));
                            Ok(AuthResult::Success)
                        } else {
                            self.state.log.warn("Smtp4devServer", format!("SMTP OAuth2 authentication failed - username not in configured users list. Username: {username}, Subject: {subject}, ClientAddress: {}", self.session.db.client_address.clone().unwrap_or_default()));
                            Ok(AuthResult::Failure)
                        }
                    } else {
                        self.state.log.warn("Smtp4devServer", format!("SMTP OAuth2 authentication failed - subject mismatch. Username: {username}, Subject: {subject}, ClientAddress: {}", self.session.db.client_address.clone().unwrap_or_default()));
                        Ok(AuthResult::Failure)
                    }
                } else {
                    self.state.log.warn("Smtp4devServer", format!("SMTP OAuth2 authentication failed - token validation failed. Username: {username}, Error: {}, ClientAddress: {}", validation.error.unwrap_or_default(), self.session.db.client_address.clone().unwrap_or_default()));
                    Ok(AuthResult::Failure)
                }
            }
            _ => Ok(AuthResult::Failure),
        }
    }
}

fn b64(data: &[u8]) -> String { base64::engine::general_purpose::STANDARD.encode(data) }
fn decode_b64(s: &str) -> Result<String, ()> {
    let cleaned: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(cleaned).map_err(|_| ())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_scram_attrs(message: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for part in message.split(',') {
        if let Some((k, v)) = part.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}
fn hmac_sha1(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("HMAC accepts any key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}
macro_rules! pbkdf2_impl {
    ($name:ident, $hash:ty, $hmac_fn:ident) => {
        fn $name(password: &[u8], salt: &[u8], iterations: u32, dklen: usize) -> Vec<u8> {
            let mut out = Vec::with_capacity(dklen);
            let mut block: u32 = 1;
            while out.len() < dklen {
                let mut salt_block = salt.to_vec();
                salt_block.extend_from_slice(&block.to_be_bytes());
                let mut u = $hmac_fn(password, &salt_block);
                let mut t = u.clone();
                for _ in 1..iterations.max(1) {
                    u = $hmac_fn(password, &u);
                    for (a, b) in t.iter_mut().zip(u.iter()) { *a ^= *b; }
                }
                out.extend_from_slice(&t);
                block += 1;
            }
            out.truncate(dklen);
            out
        }
    };
}
pbkdf2_impl!(pbkdf2_sha256, Sha256, hmac_sha256);
pbkdf2_impl!(pbkdf2_sha1, Sha1, hmac_sha1);

fn enhanced_status_for(code: u16) -> &'static str {
    match code {
        211 => "2.1.0", 214 => "2.0.0", 220 => "2.0.0", 221 => "2.0.0", 235 => "2.7.0",
        250 => "2.0.0", 251 => "2.1.5", 252 => "2.5.2",
        421 => "4.4.2", 450 => "4.2.0", 451 => "4.3.0", 452 => "4.3.1", 454 => "4.7.0", 455 => "4.7.1",
        500 => "5.5.1", 501 => "5.5.2", 502 => "5.5.1", 503 => "5.5.1", 504 => "5.5.4",
        530 => "5.7.0", 535 => "5.7.8", 550 => "5.1.1", 552 => "5.3.4", 553 => "5.1.3", 554 => "5.7.1",
        c if c < 400 => "2.0.0", c if c < 500 => "4.0.0", _ => "5.0.0",
    }
}

fn db_message_from_new(n: &NewMessage, id: Uuid) -> crate::db::MessageDb {
    crate::db::MessageDb {
        id,
        from: n.from.clone(),
        to: Some(n.to.clone()),
        delivered_to: Some(n.delivered_to.clone()),
        received_date: n.received_date,
        subject: n.subject.clone(),
        data: n.data.clone(),
        mime_parse_error: n.mime_parse_error.clone(),
        session_encoding: n.session_encoding.clone(),
        mailbox_id: Some(n.mailbox_id),
        mailbox_folder_id: n.mailbox_folder_id,
        attachment_count: n.attachment_count,
        is_unread: n.is_unread,
        flags: n.flags.clone(),
        secure_connection: n.secure_connection,
        eight_bit_transport: n.eight_bit_transport,
        has_bare_line_feed: n.has_bare_line_feed,
        mime_metadata: n.mime_metadata.clone(),
        body_text: n.body_text.clone(),
        analysis_status: n.analysis_status.clone(),
        ..Default::default()
    }
}

pub struct SmtpCommand { pub verb: String, pub arguments: String, pub is_valid: bool, pub is_empty: bool }

impl SmtpCommand {
    pub fn parse(line: &str) -> Self {
        if line.is_empty() { return Self { verb: String::new(), arguments: String::new(), is_valid: false, is_empty: true }; }
        // Regex `(?<verb>[^ :]+)[ :]*(?<arguments>.*)` with Singleline behaviour.
        let trimmed = line.trim_start_matches([' ', ':']);
        if trimmed.is_empty() { return Self { verb: String::new(), arguments: String::new(), is_valid: false, is_empty: false }; }
        let verb_end = trimmed.find([' ', ':']).unwrap_or(trimmed.len());
        let verb = trimmed[..verb_end].to_string();
        let rest = trimmed[verb_end..].trim_start_matches([' ', ':']).to_string();
        Self { verb, arguments: rest, is_valid: true, is_empty: false }
    }
}

pub fn split_arguments(text: &str) -> Vec<String> {
    let mut lt: i32 = 0;
    let mut args = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        match ch {
            '<' => { lt += 1; cur.push(ch); }
            '>' => { lt -= 1; cur.push(ch); }
            ' ' => {
                if lt == 0 { args.push(std::mem::take(&mut cur)); }
                else { cur.push(ch); }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() { args.push(cur); }
    args
}

fn glob_match(value: &str, pattern: &str) -> bool {
    match globset::GlobBuilder::new(pattern).case_insensitive(true).literal_separator(false).build() {
        Ok(g) => g.compile_matcher().is_match(value),
        Err(_) => false,
    }
}

fn regex_match(value: &str, pattern: &str) -> bool {
    match Regex::new(&format!("(?i){pattern}")) {
        Ok(re) => re.is_match(value),
        Err(_) => false,
    }
}

fn match_pattern(value: &str, pattern: &str) -> bool {
    if pattern.starts_with('/') && pattern.ends_with('/') && pattern.len() >= 2 {
        regex_match(value, &pattern[1..pattern.len() - 1])
    } else {
        glob_match(value, pattern)
    }
}

pub fn find_mailbox_for_recipient(
    recipient: &str,
    mailboxes: &[MailboxOptions],
    client_hostname: &str,
    client_address: &str,
    headers: &std::collections::HashMap<String, String>,
    authenticated_username: Option<&str>,
    user_default_mailbox: Option<&str>,
) -> Option<MailboxOptions> {
    if recipient.trim().is_empty() { return None; }
    for mailbox in mailboxes {
        if !mailbox.authenticated_users.is_empty() {
            let ok = authenticated_username.map(|u| !u.trim().is_empty()).unwrap_or(false)
                && user_default_mailbox.map(|m| !m.trim().is_empty()).unwrap_or(false)
                && mailbox.name.eq_ignore_ascii_case(user_default_mailbox.unwrap_or(""))
                && mailbox.authenticated_users.iter().any(|u| u.eq_ignore_ascii_case(authenticated_username.unwrap_or("")));
            if !ok { continue; }
        }
        if !mailbox.source_filters.is_empty() {
            let mut all = true;
            for f in &mailbox.source_filters {
                if f.pattern.trim().is_empty() { all = false; break; }
                if !(match_pattern(client_hostname, &f.pattern) || match_pattern(client_address, &f.pattern)) { all = false; break; }
            }
            if !all { continue; }
        }
        if !mailbox.header_filters.is_empty() {
            let mut all = true;
            for f in &mailbox.header_filters {
                if f.header.trim().is_empty() { all = false; break; }
                let Some(val) = headers.get(&f.header.to_ascii_lowercase()) else { all = false; break; };
                if !f.pattern.trim().is_empty() && !match_pattern(val, &f.pattern) { all = false; break; }
            }
            if !all { continue; }
        }
        let matched = !mailbox.recipients.trim().is_empty() && mailbox.recipients.split(',').map(str::trim).filter(|s| !s.is_empty()).any(|rule| match_pattern(recipient, rule));
        if matched { return Some(mailbox.clone()); }
    }
    None
}
