//! Periodic refresh for the web client while the notifications hub is
//! disconnected (for example behind a proxy that gets the WebSocket refused).
//! Nothing here runs while the hub is connected.
use crate::app::{spawn, DesktopApp, Msg};
use crate::models::{MessageSummary, Paged, SessionSummary};
use gpui_fluent_ui::Context;
use std::collections::BTreeMap;

const POLL_MS: u32 = 5_000;
const MAX_POLL_MS: u32 = 60_000;

/// Delay before the next refresh: doubles while the server cannot be reached.
fn poll_delay_ms(consecutive_failures: u32) -> u32 {
    (POLL_MS << consecutive_failures.min(4)).min(MAX_POLL_MS)
}

/// One round of results. Lists carry the URL they were fetched with, so that a
/// reply for a page, sort or search the user has since left is discarded.
pub(crate) struct PollResult {
    messages: (String, Result<Paged<MessageSummary>, String>),
    sessions: Option<(String, Result<Paged<SessionSummary>, String>)>,
    unread: Result<BTreeMap<String, BTreeMap<String, i32>>, String>,
}

impl DesktopApp {
    /// Starts the refresh loop unless one is already waiting or running. The
    /// first refresh is delayed, so a brief reconnect causes no requests.
    pub(crate) fn start_hub_poll(&mut self) {
        if cfg!(target_arch = "wasm32") && !self.hub_connected && !self.hub_poll_active {
            self.hub_poll_active = true;
            self.hub_poll_failures = 0;
            self.schedule_hub_poll();
        }
    }

    fn schedule_hub_poll(&self) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast as _;
            let tx = self.tx.clone();
            let fire = wasm_bindgen::closure::Closure::once_into_js(move || {
                let _ = tx.send(Msg::HubPoll);
            });
            if let Some(window) = web_sys::window() {
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    fire.unchecked_ref(),
                    poll_delay_ms(self.hub_poll_failures) as i32,
                );
            }
        }
    }

    /// Fetches one request after another; the next round is scheduled only once
    /// this one has been applied, so requests never overlap.
    pub(crate) fn run_hub_poll(&mut self) {
        if self.hub_connected {
            self.hub_poll_active = false;
            return;
        }
        let api = self.api.clone();
        let messages_url = self.messages_url();
        let sessions_url = (self.nav.as_ref() == "sessions").then(|| self.sessions_url());
        let targets = self.unread_count_targets();
        spawn(self.tx.clone(), async move {
            let messages = api.get_json::<Paged<MessageSummary>>(&messages_url).await;
            let sessions = match sessions_url {
                Some(url) => {
                    let result = api.get_json::<Paged<SessionSummary>>(&url).await;
                    Some((url, result))
                }
                None => None,
            };
            let unread = crate::app::fetch_unread_counts(&api, targets).await;
            Msg::HubPolled(Box::new(PollResult { messages: (messages_url, messages), sessions, unread }))
        });
    }

    pub(crate) fn apply_hub_poll(&mut self, result: PollResult, cx: &mut Context<Self>) {
        if self.hub_connected {
            self.hub_poll_active = false;
            return;
        }
        let (url, messages) = result.messages;
        match messages {
            Ok(page) => {
                self.hub_poll_failures = 0;
                // Selection is held by message id and scroll by the view, so
                // replacing the page leaves both where they are.
                if url == self.messages_url() && !self.messages_loading {
                    self.last_top_id = page.results.first().map(|m| m.id.clone());
                    self.messages_error = None;
                    self.messages = page;
                    if self.messages.page_count > 0 && self.page > self.messages.page_count {
                        self.page = self.messages.page_count;
                        self.refresh_messages(cx);
                    }
                }
                self.refresh_new_messages(cx);
            }
            Err(_) => self.hub_poll_failures = self.hub_poll_failures.saturating_add(1),
        }
        if let Some((url, Ok(page))) = result.sessions {
            if url == self.sessions_url() && !self.sessions_loading {
                self.sessions_error = None;
                self.sessions = page;
            }
        }
        if let Ok(counts) = result.unread {
            self.unread_counts = counts;
        }
        self.schedule_hub_poll();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::poll_delay_ms;

    #[test]
    fn refresh_backs_off_to_a_minute_while_the_server_is_unreachable() {
        let delays: Vec<u32> = (0..6).map(poll_delay_ms).collect();
        assert_eq!(delays, [5_000, 10_000, 20_000, 40_000, 60_000, 60_000]);
        assert_eq!(poll_delay_ms(u32::MAX), 60_000);
    }
}
