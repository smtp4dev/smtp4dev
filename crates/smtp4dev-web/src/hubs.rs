//! SignalR-compatible notifications hub at /hubs/notifications, over WebSockets
//! or, where those are refused, Server-Sent Events.
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use crate::access::Access;
use crate::api::AuthUser;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use smtp4dev_core::runtime::{AppState, HubEvent};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;

const RS: char = '\u{1e}';

struct HubTicket {
    user: Option<String>,
    expires: Instant,
}

static HUB_TICKETS: OnceLock<parking_lot::Mutex<HashMap<String, HubTicket>>> = OnceLock::new();

fn ticket_store() -> &'static parking_lot::Mutex<HashMap<String, HubTicket>> {
    HUB_TICKETS.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

fn issue_ticket(user: Option<String>) -> String {
    let mut tickets = ticket_store().lock();
    let now = Instant::now();
    tickets.retain(|_, ticket| ticket.expires > now);
    let token = Uuid::new_v4().simple().to_string();
    tickets.insert(token.clone(), HubTicket { user, expires: now + Duration::from_secs(120) });
    token
}

/// Validates and consumes a short-lived negotiate connection token. This lets
/// browsers authenticate the WebSocket upgrade when they cannot attach an
/// Authorization header (and avoids placing credentials in the URL).
pub fn consume_ticket(token: &str) -> Option<Option<String>> {
    let mut tickets = ticket_store().lock();
    let now = Instant::now();
    match tickets.remove(token) {
        Some(ticket) if ticket.expires > now => Some(ticket.user),
        _ => None,
    }
}

pub async fn negotiate(State(_state): State<Arc<AppState>>, Extension(auth): Extension<AuthUser>, Query(_q): Query<HashMap<String, String>>) -> Response {
    let id = Uuid::new_v4().simple().to_string();
    let ticket = issue_ticket(auth.0);
    let body = json!({
        "negotiateVersion": 1,
        "connectionId": id,
        "connectionToken": ticket,
        "availableTransports": [
            {"transport": "WebSockets", "transferFormats": ["Text", "Binary"]},
            {"transport": "ServerSentEvents", "transferFormats": ["Text"]}
        ]
    });
    let mut resp = Response::new(axum::body::Body::from(serde_json::to_vec(&body).unwrap_or_default()));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    resp
}

/// Marks a request that the hub authentication accepted by consuming its ticket.
#[derive(Clone, Copy)]
pub struct ConsumedTicket;

/// `GET /hubs/notifications`: a WebSocket upgrade, or a Server-Sent Events stream.
pub async fn connect(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthUser>,
    ticket: Option<Extension<ConsumedTicket>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let rejection = match ws {
        Ok(ws) => {
            return ws
                .max_message_size(MAX_CLIENT_MESSAGE)
                .max_frame_size(MAX_CLIENT_MESSAGE)
                .on_upgrade(move |socket| hub_socket(socket, state, auth.0));
        }
        Err(rejection) => rejection,
    };
    let wants_events = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/event-stream"));
    if !wants_events {
        return rejection.into_response();
    }
    // The connection id must come from negotiate: it is what lets the client's
    // POSTs reach this stream, so it has to be unguessable and used only once.
    let Some(id) = query.get("id").cloned() else {
        return no_such_connection();
    };
    let user = if ticket.is_some() {
        auth.0
    } else {
        match consume_ticket(&id) {
            Some(user) if auth.0.is_none() || auth.0 == user => user,
            _ => return no_such_connection(),
        }
    };
    event_stream(state, id, user)
}

pub const MAX_CLIENT_MESSAGE: usize = 64 * 1024;

fn no_such_connection() -> Response {
    (StatusCode::NOT_FOUND, "No Connection with that ID").into_response()
}

/// A live event stream, as seen by the client's POSTs.
struct EventStream {
    user: Option<String>,
    client: mpsc::Sender<String>,
}

static EVENT_STREAMS: OnceLock<parking_lot::Mutex<HashMap<String, EventStream>>> = OnceLock::new();

fn event_streams() -> &'static parking_lot::Mutex<HashMap<String, EventStream>> {
    EVENT_STREAMS.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

/// The user a live event stream belongs to, if there is one with this id.
pub fn event_stream_user(id: &str) -> Option<Option<String>> {
    event_streams().lock().get(id).map(|stream| stream.user.clone())
}

/// Ends every event stream, so that they do not hold up a web server shutdown.
pub fn close_event_streams() {
    event_streams().lock().clear();
}

/// `POST /hubs/notifications`: client messages for an event stream.
pub async fn receive(
    Extension(auth): Extension<AuthUser>,
    Query(query): Query<HashMap<String, String>>,
    body: String,
) -> Response {
    let client = query.get("id").and_then(|id| {
        event_streams()
            .lock()
            .get(id)
            .filter(|stream| auth.0.is_none() || auth.0 == stream.user)
            .map(|stream| stream.client.clone())
    });
    match client {
        Some(client) if client.send_timeout(body, Duration::from_secs(5)).await.is_ok() => StatusCode::OK.into_response(),
        _ => no_such_connection(),
    }
}

/// Removes the stream's registration when its session ends.
struct Registration(String);

impl Drop for Registration {
    fn drop(&mut self) {
        event_streams().lock().remove(&self.0);
    }
}

fn event_stream(state: Arc<AppState>, id: String, user: Option<String>) -> Response {
    let (client_tx, client_rx) = mpsc::channel(16);
    let (server_tx, server_rx) = mpsc::channel::<String>(64);
    let notifications = Notifications::subscribe(state, user.clone());
    event_streams().lock().insert(id.clone(), EventStream { user, client: client_tx });
    tokio::spawn(event_session(notifications, client_rx, server_tx, Registration(id)));
    let stream = futures_util::stream::unfold(server_rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (Ok::<_, std::convert::Infallible>(chunk), rx))
    });
    let mut response = Response::new(axum::body::Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-store"));
    // Proxies such as nginx otherwise hold events back until a buffer fills.
    headers.insert(header::HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"));
    response
}

/// Sends one SignalR record as an event. False once the client is gone or stuck.
async fn send_event(server: &mpsc::Sender<String>, record: &str) -> bool {
    server.send_timeout(format!("data: {record}\r\n\r\n"), Duration::from_secs(5)).await.is_ok()
}

/// The same conversation as `hub_socket`, with the client's side arriving by POST.
async fn event_session(
    mut notifications: Notifications,
    mut client: mpsc::Receiver<String>,
    server: mpsc::Sender<String>,
    _registration: Registration,
) {
    // A first, empty comment so that the client sees the stream open.
    if server.send(":\r\n\r\n".into()).await.is_err() {
        return;
    }
    let handshake = tokio::select! {
        message = tokio::time::timeout(Duration::from_secs(15), client.recv()) => message.ok().flatten(),
        _ = server.closed() => None,
    };
    let Some(text) = handshake else { return };
    if let Err(error) = check_handshake(&text) {
        send_event(&server, &error).await;
        return;
    }
    if !send_event(&server, &format!("{{}}{RS}")).await {
        return;
    }
    let mut last_client_message = Instant::now();
    let mut keepalive = tokio::time::interval(Duration::from_secs(15));
    keepalive.tick().await;
    loop {
        tokio::select! {
            incoming = client.recv() => {
                if incoming.is_none() { break; }
                last_client_message = Instant::now();
            }
            record = notifications.next() => {
                let Some(record) = record else { break };
                if !send_event(&server, &record).await { break; }
            }
            _ = keepalive.tick() => {
                if last_client_message.elapsed() > Duration::from_secs(60) { break; }
                if !send_event(&server, &format!("{{\"type\":6}}{RS}")).await { break; }
            }
            _ = server.closed() => break,
        }
    }
}

/// The notifications one connection may receive, as SignalR records. Every
/// transport reads from here, so none can send an event past the mailbox filter.
struct Notifications {
    state: Arc<AppState>,
    user: Option<String>,
    events: tokio::sync::broadcast::Receiver<HubEvent>,
    /// Received but not yet filtered, so that cancelling `next` loses nothing.
    pending: Option<HubEvent>,
}

impl Notifications {
    fn subscribe(state: Arc<AppState>, user: Option<String>) -> Self {
        let events = state.subscribe();
        Self { state, user, events, pending: None }
    }

    /// The next record to send, or `None` if the connection must close: closing
    /// on lag makes the client reconnect and resync instead of running stale.
    async fn next(&mut self) -> Option<String> {
        loop {
            if self.pending.is_none() {
                self.pending = Some(self.events.recv().await.ok()?);
            }
            // Resolved per event: settings can change while connected.
            let access = Access::resolve(&self.state.settings.read().await.server, self.user.as_deref());
            let Some(event) = self.pending.take() else { continue };
            if can_receive(&access, &event) {
                let message = json!({"type": 1, "target": event.event, "arguments": event.args});
                return Some(format!("{}{RS}", serde_json::to_string(&message).unwrap_or_default()));
            }
        }
    }
}

/// Validates the client's first message, returning the error record to send if it
/// asks for a protocol other than JSON.
fn check_handshake(text: &str) -> Result<(), String> {
    let first = text.split(RS).next().unwrap_or("");
    let value: Value = serde_json::from_str(first).unwrap_or(Value::Null);
    let protocol = value.get("protocol").and_then(Value::as_str).unwrap_or("json");
    if protocol.eq_ignore_ascii_case("json") {
        return Ok(());
    }
    Err(format!("{}{RS}", json!({"error": format!("The protocol '{protocol}' is not supported.")})))
}

async fn send_with_timeout(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    message: Message,
) -> bool {
    tokio::time::timeout(Duration::from_secs(5), sender.send(message)).await.is_ok_and(|result| result.is_ok())
}

/// Whether a user may receive a notification. Unknown events are for admins only.
fn can_receive(access: &Access, event: &HubEvent) -> bool {
    let first = event.args.first();
    match event.event {
        _ if *access == Access::Full => true,
        _ if *access == Access::Nothing => false,
        "serverchanged" | "mailboxeschanged" => true,
        "messageschanged" | "folderschanged" => {
            first.and_then(Value::as_str).is_some_and(|mailbox| access.can_access_mailbox(mailbox))
        }
        "messageanalysischanged" => first
            .and_then(|payload| payload.get("mailbox"))
            .and_then(Value::as_str)
            .is_some_and(|mailbox| access.can_access_mailbox(mailbox)),
        _ => false,
    }
}

async fn hub_socket(socket: WebSocket, state: Arc<AppState>, user: Option<String>) {
    let (mut sender, mut receiver) = socket.split();
    let mut notifications = Notifications::subscribe(state, user);
    // SignalR JSON protocol handshake: client sends {"protocol":"json","version":1}\x1e; server responds {}.
    let handshake = tokio::time::timeout(std::time::Duration::from_secs(15), receiver.next()).await;
    match handshake {
        Ok(Some(Ok(Message::Text(text)))) => {
            if let Err(err) = check_handshake(&text) {
                let _ = sender.send(Message::Text(err.into())).await;
                let _ = sender.close().await;
                return;
            }
            if !send_with_timeout(&mut sender, Message::Text(format!("{{}}{RS}").into())).await { return; }
            // Process any additional frames bundled in the handshake text.
            if let Some(rest) = text.split_once(RS).map(|(_, r)| r) {
                for frame in rest.split(RS) {
                    if let Some(reply) = handle_client_frame(frame) {
                        if !send_with_timeout(&mut sender, Message::Text(reply.into())).await { return; }
                    }
                }
            }
        }
        _ => return,
    }
    let mut last_client_message = Instant::now();
    let mut keepalive = tokio::time::interval(Duration::from_secs(15));
    keepalive.tick().await;
    loop {
        tokio::select! {
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        last_client_message = Instant::now();
                        for frame in text.split(RS) {
                            if let Some(reply) = handle_client_frame(frame) {
                                if !send_with_timeout(&mut sender, Message::Text(reply.into())).await { return; }
                            }
                        }
                    }
                    Some(Ok(Message::Binary(_))) => {
                        last_client_message = Instant::now();
                    }
                    Some(Ok(Message::Ping(data))) => {
                        last_client_message = Instant::now();
                        if !send_with_timeout(&mut sender, Message::Pong(data)).await { return; }
                    }
                    Some(Ok(Message::Pong(_))) => {
                        last_client_message = Instant::now();
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
            record = notifications.next() => {
                let Some(record) = record else { break };
                if !send_with_timeout(&mut sender, Message::Text(record.into())).await { break; }
            }
            _ = keepalive.tick() => {
                if last_client_message.elapsed() > Duration::from_secs(60) { break; }
                if !send_with_timeout(&mut sender, Message::Text(format!("{{\"type\":6}}{RS}").into())).await { break; }
            }
        }
    }
    let _ = send_with_timeout(&mut sender, Message::Close(None)).await;
}

fn handle_client_frame(frame: &str) -> Option<String> {
    let frame = frame.trim();
    if frame.is_empty() { return None; }
    let v: Value = serde_json::from_str(frame).ok()?;
    let typ = v.get("type").and_then(Value::as_i64)?;
    match typ {
        6 => None, // SignalR keepalive ping; the server does not echo it.
        7 => None, // close
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mailbox_user_receives_only_notifications_about_their_mailbox() {
        let access = Access::Mailbox("Shop".into());
        let event = |name: &'static str, args: Vec<Value>| HubEvent { event: name, args };
        for allowed in [
            event("messageschanged", vec![json!("Shop")]),
            event("folderschanged", vec![json!("Shop")]),
            event("messageanalysischanged", vec![json!({"mailbox": "Shop"})]),
            event("serverchanged", vec![]),
            event("mailboxeschanged", vec![]),
        ] {
            assert!(can_receive(&access, &allowed), "{}", allowed.event);
        }
        for refused in [
            event("messageschanged", vec![json!("Default")]),
            event("folderschanged", vec![]),
            event("messageanalysischanged", vec![json!({"mailbox": null})]),
            event("sessionschanged", vec![]),
            event("sessionupdated", vec![json!("id")]),
            event("serverlogreceived", vec![]),
            event("somethingnew", vec![]),
        ] {
            assert!(!can_receive(&access, &refused), "{}", refused.event);
            assert!(can_receive(&Access::Full, &refused), "{}", refused.event);
            assert!(!can_receive(&Access::Nothing, &refused), "{}", refused.event);
        }
    }
}
