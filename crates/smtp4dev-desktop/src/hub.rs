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

#[cfg(target_arch = "wasm32")]
pub(crate) fn connect_web_hub(url: String, tx: UnboundedSender<Msg>) {
    wasm_bindgen_futures::spawn_local(async move {
        let http_url = url.replacen("ws://", "http://", 1).replacen("wss://", "https://", 1);
        let token = browser_hub_negotiate(&format!("{http_url}/negotiate")).await;
        let connect_url = token
            .map(|token| format!("{url}?id={token}"))
            .unwrap_or_else(|| url.clone());
        open_web_socket(connect_url, tx);
    });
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
fn open_web_socket(url: String, tx: UnboundedSender<Msg>) {
    use wasm_bindgen::{JsCast as _, closure::Closure};
    use web_sys::{Event, MessageEvent, WebSocket};
    use std::{cell::Cell, rc::Rc};

    let Ok(ws) = WebSocket::new(&url) else {
        let _ = tx.send(Msg::HubConnected(false));
        let reconnect_scheduled = Cell::new(false);
        schedule_web_hub_reconnect(url, tx, &reconnect_scheduled);
        return;
    };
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
    let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        const RS: char = '\u{1e}';
        let Some(text) = event.data().as_string() else { return };
        for frame in text.split(RS).filter(|frame| !frame.trim().is_empty()) {
            match process_signalr_json_frame(frame, &mut handshake_complete) {
                SignalRFrameAction::HandshakeComplete => {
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

    let close_tx = tx.clone();
    let close_url = url.clone();
    let close_interval = ping_interval.clone();
    let close_reconnect = reconnect_scheduled.clone();
    let onclose = Closure::<dyn FnMut(Event)>::new(move |_| {
        web_hub_disconnected(&close_url, &close_tx, &close_interval, &close_reconnect);
    });
    ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));

    let error_tx = tx;
    let error_url = url;
    let error_interval = ping_interval.clone();
    let error_reconnect = reconnect_scheduled.clone();
    let onerror = Closure::<dyn FnMut(Event)>::new(move |_| {
        web_hub_disconnected(&error_url, &error_tx, &error_interval, &error_reconnect);
    });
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

