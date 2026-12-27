//! Axum web host: compatible REST API, SignalR-compatible hub, GPUI WASM UI serving and auth.
#![recursion_limit = "512"]
pub mod api;
pub mod hubs;
pub mod server;

use api::AuthUser;
use axum::body::Body;
use axum::extract::{OriginalUri, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::Engine as _;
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
        .layer(middleware::from_fn(api_compat_middleware))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    let hub_router = Router::new().without_v07_checks()
        .route("/hubs/notifications", get(hubs::websocket))
        .route("/hubs/notifications/negotiate", post(hubs::negotiate))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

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
        .nest_service("/assets/gpui-web", ServeDir::new(content_root.join("wwwroot").join("assets").join("gpui-web")))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    let inner: Router<Arc<AppState>> = Router::new().without_v07_checks()
        .merge(public_router)
        .merge(ui_router)
        .merge(api_router)
        .merge(hub_router)
        .layer(middleware::from_fn(nosniff_middleware));

    let base_trim = base_path.trim_end_matches('/');
    let app = if !base_path.is_empty() && base_trim != "" {
        let routed: Router<Arc<AppState>> = Router::new().without_v07_checks()
            .nest(base_trim, inner)
            .fallback(base_redirect)
            .layer(middleware::from_fn(nosniff_middleware));
        routed.with_state(state)
    } else {
        inner.with_state(state)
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

fn canonical_controller(segment: &str) -> Option<&'static str> {
    for known in [
        "Messages", "Sessions", "Mailboxes", "Server", "ServerLog", "Version",
        "ClientSettings", "v1", "index.html", "swagger-ui",
    ] {
        if segment.eq_ignore_ascii_case(known) {
            return Some(known);
        }
    }
    None
}

fn canonical_message_literal(segment: &str) -> Option<&'static str> {
    for known in [
        "new", "folders", "send", "markAllRead", "reply", "raw", "source",
        "plaintext", "html", "download", "relay", "markRead", "analysis",
        "grammar", "html-compatibility", "html-validation", "part", "content",
    ] {
        if segment.eq_ignore_ascii_case(known) {
            return Some(known);
        }
    }
    None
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
                0 => "hubs",
                1 => "notifications",
                2 if segment.eq_ignore_ascii_case("negotiate") => "negotiate",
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
            "Sessions" if segment.eq_ignore_ascii_case("log") => "log".to_string(),
            "ServerLog" => {
                match segment.to_ascii_lowercase().as_str() {
                    "entries" => "entries".to_string(),
                    "sources" => "sources".to_string(),
                    "levels" => "levels".to_string(),
                    _ => (*segment).to_string(),
                }
            }
            "v1" if segment.eq_ignore_ascii_case("swagger.json") => "swagger.json".to_string(),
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

async fn nosniff_middleware(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    resp.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    resp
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
        let (require, users) = {
            let s = state.settings.read().await;
            (s.server.web_authentication_required, s.server.users.clone())
        };
        if require {
            let header_val = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
            if basic_auth_user(header_val, &users).is_none() {
                return unauthorized_response();
            }
        }
        return gpui_index_response(&state).await;
    }
    (StatusCode::NOT_FOUND, "Not Found").into_response()
}

fn basic_auth_user(header_val: &str, users: &[smtp4dev_core::model::UserOptions]) -> Option<String> {
    let (scheme, b64) = header_val.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let decoded = String::from_utf8_lossy(&decoded);
    let (user, pass) = decoded.split_once(':')?;
    users
        .iter()
        .find(|u| u.username.eq_ignore_ascii_case(user) && u.password == pass)
        .map(|u| u.username.clone())
}

async fn auth_middleware(State(state): State<Arc<AppState>>, mut req: Request, next: Next) -> Response {
    let require = { state.settings.read().await.server.web_authentication_required };
    if !require {
        req.extensions_mut().insert(AuthUser(None));
        return next.run(req).await;
    }
    let header_val = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    let users = { state.settings.read().await.server.users.clone() };
    if let Some(username) = basic_auth_user(header_val, &users) {
        req.extensions_mut().insert(AuthUser(Some(username)));
        return next.run(req).await;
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
            let mut html = String::from_utf8_lossy(&file.bytes).into_owned();
            // The bundled Swagger UI index uses paths relative to /api/, while
            // its embedded assets are served under /api/swagger-ui/ so they do
            // not collide with REST API routes.
            html = html.replace("./", "./swagger-ui/");
            html = html.replace("href=\"index.css\"", "href=\"./swagger-ui/index.css\"");
            let mut resp = Response::new(Body::from(html));
            resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            resp
        }
        Ok(None) => (StatusCode::NOT_FOUND, "Not Found").into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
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
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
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
    use super::normalize_request_path;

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
