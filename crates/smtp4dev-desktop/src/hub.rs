//! SignalR-compatible notifications hub transport shared by native and browser UI.
use crate::app::Msg;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn hub_loop(url: String, tx: UnboundedSender<Msg>) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(_) => return,
    };
    rt.block_on(async move {
        const RS: char = '\u{1e}';
        let http_url = url.replacen("ws://", "http://", 1).replacen("wss://", "https://", 1);
        loop {
            let connect_url = ureq::post(&format!("{http_url}/negotiate"))
                .call()
                .ok()
                .and_then(|resp| resp.into_json::<Value>().ok())
                .and_then(|value| value.get("connectionToken").and_then(Value::as_str).map(str::to_string))
                .map(|token| format!("{url}?id={token}"))
                .unwrap_or_else(|| url.clone());
            match tokio_tungstenite::connect_async(&connect_url).await {
                Ok((mut ws, _)) => {
                    if ws.send(WsMessage::Text(format!("{{\"protocol\":\"json\",\"version\":1}}{RS}").into())).await.is_err() {
                        let _ = tx.send(Msg::HubConnected(false));
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        continue;
                    }
                    let _ = tx.send(Msg::HubConnected(true));
                    let mut ping = tokio::time::interval(std::time::Duration::from_secs(15));
                    ping.tick().await;
                    loop {
                        tokio::select! {
                            incoming = ws.next() => {
                                match incoming {
                                    Some(Ok(WsMessage::Text(text))) => {
                                        for frame in text.split(RS) {
                                            if frame.trim().is_empty() { continue; }
                                            if let Ok(v) = serde_json::from_str::<Value>(frame) {
                                                if v.get("type").and_then(Value::as_i64) == Some(1) {
                                                    if let Some(target) = v.get("target").and_then(Value::as_str) {
                                                        let args = v.get("arguments").and_then(Value::as_array).cloned().unwrap_or_default();
                                                        let _ = tx.send(Msg::HubEvent { target: target.to_string(), args });
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Some(Ok(WsMessage::Ping(data))) => { let _ = ws.send(WsMessage::Pong(data)).await; }
                                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                                    _ => {}
                                }
                            }
                            _ = ping.tick() => {
                                if ws.send(WsMessage::Text(format!("{{\"type\":6}}{RS}").into())).await.is_err() { break; }
                            }
                        }
                    }
                    let _ = tx.send(Msg::HubConnected(false));
                }
                Err(_) => {
                    let _ = tx.send(Msg::HubConnected(false));
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
}

/// Connects over a WebSocket, falling back to Server-Sent Events if that fails.
/// Every attempt starts from the bare hub URL with a ticket of its own.
#[cfg(target_arch = "wasm32")]
pub(crate) fn connect_web_hub(url: String, tx: UnboundedSender<Msg>) {
    wasm_bindgen_futures::spawn_local(async move {
        let token = browser_hub_negotiate(&format!("{}/negotiate", http_url(&url))).await;
        open_web_socket(url, token, tx);
    });
}

#[cfg(target_arch = "wasm32")]
fn http_url(url: &str) -> String {
    url.replacen("ws://", "http://", 1).replacen("wss://", "https://", 1)
}

#[cfg(target_arch = "wasm32")]
async fn browser_hub_negotiate(url: &str) -> Option<String> {
    use wasm_bindgen::{JsCast as _, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Request, RequestInit, Response};

    let window = web_sys::window()?;
    let init = RequestInit::new();
    init.set_method("POST");
    let request = Request::new_with_str_and_init(url, &init).ok()?;
    let response_value = JsFuture::from(window.fetch_with_request(&request)).await.ok()?;
    let response: Response = response_value.dyn_into().ok()?;
    if !response.ok() {
        return None;
    }
    let json_value = JsFuture::from(response.json().ok()?).await.ok()?;
    let value: JsValue = json_value;
    let parsed: Value = serde_json::from_str(&js_sys::JSON::stringify(&value).ok()?.as_string()?).ok()?;
    parsed.get("connectionToken").and_then(Value::as_str).map(str::to_string)
}

#[cfg(target_arch = "wasm32")]
fn open_web_socket(url: String, token: Option<String>, tx: UnboundedSender<Msg>) {
    use wasm_bindgen::{JsCast as _, closure::Closure};
    use web_sys::{Event, MessageEvent, WebSocket};
    use std::{cell::Cell, rc::Rc};

    let connect_url = match &token {
        Some(token) => format!("{url}?id={token}"),
        None => url.clone(),
    };
    let Ok(ws) = WebSocket::new(&connect_url) else {
        connect_event_stream(url, tx);
        return;
    };
    let connected = Rc::new(Cell::new(false));
    let reconnect_scheduled = Rc::new(Cell::new(false));
    let ping_interval = Rc::new(Cell::new(None));

    let open_tx = tx.clone();
    let onopen = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        const RS: char = '\u{1e}';
        let handshake = format!("{{\"protocol\":\"json\",\"version\":1}}{RS}");
        let sent = event
            .current_target()
            .and_then(|target| target.dyn_into::<WebSocket>().ok())
            .is_some_and(|ws| ws.send_with_str(&handshake).is_ok());
        if !sent {
            let _ = open_tx.send(Msg::HubConnected(false));
            if let Some(ws) = event.current_target().and_then(|target| target.dyn_into::<WebSocket>().ok()) {
                let _ = ws.close();
            }
        }
    });
    ws.set_onopen(Some(onopen.as_ref().unchecked_ref()));

    let message_tx = tx.clone();
    let mut handshake_complete = false;
    let message_connected = connected.clone();
    let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        const RS: char = '\u{1e}';
        let Some(text) = event.data().as_string() else { return };
        for frame in text.split(RS).filter(|frame| !frame.trim().is_empty()) {
            match process_signalr_json_frame(frame, &mut handshake_complete) {
                SignalRFrameAction::HandshakeComplete => {
                    message_connected.set(true);
                    let _ = message_tx.send(Msg::HubConnected(true));
                }
                SignalRFrameAction::HandshakeFailed => {
                    let _ = message_tx.send(Msg::HubConnected(false));
                    if let Some(ws) = event.current_target().and_then(|target| target.dyn_into::<WebSocket>().ok()) {
                        let _ = ws.close();
                    }
                }
                SignalRFrameAction::Event(target, args) => {
                    let _ = message_tx.send(Msg::HubEvent { target, args });
                }
                SignalRFrameAction::Ignored => {}
            }
        }
    });
    ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));

    // Runs once, on whichever of close and error comes first.
    let lost_url = url;
    let lost_interval = ping_interval.clone();
    let lost = Rc::new(move || {
        if connected.get() {
            web_hub_disconnected(&lost_url, &tx, &lost_interval, &reconnect_scheduled);
        } else if !reconnect_scheduled.replace(true) {
            if let Some(interval) = lost_interval.take() {
                if let Some(window) = web_sys::window() {
                    window.clear_interval_with_handle(interval);
                }
            }
            connect_event_stream(lost_url.clone(), tx.clone());
        }
    });
    let close_lost = lost.clone();
    let onclose = Closure::<dyn FnMut(Event)>::new(move |_| close_lost());
    ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));
    let onerror = Closure::<dyn FnMut(Event)>::new(move |_| lost());
    ws.set_onerror(Some(onerror.as_ref().unchecked_ref()));

    // SignalR JSON protocol keepalive ping. Browser WebSocket handles control
    // frame PINGs itself; the hub additionally expects this text record.
    if let Some(window) = web_sys::window() {
        let ping_ws = ws;
        let ping = Closure::<dyn FnMut()>::new(move || {
            if ping_ws.ready_state() == WebSocket::OPEN {
                let _ = ping_ws.send_with_str("{\"type\":6}\u{1e}");
            }
        });
        if let Ok(interval) = window.set_interval_with_callback_and_timeout_and_arguments_0(
            ping.as_ref().unchecked_ref(),
            15_000,
        ) {
            ping_interval.set(Some(interval));
            let _ = ping.into_js_value();
        }
    }

    // Let the browser own the callbacks while the socket is alive; when it is
    // closed and collected, these closures can be reclaimed as well.
    let _ = onopen.into_js_value();
    let _ = onmessage.into_js_value();
    let _ = onclose.into_js_value();
    let _ = onerror.into_js_value();
}

/// The SignalR Server-Sent Events transport: the server's records arrive on an
/// `EventSource`, and the client's are POSTed to the same URL.
#[cfg(target_arch = "wasm32")]
fn connect_event_stream(url: String, tx: UnboundedSender<Msg>) {
    use std::{cell::Cell, rc::Rc};
    use wasm_bindgen::{closure::Closure, JsCast as _};
    use web_sys::{Event, EventSource, MessageEvent};

    wasm_bindgen_futures::spawn_local(async move {
        const RS: char = '\u{1e}';
        let http = http_url(&url);
        let token = browser_hub_negotiate(&format!("{http}/negotiate")).await;
        let ping_interval = Rc::new(Cell::new(None));
        let reconnect_scheduled = Rc::new(Cell::new(false));
        let stream = token.and_then(|token| {
            let connection = format!("{http}?id={token}");
            EventSource::new(&connection).ok().map(|source| (source, connection))
        });
        let Some((source, connection)) = stream else {
            web_hub_disconnected(&url, &tx, &ping_interval, &reconnect_scheduled);
            return;
        };

        // Closing stops the EventSource retrying with the used ticket itself.
        let lost_source = source.clone();
        let lost_tx = tx.clone();
        let lost_interval = ping_interval.clone();
        let lost = Rc::new(move || {
            lost_source.close();
            if !reconnect_scheduled.get() {
                web_hub_disconnected(&url, &lost_tx, &lost_interval, &reconnect_scheduled);
            }
        });

        let open_connection = connection.clone();
        let open_lost = lost.clone();
        let open_interval = ping_interval.clone();
        let onopen = Closure::<dyn FnMut(Event)>::new(move |_| {
            post_hub_record(
                open_connection.clone(),
                format!("{{\"protocol\":\"json\",\"version\":1}}{RS}"),
                open_lost.clone(),
            );
            let ping_connection = open_connection.clone();
            let ping_lost = open_lost.clone();
            let ping = Closure::<dyn FnMut()>::new(move || {
                post_hub_record(ping_connection.clone(), format!("{{\"type\":6}}{RS}"), ping_lost.clone());
            });
            if let Some(window) = web_sys::window() {
                if let Ok(interval) = window
                    .set_interval_with_callback_and_timeout_and_arguments_0(ping.as_ref().unchecked_ref(), 15_000)
                {
                    open_interval.set(Some(interval));
                    let _ = ping.into_js_value();
                }
            }
        });
        source.set_onopen(Some(onopen.as_ref().unchecked_ref()));

        let connected = Rc::new(Cell::new(false));
        let message_connected = connected.clone();
        let message_lost = lost.clone();
        let message_tx = tx;
        let mut handshake_complete = false;
        let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let Some(text) = event.data().as_string() else { return };
            for frame in text.split(RS).filter(|frame| !frame.trim().is_empty()) {
                match process_signalr_json_frame(frame, &mut handshake_complete) {
                    SignalRFrameAction::HandshakeComplete => {
                        message_connected.set(true);
                        let _ = message_tx.send(Msg::HubConnected(true));
                    }
                    SignalRFrameAction::HandshakeFailed => message_lost(),
                    SignalRFrameAction::Event(target, args) => {
                        let _ = message_tx.send(Msg::HubEvent { target, args });
                    }
                    SignalRFrameAction::Ignored => {}
                }
            }
        });
        source.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));

        let error_lost = lost.clone();
        let onerror = Closure::<dyn FnMut(Event)>::new(move |_| error_lost());
        source.set_onerror(Some(onerror.as_ref().unchecked_ref()));

        // A proxy that buffers the stream would otherwise leave it silent for ever.
        let give_up = Closure::once_into_js(move || {
            if !connected.get() {
                lost();
            }
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(give_up.unchecked_ref(), 10_000);
        }

        let _ = onopen.into_js_value();
        let _ = onmessage.into_js_value();
        let _ = onerror.into_js_value();
    });
}

#[cfg(target_arch = "wasm32")]
fn post_hub_record(url: String, record: String, lost: std::rc::Rc<impl Fn() + 'static>) {
    use wasm_bindgen::{JsCast as _, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Request, RequestInit, Response};

    wasm_bindgen_futures::spawn_local(async move {
        let init = RequestInit::new();
        init.set_method("POST");
        init.set_body(&JsValue::from_str(&record));
        let sent = match (web_sys::window(), Request::new_with_str_and_init(&url, &init)) {
            (Some(window), Ok(request)) => JsFuture::from(window.fetch_with_request(&request))
                .await
                .ok()
                .and_then(|response| response.dyn_into::<Response>().ok())
                .is_some_and(|response| response.ok()),
            _ => false,
        };
        if !sent {
            lost();
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn web_hub_disconnected(
    url: &str,
    tx: &UnboundedSender<Msg>,
    ping_interval: &std::cell::Cell<Option<i32>>,
    reconnect_scheduled: &std::cell::Cell<bool>,
) {
    let _ = tx.send(Msg::HubConnected(false));
    if let Some(interval) = ping_interval.take() {
        if let Some(window) = web_sys::window() {
            window.clear_interval_with_handle(interval);
        }
    }
    schedule_web_hub_reconnect(url.to_string(), tx.clone(), reconnect_scheduled);
}

#[cfg(target_arch = "wasm32")]
fn schedule_web_hub_reconnect(
    url: String,
    tx: UnboundedSender<Msg>,
    reconnect_scheduled: &std::cell::Cell<bool>,
) {
    if reconnect_scheduled.replace(true) {
        return;
    }
    let retry = wasm_bindgen::closure::Closure::once_into_js(move || {
        connect_web_hub(url, tx);
    });
    if let Some(window) = web_sys::window() {
        use wasm_bindgen::JsCast as _;
        if window
            .set_timeout_with_callback_and_timeout_and_arguments_0(retry.unchecked_ref(), 1_000)
            .is_err()
        {
            reconnect_scheduled.set(false);
        }
    } else {
        reconnect_scheduled.set(false);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SignalRFrameAction {
    HandshakeComplete,
    HandshakeFailed,
    Event(String, Vec<Value>),
    Ignored,
}

pub(crate) fn process_signalr_json_frame(frame: &str, handshake_complete: &mut bool) -> SignalRFrameAction {
    let Ok(value) = serde_json::from_str::<Value>(frame) else {
        return SignalRFrameAction::Ignored;
    };
    if !*handshake_complete {
        if value.get("error").and_then(Value::as_str).is_some() {
            return SignalRFrameAction::HandshakeFailed;
        }
        *handshake_complete = true;
        return SignalRFrameAction::HandshakeComplete;
    }
    if value.get("type").and_then(Value::as_i64) == Some(1) {
        if let Some(target) = value.get("target").and_then(Value::as_str) {
            let args = value.get("arguments").and_then(Value::as_array).cloned().unwrap_or_default();
            return SignalRFrameAction::Event(target.to_string(), args);
        }
    }
    SignalRFrameAction::Ignored
}

