//! Mailbox restriction (`RestrictUsersToOwnMailbox`) for the API and live notifications.
//!
//! The API is closed by default: a user who is not an admin reaches only the
//! routes listed in [`scope_of`], so a new route stays admin-only until it is
//! added there.
use crate::api::{self, AuthUser};
use axum::extract::{Extension, MatchedPath, RawPathParams, Request, State};
use axum::http::{Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;
use smtp4dev_core::config::ServerOptions;
use smtp4dev_core::model::UserOptions;
use smtp4dev_core::runtime::AppState;
use std::sync::Arc;
use uuid::Uuid;

/// What a web/API user may see and change. Resolved from the current settings on
/// every use, so changes apply to the next request and notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// The restriction is off, web authentication is off, or the user is an admin.
    Full,
    /// Only this mailbox.
    Mailbox(String),
    /// The user no longer exists.
    Nothing,
}

impl Access {
    pub fn resolve(options: &ServerOptions, username: Option<&str>) -> Access {
        if !is_restriction_active(options) {
            return Access::Full;
        }
        let Some(user) = username.and_then(|name| find_user(&options.users, name)) else {
            return Access::Nothing;
        };
        if user.is_admin {
            Access::Full
        } else if user.default_mailbox.is_empty() {
            Access::Mailbox("Default".into())
        } else {
            Access::Mailbox(user.default_mailbox.clone())
        }
    }

    pub fn can_access_mailbox(&self, mailbox: &str) -> bool {
        match self {
            Access::Full => true,
            // Exact match, as IMAP and POP3 select mailboxes.
            Access::Mailbox(own) => own == mailbox,
            Access::Nothing => false,
        }
    }
}

pub fn is_restriction_active(options: &ServerOptions) -> bool {
    options.restrict_users_to_own_mailbox && options.web_authentication_required
}

/// The first configured user with this name. Login and authorization must agree
/// on which entry a name means, or a duplicate could lend its role or mailbox.
pub fn find_user<'a>(users: &'a [UserOptions], username: &str) -> Option<&'a UserOptions> {
    users.iter().find(|u| u.username.eq_ignore_ascii_case(username))
}

/// What a route needs from a user who is restricted to one mailbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    /// No mailbox data, or the handler filters it.
    General,
    /// Acts on the mailbox named by `mailboxName`.
    Mailbox,
    /// Acts on the message named by `{id}`.
    Message,
    AdminOnly,
}

fn scope_of(method: &Method, route: &str) -> Scope {
    // HEAD runs the GET handler.
    let method = if method == Method::HEAD { &Method::GET } else { method };
    match (method.as_str(), route) {
        ("GET", "/api/Version" | "/api/ClientSettings" | "/api/Server" | "/api/Mailboxes") => Scope::General,
        ("GET", "/api/Messages" | "/api/Messages/new" | "/api/Messages/folders")
        | ("POST", "/api/Messages/markAllRead")
        | ("DELETE", "/api/Messages/*") => Scope::Mailbox,
        (
            "GET",
            "/api/Messages/{id}"
            | "/api/Messages/{id}/raw"
            | "/api/Messages/{id}/source"
            | "/api/Messages/{id}/plaintext"
            | "/api/Messages/{id}/html"
            | "/api/Messages/{id}/download"
            | "/api/Messages/{id}/part/{partid}/content"
            | "/api/Messages/{id}/part/{partid}/source"
            | "/api/Messages/{id}/part/{partid}/raw"
            | "/api/Messages/{id}/grammar"
            | "/api/Messages/{id}/html-compatibility"
            | "/api/Messages/{id}/html-validation"
            | "/api/Messages/{id}/analysis",
        )
        | ("POST", "/api/Messages/{id}/markRead" | "/api/Messages/{id}/analysis")
        | ("DELETE", "/api/Messages/{id}") => Scope::Message,
        _ => Scope::AdminOnly,
    }
}

/// Replaces every `mailboxName` in the query with the user's own mailbox, so the
/// handler cannot read a different value from the one checked here. Returns
/// `None` when the request names another mailbox.
fn restrict_query(uri: &Uri, own: &str) -> Option<Uri> {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()) {
        if !key.eq_ignore_ascii_case("mailboxName") {
            query.append_pair(&key, &value);
        } else if !value.is_empty() && value != own {
            return None;
        }
    }
    query.append_pair("mailboxName", own);
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(format!("{}?{}", uri.path(), query.finish()).parse().ok()?);
    Uri::from_parts(parts).ok()
}

/// Runs after authentication and before every API handler.
pub async fn api_access_middleware(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    matched: MatchedPath,
    params: RawPathParams,
    mut req: Request,
    next: Next,
) -> Response {
    let access = Access::resolve(&state.settings.read().await.server, user.0.as_deref());
    if access == Access::Full {
        return next.run(req).await;
    }
    let route = matched.as_str();
    // Strip the BasePath the route is nested under.
    let route = route.rfind("/api/").map_or(route, |start| &route[start..]);
    let Access::Mailbox(own) = &access else {
        return api::empty(StatusCode::FORBIDDEN);
    };
    match scope_of(req.method(), route) {
        Scope::General => {}
        Scope::Mailbox => match restrict_query(req.uri(), own) {
            Some(uri) => *req.uri_mut() = uri,
            None => return api::empty(StatusCode::FORBIDDEN),
        },
        Scope::Message => {
            let raw = params.iter().find(|(name, _)| *name == "id").map(|(_, value)| value);
            // An id that does not parse reaches the handler, which rejects it.
            if let Some(id) = raw.and_then(|value| Uuid::parse_str(value.trim()).ok()) {
                let message = match state.db.run(move |db| db.message_by_id(id)).await {
                    Ok(message) => message,
                    Err(e) => return api::internal_error(&e),
                };
                let visible = message
                    .and_then(|m| m.mailbox_name)
                    .is_some_and(|mailbox| access.can_access_mailbox(&mailbox));
                // The same answer whether the message is elsewhere or missing.
                if !visible {
                    return api::not_found_msg(format!("Message with id {id} was not found."));
                }
            }
        }
        Scope::AdminOnly => return api::empty(StatusCode::FORBIDDEN),
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(restrict: bool, web_auth: bool) -> ServerOptions {
        let user = |name: &str, mailbox: &str, is_admin: bool| UserOptions {
            username: name.into(),
            password: "pw".into(),
            default_mailbox: mailbox.into(),
            is_admin,
        };
        ServerOptions {
            restrict_users_to_own_mailbox: restrict,
            web_authentication_required: web_auth,
            users: vec![user("boss", "Default", true), user("shop", "Shop", false), user("plain", "Default", false)],
            ..Default::default()
        }
    }

    #[test]
    fn everyone_has_full_access_unless_the_restriction_and_web_authentication_are_on() {
        for (restrict, web_auth) in [(false, false), (false, true), (true, false)] {
            let options = options(restrict, web_auth);
            for name in [None, Some("shop"), Some("nobody")] {
                assert_eq!(Access::resolve(&options, name), Access::Full);
            }
        }
    }

    #[test]
    fn only_users_marked_admin_are_admins() {
        let options = options(true, true);
        assert_eq!(Access::resolve(&options, Some("BOSS")), Access::Full);
        assert_eq!(Access::resolve(&options, Some("shop")), Access::Mailbox("Shop".into()));
        // No fallback to the users of the Default mailbox.
        assert_eq!(Access::resolve(&options, Some("plain")), Access::Mailbox("Default".into()));
        assert_eq!(Access::resolve(&options, Some("nobody")), Access::Nothing);
        assert_eq!(Access::resolve(&options, None), Access::Nothing);
    }

    #[test]
    fn a_duplicate_name_does_not_lend_its_role() {
        let mut options = options(true, true);
        options.users.push(UserOptions { username: "SHOP".into(), is_admin: true, ..Default::default() });
        assert_eq!(Access::resolve(&options, Some("SHOP")), Access::Mailbox("Shop".into()));
    }

    #[test]
    fn unlisted_routes_are_admin_only() {
        for (method, route) in [
            (Method::PUT, "/api/Messages"),
            (Method::POST, "/api/Messages/send"),
            (Method::POST, "/api/Messages/{id}/reply"),
            (Method::POST, "/api/Messages/{id}/relay"),
            (Method::GET, "/api/Sessions"),
            (Method::GET, "/api/ServerLog"),
            (Method::POST, "/api/Server"),
            (Method::GET, "/api/SomethingNew"),
        ] {
            assert_eq!(scope_of(&method, route), Scope::AdminOnly, "{method} {route}");
        }
        assert_eq!(scope_of(&Method::HEAD, "/api/Messages"), Scope::Mailbox);
    }

    #[test]
    fn mailbox_name_is_checked_and_replaced() {
        let restrict = |uri: &str| restrict_query(&uri.parse().unwrap(), "Shop").map(|u| u.to_string());
        assert_eq!(restrict("/api/Messages").as_deref(), Some("/api/Messages?mailboxName=Shop"));
        assert_eq!(
            restrict("/api/Messages?MAILBOXNAME=&page=2").as_deref(),
            Some("/api/Messages?page=2&mailboxName=Shop")
        );
        for other in [
            "/api/Messages?mailboxName=Default",
            "/api/Messages?mailboxName=shop",
            "/api/Messages?mailboxName=Shop&MailboxName=Default",
            "/api/Messages?mailbox%4Eame=Default",
        ] {
            assert_eq!(restrict(other), None, "{other}");
        }
    }
}
