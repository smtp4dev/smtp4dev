//! Axum REST API handlers matching smtp4dev's routes, DTOs, statuses and ETag behaviour.
use crate::access::Access;
use crate::server::{build_server_dto, apply_server_update};
use anyhow::{anyhow, Context, Result};
use axum::body::Body;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use md5::{Digest, Md5};
use serde_json::{json, Map, Value};
use smtp4dev_core::analysis::{self, analysis_delay};
use smtp4dev_core::config;
use smtp4dev_core::db::{MessageQuery, NewMessage};
use smtp4dev_core::mime;
use smtp4dev_core::model::*;
use smtp4dev_core::relay::{self, OutgoingAttachment, OutgoingMessage};
use smtp4dev_core::runtime::AppState;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use uuid::Uuid;
use utoipa::{Modify, OpenApi, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(Clone, Debug)]
pub struct AuthUser(pub Option<String>);

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub problem_type: Option<String>,
    pub title: Option<String>,
    pub status: Option<i32>,
    pub detail: Option<String>,
    pub trace_id: Option<String>,
    pub errors: Option<BTreeMap<String, Vec<String>>>,
}

#[derive(Debug, Clone, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageSendForm {
    /// HTML message body.
    pub body_html: String,
    /// Multipart file parts named attachments.
    pub attachments: Vec<String>,
}

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "basicAuth",
                utoipa::openapi::security::SecurityScheme::Http(
                    utoipa::openapi::security::HttpBuilder::new()
                        .scheme(utoipa::openapi::security::HttpAuthScheme::Basic)
                        .build(),
                ),
            );
        }
    }
}

/// Fully generated OpenAPI document (utoipa code-first specification).
#[derive(OpenApi)]
#[openapi(
    info(
        title = "smtp4dev",
        version = "v1",
        description = "REST API for the smtp4dev mail capture, inspection, session and relay server. HTTP Basic authentication is required on API operations when WebAuthenticationRequired is enabled."
    ),
    components(schemas(
        Header,
        MessageWarning,
        SessionWarning,
        AttachmentSummary,
        MessageEntitySummary,
        SpamSymbol,
        AnalysisCategorySummary,
        AnalysisSummary,
        AnalysisFinding,
        SpamAnalysisCheck,
        HarperLint,
        GrammarAnalysisCheck,
        HtmlCompatibilityWarning,
        HtmlCompatibilityAnalysisCheck,
        HtmlValidationAnalysisCheck,
        MimeAnalysisCheck,
        MessageAnalysisChecks,
        MessageAnalysisResults,
        MessageAnalysisDetails,
        MessageSummary,
        Message,
        Session,
        SessionSummary,
        MailboxFolderDto,
        MailboxDto,
        UserOptions,
        HeaderFilterOptions,
        SourceFilterOptions,
        MailboxOptions,
        ServerDto,
        ServerLogEntryDto,
        ClientSettingsDto,
        VersionInfoDto,
        MessageRelayOptions,
        HarperScanResult,
        ProblemDetails,
        MessageSendForm
    )),
    modifiers(&SecurityAddon)
)]
pub struct ApiDoc;

/// Builds the OpenAPI-aware Axum router for all API operations.
pub fn api_openapi_router() -> OpenApiRouter<Arc<AppState>> {
    let mut router = OpenApiRouter::<Arc<AppState>>::from(axum::Router::new().without_v07_checks());
    *router.get_openapi_mut() = ApiDoc::openapi();
    router
        .routes(routes!(messages_list, messages_import))
        .routes(routes!(messages_new))
        .routes(routes!(messages_delete_all))
        .routes(routes!(messages_folders))
        .routes(routes!(message_send))
        .routes(routes!(messages_mark_all_read))
        .routes(routes!(message_detail, message_delete))
        .routes(routes!(message_reply))
        .routes(routes!(message_raw))
        .routes(routes!(message_source))
        .routes(routes!(message_plaintext))
        .routes(routes!(message_html))
        .routes(routes!(message_download))
        .routes(routes!(message_relay))
        .routes(routes!(message_mark_read))
        .routes(routes!(message_analysis_get, message_analysis_post))
        .routes(routes!(message_grammar))
        .routes(routes!(message_html_compat))
        .routes(routes!(message_html_validation))
        .routes(routes!(message_part_content))
        .routes(routes!(message_part_source))
        .routes(routes!(message_part_raw))
        .routes(routes!(sessions_list))
        .routes(routes!(sessions_delete_all))
        .routes(routes!(session_detail, session_delete))
        .routes(routes!(session_log))
        .routes(routes!(mailboxes_list))
        .routes(routes!(server_get, server_post))
        .routes(routes!(serverlog_text, serverlog_clear))
        .routes(routes!(serverlog_entries))
        .routes(routes!(serverlog_sources))
        .routes(routes!(serverlog_levels))
        .routes(routes!(version_get))
        .routes(routes!(client_settings_get))
}

static OPENAPI_DOCUMENT: OnceLock<utoipa::openapi::OpenApi> = OnceLock::new();
static OPENAPI_NORMALIZED: OnceLock<Value> = OnceLock::new();
static OPENAPI_RESPONSE_CACHE: OnceLock<parking_lot::Mutex<HashMap<String, Arc<Vec<u8>>>>> = OnceLock::new();

pub fn set_openapi_document(document: utoipa::openapi::OpenApi) {
    let _ = OPENAPI_DOCUMENT.set(document);
}

pub fn openapi_document() -> utoipa::openapi::OpenApi {
    OPENAPI_DOCUMENT
        .get()
        .cloned()
        .unwrap_or_else(|| api_openapi_router().into_openapi())
}

fn normalized_openapi_value() -> &'static Value {
    OPENAPI_NORMALIZED.get_or_init(|| {
        let doc = openapi_document();
        let mut value = serde_json::to_value(&doc).unwrap_or(Value::Null);
        openapi_30_compat(&mut value);
        apply_reference_schema_names(&mut value);
        value
    })
}

/// Max request body accepted for the multipart/text send/reply and EML import endpoints.
const MAX_SEND_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_EML_BODY_BYTES: usize = 50 * 1024 * 1024;
const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;
const MAX_ATTACHMENT_COUNT: usize = 100;
const MAX_FORM_FIELD_BYTES: usize = 2 * 1024 * 1024;

/// Sanitizes internal failures so SQLite/schema details never reach clients;
/// the full error is logged for operators.
pub(crate) fn internal_error(err: &dyn std::fmt::Display) -> Response {
    tracing::error!(error = %err, "smtp4dev API internal error");
    status_text(StatusCode::INTERNAL_SERVER_ERROR, "An error occurred while processing your request.")
}

// ---------------------------------------------------------------------------
// Response helpers
// ---------------------------------------------------------------------------

pub fn json_resp<T: serde::Serialize>(value: &T) -> Response {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    let mut resp = Response::new(Body::from(body));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    resp
}

pub fn json_value_resp(value: Value) -> Response { json_resp(&value) }

pub fn plain_resp(status: StatusCode, text: impl Into<String>) -> Response {
    let mut resp = Response::new(Body::from(text.into()));
    *resp.status_mut() = status;
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    resp
}

pub fn empty(status: StatusCode) -> Response {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = status;
    resp
}

pub fn text_ok(text: impl Into<String>) -> Response { plain_resp(StatusCode::OK, text) }

pub fn not_found_msg(msg: impl Into<String>) -> Response {
    // ASP.NET's NotFound(string) in these controllers has no Content-Type header.
    let mut resp = Response::new(Body::from(msg.into()));
    *resp.status_mut() = StatusCode::NOT_FOUND;
    resp
}

fn plain_not_found_msg(msg: impl Into<String>) -> Response { plain_resp(StatusCode::NOT_FOUND, msg) }

fn uuid_validation_problem(value: &str) -> Response {
    let trace = format!("00-{}-{}-00", Uuid::new_v4().simple(), &Uuid::new_v4().simple().to_string()[..16]);
    let body = json!({
        "type": "https://tools.ietf.org/html/rfc9110#section-15.5.1",
        "title": "One or more validation errors occurred.",
        "status": 400,
        "errors": { "id": [format!("The value '{value}' is not valid.")] },
        "traceId": trace,
    });
    let mut resp = Response::new(Body::from(serde_json::to_vec(&body).unwrap_or_default()));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json; charset=utf-8"));
    *resp.status_mut() = StatusCode::BAD_REQUEST;
    resp
}

pub fn status_text(status: StatusCode, msg: impl Into<String>) -> Response { plain_resp(status, msg) }

pub(crate) fn uuid_validation_problem_response(value: &str) -> Response { uuid_validation_problem(value) }

fn problem_not_found() -> Response {
    let trace = format!("00-{}-{}-00", Uuid::new_v4().simple(), &Uuid::new_v4().simple().to_string()[..16]);
    let body = json!({
        "type": "https://tools.ietf.org/html/rfc9110#section-15.5.5",
        "title": "Not Found",
        "status": 404,
        "traceId": trace,
    });
    let mut resp = Response::new(Body::from(serde_json::to_vec(&body).unwrap_or_default()));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json; charset=utf-8"));
    *resp.status_mut() = StatusCode::NOT_FOUND;
    resp
}

fn etag_for(key: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();
    base64::engine::general_purpose::STANDARD.encode(digest)
}

fn maybe_not_modified(headers: &HeaderMap, etag: &str, resp: Response) -> Response {
    let mut resp = resp;
    if let Ok(v) = HeaderValue::from_str(etag) { resp.headers_mut().insert(header::ETAG, v); }
    if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if inm == etag {
            let mut out = empty(StatusCode::NOT_MODIFIED);
            if let Ok(v) = HeaderValue::from_str(etag) { out.headers_mut().insert(header::ETAG, v); }
            return out;
        }
    }
    resp
}

fn qget<'a>(q: &'a HashMap<String, String>, key: &str, default: &'a str) -> &'a str {
    q.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str()).unwrap_or(default)
}
fn qopt<'a>(q: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}
fn qbool(q: &HashMap<String, String>, key: &str, default: bool) -> bool {
    match qopt(q, key) {
        Some(v) => matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
        None => default,
    }
}
fn qi32(q: &HashMap<String, String>, key: &str, default: i32) -> i32 {
    qopt(q, key).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

fn parse_uuid(s: &str) -> std::result::Result<Uuid, Response> {
    Uuid::parse_str(s.trim()).map_err(|_| uuid_validation_problem(s))
}

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/Messages",
    tag = "Messages",
    operation_id = "Messages_GetSummaries",
    params(
        ("mailboxName" = Option<String>, Query, description = "Mailbox name (default: Default)"),
        ("folderName" = Option<String>, Query, description = "Folder name (default: INBOX)"),
        ("searchTerms" = Option<String>, Query, description = "Search terms"),
        ("sortColumn" = Option<String>, Query, description = "Sort column: receivedDate (default), subject, from, to, attachmentCount, isUnread, deliveredTo"),
        ("sortIsDescending" = Option<bool>, Query, description = "Sort descending (default: true)"),
        ("page" = Option<i32>, Query, description = "1-based page number (default: 1)"),
        ("pageSize" = Option<i32>, Query, description = "Page size (default: 5)"),
    ),
    responses(
        (status = 200, description = "Paged message summaries", body = PagedResult<MessageSummary>, content_type = "application/json", headers(("ETag" = String, description = "Entity tag for conditional requests"))),
        (status = 400, description = "Invalid sortColumn", body = String, content_type = "text/plain"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn messages_list(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let sort_col = qget(&q, "sortColumn", "receivedDate").to_string();
    let known = ["receivedDate", "subject", "from", "to", "attachmentCount", "isUnread", "deliveredTo"];
    if !known.iter().any(|k| k.eq_ignore_ascii_case(&sort_col)) {
        return status_text(
            StatusCode::BAD_REQUEST,
            format!("Invalid sortColumn '{sort_col}'. Expected one of: receivedDate, subject, from, to, attachmentCount, isUnread, deliveredTo."),
        );
    }
    let query = MessageQuery {
        mailbox_name: qget(&q, "mailboxName", "Default").to_string(),
        folder_name: qget(&q, "folderName", "INBOX").to_string(),
        search_terms: qopt(&q, "searchTerms").map(String::from),
        sort_column: sort_col,
        sort_descending: qbool(&q, "sortIsDescending", true),
        page: qi32(&q, "page", 1),
        page_size: qi32(&q, "pageSize", 5),
    };
    let page = query.page.max(1);
    let page_size = query.page_size.clamp(1, smtp4dev_core::db::MAX_PAGE_SIZE);
    match state.db.run(move |db| db.query_messages(&query)).await {
        Ok((rows, count)) => {
            let results: Vec<MessageSummary> = rows.iter().map(mime::build_summary_dto).collect();
            json_resp(&PagedResult::new(results, page, page_size, count))
        }
        Err(e) => internal_error(&e),
    }
}

fn summary_cache_key(s: &MessageSummary, raw_summary: Option<&str>, parsed: bool, status: &str, warning_count: i32, has_warnings: bool) -> String {
    let b = |v: bool| if v { "True" } else { "False" };
    let num = |v: Option<f64>| v.map(|x| x.to_string()).unwrap_or_default();
    let analysis_key = if parsed { raw_summary.unwrap_or("").to_string() } else { format!("{status}:{warning_count}") };
    let rules = s.spam_rules.join(",");
    let symbols = s.spam_symbols.iter().map(|x| format!("{}:{}", x.name, x.score)).collect::<Vec<_>>().join(",");
    let thresholds = s.spam_thresholds.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(",");
    format!(
        "{}{}{}{}{}{}{}{}{}{}{}{}{}{}v9",
        s.id,
        b(s.is_unread),
        b(s.is_relayed),
        b(has_warnings),
        warning_count,
        num(s.spam_score),
        num(s.spam_threshold),
        s.is_spam.map(|x| if x { "True" } else { "False" }).unwrap_or(""),
        s.spam_action.clone().unwrap_or_default(),
        rules,
        symbols,
        thresholds,
        analysis_key,
        ""
    )
}

#[utoipa::path(
    get,
    path = "/api/Messages/new",
    tag = "Messages",
    operation_id = "Messages_GetNewSummaries",
    params(
        ("mailboxName" = Option<String>, Query, description = "Mailbox name (default: Default)"),
        ("lastSeenMessageId" = Option<String>, Query, description = "Last seen message UUID"),
        ("pageSize" = Option<i32>, Query, description = "Maximum number of messages (default: 50)"),
    ),
    responses(
        (status = 200, description = "Message summaries newer than lastSeenMessageId", body = Vec<MessageSummary>, content_type = "application/json", headers(("ETag" = String, description = "Entity tag for conditional requests"))),
        (status = 304, description = "Not modified"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn messages_new(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    let last_seen = match qopt(&q, "lastSeenMessageId") {
        Some(s) if !s.trim().is_empty() => match parse_uuid(s) { Ok(id) => Some(id), Err(r) => return r },
        _ => None,
    };
    let mailbox = qget(&q, "mailboxName", "Default").to_string();
    let page_size = qi32(&q, "pageSize", 50).clamp(0, smtp4dev_core::db::MAX_PAGE_SIZE);
    let mailbox_for_db = mailbox.clone();
    let taken = match state.db.run(move |db| db.new_messages(&mailbox_for_db, last_seen, page_size)).await {
        Ok(r) => r,
        Err(e) => return internal_error(&e),
    };
    let mut keys = Vec::new();
    let mut summaries = Vec::new();
    for dbm in &taken {
        let s = mime::build_summary_dto(dbm);
        let raw_summary = dbm.analysis_summary_json.as_deref();
        let parsed = analysis::parse_summary_json(raw_summary).is_some();
        let has_dup = dbm.mime_metadata.as_deref().and_then(|x| serde_json::from_str::<mime::MimeMetadata>(x).ok()).and_then(|m| m.has_duplicated_content_ids).unwrap_or(false);
        let has_warnings = dbm.has_bare_line_feed || has_dup;
        keys.push(summary_cache_key(&s, raw_summary, parsed, &s.analysis_status, s.warning_count, has_warnings));
        summaries.push(s);
    }
    let key = if keys.is_empty() { "empty".to_string() } else { keys.join(",") };
    maybe_not_modified(&headers, &etag_for(&key), json_resp(&summaries))
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}",
    tag = "Messages",
    operation_id = "Messages_GetMessage",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Message detail", body = Message, content_type = "application/json", headers(("ETag" = String, description = "Entity tag for conditional requests"))),
        (status = 304, description = "Not modified"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_detail(State(state): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let dto = mime::build_message_dto(&dbm);
    let key = format!("{}{}{}v7", id, dto.analysis_status, dto.warning_count);
    maybe_not_modified(&headers, &etag_for(&key), json_resp(&dto))
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/raw",
    tag = "Messages",
    operation_id = "Messages_GetMessageSourceRaw",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Raw RFC 822 message text", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_raw(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let charset = mime::root_charset(&dbm.data);
    cache_no_store(text_ok(mime::raw_message_text(&dbm.data, charset.as_deref(), dbm.session_encoding.as_deref())))
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/source",
    tag = "Messages",
    operation_id = "Messages_GetMessageSource",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Decoded message source body", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_source(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    if dbm.mime_parse_error.is_some() { return cache_no_store(text_ok("")); }
    cache_no_store(text_ok(mime::get_source_body(&dbm.data)))
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/plaintext",
    tag = "Messages",
    operation_id = "Messages_GetMessagePlainText",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Plain text body", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message or plain text body not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_plaintext(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return cache_no_store(not_found_msg(format!("Message with id {id} was not found."))); };
    if dbm.mime_parse_error.is_some() {
        return cache_no_store(text_ok(mime::body_text_from_raw(&dbm.data, dbm.session_encoding.as_deref())));
    }
    match mime::get_plain_text_body(&dbm.data) {
        Some(t) => cache_no_store(text_ok(t)),
        None => cache_no_store(plain_not_found_msg("MIME message does not have a plain text body")),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/html",
    tag = "Messages",
    operation_id = "Messages_GetMessageHtml",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "HTML body with CID URLs rewritten", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message or HTML body not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_html(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return cache_no_store(not_found_msg(format!("Message with id {id} was not found."))); };
    if dbm.mime_parse_error.is_some() { return cache_no_store(plain_not_found_msg("Message does not have a HTML body")); }
    match mime::get_html_body(&dbm.data) {
        Some(html) => cache_no_store(text_ok(mime::rewrite_cid_urls(&html, id, &dbm.data))),
        None => cache_no_store(plain_not_found_msg("Message does not have a HTML body")),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/download",
    tag = "Messages",
    operation_id = "Messages_DownloadMessage",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Raw EML download", body = Vec<u8>, content_type = "message/rfc822", headers(("Content-Disposition" = String, description = "Attachment filename"))),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_download(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let mut resp = Response::new(Body::from(dbm.data));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("message/rfc822"));
    if let Ok(v) = HeaderValue::from_str(&content_disposition_attachment(&format!("{id}.eml"))) { resp.headers_mut().insert(header::CONTENT_DISPOSITION, v); }
    cache_no_store(resp)
}

fn cache_no_store(mut resp: Response) -> Response {
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store,no-cache"));
    resp.headers_mut().insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    resp
}

fn is_http_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~')
}

fn content_disposition_attachment(filename: &str) -> String {
    let mut encoded = String::new();
    for b in filename.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'.' | b'_' | b'~') {
            encoded.push(*b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    let ascii_valid = filename.is_ascii() && !filename.bytes().any(|b| b < 0x20 || b == 0x7f);
    if !ascii_valid {
        return format!("attachment; filename*=UTF-8''{encoded}");
    }
    let value = if !filename.is_empty() && filename.bytes().all(is_http_token_char) {
        filename.to_string()
    } else {
        format!("\"{}\"", filename.replace('\\', "\\\\").replace('"', "\\\""))
    };
    format!("attachment; filename={value}; filename*=UTF-8''{encoded}")
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/part/{partid}/content",
    tag = "Messages",
    operation_id = "Messages_GetPartContent",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
        ("partid" = String, Path, description = "MIME part id"),
        ("download" = Option<bool>, Query, description = "Force Content-Disposition attachment (default: false)"),
    ),
    responses(
        (status = 200, description = "Part content (media type depends on the MIME part)", body = Vec<u8>, content_type = "application/octet-stream", headers(("Content-Disposition" = String, description = "Attachment filename"))),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 404, description = "Part not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_part_content(State(state): State<Arc<AppState>>, Path((id, part_id)): Path<(String, String)>, Query(q): Query<HashMap<String, String>>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let part = match mime::get_part(&dbm.data, &part_id, dbm.session_encoding.as_deref()) {
        Ok(p) => p,
        Err(_) => return not_found_msg(format!("Part with id '{part_id}' in message {id} is not found")),
    };
    let download = qbool(&q, "download", false);
    let mime_type = if part.mime_type.is_empty() { "application/text".to_string() } else { part.mime_type.clone() };
    let mut resp = Response::new(Body::from(part.bytes));
    if let Ok(v) = HeaderValue::from_str(&mime_type) { resp.headers_mut().insert(header::CONTENT_TYPE, v); }
    let attachment = download || !mime::is_inline_safe_mime(&mime_type);
    if attachment {
        let extension = mime::mime_extension(&mime_type);
        let filename = if !part.is_leaf {
            format!("part{extension}")
        } else {
            part.file_name.clone().filter(|s| !s.trim().is_empty())
                .or_else(|| part.content_id.clone().filter(|s| !s.trim().is_empty()).map(|cid| format!("{cid}{extension}")))
                .unwrap_or_else(|| format!("part{extension}"))
        };
        if let Ok(v) = HeaderValue::from_str(&content_disposition_attachment(&filename)) { resp.headers_mut().insert(header::CONTENT_DISPOSITION, v); }
    }
    cache_no_store(resp)
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/part/{partid}/source",
    tag = "Messages",
    operation_id = "Messages_GetPartSource",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
        ("partid" = String, Path, description = "MIME part id"),
    ),
    responses(
        (status = 200, description = "Decoded part source", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 404, description = "Part not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_part_source(State(state): State<Arc<AppState>>, Path((id, part_id)): Path<(String, String)>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    match mime::get_part(&dbm.data, &part_id, dbm.session_encoding.as_deref()) {
        Ok(p) => cache_no_store(text_ok(p.decoded_text)),
        Err(_) => not_found_msg(format!("Part with id '{part_id}' in message {id} is not found")),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/part/{partid}/raw",
    tag = "Messages",
    operation_id = "Messages_GetPartSourceRaw",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
        ("partid" = String, Path, description = "MIME part id"),
    ),
    responses(
        (status = 200, description = "Encoded raw part source", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 404, description = "Part not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_part_raw(State(state): State<Arc<AppState>>, Path((id, part_id)): Path<(String, String)>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    match mime::get_part(&dbm.data, &part_id, dbm.session_encoding.as_deref()) {
        Ok(p) => cache_no_store(text_ok(p.raw_text)),
        Err(_) => not_found_msg(format!("Part with id '{part_id}' in message {id} is not found")),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/grammar",
    tag = "Messages",
    operation_id = "Messages_GetMessageGrammar",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
        ("engine" = Option<String>, Query, description = "Grammar checker override: LanguageTool, Harper, or Off (default: server setting)"),
        ("language" = Option<String>, Query, description = "Language code override (Harper: en, en-GB, en-AU, en-CA, en-IN; LanguageTool: ast, be, br, ca, da, de, de-DE-x-simple-language, el, en, eo, es, fa, fr, gl, is, it, ja, km, lt, ml, nl, pl, pt, ro, ru, sk, sl, sr, sv, ta, tl, uk, zh)"),
    ),
    responses(
        (status = 200, description = "Grammar check result", body = HarperScanResult, content_type = "application/json"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_grammar(State(state): State<Arc<AppState>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let opts = state.server_options().await;
    let engine = qget(&q, "engine", &opts.grammar_checker).to_string();
    let language = qget(&q, "language", &opts.grammar_language).to_string();
    if analysis::is_grammar_off(&engine) {
        return cache_no_store(json_resp(&HarperScanResult {
            status: "disabled".into(),
            error: Some("Grammar checking is disabled.".into()),
            lints: Vec::new(),
            count: 0,
        }));
    }
    let lt_engine = analysis::is_languagetool_engine(&engine);
    let available = if lt_engine {
        state.languagetool.as_ref().map(|s| s.is_available && s.supports_language(&language)).unwrap_or(false)
    } else {
        state.harper.as_ref().map(|h| h.is_available).unwrap_or(false)
    };
    if !available {
        let message = if lt_engine {
            format!("The LanguageTool grammar checker is not available for language '{language}'.")
        } else {
            "The Harper grammar checker is not available.".into()
        };
        return cache_no_store(json_resp(&HarperScanResult { status: "unavailable".into(), error: Some(message), lints: Vec::new(), count: 0 }));
    }
    // Extract text: reuse message body text extraction (plain + HTML inner text).
    let text = grammar_text(&dbm);
    let result = match analysis::check_grammar_text(&engine, &language, &text, state.harper.as_ref(), state.languagetool.as_ref()).await {
        Ok(r) => r,
        Err(e) => HarperScanResult { status: "failed".into(), error: Some(e.to_string()), lints: Vec::new(), count: 0 },
    };
    cache_no_store(json_resp(&result))
}

fn grammar_text(dbm: &smtp4dev_core::db::MessageDb) -> String {
    if let Ok(parsed) = mailparse::parse_mail(&dbm.data) {
        return mime::extract_body_text(&parsed);
    }
    dbm.body_text.clone().unwrap_or_default()
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/html-compatibility",
    tag = "Messages",
    operation_id = "Messages_GetMessageHtmlCompatibility",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "HTML compatibility warnings", body = Vec<HtmlCompatibilityWarning>, content_type = "application/json"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_html_compat(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let opts = state.server_options().await;
    let html = if dbm.mime_parse_error.is_none() { mime::get_html_body(&dbm.data) } else { None };
    if html.as_deref().unwrap_or("").is_empty() || opts.disable_html_compatibility_check {
        return cache_no_store(json_resp(&Vec::<HtmlCompatibilityWarning>::new()));
    }
    match state.html_checks.check_compatibility(html.as_deref().unwrap_or("")).await {
        Ok(w) => cache_no_store(json_resp(&w)),
        Err(e) => cache_no_store(internal_error(&e)),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/html-validation",
    tag = "Messages",
    operation_id = "Messages_GetMessageHtmlValidation",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "HTML validation messages", body = Value, content_type = "application/json"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_html_validation(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let opts = state.server_options().await;
    let html = if dbm.mime_parse_error.is_none() { mime::get_html_body(&dbm.data) } else { None };
    if html.as_deref().unwrap_or("").is_empty() || opts.disable_html_validation {
        return cache_no_store(json_value_resp(Value::Array(Vec::new())));
    }
    let config = opts.html_validate_config.clone().unwrap_or_else(|| "{}".into());
    match state.html_checks.validate_html(html.as_deref().unwrap_or(""), &config).await {
        Ok(v) => cache_no_store(json_value_resp(v)),
        Err(e) => cache_no_store(internal_error(&e)),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/{id}/analysis",
    tag = "Messages",
    operation_id = "Messages_GetMessageAnalysis",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Unified analysis details", body = MessageAnalysisDetails, content_type = "application/json"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_analysis_get(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(mut dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let mut status = dbm.analysis_status.clone().unwrap_or_else(|| "notAnalyzed".into());
    if status.trim().is_empty() || status == "notAnalyzed" || status == "pending" {
        state.analysis_queue.enqueue(id, false);
        status = "pending".into();
        dbm.analysis_status = Some("pending".into());
    }
    cache_no_store(json_resp(&analysis::build_analysis_details(&dbm, Some(&status))))
}

#[utoipa::path(
    post,
    path = "/api/Messages/{id}/analysis",
    tag = "Messages",
    operation_id = "Messages_QueueMessageAnalysis",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 202, description = "Analysis queued", body = MessageAnalysisDetails, content_type = "application/json"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 503, description = "Analysis queue unavailable", body = String, content_type = "text/plain"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_analysis_post(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(mut dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let previous = (dbm.analysis_status.clone(), dbm.analysis_summary_json.clone(), dbm.analysis_results_json.clone(), dbm.analysis_warning_count);
    let _ = state.db.run(move |db| db.set_analysis(id, "pending", 0, "", "")).await;
    let queued = state.analysis_queue.enqueue(id, true);
    if !queued {
        let prev_status = previous.0.unwrap_or_else(|| "notAnalyzed".into());
        let prev_warnings = previous.3;
        let prev_summary = previous.1.unwrap_or_default();
        let prev_results = previous.2.unwrap_or_default();
        let _ = state.db.run(move |db| db.set_analysis(id, &prev_status, prev_warnings, &prev_summary, &prev_results)).await;
        return cache_no_store(status_text(StatusCode::SERVICE_UNAVAILABLE, "The background analysis queue is unavailable."));
    }
    dbm.analysis_status = Some("pending".into());
    dbm.analysis_summary_json = None;
    dbm.analysis_results_json = None;
    dbm.analysis_warning_count = 0;
    let mut resp = cache_no_store(json_resp(&analysis::build_analysis_details(&dbm, Some("pending"))));
    *resp.status_mut() = StatusCode::ACCEPTED;
    resp
}

#[utoipa::path(
    post,
    path = "/api/Messages/{id}/relay",
    tag = "Messages",
    operation_id = "Messages_RelayMessage",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    request_body(content = MessageRelayOptions, description = "Optional recipient overrides; empty uses configured automatic relay recipients", content_type = "application/json"),
    responses(
        (status = 200, description = "Relay completed or relay not configured"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 500, description = "Relay failed or invalid recipients", body = ProblemDetails, content_type = "application/problem+json"),
    ),
)]
pub async fn message_relay(State(state): State<Arc<AppState>>, Path(id): Path<String>, body: Result<Json<MessageRelayOptions>, axum::extract::rejection::JsonRejection>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Json(options) = match body {
        Ok(v) => v,
        Err(e) => return status_text(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {}", e.body_text())),
    };
    let Some(dbm) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let relay_opts = state.relay_options().await;
    if !relay_opts.is_enabled() { return empty(StatusCode::OK); }
    let mut targets: Vec<String> = Vec::new();
    if !options.override_recipient_addresses.is_empty() {
        for a in &options.override_recipient_addresses {
            match relay::parse_outgoing_address(a) {
                Ok(addr) => targets.push(addr.address),
                Err(e) => return status_text(StatusCode::BAD_REQUEST, format!("Invalid override recipient address: {e}")),
            }
        }
    } else {
        let api_message = mime::build_message_dto(&dbm);
        let session_json = json!({"id": dbm.session_id, "clientAddress": null, "clientName": null, "errorType": null, "startDate": dbm.received_date, "error": null, "warnings": []});
        let sh = state.scripting_host().await;
        for r in dbm.to.as_deref().unwrap_or("").split(',') {
            let normalized = r.trim();
            if relay_opts.automatic_emails.iter().any(|a| a.eq_ignore_ascii_case(normalized)) {
                match relay::parse_outgoing_address(normalized) {
                    Ok(addr) => targets.push(addr.address),
                    Err(e) => return status_text(StatusCode::BAD_REQUEST, format!("Invalid automatic relay recipient: {e}")),
                }
            }
            let api_val = serde_json::to_value(&api_message).unwrap_or(Value::Null);
            for extra in sh.get_auto_relay_recipients_async(api_val, r, session_json.clone()).await {
                match relay::parse_outgoing_address(&extra) {
                    Ok(addr) => targets.push(addr.address),
                    Err(e) => return status_text(StatusCode::BAD_REQUEST, format!("Invalid automatic relay recipient: {e}")),
                }
            }
        }
    }
    targets.retain(|t| !t.is_empty());
    let mut distinct_targets: Vec<String> = Vec::new();
    for t in targets {
        if !distinct_targets.contains(&t) { distinct_targets.push(t); }
    }
    targets = distinct_targets;
    if targets.is_empty() { return empty(StatusCode::OK); }
    let (relayed, errors) = relay::relay_captured_message(&relay_opts, &dbm.data, &relay_opts.sender_address, &targets).await;
    if !errors.is_empty() {
        let detail = errors.iter().map(|(a, e)| format!("{a}: {e}")).collect::<Vec<_>>().join(". ");
        let mut resp = json_value_resp(json!({"type": "https://tools.ietf.org/html/rfc7231#section-6.6.1", "title": "Failed to relay to recipients", "status": 500, "detail": format!("Failed to relay to recipients: {detail}")}));
        *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json; charset=utf-8"));
        return resp;
    }
    let mut mailbox = None;
    for r in &relayed {
        let email = r.email.clone();
        let _ = state.db.run(move |db| db.add_relay(id, &email)).await;
        if mailbox.is_none() { mailbox = dbm.mailbox_name.clone(); }
    }
    if let Some(m) = mailbox { state.notify("messageschanged", vec![json!(m)]); }
    empty(StatusCode::OK)
}

#[utoipa::path(
    post,
    path = "/api/Messages/{id}/markRead",
    tag = "Messages",
    operation_id = "Messages_MarkMessageRead",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Message marked read"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_mark_read(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    match state.db.run(move |db| db.mark_read(id)).await {
        Ok(Some(mb)) => { state.notify("messageschanged", vec![json!(mb)]); empty(StatusCode::OK) }
        Ok(None) => empty(StatusCode::OK),
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    post,
    path = "/api/Messages/markAllRead",
    tag = "Messages",
    operation_id = "Messages_MarkAllRead",
    params(
        ("mailboxName" = Option<String>, Query, description = "Mailbox name (default: Default)"),
    ),
    responses(
        (status = 200, description = "All messages marked read"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn messages_mark_all_read(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mailbox = qget(&q, "mailboxName", "Default").to_string();
    let mailbox_for_db = mailbox.clone();
    match state.db.run(move |db| db.mark_all_read(&mailbox_for_db)).await {
        Ok(()) => { state.notify("messageschanged", vec![json!(mailbox)]); empty(StatusCode::OK) }
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    delete,
    path = "/api/Messages/{id}",
    tag = "Messages",
    operation_id = "Messages_Delete",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
    ),
    responses(
        (status = 200, description = "Message deleted"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_delete(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    match state.db.run(move |db| db.delete_message(id)).await {
        Ok(Some(mb)) => { state.notify("messageschanged", vec![json!(mb)]); empty(StatusCode::OK) }
        Ok(None) => empty(StatusCode::OK),
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    delete,
    path = "/api/Messages/*",
    tag = "Messages",
    operation_id = "Messages_DeleteAll",
    params(
        ("mailboxName" = Option<String>, Query, description = "Mailbox name (default: Default)"),
    ),
    responses(
        (status = 200, description = "All messages in mailbox deleted"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn messages_delete_all(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mailbox = qget(&q, "mailboxName", "Default").to_string();
    let mailbox_for_db = mailbox.clone();
    match state.db.run(move |db| db.delete_all_messages(&mailbox_for_db)).await {
        Ok(()) => { state.notify("messageschanged", vec![json!(mailbox)]); empty(StatusCode::OK) }
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    get,
    path = "/api/Messages/folders",
    tag = "Messages",
    operation_id = "Messages_GetFolders",
    params(
        ("mailboxName" = Option<String>, Query, description = "Mailbox name (default: Default)"),
    ),
    responses(
        (status = 200, description = "Folder names for the mailbox", body = Vec<String>, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn messages_folders(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mailbox = qget(&q, "mailboxName", "Default");
    let mut folders: Vec<String> = match state.db.run(|db| db.mailboxes()).await {
        Ok(list) => list.into_iter().find(|m| m.name.eq_ignore_ascii_case(mailbox)).map(|m| m.folders.into_iter().filter_map(|f| f.name).collect()).unwrap_or_default(),
        Err(e) => return internal_error(&e),
    };
    folders.sort_by_key(|f| if f == "INBOX" { 0 } else if f == "Sent" { 1 } else { 2 });
    json_resp(&folders)
}

#[utoipa::path(
    put,
    path = "/api/Messages",
    tag = "Messages",
    operation_id = "Messages_ImportMessage",
    params(
        ("mailboxName" = Option<String>, Query, description = "Target mailbox (default: Default). Created if it does not exist"),
        ("folderName" = Option<String>, Query, description = "Existing folder of the mailbox to import into (default: INBOX)"),
    ),
    request_body(content = String, description = "Raw RFC 822 EML message", content_type = "message/rfc822"),
    responses(
        (status = 200, description = "Imported message UUID", body = Uuid, content_type = "application/json"),
        (status = 400, description = "Invalid or empty EML", body = String, content_type = "text/plain"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "The folder does not exist in the mailbox", body = String, content_type = "text/plain"),
        (status = 415, description = "Content-Type must be message/rfc822"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn messages_import(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>, request: Request) -> Response {
    let ct = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let media = ct.split(';').next().unwrap_or("").trim();
    if !media.eq_ignore_ascii_case("message/rfc822") {
        return empty(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let body = match axum::body::to_bytes(request.into_body(), MAX_EML_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => return status_text(StatusCode::PAYLOAD_TOO_LARGE, format!("EML content exceeds maximum allowed size of {} MB", MAX_EML_BODY_BYTES / (1024 * 1024))),
    };
    if body.is_empty() { return status_text(StatusCode::BAD_REQUEST, "EML content is empty"); }
    let mailbox_name = qget(&q, "mailboxName", "Default").to_string();
    let folder_name = match qget(&q, "folderName", "") {
        "" => "INBOX",
        name if name.eq_ignore_ascii_case("INBOX") => "INBOX",
        name => name,
    };
    match import_eml(&state, &body, &mailbox_name, folder_name).await {
        Ok(Some(id)) => json_resp(&id),
        Ok(None) => status_text(StatusCode::NOT_FOUND, format!("Folder '{folder_name}' does not exist in mailbox '{mailbox_name}'")),
        Err(e) => status_text(StatusCode::BAD_REQUEST, format!("Failed to import EML: {e}")),
    }
}

/// Returns `None`, having stored nothing, if the mailbox has no such folder.
async fn import_eml(state: &Arc<AppState>, raw: &[u8], mailbox_name: &str, folder_name: &str) -> Result<Option<Uuid>> {
    let parsed = mailparse::parse_mail(raw).map_err(|e| anyhow!("{e}"))?;
    let mut recipients: Vec<String> = Vec::new();
    for key in ["To", "Cc", "Bcc"] {
        if let Some(h) = parsed.headers.iter().find(|h| h.get_key().eq_ignore_ascii_case(key)) {
            if let Ok(list) = mailparse::addrparse_header(h) {
                for a in list.iter() {
                    match a {
                        mailparse::MailAddr::Single(s) => recipients.push(s.addr.clone()),
                        mailparse::MailAddr::Group(g) => for s in &g.addrs { recipients.push(s.addr.clone()); },
                    }
                }
            }
        }
    }
    if recipients.is_empty() { recipients.push("imported@localhost".into()); }
    let from = parsed.headers.iter().find(|h| h.get_key().eq_ignore_ascii_case("From")).and_then(|h| mailparse::addrparse_header(h).ok()).map(|list| {
        for a in list.iter() {
            match a { mailparse::MailAddr::Single(s) => return s.addr.clone(), mailparse::MailAddr::Group(g) => if let Some(s) = g.addrs.first() { return s.addr.clone(); } }
        }
        "imported@localhost".to_string()
    }).unwrap_or_else(|| "imported@localhost".into());
    let mb_name = mailbox_name.to_string();
    let wanted = folder_name.to_string();
    let Some(folder) = state.db.run(move |db| db.import_folder(&mb_name, &wanted)).await? else { return Ok(None) };
    let mut msg = mime::convert_message(raw, Some(&from), &recipients, &recipients, false, true, false, chrono::Utc::now())?;
    msg.mailbox_id = folder.mailbox_id;
    msg.mailbox_folder_id = Some(folder.id);
    msg.is_unread = true;
    msg.analysis_status = Some("pending".into());
    let keep = state.server_options().await.number_of_messages_to_keep;
    let inserted = state.db.run(move |db| db.insert_message(msg, keep)).await?;
    state.notify("messageschanged", vec![json!(mailbox_name)]);
    state.notify("folderschanged", vec![json!(mailbox_name)]);
    state.analysis_queue.enqueue(inserted.id, false);
    Ok(Some(inserted.id))
}

struct SendInput {
    to: Vec<relay::OutgoingAddress>,
    cc: Vec<relay::OutgoingAddress>,
    bcc: Vec<relay::OutgoingAddress>,
    from: Option<relay::OutgoingAddress>,
    subject: String,
    deliver_to_all: bool,
    body_html: String,
    attachments: Vec<OutgoingAttachment>,
}

async fn parse_send_request(request: Request) -> std::result::Result<SendInput, (StatusCode, String)> {
    let (parts, body) = request.into_parts();
    let content_type = parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let media = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if media != "text/html" && media != "multipart/form-data" {
        return Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, String::new()));
    }
    let uri_query = parts.uri.query().unwrap_or("");
    let mut fields: HashMap<String, String> = HashMap::new();
    for pair in uri_query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dec = |s: &str| -> String {
            let b = s.replace('+', " ");
            let mut out = Vec::new();
            let bytes = b.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' && i + 2 < bytes.len() {
                    if let Ok(v) = u8::from_str_radix(&b[i + 1..i + 3], 16) { out.push(v); i += 3; continue; }
                }
                out.push(bytes[i]); i += 1;
            }
            String::from_utf8_lossy(&out).into_owned()
        };
        fields.insert(dec(k).to_ascii_lowercase(), dec(v));
    }
    let mut body_html = String::new();
    let mut attachments = Vec::new();
    if media == "text/html" {
        let bytes = axum::body::to_bytes(body, MAX_SEND_BODY_BYTES).await.map_err(|_| (StatusCode::PAYLOAD_TOO_LARGE, "Request body too large".to_string()))?;
        body_html = String::from_utf8_lossy(&bytes).into_owned();
    } else {
        let boundary = multer::parse_boundary(&content_type)
            .map_err(|_| (StatusCode::BAD_REQUEST, "Missing multipart boundary".to_string()))?;
        let stream = body.into_data_stream();
        let mut mp = multer::Multipart::new(stream, boundary);
        let mut consumed_total: usize = 0;
        loop {
            let mut field = match mp.next_field().await {
                Ok(Some(field)) => field,
                Ok(None) => break,
                Err(e) => return Err((StatusCode::BAD_REQUEST, e.to_string())),
            };
            let name = field.name().unwrap_or("").to_string();
            let file_name = field.file_name().map(String::from);
            let ctype = field.content_type().map(|m| m.to_string()).unwrap_or_else(|| "application/octet-stream".into());
            let is_attachment = name.eq_ignore_ascii_case("attachments") || file_name.is_some();
            if is_attachment && attachments.len() >= MAX_ATTACHMENT_COUNT {
                return Err((StatusCode::BAD_REQUEST, format!("Too many attachments (maximum {MAX_ATTACHMENT_COUNT})")));
            }
            let limit = if is_attachment { MAX_ATTACHMENT_BYTES } else { MAX_FORM_FIELD_BYTES };
            let mut data: Vec<u8> = Vec::new();
            loop {
                let chunk = field.chunk().await.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
                let Some(chunk) = chunk else { break };
                consumed_total = consumed_total.saturating_add(chunk.len());
                if consumed_total > MAX_SEND_BODY_BYTES {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "Request body too large".to_string()));
                }
                data.extend_from_slice(&chunk);
                if data.len() > limit {
                    return if is_attachment {
                        Err((StatusCode::INTERNAL_SERVER_ERROR, "Attachment exceeds maximum allowed size of 10 MB".into()))
                    } else {
                        Err((StatusCode::BAD_REQUEST, format!("Form field '{name}' exceeds maximum allowed size")))
                    };
                }
            }
            if name.eq_ignore_ascii_case("bodyHtml") {
                body_html = String::from_utf8_lossy(&data).into_owned();
            } else if is_attachment {
                let attachment_name = file_name.unwrap_or_else(|| name.clone());
                relay::validate_single_line(&attachment_name, "attachment filename").map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
                relay::validate_single_line(&ctype, "attachment content type").map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
                attachments.push(OutgoingAttachment { file_name: attachment_name, content_type: ctype, data });
            } else {
                fields.insert(name.to_ascii_lowercase(), String::from_utf8_lossy(&data).into_owned());
            }
        }
    }
    let getf = |k: &str| fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone()).unwrap_or_default();
    let deliver_to_all = matches!(getf("deliverToAll").to_ascii_lowercase().as_str(), "true" | "on" | "1");
    let parse_list = |raw: &str, what: &str| -> std::result::Result<Vec<relay::OutgoingAddress>, (StatusCode, String)> {
        relay::parse_outgoing_addresses(raw).map_err(|e| (StatusCode::BAD_REQUEST, format!("Invalid {what}: {e}")))
    };
    let to = parse_list(&getf("to"), "to addresses")?;
    let cc = parse_list(&getf("cc"), "cc addresses")?;
    let bcc = parse_list(&getf("bcc"), "bcc addresses")?;
    let from_raw = getf("from");
    let from = if from_raw.trim().is_empty() {
        None
    } else {
        Some(relay::parse_outgoing_address(&from_raw).map_err(|e| (StatusCode::BAD_REQUEST, format!("Invalid from address: {e}")))?)
    };
    let subject = getf("subject");
    relay::validate_single_line(&subject, "subject").map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(SendInput {
        to,
        cc,
        bcc,
        from,
        subject,
        deliver_to_all,
        body_html,
        attachments,
    })
}

async fn relay_outgoing(state: &Arc<AppState>, input: SendInput, extra_headers: Vec<(String, String)>, to_envelope_all: bool) -> std::result::Result<(), (StatusCode, String)> {
    let relay_opts = state.relay_options().await;
    if !relay_opts.is_enabled() { return Err((StatusCode::INTERNAL_SERVER_ERROR, "Relay SMTP server must be configued to send messages.".into())); }
    let from = match input.from.clone().or_else(|| input.to.first().cloned()) {
        Some(addr) => addr,
        None => return Err((StatusCode::INTERNAL_SERVER_ERROR, "No recipients specified".into())),
    };
    let out = OutgoingMessage {
        from: from.formatted.clone(),
        to: input.to.iter().map(|a| a.formatted.clone()).collect(),
        cc: input.cc.iter().map(|a| a.formatted.clone()).collect(),
        subject: input.subject.clone(),
        body_html: input.body_html.clone(),
        attachments: input.attachments.clone(),
        headers: extra_headers,
    };
    let eml = relay::build_outgoing_eml(&out, &state.server_options().await.host_name);
    let mut envelope: Vec<relay::OutgoingAddress> = input.to.clone();
    if to_envelope_all || input.deliver_to_all {
        envelope.extend(input.cc.clone());
        envelope.extend(input.bcc.clone());
    }
    // .NET `envelopeRecipients.Distinct()` preserves first-seen order.
    let mut distinct: Vec<relay::OutgoingAddress> = Vec::new();
    for rcpt in envelope {
        if !distinct.iter().any(|r| r.address == rcpt.address) { distinct.push(rcpt); }
    }
    if distinct.is_empty() { return Err((StatusCode::INTERNAL_SERVER_ERROR, "No recipients specified".into())); }
    let envelope_addresses: Vec<String> = distinct.into_iter().map(|r| r.address).collect();
    if let Err(e) = relay::relay_send_raw_multi(&relay_opts, &from.address, &envelope_addresses, &eml).await {
        tracing::error!(error = %e, "Relay send failed");
        return Err((StatusCode::INTERNAL_SERVER_ERROR, "An error occurred while sending the message.".into()));
    }
    Ok(())
}

fn send_request_error(status: StatusCode, msg: String) -> Response {
    if status == StatusCode::UNSUPPORTED_MEDIA_TYPE { empty(status) } else { status_text(status, msg) }
}

#[utoipa::path(
    post,
    path = "/api/Messages/send",
    tag = "Messages",
    operation_id = "Messages_Send",
    params(
        ("to" = Option<String>, Query, description = "Comma-separated To recipients"),
        ("cc" = Option<String>, Query, description = "Comma-separated Cc recipients"),
        ("bcc" = Option<String>, Query, description = "Comma-separated Bcc recipients"),
        ("from" = Option<String>, Query, description = "Sender address"),
        ("subject" = Option<String>, Query, description = "Subject"),
        ("deliverToAll" = Option<bool>, Query, description = "Deliver envelope copies to all recipients"),
    ),
    request_body(description = "HTML body or multipart bodyHtml + attachments", content(
        (String = "text/html"),
        (MessageSendForm = "multipart/form-data")
    )),
    responses(
        (status = 200, description = "Message relayed"),
        (status = 400, description = "Invalid recipient, subject or multipart data", body = String, content_type = "text/plain"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 415, description = "Unsupported Content-Type"),
        (status = 500, description = "Relay server not configured or send failed", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_send(State(state): State<Arc<AppState>>, request: Request) -> Response {
    let input = match parse_send_request(request).await { Ok(v) => v, Err((s, m)) => return send_request_error(s, m) };
    match relay_outgoing(&state, input, Vec::new(), false).await {
        Ok(()) => empty(StatusCode::OK),
        Err((s, m)) => status_text(s, m),
    }
}

#[utoipa::path(
    post,
    path = "/api/Messages/{id}/reply",
    tag = "Messages",
    operation_id = "Messages_Reply",
    params(
        ("id" = Uuid, Path, description = "Message UUID"),
        ("to" = Option<String>, Query, description = "Comma-separated To recipients"),
        ("cc" = Option<String>, Query, description = "Comma-separated Cc recipients"),
        ("bcc" = Option<String>, Query, description = "Comma-separated Bcc recipients"),
        ("from" = Option<String>, Query, description = "Sender address"),
        ("subject" = Option<String>, Query, description = "Subject"),
        ("deliverToAll" = Option<bool>, Query, description = "Deliver envelope copies to all recipients"),
    ),
    request_body(description = "HTML body or multipart bodyHtml + attachments", content(
        (String = "text/html"),
        (MessageSendForm = "multipart/form-data")
    )),
    responses(
        (status = 200, description = "Reply relayed"),
        (status = 400, description = "Invalid recipient, subject or multipart data", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Message not found", body = String, content_type = "text/plain"),
        (status = 415, description = "Unsupported Content-Type"),
        (status = 500, description = "Relay server not configured or send failed", body = String, content_type = "text/plain"),
    ),
)]
pub async fn message_reply(State(state): State<Arc<AppState>>, Path(id): Path<String>, request: Request) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(original) = (match state.db.run(move |db| db.message_by_id(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return not_found_msg(format!("Message with id {id} was not found.")); };
    let input = match parse_send_request(request).await { Ok(v) => v, Err((s, m)) => return send_request_error(s, m) };
    let mut extra = Vec::new();
    if let Ok(parsed) = mailparse::parse_mail(&original.data) {
        let msg_id = relay::sanitize_header_value(
            &parsed.headers.iter().find(|h| h.get_key().eq_ignore_ascii_case("Message-ID")).map(|h| h.get_value()).unwrap_or_default(),
        );
        let refs = relay::sanitize_header_value(
            &parsed.headers.iter().find(|h| h.get_key().eq_ignore_ascii_case("References")).map(|h| h.get_value()).unwrap_or_default(),
        );
        let combined = format!("{msg_id} {refs}").trim().to_string();
        if !combined.is_empty() { extra.push(("References".into(), combined)); }
        if !msg_id.trim().is_empty() { extra.push(("In-Reply-To".into(), msg_id.trim().to_string())); }
    }
    match relay_outgoing(&state, input, extra, false).await {
        Ok(()) => empty(StatusCode::OK),
        Err((s, m)) => status_text(s, m),
    }
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/Sessions",
    tag = "Sessions",
    operation_id = "Sessions_GetSummaries",
    params(
        ("page" = Option<i32>, Query, description = "1-based page number (default: 1)"),
        ("pageSize" = Option<i32>, Query, description = "Page size (default: 5)"),
        ("sortColumn" = Option<String>, Query, description = "Sort column: started, client, messages, size, ended, status"),
        ("sortIsDescending" = Option<bool>, Query, description = "Sort descending (default: true)"),
    ),
    responses(
        (status = 200, description = "Paged SMTP sessions", body = PagedResult<SessionSummary>, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn sessions_list(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let page = qi32(&q, "page", 1);
    let page_size = qi32(&q, "pageSize", 5);
    let sort_column = q.get("sortColumn").map(String::as_str);
    let sort_descending = qbool(&q, "sortIsDescending", true);
    let sort_column = sort_column.map(str::to_string);
    match state.db.run(move |db| db.sessions_sorted(page, page_size, sort_column.as_deref(), sort_descending)).await {
        Ok((rows, count)) => {
            let results: Vec<SessionSummary> = rows.into_iter().map(|s| SessionSummary {
                client_address: s.client_address,
                client_name: s.client_name,
                number_of_messages: s.number_of_messages,
                id: s.id,
                end_date: s.end_date,
                start_date: s.start_date,
                terminated_with_error: s.session_error.is_some(),
                size: s.log.as_deref().map(|l| l.chars().count() as i32).unwrap_or(0),
                has_warnings: s.has_bare_line_feed,
            }).collect();
            json_resp(&PagedResult::new(results, page.max(1), page_size.max(1), count))
        }
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    get,
    path = "/api/Sessions/{id}",
    tag = "Sessions",
    operation_id = "Sessions_GetSession",
    params(
        ("id" = Uuid, Path, description = "Session UUID"),
    ),
    responses(
        (status = 200, description = "Session detail", body = Session, content_type = "application/json"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Session not found", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn session_detail(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(s) = (match state.db.run(move |db| db.session(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return problem_not_found(); };
    let mut warnings = Vec::new();
    if s.has_bare_line_feed { warnings.push(SessionWarning { details: "Session contains bare line feeds (LF without CR). RFC 5321 requires CRLF line endings.".into() }); }
    json_resp(&Session {
        id: s.id,
        client_address: s.client_address,
        client_name: s.client_name,
        error_type: s.session_error_type.map(|v| smtp_error_type_name(v).to_string()),
        start_date: s.start_date,
        error: s.session_error,
        warnings,
    })
}

fn smtp_error_type_name(v: i32) -> &'static str {
    match v { 1 => "NetworkError", 2 => "UnexpectedException", 3 => "ServerShutdown", _ => "None" }
}

#[utoipa::path(
    get,
    path = "/api/Sessions/{id}/log",
    tag = "Sessions",
    operation_id = "Sessions_GetSessionLog",
    params(
        ("id" = Uuid, Path, description = "Session UUID"),
    ),
    responses(
        (status = 200, description = "Session transcript log", body = String, content_type = "text/plain"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 404, description = "Session not found", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn session_log(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    let Some(s) = (match state.db.run(move |db| db.session(id)).await { Ok(v) => v, Err(e) => return internal_error(&e) }) else { return problem_not_found(); };
    text_ok(s.log.unwrap_or_default())
}

#[utoipa::path(
    delete,
    path = "/api/Sessions/{id}",
    tag = "Sessions",
    operation_id = "Sessions_Delete",
    params(
        ("id" = Uuid, Path, description = "Session UUID"),
    ),
    responses(
        (status = 200, description = "Session deleted"),
        (status = 400, description = "Invalid UUID", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn session_delete(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let id = match parse_uuid(&id) { Ok(v) => v, Err(r) => return r };
    match state.db.run(move |db| db.delete_session(id)).await {
        Ok(()) => { state.notify("sessionschanged", vec![]); empty(StatusCode::OK) }
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    delete,
    path = "/api/Sessions/*",
    tag = "Sessions",
    operation_id = "Sessions_DeleteAll",
    responses(
        (status = 200, description = "Ended sessions deleted"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn sessions_delete_all(State(state): State<Arc<AppState>>) -> Response {
    match state.db.run(|db| db.delete_all_ended_sessions()).await {
        Ok(()) => { state.notify("sessionschanged", vec![]); empty(StatusCode::OK) }
        Err(e) => internal_error(&e),
    }
}

// ---------------------------------------------------------------------------
// Mailboxes, server, log, version, client settings
// ---------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/Mailboxes",
    tag = "Mailboxes",
    operation_id = "Mailboxes_GetAll",
    responses(
        (status = 200, description = "Configured mailboxes", body = Vec<MailboxDto>, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn mailboxes_list(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let access = Access::resolve(&state.settings.read().await.server, user.0.as_deref());
    match state.db.run(|db| db.mailboxes()).await {
        Ok(list) => {
            let dtos: Vec<MailboxDto> = list.into_iter().filter(|m| access.can_access_mailbox(&m.name)).map(|m| MailboxDto { id: m.id, name: Some(m.name), mailbox_folders: Vec::new() }).collect();
            json_resp(&dtos)
        }
        Err(e) => internal_error(&e),
    }
}

#[utoipa::path(
    get,
    path = "/api/Server",
    tag = "Server",
    operation_id = "Server_GetServer",
    responses(
        (status = 200, description = "Server settings and runtime status", body = ServerDto, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn server_get(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    json_resp(&build_server_dto(&state, user.0.as_deref()).await)
}

#[utoipa::path(
    post,
    path = "/api/Server",
    tag = "Server",
    operation_id = "Server_UpdateServer",
    request_body(content = ServerDto, description = "Updated server settings", content_type = "application/json"),
    responses(
        (status = 200, description = "Settings saved"),
        (status = 400, description = "Invalid settings", body = String, content_type = "text/plain"),
        (status = 401, description = "Settings locked or authentication required", body = String, content_type = "text/plain"),
        (status = 500, description = "Failed saving settings", body = String, content_type = "text/plain"),
    ),
)]
pub async fn server_post(State(state): State<Arc<AppState>>, body: Result<Json<ServerDto>, axum::extract::rejection::JsonRejection>) -> Response {
    let Json(update) = match body {
        Ok(v) => v,
        Err(e) => return status_text(StatusCode::BAD_REQUEST, format!("Invalid server settings: {}", e.body_text())),
    };
    match apply_server_update(&state, update).await {
        Ok(()) => empty(StatusCode::OK),
        Err((code, msg)) => status_text(StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), msg),
    }
}

#[utoipa::path(
    get,
    path = "/api/ServerLog",
    tag = "ServerLog",
    operation_id = "ServerLog_GetLogs",
    responses(
        (status = 200, description = "Formatted server log text", body = String, content_type = "text/plain"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn serverlog_text(State(state): State<Arc<AppState>>) -> Response { text_ok(state.log.text()) }

#[utoipa::path(
    get,
    path = "/api/ServerLog/entries",
    tag = "ServerLog",
    operation_id = "ServerLog_GetLogEntries",
    params(
        ("level" = Option<String>, Query, description = "Minimum/filter log level"),
        ("source" = Option<String>, Query, description = "Log source filter"),
        ("search" = Option<String>, Query, description = "Search text filter"),
    ),
    responses(
        (status = 200, description = "Filtered server log entries", body = Vec<ServerLogEntryDto>, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn serverlog_entries(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let entries = state.log.filtered(qopt(&q, "level"), qopt(&q, "source"), qopt(&q, "search"));
    json_resp(&entries)
}

#[utoipa::path(
    get,
    path = "/api/ServerLog/sources",
    tag = "ServerLog",
    operation_id = "ServerLog_GetLogSources",
    responses(
        (status = 200, description = "Known log sources", body = Vec<String>, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn serverlog_sources(State(state): State<Arc<AppState>>) -> Response { json_resp(&state.log.sources()) }

#[utoipa::path(
    get,
    path = "/api/ServerLog/levels",
    tag = "ServerLog",
    operation_id = "ServerLog_GetLogLevels",
    responses(
        (status = 200, description = "Known log levels", body = Vec<String>, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn serverlog_levels(State(state): State<Arc<AppState>>) -> Response { json_resp(&state.log.levels()) }

#[utoipa::path(
    delete,
    path = "/api/ServerLog",
    tag = "ServerLog",
    operation_id = "ServerLog_ClearLogs",
    responses(
        (status = 200, description = "Server log cleared"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn serverlog_clear(State(state): State<Arc<AppState>>) -> Response { state.log.clear(); empty(StatusCode::OK) }

#[utoipa::path(
    get,
    path = "/api/Version",
    tag = "Version",
    operation_id = "Version_Get",
    responses(
        (status = 200, description = "Server version information", body = VersionInfoDto, content_type = "application/json"),
    ),
)]
pub async fn version_get() -> Response {
    json_resp(&VersionInfoDto { version: config::ASSEMBLY_VERSION.into(), info_version: config::INFO_VERSION.into() })
}

#[utoipa::path(
    get,
    path = "/api/ClientSettings",
    tag = "ClientSettings",
    operation_id = "ClientSettings_Get",
    responses(
        (status = 200, description = "Client UI preferences", body = ClientSettingsDto, content_type = "application/json"),
        (status = 401, description = "Authentication required when WebAuthenticationRequired is enabled"),
        (status = 500, description = "Internal server error", body = String, content_type = "text/plain"),
    ),
)]
pub async fn client_settings_get(State(state): State<Arc<AppState>>) -> Response {
    let c = state.client_options().await;
    json_resp(&ClientSettingsDto { page_size: c.page_size, auto_view_new_messages: c.auto_view_new_messages, dark_mode: c.dark_mode })
}

pub async fn swagger_json(State(state): State<Arc<AppState>>) -> Response {
    let base = { state.settings.read().await.server.base_path.trim_end_matches('/').to_string() };
    let cache = OPENAPI_RESPONSE_CACHE.get_or_init(|| parking_lot::Mutex::new(HashMap::new()));
    let cached = cache.lock().get(&base).cloned();
    let body = if let Some(body) = cached {
        body
    } else {
        let mut value = normalized_openapi_value().clone();
        // Relative server URL works for HTTP, HTTPS and reverse proxies without
        // trusting the client Host header.
        let server_url = if base.is_empty() { "/".to_string() } else { base.clone() };
        if let Some(root) = value.as_object_mut() {
            root.insert("servers".into(), json!([{"url": server_url}]));
        }
        let bytes = Arc::new(serde_json::to_vec(&value).unwrap_or_default());
        cache.lock().insert(base, bytes.clone());
        bytes
    };
    let mut resp = Response::new(Body::from((*body).clone()));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    resp
}

/// Convert utoipa's 3.1 schema output (type arrays with "null") to the
/// OpenAPI 3.0.0 shape used by the 3.21.0 reference document.
fn openapi_30_compat(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Array(types)) = map.get("type").cloned() {
                let has_null = types.iter().any(|t| t.as_str() == Some("null"));
                let non_null: Vec<Value> = types.into_iter().filter(|t| t.as_str() != Some("null")).collect();
                if has_null && non_null.len() == 1 {
                    map.insert("type".into(), non_null.into_iter().next().unwrap_or(Value::Null));
                    map.insert("nullable".into(), Value::Bool(true));
                }
            }
            map.remove("propertyNames");
            for child in map.values_mut() {
                openapi_30_compat(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                openapi_30_compat(item);
            }
        }
        _ => {}
    }
    if let Some(obj) = value.as_object_mut() {
        if let Some(openapi) = obj.get_mut("openapi") {
            if openapi.as_str().is_some_and(|s| s.starts_with("3.1")) {
                *openapi = Value::String("3.0.0".into());
            }
        }
        if obj.get("info").is_some_and(Value::is_object) {
            if let Some(info) = obj.get_mut("info").and_then(Value::as_object_mut) {
                info.remove("license");
                info.remove("description");
                info.remove("contact");
            }
        }
    }
}

/// Rename generic/nested utoipa schemas to the names emitted by the 3.21.0
/// NSwag document so generated clients can reference the same component names.
fn apply_reference_schema_names(value: &mut Value) {
    const RENAMES: &[(&str, &str)] = &[
        ("PagedResult_MessageSummary", "PagedResultOfMessageSummary"),
        ("PagedResult_SessionSummary", "PagedResultOfSessionSummary"),
        ("Message", "Message2"),
        ("Session", "Session2"),
    ];
    let Some(root) = value.as_object_mut() else { return; };
    if let Some(schemas) = root
        .get_mut("components")
        .and_then(Value::as_object_mut)
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    {
        for (old, new) in RENAMES {
            if let Some(schema) = schemas.remove(*old) {
                schemas.insert((*new).to_string(), schema);
            }
        }
    }
    fn rewrite_refs(node: &mut Value) {
        match node {
            Value::Object(map) => {
                if let Some(Value::String(reference)) = map.get_mut("$ref") {
                    for (old, new) in RENAMES {
                        let suffix = format!("/{old}");
                        if let Some(prefix) = reference.strip_suffix(&suffix) {
                            *reference = format!("{prefix}/{new}");
                        }
                    }
                }
                for child in map.values_mut() {
                    rewrite_refs(child);
                }
            }
            Value::Array(items) => {
                for item in items {
                    rewrite_refs(item);
                }
            }
            _ => {}
        }
    }
    rewrite_refs(value);
}

#[cfg(test)]
mod import_tests {
    use super::*;
    use smtp4dev_core::config::{load_settings, parse_cli};

    async fn import(state: &Arc<AppState>, query: &[(&str, &str)]) -> StatusCode {
        let query = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let request = Request::builder()
            .header(header::CONTENT_TYPE, "message/rfc822")
            .body(axum::body::Body::from("From: a@example.com\r\nTo: b@example.com\r\nSubject: s\r\n\r\nbody\r\n"))
            .unwrap();
        messages_import(State(state.clone()), Query(query), request).await.status()
    }

    fn unread(state: &AppState, mailbox: &str) -> Vec<(String, i32)> {
        let mut counts = state.db.unread_counts(Some(mailbox)).unwrap();
        counts.remove(mailbox).unwrap_or_default().into_iter().collect()
    }

    #[tokio::test]
    async fn imports_into_the_requested_folder_only_if_it_exists() {
        let data_dir = std::env::temp_dir().join(format!("smtp4dev-import-{}", Uuid::new_v4()));
        let args = [format!("--baseappdatapath={}", data_dir.display()), "--db=".to_string(), "--nousersettings".to_string()];
        let settings = load_settings(&parse_cli(&args, false), None, false).unwrap();
        let state = AppState::new(settings, false, Default::default(), false, false).await.unwrap();
        state.db.create_folder("Default", "Projects/2026").unwrap();

        for query in [&[][..], &[("folderName", "")], &[("folderName", "inbox")], &[("folderName", "Sent")], &[("folderName", "Projects/2026")]] {
            assert_eq!(import(&state, query).await, StatusCode::OK, "{query:?}");
        }
        let expected = vec![("INBOX".to_string(), 3), ("Projects/2026".to_string(), 1), ("Sent".to_string(), 1)];
        assert_eq!(unread(&state, "Default"), expected);

        assert_eq!(import(&state, &[("folderName", "Missing")]).await, StatusCode::NOT_FOUND);
        assert_eq!(import(&state, &[("folderName", "sent")]).await, StatusCode::NOT_FOUND);
        assert_eq!(import(&state, &[("mailboxName", "New"), ("folderName", "Missing")]).await, StatusCode::NOT_FOUND);
        assert_eq!(unread(&state, "Default"), expected);
        assert!(state.db.folders("Default").unwrap().iter().all(|f| f.name.as_deref() != Some("Missing")));
        assert!(state.db.mailbox("New").unwrap().is_none());

        assert_eq!(import(&state, &[("mailboxName", "New"), ("folderName", "Archive")]).await, StatusCode::OK);
        assert_eq!(unread(&state, "New"), vec![("Archive".to_string(), 1)]);
        let _ = std::fs::remove_dir_all(data_dir);
    }
}

#[cfg(test)]
mod openapi_tests {
    use super::*;

    fn generated_document() -> serde_json::Value {
        let mut doc = serde_json::to_value(api_openapi_router().into_openapi()).unwrap();
        openapi_30_compat(&mut doc);
        apply_reference_schema_names(&mut doc);
        doc
    }

    #[test]
    fn generated_openapi_covers_all_reference_paths_and_typed_schemas() {
        let doc = generated_document();
        assert_eq!(doc["openapi"], "3.0.0");
        assert_eq!(doc["info"]["title"], "smtp4dev");
        assert_eq!(doc["info"]["version"], "v1");
        let paths = doc["paths"].as_object().expect("paths");
        assert_eq!(paths.len(), 34);
        for path in [
            "/api/Messages", "/api/Messages/*", "/api/Messages/{id}/analysis",
            "/api/Messages/{id}/part/{partid}/content", "/api/Sessions", "/api/Sessions/*",
            "/api/ServerLog", "/api/Version", "/api/ClientSettings",
        ] {
            assert!(paths.contains_key(path), "missing OpenAPI path {path}");
        }
        assert!(paths["/api/Messages"]["get"].is_object());
        assert_eq!(paths["/api/Messages"]["get"]["operationId"], "Messages_GetSummaries");
        assert!(paths["/api/Messages"]["put"].is_object());
        assert_eq!(paths["/api/Messages/send"]["post"]["operationId"], "Messages_Send");
        assert_eq!(paths["/api/ServerLog"]["delete"]["operationId"], "ServerLog_ClearLogs");
        assert!(paths["/api/Messages/*"]["delete"].is_object());
        assert!(paths["/api/Sessions/*"]["delete"].is_object());
        let schemas = doc["components"]["schemas"].as_object().expect("schemas");
        for schema in [
            "MessageSummary", "Message2", "MessageAnalysisDetails", "Server", "Session2",
            "SessionSummary", "Mailbox", "MailboxFolder", "MailboxOptions", "UserOptions",
            "LogEntry", "VersionInfo", "ClientSettings", "MessageRelayOptions",
            "ProblemDetails", "MessageSendForm", "PagedResultOfMessageSummary",
            "PagedResultOfSessionSummary",
        ] {
            assert!(schemas.contains_key(schema), "missing schema {schema}");
        }
        assert_eq!(schemas["MessageSummary"]["properties"]["from"]["nullable"], true);
        assert!(schemas["MessageSummary"]["properties"]["from"].get("type").and_then(serde_json::Value::as_str) == Some("string"));
        assert_eq!(schemas["Message2"]["properties"]["parts"]["type"], "array");
        assert_eq!(
            schemas["Message2"]["properties"]["parts"]["items"]["$ref"],
            "#/components/schemas/MessageEntitySummary"
        );
        let security = &doc["components"]["securitySchemes"]["basicAuth"];
        assert_eq!(security["type"], "http");
        assert_eq!(security["scheme"], "basic");
    }

    #[test]
    fn generated_openapi_documents_parameters_bodies_and_responses() {
        let doc = generated_document();
        let messages_get = &doc["paths"]["/api/Messages"]["get"];
        let params = messages_get["parameters"].as_array().expect("parameters");
        for name in ["mailboxName", "folderName", "sortColumn", "sortIsDescending", "page", "pageSize", "searchTerms"] {
            assert!(
                params.iter().any(|p| p["name"] == name && p["in"] == "query"),
                "missing query parameter {name}"
            );
        }
        assert_eq!(
            messages_get["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/PagedResultOfMessageSummary"
        );
        let id_params = doc["paths"]["/api/Messages/{id}"]["get"]["parameters"].as_array().expect("id params");
        assert!(id_params.iter().any(|p| p["name"] == "id" && p["in"] == "path" && p["schema"]["format"] == "uuid"));

        let send = &doc["paths"]["/api/Messages/send"]["post"];
        let content = send["requestBody"]["content"].as_object().expect("send content");
        assert!(content.contains_key("text/html"));
        assert!(content.contains_key("multipart/form-data"));
        assert_eq!(
            content["multipart/form-data"]["schema"]["$ref"],
            "#/components/schemas/MessageSendForm"
        );
        assert!(send["parameters"].as_array().unwrap().iter().any(|p| p["name"] == "to"));

        let relay = &doc["paths"]["/api/Messages/{id}/relay"]["post"];
        assert_eq!(
            relay["requestBody"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/MessageRelayOptions"
        );
        let server_post = &doc["paths"]["/api/Server"]["post"];
        assert_eq!(
            server_post["requestBody"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/Server"
        );
        let analysis_get = &doc["paths"]["/api/Messages/{id}/analysis"]["get"];
        assert_eq!(
            analysis_get["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/MessageAnalysisDetails"
        );
        let grammar = &doc["paths"]["/api/Messages/{id}/grammar"]["get"];
        assert_eq!(
            grammar["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/HarperScanResult"
        );
        let log_entries = &doc["paths"]["/api/ServerLog/entries"]["get"];
        let log_params: Vec<&str> = log_entries["parameters"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
        for name in ["level", "source", "search"] {
            assert!(log_params.contains(&name), "missing log parameter {name}");
        }
        let sessions = &doc["paths"]["/api/Sessions"]["get"];
        let session_params: Vec<&str> = sessions["parameters"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
        for name in ["page", "pageSize", "sortColumn", "sortIsDescending"] {
            assert!(session_params.contains(&name), "missing session parameter {name}");
        }
        assert_eq!(
            doc["paths"]["/api/Messages/{id}/download"]["get"]["responses"]["200"]["content"]["message/rfc822"]["schema"]["type"],
            "array"
        );
        assert_eq!(doc["paths"]["/api/ServerLog"]["get"]["responses"]["200"]["content"]["text/plain"]["schema"]["type"], "string");
    }

    #[test]
    fn openapi_30_compat_converts_nullable_arrays_and_preserves_other_fields() {
        let mut value = serde_json::json!({
            "openapi": "3.1.0",
            "info": {"title": "smtp4dev", "version": "v1", "license": {"name": "MIT"}},
            "components": {"schemas": {"Thing": {
                "type": "object",
                "properties": {"name": {"type": ["string", "null"]}, "count": {"type": "integer"}},
                "additionalProperties": {"type": ["boolean", "null"]},
                "propertyNames": {"type": "string"}
            }}}
        });
        openapi_30_compat(&mut value);
        assert_eq!(value["openapi"], "3.0.0");
        assert!(value["info"].get("license").is_none());
        let thing = &value["components"]["schemas"]["Thing"];
        assert_eq!(thing["properties"]["name"]["type"], "string");
        assert_eq!(thing["properties"]["name"]["nullable"], true);
        assert_eq!(thing["properties"]["count"]["type"], "integer");
        assert!(thing.get("propertyNames").is_none());
        assert_eq!(thing["additionalProperties"]["nullable"], true);
    }
}
