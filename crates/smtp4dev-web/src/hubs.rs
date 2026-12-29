//! SignalR-compatible WebSocket notifications hub at /hubs/notifications.
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Query, State};
use axum::http::{header, HeaderValue};
use axum::response::Response;
use crate::access::Access;
use crate::api::AuthUser;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use smtp4dev_core::runtime::{AppState, HubEvent};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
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
            {"transport": "WebSockets", "transferFormats": ["Text", "Binary"]}
        ]
    });
    let mut resp = Response::new(axum::body::Body::from(serde_json::to_vec(&body).unwrap_or_default()));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    resp
}

pub async fn websocket(State(state): State<Arc<AppState>>, Extension(auth): Extension<AuthUser>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| hub_socket(socket, state, auth.0))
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
    let mut events = state.subscribe();
    // SignalR JSON protocol handshake: client sends {"protocol":"json","version":1}\x1e; server responds {}.
    let handshake = tokio::time::timeout(std::time::Duration::from_secs(15), receiver.next()).await;
    match handshake {
        Ok(Some(Ok(Message::Text(text)))) => {
            let first = text.split(RS).next().unwrap_or("");
            let v: Value = serde_json::from_str(first).unwrap_or(Value::Null);
            let protocol = v.get("protocol").and_then(Value::as_str).unwrap_or("json");
            if !protocol.eq_ignore_ascii_case("json") {
                let err = format!("{{\"error\":\"The protocol '{protocol}' is not supported.\"}}{RS}");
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
            ev = events.recv() => {
                match ev {
                    Ok(ev) => {
                        // Resolved per event: settings can change while connected.
                        let access = Access::resolve(&state.settings.read().await.server, user.as_deref());
                        if !can_receive(&access, &ev) { continue; }
                        let msg = json!({"type": 1, "target": ev.event, "arguments": ev.args});
                        let frame = format!("{}{}", serde_json::to_string(&msg).unwrap_or_default(), RS);
                        if !send_with_timeout(&mut sender, Message::Text(frame.into())).await { break; }
                    }
                    // Closing on lag makes the client reconnect and resync
                    // instead of silently running with stale UI state.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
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
