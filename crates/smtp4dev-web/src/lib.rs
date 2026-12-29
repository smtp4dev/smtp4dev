//! Axum web host: compatible REST API, SignalR-compatible hub, GPUI WASM UI serving and auth.
#![recursion_limit = "512"]
mod body_drain;
pub mod access;
pub mod api;
pub mod hubs;
pub mod server;

use api::AuthUser;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, OriginalUri, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, on, post, MethodFilter};
use axum::Router;
use base64::Engine as _;
use smtp4dev_core::config::ServerOptions;
use smtp4dev_core::runtime::AppState;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use tower::{Service, ServiceExt};
use tower_http::services::ServeDir;

#[derive(Clone)]
pub struct AppRouter {
    pub state: Arc<AppState>,
}

pub async fn build_router(state: Arc<AppState>) -> Router {
    let (base_path, content_root) = {
        let s = state.settings.read().await;
        (s.server.base_path.trim().to_string(), s.content_root.clone())
    };

    let (api_router, openapi_document) = api::api_openapi_router().split_for_parts();
    api::set_openapi_document(openapi_document);
    let api_router = api_router
        .route_layer(middleware::from_fn_with_state(state.clone(), access::api_access_middleware))
        .layer(middleware::from_fn(api_compat_middleware));

    let hub_router = Router::new().without_v07_checks()
        // Browsers open WebSockets with CONNECT over HTTP/2 (RFC 8441).
        .route(
            "/hubs/notifications",
            on(MethodFilter::GET.or(MethodFilter::CONNECT), hubs::connect)
                .post(hubs::receive)
                .layer(DefaultBodyLimit::max(hubs::MAX_CLIENT_MESSAGE)),
        )
        .route("/hubs/notifications/negotiate", post(hubs::negotiate))
        .layer(middleware::from_fn_with_state(state.clone(), hub_auth_middleware));

    // API documentation stays public (matching the reference), while the UI
    // shell and static assets are protected when WebAuthenticationRequired is on.
    let public_router = Router::new().without_v07_checks()
        .route("/api", get(swagger_redirect))
        .route("/api/", get(swagger_redirect))
        .route("/api/index.html", get(swagger_ui))
        .route("/api/swagger-ui/{*path}", get(swagger_ui_asset))
        .route("/api/v1/swagger.json", get(api::swagger_json));

    let ui_router = Router::new().without_v07_checks()
        .route("/", get(gpui_page))
        .route("/index.html", get(gpui_page))
        .route("/favicon.ico", get(favicon))
        .nest_service("/assets/gpui-web", ServeDir::new(content_root.join("wwwroot").join("assets").join("gpui-web")));

    // One shared authentication boundary for both the UI and REST API.
    let protected_router = Router::new().without_v07_checks()
        .merge(ui_router)
        .merge(api_router)
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    let inner: Router<Arc<AppState>> = Router::new().without_v07_checks()
        .merge(public_router)
        .merge(protected_router)
        .merge(hub_router);

    let base_trim = base_path.trim_end_matches('/');
    let csrf_state = state.clone();
    let app = if !base_path.is_empty() && base_trim != "" {
        let routed: Router<Arc<AppState>> = Router::new().without_v07_checks()
            .nest(base_trim, inner)
            .fallback(base_redirect)
            .layer(middleware::from_fn_with_state(csrf_state, csrf_middleware))
            .layer(middleware::from_fn(security_headers_middleware))
            .layer(middleware::from_fn(body_drain::drain_body_middleware));
        routed.with_state(state)
    } else {
        inner
            .layer(middleware::from_fn_with_state(csrf_state, csrf_middleware))
            .layer(middleware::from_fn(security_headers_middleware))
            .layer(middleware::from_fn(body_drain::drain_body_middleware))
            .with_state(state)
    };
    // Normalize case and trailing slashes before routing so ASP.NET-style
    // case-insensitive API/BasePath URLs resolve like the reference server.
    Router::new().fallback_service(NormalizedService { inner: app, base_path: base_trim.to_string() })
}

#[derive(Clone)]
struct NormalizedService {
    inner: Router,
    base_path: String,
}

impl Service<Request> for NormalizedService {
    type Response = Response;
    type Error = std::convert::Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut req: Request) -> Self::Future {
        let new_path = normalize_request_path(req.uri().path(), &self.base_path);
        if new_path != req.uri().path() {
            let with_query = match req.uri().query() {
                Some(query) => format!("{new_path}?{query}"),
                None => new_path,
            };
            if let Ok(path_and_query) = with_query.parse::<axum::http::uri::PathAndQuery>() {
                let mut parts = req.uri().clone().into_parts();
                parts.path_and_query = Some(path_and_query);
                if let Ok(uri) = Uri::from_parts(parts) {
                    *req.uri_mut() = uri;
                }
            }
        }
        // HTTP/2 sends `:authority` (exposed on the URI) instead of `Host`,
        // which the origin check compares against.
        if !req.headers().contains_key(header::HOST) {
            let authority = req.uri().authority().and_then(|a| HeaderValue::from_str(a.as_str()).ok());
            if let Some(authority) = authority {
                req.headers_mut().insert(header::HOST, authority);
            }
        }
        let inner = self.inner.clone();
        Box::pin(async move { inner.oneshot(req).await })
    }
}

fn normalize_request_path(path: &str, base_path: &str) -> String {
    if path.is_empty() {
        return "/".to_string();
    }
    let (prefix, inner) = if !base_path.is_empty() {
        if let Some(head) = path.get(..base_path.len()) {
            if head.eq_ignore_ascii_case(base_path) {
                let rest = &path[base_path.len()..];
                if rest.is_empty() || rest.starts_with('/') {
                    (base_path, rest)
                } else {
                    ("", path)
                }
            } else {
                ("", path)
            }
        } else {
            ("", path)
        }
    } else {
        ("", path)
    };
    let normalized = normalize_inner_path(inner);
    format!("{prefix}{normalized}")
}

/// Canonical casing for route segments, shared by request normalization and
/// compatibility tests. Table-driven so new API literals are added in one place.
const ROUTE_TABLES: &[(&str, &[&str])] = &[
    ("api", &[
        "Messages", "Sessions", "Mailboxes", "Server", "ServerLog", "Version",
        "ClientSettings", "v1", "index.html", "swagger-ui",
    ]),
    ("messages", &[
        "new", "folders", "send", "markAllRead", "reply", "raw", "source",
        "plaintext", "html", "download", "relay", "markRead", "analysis",
        "grammar", "html-compatibility", "html-validation", "part", "content",
    ]),
    ("sessions", &["log"]),
    ("serverlog", &["entries", "sources", "levels"]),
    ("v1", &["swagger.json"]),
    ("hubs", &["hubs", "notifications", "negotiate"]),
];

fn canonical_from_table(table: &str, segment: &str) -> Option<&'static str> {
    ROUTE_TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .and_then(|(_, known)| known.iter().copied().find(|candidate| segment.eq_ignore_ascii_case(candidate)))
}

fn canonical_controller(segment: &str) -> Option<&'static str> {
    canonical_from_table("api", segment)
}

fn canonical_message_literal(segment: &str) -> Option<&'static str> {
    canonical_from_table("messages", segment)
}

fn normalize_inner_path(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    if path == "/" {
        return "/".to_string();
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return "/".to_string();
    }
    if segments[0].eq_ignore_ascii_case("hubs") {
        let out: Vec<&str> = segments
            .iter()
            .enumerate()
            .map(|(index, segment)| match index {
                0 => canonical_from_table("hubs", "hubs").unwrap_or("hubs"),
                1 => canonical_from_table("hubs", "notifications").unwrap_or("notifications"),
                2 if segment.eq_ignore_ascii_case("negotiate") => canonical_from_table("hubs", "negotiate").unwrap_or("negotiate"),
                _ => *segment,
            })
            .collect();
        return format!("/{}", out.join("/"));
    }
    if !segments[0].eq_ignore_ascii_case("api") {
        return path.to_string();
    }
    let mut out: Vec<String> = vec!["api".into()];
    let mut controller = "";
    for (index, segment) in segments.iter().enumerate().skip(1) {
        if index == 1 {
            if let Some(known) = canonical_controller(segment) {
                controller = known;
                out.push(known.to_string());
            } else {
                out.push((*segment).to_string());
            }
            continue;
        }
        let normalized = match controller {
            "Messages" => canonical_message_literal(segment).unwrap_or(segment).to_string(),
            "Sessions" => canonical_from_table("sessions", segment).unwrap_or(segment).to_string(),
            "ServerLog" => canonical_from_table("serverlog", segment).unwrap_or(segment).to_string(),
            "v1" => canonical_from_table("v1", segment).unwrap_or(segment).to_string(),
            _ => (*segment).to_string(),
        };
        out.push(normalized);
    }
    format!("/{}", out.join("/"))
}

/// Match ASP.NET MVC routing details that Axum's method router handles
/// differently: HEAD on GET-only controllers returns 405 + Allow: GET, and a
/// static POST route such as `/api/Messages/send` falls through to
/// `/api/Messages/{id}` for GET so model binding returns a 400 validation
/// problem instead of a bare 405.
async fn api_compat_middleware(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path();
    if method == axum::http::Method::HEAD && path.eq_ignore_ascii_case("/api/Version") {
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        resp.headers_mut().insert(header::ALLOW, HeaderValue::from_static("GET"));
        return resp;
    }
    if method == axum::http::Method::GET && path.eq_ignore_ascii_case("/api/Messages/send") {
        return api::uuid_validation_problem_response("send");
    }
    next.run(req).await
}

async fn security_headers_middleware(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    resp
}

/// Request extension added by TLS listeners. An HTTP/1.1 request target carries
/// no scheme, so only the listener knows that a request arrived over HTTPS.
#[derive(Clone, Copy)]
pub struct TlsConnection;

/// Scheme and authority the client used to reach this server.
fn request_target(req: &Request) -> (&str, &str) {
    let scheme = if req.extensions().get::<TlsConnection>().is_some() {
        "https"
    } else {
        req.uri().scheme_str().unwrap_or("http")
    };
    // HTTP/2 sends `:authority` (exposed on the URI) instead of `Host`.
    let authority = req
        .uri()
        .authority()
        .map(|authority| authority.as_str())
        .or_else(|| req.headers().get(header::HOST).and_then(|value| value.to_str().ok()))
        .unwrap_or("");
    (scheme, authority)
}

fn parse_origin_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    Some(url)
}

fn parse_public_origin(value: &str) -> Option<url::Url> {
    let url = parse_origin_url(value)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url)
}

fn same_origin_url(candidate: &url::Url, expected: &url::Url) -> bool {
    candidate.scheme().eq_ignore_ascii_case(expected.scheme())
        && candidate
            .host_str()
            .zip(expected.host_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        && candidate.port_or_known_default() == expected.port_or_known_default()
}

fn expected_origin(scheme: &str, host: &str, public_origin: Option<&str>) -> Option<url::Url> {
    if let Some(public) = public_origin.map(str::trim).filter(|value| !value.is_empty()) {
        return parse_public_origin(public);
    }
    if host.trim().is_empty() {
        return None;
    }
    let url = url::Url::parse(&format!("{scheme}://{host}")).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    Some(url)
}

fn browser_request_same_origin(origin_header: &str, referer_header: &str, expected: &url::Url) -> bool {
    let candidate = if !origin_header.is_empty() { origin_header } else { referer_header };
    if candidate.is_empty() {
        return true;
    }
    let Some(candidate_url) = parse_origin_url(candidate) else {
        return false;
    };
    if !same_origin_url(&candidate_url, expected) {
        return false;
    }
    if !origin_header.is_empty() && !referer_header.is_empty() {
        let Some(referer_url) = parse_origin_url(referer_header) else {
            return false;
        };
        return same_origin_url(&referer_url, expected);
    }
    true
}

/// Decides a protected request from the headers a browser attaches to it.
/// Page scripts cannot set `Sec-Fetch-Site`, and the browser computes it from
/// the address it actually used, so it holds behind proxies that terminate HTTPS
/// or rewrite `Host`. `scheme` and `host` describe the request as received here.
fn browser_request_allowed(
    sec_fetch_site: &str,
    origin_header: &str,
    referer_header: &str,
    scheme: &str,
    host: &str,
    public_origin: Option<&str>,
) -> bool {
    match sec_fetch_site.to_ascii_lowercase().as_str() {
        "same-origin" => true,
        // Another site, or a sibling host or port: only the configured origin.
        "cross-site" | "same-site" => public_origin
            .and_then(parse_public_origin)
            .zip(parse_origin_url(origin_header))
            .is_some_and(|(public, origin)| same_origin_url(&origin, &public)),
        // Absent (older browsers, plain HTTP, WebSockets, non-browser clients),
        // "none" (typed or bookmarked by the user) or unknown: compare origins.
        _ => {
            (origin_header.is_empty() && referer_header.is_empty())
                || expected_origin(scheme, host, public_origin)
                    .is_some_and(|expected| browser_request_same_origin(origin_header, referer_header, &expected))
        }
    }
}

/// Chromium sends no `Sec-Fetch-Site` on WebSocket handshakes, and a proxy that
/// terminates HTTPS hides the scheme, so such a handshake is matched on host and
/// port only (80, 443 and no port being equal), or against `PublicOrigin`.
fn websocket_origin_allowed(origin_header: &str, host: &str, public_origin: Option<&str>) -> bool {
    let Some(origin) = parse_origin_url(origin_header) else {
        return false;
    };
    if public_origin
        .and_then(parse_public_origin)
        .is_some_and(|public| same_origin_url(&origin, &public))
    {
        return true;
    }
    let Ok(target) = url::Url::parse(&format!("http://{host}")) else {
        return false;
    };
    let port = |url: &url::Url| url.port().filter(|port| !matches!(port, 80 | 443));
    origin.host_str() == target.host_str() && port(&origin) == port(&target)
}

/// Whether a request must pass the origin check. `path` is the normalized path,
/// including any BasePath.
fn needs_origin_check(method: &axum::http::Method, path: &str) -> bool {
    use axum::http::Method;
    if *method == Method::OPTIONS {
        return false;
    }
    if *method != Method::GET && *method != Method::HEAD {
        return true;
    }
    // Reads that are not safe: browsers let any site open a WebSocket, and
    // fetching analysis details queues the analysis if it has not run yet.
    path.ends_with("/hubs/notifications")
        || (path.contains("/api/Messages/") && path.ends_with("/analysis"))
}

/// The origin rules for one protected request. A WebSocket handshake is a GET
/// over HTTP/1.1 and a CONNECT over HTTP/2 (RFC 8441).
fn request_allowed(req: &Request, public_origin: Option<&str>) -> bool {
    use axum::http::Method;
    let header_text = |name: &str| req.headers().get(name).and_then(|value| value.to_str().ok()).unwrap_or("");
    let sec_fetch_site = header_text("sec-fetch-site");
    let origin_header = header_text("origin");
    let (scheme, host) = request_target(req);
    let websocket = (req.method() == Method::GET || req.method() == Method::CONNECT)
        && req.uri().path().ends_with("/hubs/notifications");
    if websocket && sec_fetch_site.is_empty() && !origin_header.is_empty() {
        websocket_origin_allowed(origin_header, host, public_origin)
    } else {
        browser_request_allowed(sec_fetch_site, origin_header, header_text("referer"), scheme, host, public_origin)
    }
}

/// Applies the origin rules to a protected request, logging any refusal.
fn passes_origin_check(state: &AppState, req: &Request, public_origin: Option<&str>) -> bool {
    let header_text = |name: &str| req.headers().get(name).and_then(|value| value.to_str().ok()).unwrap_or("");
    let sec_fetch_site = header_text("sec-fetch-site");
    let origin_header = header_text("origin");
    let referer_header = header_text("referer");
    let (scheme, host) = request_target(req);
    if request_allowed(req, public_origin) {
        return true;
    }
    if public_origin.is_some_and(|value| parse_public_origin(value).is_none()) {
        state.log.error("Csrf", "ServerOptions:PublicOrigin must be an absolute HTTP(S) origin without a path, query or fragment.");
    }
    // Only the origins are logged: a Referer path or query may be sensitive.
    let describe = |value: &str| match parse_origin_url(value) {
        Some(url) => url.origin().ascii_serialization(),
        None if value.is_empty() => "none".to_string(),
        None => "opaque or invalid".to_string(),
    };
    let expected = expected_origin(scheme, host, public_origin)
        .map_or_else(|| "unknown".to_string(), |url| url.origin().ascii_serialization());
    state.log.warn(
        "Csrf",
        format!(
            "Rejected cross-origin request (Origin: {}, Referer: {}, Sec-Fetch-Site: {}, expected: {expected}). Behind a reverse proxy, set ServerOptions:PublicOrigin to the address used in the browser.",
            describe(origin_header),
            describe(referer_header),
            if sec_fetch_site.is_empty() { "none sent" } else { sec_fetch_site },
        ),
    );
    false
}

/// Rejects browser-initiated cross-origin state changes. Requests without
/// Origin/Referer/Sec-Fetch-Site (CLI, SDK, desktop client) remain allowed.
async fn csrf_middleware(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    if !needs_origin_check(req.method(), req.uri().path()) {
        return next.run(req).await;
    }
    let public_origin = {
        state.settings.read().await.server.public_origin.clone()
    };
    if !passes_origin_check(&state, &req, public_origin.as_deref()) {
        let mut resp = Response::new(Body::from("Cross-site request forbidden"));
        *resp.status_mut() = StatusCode::FORBIDDEN;
        resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
        return resp;
    }
    next.run(req).await
}

async fn base_redirect(State(state): State<Arc<AppState>>, uri: Uri, headers: HeaderMap) -> Response {
    let base = {
        let s = state.settings.read().await;
        s.server.base_path.trim_end_matches('/').to_string()
    };
    if uri.path() == "/" || uri.path().is_empty() || uri.path().eq_ignore_ascii_case(&base) {
        let target = if uri.query().is_some() { format!("{base}/?{}", uri.query().unwrap()) } else { format!("{base}/") };
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::MOVED_PERMANENTLY;
        if let Ok(v) = HeaderValue::from_str(&target) { resp.headers_mut().insert(header::LOCATION, v); }
        return resp;
    }
    // `Router::nest` maps the nested `/` route to the prefix without a
    // trailing slash, so axum sends `/base/` to the outer fallback. Serve the
    // UI index there just like upstream's BasePath hosting.
    if uri.path() == format!("{base}/") {
        let (require, authenticated) = {
            let s = state.settings.read().await;
            (s.server.web_authentication_required, authenticated_user(&headers, &s.server).is_some())
        };
        if require && !authenticated {
            return unauthorized_response();
        }
        return gpui_index_response(&state).await;
    }
    (StatusCode::NOT_FOUND, "Not Found").into_response()
}

fn authenticated_user(headers: &HeaderMap, options: &ServerOptions) -> Option<String> {
    let header_val = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    basic_auth_user(header_val, &options.users, access::is_restriction_active(options))
}

/// With `first_user_only`, the password is checked against the first user with
/// the name, which is the one [`access::Access`] authorizes.
fn basic_auth_user(header_val: &str, users: &[smtp4dev_core::model::UserOptions], first_user_only: bool) -> Option<String> {
    let (scheme, b64) = header_val.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let decoded = String::from_utf8_lossy(&decoded);
    let (user, pass) = decoded.split_once(':')?;
    let candidates = if first_user_only {
        access::find_user(users, user).map(std::slice::from_ref).unwrap_or_default()
    } else {
        users
    };
    let mut matched = None;
    for candidate in candidates {
        if candidate.username.eq_ignore_ascii_case(user)
            && smtp4dev_core::config::constant_time_str_eq(&candidate.password, pass)
        {
            matched = Some(candidate.username.clone());
        }
    }
    matched
}

fn query_token<'a>(query: Option<&'a str>, name: &str) -> Option<&'a str> {
    for pair in query?.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key.eq_ignore_ascii_case(name) && !value.is_empty() {
            return Some(value);
        }
    }
    None
}

async fn auth_middleware(State(state): State<Arc<AppState>>, mut req: Request, next: Next) -> Response {
    let require = { state.settings.read().await.server.web_authentication_required };
    if !require {
        req.extensions_mut().insert(AuthUser(None));
        return next.run(req).await;
    }
    let user = authenticated_user(req.headers(), &state.settings.read().await.server);
    if let Some(username) = user {
        req.extensions_mut().insert(AuthUser(Some(username)));
        return next.run(req).await;
    }
    unauthorized_response()
}

async fn hub_auth_middleware(State(state): State<Arc<AppState>>, mut req: Request, next: Next) -> Response {
    let require = { state.settings.read().await.server.web_authentication_required };
    if !require {
        req.extensions_mut().insert(AuthUser(None));
        return next.run(req).await;
    }
    let user = authenticated_user(req.headers(), &state.settings.read().await.server);
    if let Some(username) = user {
        req.extensions_mut().insert(AuthUser(Some(username)));
        return next.run(req).await;
    }
    if let Some(token) = query_token(req.uri().query(), "id").or_else(|| query_token(req.uri().query(), "access_token")) {
        // A negotiate ticket opens one connection. An open event stream's id
        // then authorizes the POSTs that go with it, and nothing else.
        if req.method() == axum::http::Method::GET || req.method() == axum::http::Method::CONNECT {
            if let Some(username) = hubs::consume_ticket(token) {
                req.extensions_mut().insert(AuthUser(username));
                req.extensions_mut().insert(hubs::ConsumedTicket);
                return next.run(req).await;
            }
        } else if req.method() == axum::http::Method::POST {
            if let Some(username) = hubs::event_stream_user(token) {
                req.extensions_mut().insert(AuthUser(username));
                return next.run(req).await;
            }
        }
    }
    unauthorized_response()
}

fn unauthorized_response() -> Response {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::UNAUTHORIZED;
    resp.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Basic realm=\"smtp4dev\", charset=\"UTF-8\""),
    );
    resp
}

async fn swagger_redirect(State(state): State<Arc<AppState>>) -> Response {
    let base = { state.settings.read().await.server.base_path.trim_end_matches('/').to_string() };
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::FOUND;
    if let Ok(location) = HeaderValue::from_str(&format!("{base}/api/index.html")) {
        resp.headers_mut().insert(header::LOCATION, location);
    }
    resp
}

async fn swagger_config(state: &Arc<AppState>) -> utoipa_swagger_ui::Config<'static> {
    let base = { state.settings.read().await.server.base_path.trim_end_matches('/').to_string() };
    let url = format!("{base}/api/v1/swagger.json");
    utoipa_swagger_ui::Config::new([url])
        .try_it_out_enabled(true)
        .filter(true)
}

async fn swagger_ui(State(state): State<Arc<AppState>>) -> Response {
    let config = Arc::new(swagger_config(&state).await);
    match utoipa_swagger_ui::serve("index.html", config) {
        Ok(Some(file)) => {
            let html = String::from_utf8_lossy(&file.bytes);
            let html = rewrite_swagger_index_html(&html);
            let mut resp = Response::new(Body::from(html));
            resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            resp
        }
        Ok(None) => (StatusCode::NOT_FOUND, "Not Found").into_response(),
        Err(error) => {
            tracing::error!(error = %error, "Swagger UI asset load failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
        }
    }
}

/// Rewrites Swagger UI index asset attributes to the /api/swagger-ui/ mount
/// without touching unrelated text in the template.
fn rewrite_swagger_index_html(html: &str) -> String {
    html.replace("href=\"./", "href=\"./swagger-ui/")
        .replace("src=\"./", "src=\"./swagger-ui/")
        .replace("href=\"index.css\"", "href=\"./swagger-ui/index.css\"")
}

async fn swagger_ui_asset(State(state): State<Arc<AppState>>, axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    let config = Arc::new(swagger_config(&state).await);
    match utoipa_swagger_ui::serve(&path, config) {
        Ok(Some(file)) => {
            let mut resp = Response::new(Body::from(file.bytes.into_owned()));
            if let Ok(content_type) = HeaderValue::from_str(&file.content_type) {
                resp.headers_mut().insert(header::CONTENT_TYPE, content_type);
            }
            if file.gzpipped {
                resp.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            }
            resp
        }
        Ok(None) => (StatusCode::NOT_FOUND, "Not Found").into_response(),
        Err(error) => {
            tracing::error!(error = %error, "Swagger UI asset load failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
        }
    }
}

/// GPUI Fluent frontend compiled to WebAssembly, served at `/` (and
/// `/index.html`) with the shared Rust UI and same-origin API transport.
async fn gpui_page(State(state): State<Arc<AppState>>, OriginalUri(uri): OriginalUri) -> Response {
    let base = {
        let raw = state.settings.read().await.server.base_path.clone();
        raw.trim_end_matches('/').to_string()
    };
    if !base.is_empty() && uri.path() == base {
        let target = if uri.query().is_some() { format!("{base}/?{}", uri.query().unwrap()) } else { format!("{base}/") };
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::MOVED_PERMANENTLY;
        if let Ok(v) = HeaderValue::from_str(&target) { resp.headers_mut().insert(header::LOCATION, v); }
        return resp;
    }
    gpui_index_response(&state).await
}

async fn gpui_index_response(state: &Arc<AppState>) -> Response {
    let base_raw = { state.settings.read().await.server.base_path.clone() };
    let base = base_raw.trim_end_matches('/');
    let base_href = format!("{base}/");
    let html = format!(r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>smtp4dev</title>
<link rel="icon" type="image/x-icon" href="{base}/favicon.ico">
<base href="{base_href}">
<style>
html,body{{margin:0;width:100%;height:100%;overflow:hidden}}
body{{background:#f3f3f3;color:#333;font-family:'Segoe UI',system-ui,-apple-system,sans-serif}}
#smtp4dev-loading{{position:fixed;inset:0;z-index:10;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:18px;background:#f3f3f3}}
#smtp4dev-loading img{{width:72px;height:72px}}
#smtp4dev-loading .spinner{{width:22px;height:22px;border:3px solid #d0d0d0;border-top-color:#0f6cbd;border-radius:50%;animation:smtp4dev-spin .8s linear infinite}}
#smtp4dev-loading .label{{font-size:14px;color:#616161;text-align:center;padding:0 24px}}
@keyframes smtp4dev-spin{{to{{transform:rotate(360deg)}}}}
body > p{{position:fixed;inset:0;z-index:20;display:flex;align-items:center;justify-content:center;margin:0;padding:24px;text-align:center;background:#f3f3f3}}
@media (prefers-color-scheme: dark) {{
  body{{background:#202020;color:#f3f3f3}}
  #smtp4dev-loading, body > p{{background:#202020}}
  #smtp4dev-loading .label{{color:#c8c8c8}}
  #smtp4dev-loading .spinner{{border-color:#4a4a4a;border-top-color:#62abf5}}
}}
</style>
</head>
<body>
<div id="smtp4dev-loading" role="status" aria-live="polite">
<img src="{base}/favicon.ico" alt="">
<div class="spinner" aria-hidden="true"></div>
<div class="label">Loading smtp4dev…</div>
</div>
<script type="module">
import init from "./assets/gpui-web/smtp4dev_gpui_web.js";
const loading = document.getElementById("smtp4dev-loading");
const reveal = () => {{
  requestAnimationFrame(() => requestAnimationFrame(() => loading?.remove()));
}};
const observer = new MutationObserver(() => {{
  const canvas = document.querySelector("body > canvas");
  const error = document.querySelector("body > p");
  if (canvas || error) {{
    observer.disconnect();
    if (canvas) reveal(); else loading?.remove();
  }}
}});
observer.observe(document.body, {{ childList: true }});
init().catch(error => {{
  console.error("Could not start smtp4dev GPUI WebAssembly UI", error);
  if (loading) {{
    loading.innerHTML = '<div class="label">Could not start the smtp4dev user interface. Check the browser console for details.</div>';
  }}
}});
</script>
</body>
</html>"#);
    let mut resp = Response::new(Body::from(html));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    resp
}

async fn favicon() -> Response {
    // Use the square blue-envelope mark from the logo rather than the wide
    // wordmark, which browsers would squeeze into a square favicon tile.
    let mut resp = Response::new(Body::from(&include_bytes!("../../../assets/icon.ico")[..]));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/x-icon"));
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=86400"));
    resp
}

#[cfg(test)]
mod path_normalization_tests {
    use super::{normalize_request_path, rewrite_swagger_index_html};

    #[test]
    fn swagger_index_rewrite_only_touches_asset_attributes() {
        let html = r#"<link href="./swagger-ui.css"><script src="./swagger-ui-bundle.js"></script><p>keep ./text</p>"#;
        let out = rewrite_swagger_index_html(html);
        assert!(out.contains("href=\"./swagger-ui/swagger-ui.css\""));
        assert!(out.contains("src=\"./swagger-ui/swagger-ui-bundle.js\""));
        assert!(out.contains("<p>keep ./text</p>"), "unrelated text must not be rewritten: {out}");
    }

    #[test]
    fn api_and_basepath_routes_are_case_insensitive_and_ignore_trailing_slashes() {
        assert_eq!(normalize_request_path("/api/messages", ""), "/api/Messages");
        assert_eq!(normalize_request_path("/API/SERVER/", ""), "/api/Server");
        assert_eq!(normalize_request_path("/api/version/", ""), "/api/Version");
        assert_eq!(normalize_request_path("/api/messages/ABC/part/1/CONTENT", ""), "/api/Messages/ABC/part/1/content");
        assert_eq!(normalize_request_path("/hubs/notifications/NEGOTIATE/", ""), "/hubs/notifications/negotiate");
        assert_eq!(
            normalize_request_path("/SMTP4DEV/api/messages/Part/Content", "/smtp4dev"),
            "/smtp4dev/api/Messages/part/content"
        );
        assert_eq!(normalize_request_path("/smtp4dev/api/", "/smtp4dev"), "/smtp4dev/api");
    }
}

#[cfg(test)]
mod csrf_tests {
    use super::{browser_request_allowed, websocket_origin_allowed, browser_request_same_origin, expected_origin, parse_public_origin, needs_origin_check, request_allowed, request_target, TlsConnection};
    use axum::body::Body;
    use axum::extract::Request;

    /// The server sees plain HTTP and an internal Host, as behind a proxy.
    fn allowed(site: &str, origin: &str, referer: &str, public_origin: Option<&str>) -> bool {
        browser_request_allowed(site, origin, referer, "http", "smtp4dev:5000", public_origin)
    }

    #[test]
    fn same_origin_fetch_metadata_works_behind_an_https_proxy_without_public_origin() {
        let browser = "https://mail.example";
        assert!(allowed("same-origin", browser, "", None));
        assert!(allowed("Same-Origin", "", "", None));
        // The same request from a browser that sends no fetch metadata.
        assert!(!allowed("", browser, "", None));
        assert!(allowed("", browser, "", Some(browser)));
    }

    #[test]
    fn same_site_and_cross_site_require_the_public_origin() {
        let internal = "http://smtp4dev:5000";
        for site in ["same-site", "cross-site"] {
            // Even an Origin that matches the request as received is refused.
            assert!(!allowed(site, internal, "", None), "{site}");
            assert!(!allowed(site, "", "", None), "{site}");
            assert!(!allowed(site, "https://evil.example", "", Some("https://mail.example")), "{site}");
            assert!(!allowed(site, "", "https://mail.example/", Some("https://mail.example")), "{site}");
            assert!(!allowed(site, "https://mail.example", "", Some("https://mail.example/path")), "{site}");
            assert!(allowed(site, "https://mail.example", "", Some("https://mail.example")), "{site}");
        }
    }

    #[test]
    fn none_absent_and_unknown_fetch_metadata_compare_origins() {
        for site in ["none", "", "something-new"] {
            assert!(allowed(site, "", "", None), "{site}");
            assert!(allowed(site, "http://smtp4dev:5000", "", None), "{site}");
            assert!(allowed(site, "", "http://smtp4dev:5000/page", None), "{site}");
            assert!(!allowed(site, "http://evil.example", "", None), "{site}");
            assert!(!allowed(site, "null", "", None), "{site}");
            assert!(!allowed(site, "", "http://evil.example/page", None), "{site}");
        }
    }

    #[test]
    fn websocket_without_fetch_metadata_matches_host_and_port_but_not_scheme() {
        for (origin, host) in [
            ("https://mail.example", "mail.example"),
            ("https://MAIL.example", "mail.example:443"),
            ("https://mail.example", "mail.example:80"),
            ("http://mail.example:80", "mail.example"),
            ("http://127.0.0.1:5000", "127.0.0.1:5000"),
            ("https://127.0.0.1:5000", "127.0.0.1:5000"),
            ("https://[::1]:5000", "[::1]:5000"),
        ] {
            assert!(websocket_origin_allowed(origin, host, None), "{origin} {host}");
        }
        for (origin, host) in [
            ("https://evil.example", "mail.example"),
            ("https://sub.mail.example", "mail.example"),
            ("http://127.0.0.1:5001", "127.0.0.1:5000"),
            ("https://mail.example", "mail.example:8443"),
            ("https://mail.example", "smtp4dev:5000"),
            ("https://mail.example", ""),
            ("null", "mail.example"),
        ] {
            assert!(!websocket_origin_allowed(origin, host, None), "{origin} {host}");
        }
        let public = Some("https://mail.example");
        assert!(websocket_origin_allowed("https://mail.example", "smtp4dev:5000", public));
        assert!(!websocket_origin_allowed("http://mail.example:8080", "smtp4dev:5000", public));
    }

    #[test]
    fn websocket_handshake_over_get_or_connect_is_origin_checked() {
        use axum::http::Method;
        // A proxy terminating HTTPS: the scheme differs from the browser's.
        let handshake = |method: Method, origin: &str| {
            let request = Request::builder()
                .method(method)
                .uri("http://mail.example/hubs/notifications")
                .header("origin", origin)
                .body(Body::empty())
                .unwrap();
            assert!(needs_origin_check(request.method(), request.uri().path()));
            request_allowed(&request, None)
        };
        for method in [Method::GET, Method::CONNECT] {
            assert!(handshake(method.clone(), "https://mail.example"), "{method}");
            assert!(!handshake(method.clone(), "https://evil.example"), "{method}");
            assert!(!handshake(method.clone(), "null"), "{method}");
        }
        // Any other request keeps the strict check, scheme included.
        assert!(!handshake(Method::POST, "https://mail.example"));
    }

    #[test]
    fn origin_check_covers_writes_and_state_changing_reads() {
        use axum::http::Method;
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(needs_origin_check(&method, "/api/Messages/markAllRead"));
        }
        for path in ["/hubs/notifications", "/base/hubs/notifications", "/api/Messages/1/analysis"] {
            assert!(needs_origin_check(&Method::GET, path), "{path}");
            assert!(needs_origin_check(&Method::HEAD, path), "{path}");
            assert!(!needs_origin_check(&Method::OPTIONS, path), "{path}");
        }
        assert!(!needs_origin_check(&Method::GET, "/api/Messages"));
        assert!(!needs_origin_check(&Method::GET, "/"));
    }

    #[test]
    fn request_target_reflects_the_listener_and_http2_authority() {
        let mut http1 = Request::builder()
            .uri("/api/Messages")
            .header("host", "127.0.0.1:5000")
            .body(Body::empty())
            .unwrap();
        assert_eq!(request_target(&http1), ("http", "127.0.0.1:5000"));
        http1.extensions_mut().insert(TlsConnection);
        assert_eq!(request_target(&http1), ("https", "127.0.0.1:5000"));

        let mut http2 = Request::builder()
            .uri("https://smtp4dev.example:8443/api/Messages")
            .body(Body::empty())
            .unwrap();
        http2.extensions_mut().insert(TlsConnection);
        assert_eq!(request_target(&http2), ("https", "smtp4dev.example:8443"));
    }

    #[test]
    fn direct_request_origin_must_match_scheme_host_and_port() {
        let expected = expected_origin("http", "127.0.0.1:5000", None).unwrap();
        assert!(browser_request_same_origin("http://127.0.0.1:5000", "", &expected));
        assert!(browser_request_same_origin("", "http://127.0.0.1:5000/page", &expected));
        assert!(!browser_request_same_origin("http://127.0.0.1:5001", "", &expected));
        assert!(!browser_request_same_origin("https://127.0.0.1:5000", "", &expected));
        assert!(!browser_request_same_origin("http://evil.example", "", &expected));
        assert!(!browser_request_same_origin("null", "", &expected));
    }

    #[test]
    fn origin_and_referer_must_both_match_when_present() {
        let expected = expected_origin("http", "127.0.0.1:5000", None).unwrap();
        assert!(browser_request_same_origin(
            "http://127.0.0.1:5000",
            "http://127.0.0.1:5000/messages",
            &expected
        ));
        assert!(!browser_request_same_origin(
            "http://127.0.0.1:5000",
            "http://evil.example/messages",
            &expected
        ));
    }

    #[test]
    fn configured_public_origin_allows_reverse_proxy_requests() {
        assert!(parse_public_origin("https://smtp4dev.example").is_some());
        assert!(parse_public_origin("https://smtp4dev.example/").is_some());
        assert!(parse_public_origin("https://smtp4dev.example/path").is_none());
        assert!(parse_public_origin("https://smtp4dev.example?query").is_none());
        assert!(parse_public_origin("https://user:pass@smtp4dev.example").is_none());

        let expected = expected_origin("http", "127.0.0.1:5000", Some("https://smtp4dev.example")).unwrap();
        assert!(browser_request_same_origin("https://smtp4dev.example", "", &expected));
        assert!(!browser_request_same_origin("https://evil.example", "", &expected));
        assert!(expected_origin("http", "127.0.0.1:5000", Some("https://smtp4dev.example/path")).is_none());
    }
}
