use crate::auth;
use crate::chat::{ChatFrame, ChatRequest, ChatService};
use axum::body::{Body, Bytes};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use include_dir::{include_dir, Dir};
use serde_json::{json, Value};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tokio_stream::wrappers::{BroadcastStream, IntervalStream, ReceiverStream};
use tokio_stream::StreamExt;
use uuid::Uuid;
use workbench_core::{AuthService, ChatRole, Error, Factory, Manifest, PublishedEvent};

const INDEX_HTML: &str = include_str!("../static/index.html");
static UI_ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/static");

#[derive(Clone)]
pub struct AppState {
    pub factory: Arc<Factory>,
    /// Root of `deployments/<project-id>/<attempt-id>/...` version trees.
    pub deployments_dir: PathBuf,
    pub chat: Option<Arc<ChatService>>,
    pub auth: Option<Arc<AuthService>>,
}

pub fn router(state: AppState) -> Router {
    let middleware_state = state.clone();
    Router::new()
        .route("/", get(index))
        .route("/assets/{*path}", get(ui_asset))
        .route("/mcp", post(mcp_post).get(mcp_get).delete(mcp_delete))
        .route("/openapi.json", get(openapi))
        .route("/auth/login", get(auth::login))
        .route("/auth/callback", get(auth::callback))
        .route("/auth/logout", get(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/api/health", get(health))
        .route("/api/events", get(events))
        .route("/api/chat", post(chat_turn))
        .route("/api/projects", post(create_project).get(list_projects))
        .route(
            "/api/projects/{id}",
            get(get_project)
                .patch(rename_project)
                .delete(delete_project),
        )
        .route(
            "/api/projects/{id}/attempts",
            post(submit_attempt).get(list_attempts),
        )
        .route("/api/attempts/{id}", get(get_attempt))
        .route("/apps/projects/{slug}", get(redirect_app))
        .route("/apps/projects/{slug}/", get(serve_app_index))
        .route("/apps/projects/{slug}/{*path}", get(serve_app_file))
        .with_state(state)
        .layer(axum::middleware::from_fn_with_state(
            middleware_state,
            auth::require_auth,
        ))
}

pub async fn serve(state: AppState, addr: SocketAddr) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("workbench listening on http://{addr}");
    axum::serve(listener, router(state)).await?;
    Ok(())
}

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

/// Vite emits hashed files under `assets/`; they are embedded at compile time.
async fn ui_asset(AxumPath(path): AxumPath<String>) -> Response {
    let path = format!("assets/{}", path.trim_start_matches('/'));
    let Some(file) = UI_ASSETS.get_file(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Response::builder()
        .header(header::CONTENT_TYPE, content_type(Path::new(&path)))
        .body(Body::from(file.contents()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Stateless Streamable HTTP: one JSON-RPC message per request. No session is
/// issued, so GET (server-initiated stream) and DELETE (session teardown) are
/// not supported.
async fn mcp_post(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if !origin_allowed(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "cross-origin request rejected" })),
        )
            .into_response();
    }
    let Ok(line) = std::str::from_utf8(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "request body must be UTF-8" })),
        )
            .into_response();
    };
    match crate::mcp::handle_line(&state.factory, line).await {
        Some(response) => {
            ([(header::CONTENT_TYPE, "application/json")], Json(response)).into_response()
        }
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn mcp_get() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn mcp_delete() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

/// Browser requests carry `Origin`; require it to match the host that served
/// them. Non-browser MCP clients omit the header and are unaffected.
fn origin_allowed(headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return true;
    };
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    origin
        .split_once("://")
        .map(|(_, authority)| authority.eq_ignore_ascii_case(host))
        .unwrap_or(false)
}

async fn chat_turn(
    State(state): State<AppState>,
    body: Result<Json<ChatRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match body {
        Ok(body) => body,
        Err(rejection) => {
            return ApiError::BadRequest(format!("invalid JSON body: {rejection}")).into_response()
        }
    };
    if request.messages.is_empty() {
        return ApiError::BadRequest("`messages` must not be empty".into()).into_response();
    }
    if request
        .messages
        .iter()
        .any(|message| !matches!(message.role, ChatRole::User | ChatRole::Assistant))
    {
        return ApiError::BadRequest("messages may only use the user or assistant role".into())
            .into_response();
    }
    if let Some(project_id) = request.project_id {
        if let Err(err) = state.factory.get_project(project_id).await {
            return ApiError::from(err).into_response();
        }
    }
    let Some(service) = state.chat.clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "no model is configured" })),
        )
            .into_response();
    };

    let (frames, mut responses) = mpsc::channel(32);
    tokio::spawn(async move {
        service.run(request, frames).await;
    });

    match responses.recv().await {
        Some(ChatFrame::Content(first)) => {
            let stream = tokio_stream::once(ChatFrame::Content(first))
                .chain(ReceiverStream::new(responses))
                .map(sse_frame);
            Response::builder()
                .header(header::CONTENT_TYPE, "text/event-stream")
                .header(header::CACHE_CONTROL, "no-cache")
                .header("x-accel-buffering", "no")
                .body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Some(ChatFrame::Error(error)) => {
            (StatusCode::BAD_GATEWAY, Json(json!({ "error": error }))).into_response()
        }
        _ => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "model produced no response" })),
        )
            .into_response(),
    }
}

fn sse_frame(frame: ChatFrame) -> Result<Bytes, Infallible> {
    let body = match frame {
        ChatFrame::Content(transcript) => {
            let json = serde_json::to_string(&transcript).unwrap_or_else(|_| "{}".to_string());
            format!("data: {json}\n\n")
        }
        ChatFrame::Error(error) => {
            format!("data: {}\n\n", json!({ "error": error }))
        }
        ChatFrame::Done => "data: [DONE]\n\n".to_string(),
    };
    Ok(Bytes::from(body))
}

async fn openapi() -> Json<Value> {
    Json(workbench_core::api::openapi())
}

async fn health(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let counts = state.factory.counts().await?;
    Ok(Json(json!({
        "status": "ok",
        "projects": counts.projects,
        "attempts": counts.attempts,
    })))
}

/// Streams factory changes as server-sent events. Every connection starts with
/// `resync` so the client can snapshot after subscribing; a lagging subscriber
/// gets another `resync` instead of a silent gap. There is no replay.
async fn events(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !origin_allowed(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "cross-origin request rejected" })),
        )
            .into_response();
    }

    let factory = Arc::clone(&state.factory);
    let receiver = factory.subscribe();
    let seq = factory.current_sequence();

    let initial = tokio_stream::once(Ok::<_, Infallible>(live_frame(
        "resync",
        seq,
        json!({ "seq": seq }),
    )));
    let changes = BroadcastStream::new(receiver)
        .map(move |item| Ok::<_, Infallible>(event_frame(item, factory.current_sequence())));
    let keepalive = IntervalStream::new(tokio::time::interval(Duration::from_secs(15)))
        .map(|_| Ok::<_, Infallible>(Bytes::from_static(b": keep-alive\n\n")));

    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(initial.chain(changes.merge(keepalive))))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn event_frame(
    item: Result<PublishedEvent, BroadcastStreamRecvError>,
    current_sequence: u64,
) -> Bytes {
    match item {
        Ok(event) => live_frame(event.name(), event.seq, event.payload()),
        Err(BroadcastStreamRecvError::Lagged(_)) => live_frame(
            "resync",
            current_sequence,
            json!({ "seq": current_sequence }),
        ),
    }
}

fn live_frame(name: &str, seq: u64, payload: Value) -> Bytes {
    let data = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    Bytes::from(format!("event: {name}\nid: {seq}\ndata: {data}\n\n"))
}

async fn create_project(
    State(state): State<AppState>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<workbench_core::Project>), ApiError> {
    let name = parse_project_body(extract_body(body)?)?;
    let project = state.factory.create_project(name.as_deref()).await?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<Vec<workbench_core::Project>>, ApiError> {
    Ok(Json(state.factory.list_projects().await?))
}

async fn get_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::Project>, ApiError> {
    let id = parse_uuid(&id, "project")?;
    Ok(Json(state.factory.get_project(id).await?))
}

async fn submit_attempt(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<workbench_core::Attempt>), ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    let prompt = parse_attempt_body(extract_body(body)?)?;
    let attempt = state.factory.submit_attempt(project_id, &prompt).await?;
    Ok((StatusCode::CREATED, Json(attempt)))
}

async fn rename_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<workbench_core::Project>, ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    let name = parse_rename_body(extract_body(body)?)?;
    Ok(Json(state.factory.rename_project(project_id, &name).await?))
}

async fn delete_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::Project>, ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    Ok(Json(state.factory.delete_project(project_id).await?))
}

async fn list_attempts(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<workbench_core::Attempt>>, ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    Ok(Json(state.factory.list_attempts(project_id).await?))
}

async fn get_attempt(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::Attempt>, ApiError> {
    let id = parse_uuid(&id, "attempt")?;
    Ok(Json(state.factory.get_attempt(id).await?))
}

async fn redirect_app(AxumPath(slug): AxumPath<String>) -> Redirect {
    Redirect::permanent(&format!("/apps/projects/{slug}/"))
}

async fn serve_app_index(
    State(state): State<AppState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    serve_app(&state, &slug, "").await
}

async fn serve_app_file(
    State(state): State<AppState>,
    AxumPath((slug, path)): AxumPath<(String, String)>,
) -> Response {
    serve_app(&state, &slug, &path).await
}

/// Resolves `slug` through the store, then the project's `current` pointer, and
/// serves the requested file from that immutable version tree.
async fn serve_app(state: &AppState, slug: &str, path: &str) -> Response {
    let Some(version) = current_version(state, slug).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(base) = tokio::fs::canonicalize(&version).await else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let relative = if path.trim().is_empty() {
        index_entry(&base).await
    } else {
        path.to_string()
    };
    let Some(relative) = safe_relative(&relative) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let mut file = base.join(relative);
    if file.is_dir() {
        file = file.join("index.html");
    }

    // Canonicalize so a symlink inside the deployed tree cannot escape it.
    let Ok(file) = tokio::fs::canonicalize(&file).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !file.starts_with(&base) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let Ok(bytes) = tokio::fs::read(&file).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Response::builder()
        .header(header::CONTENT_TYPE, content_type(&file))
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// The version directory the project currently serves, if it has one.
async fn current_version(state: &AppState, slug: &str) -> Option<PathBuf> {
    let project = state.factory.get_project_by_slug(slug).await.ok()??;
    let project_dir = state.deployments_dir.join(project.id.to_string());
    let pointer = tokio::fs::read_to_string(project_dir.join("current"))
        .await
        .ok()?;
    // The pointer is written by `LocalDeployer`; parsing it as a UUID keeps a
    // corrupt or tampered pointer from becoming a path segment.
    let attempt = Uuid::parse_str(pointer.trim()).ok()?;
    Some(project_dir.join(attempt.to_string()))
}

/// The manifest entry file is the document root; fall back to `index.html`.
async fn index_entry(base: &Path) -> String {
    let entry = tokio::fs::read(base.join("app.json"))
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Manifest>(&bytes).ok())
        .map(|manifest| manifest.entry);
    entry
        .filter(|entry| safe_relative(entry).is_some())
        .unwrap_or_else(|| "index.html".to_string())
}

fn extract_body(body: Result<Json<Value>, JsonRejection>) -> Result<Value, ApiError> {
    body.map(|Json(value)| value)
        .map_err(|rejection| ApiError::BadRequest(format!("invalid JSON body: {rejection}")))
}

/// Parses `{"name": "..."}`; the name must be a string when present and no
/// other fields are accepted.
fn parse_project_body(value: Value) -> Result<Option<String>, ApiError> {
    let Value::Object(object) = value else {
        return Err(ApiError::BadRequest(
            "request body must be a JSON object".into(),
        ));
    };
    let mut name = None;
    for (key, value) in object {
        match key.as_str() {
            "name" => match value {
                Value::String(text) => name = Some(text),
                _ => return Err(ApiError::BadRequest("`name` must be a string".into())),
            },
            other => {
                return Err(ApiError::BadRequest(format!("unknown field `{other}`")));
            }
        }
    }
    Ok(name)
}

/// Parses `{"name": "..."}` for a rename; the name must be a non-empty string
/// and no other fields are accepted.
fn parse_rename_body(value: Value) -> Result<String, ApiError> {
    let Value::Object(object) = value else {
        return Err(ApiError::BadRequest(
            "request body must be a JSON object".into(),
        ));
    };
    let mut name = None;
    for (key, value) in object {
        match key.as_str() {
            "name" => match value {
                Value::String(text) if !text.trim().is_empty() => name = Some(text),
                Value::String(_) => {
                    return Err(ApiError::BadRequest("`name` must not be empty".into()));
                }
                _ => return Err(ApiError::BadRequest("`name` must be a string".into())),
            },
            other => {
                return Err(ApiError::BadRequest(format!("unknown field `{other}`")));
            }
        }
    }
    name.ok_or_else(|| ApiError::BadRequest("`name` is required".into()))
}

/// Parses `{"prompt": "..."}`; a missing or whitespace-only prompt is invalid.
fn parse_attempt_body(value: Value) -> Result<String, ApiError> {
    let Value::Object(object) = value else {
        return Err(ApiError::BadRequest(
            "request body must be a JSON object".into(),
        ));
    };
    let mut prompt = None;
    for (key, value) in object {
        match key.as_str() {
            "prompt" => match value {
                Value::String(text) if !text.trim().is_empty() => prompt = Some(text),
                Value::String(_) => {
                    return Err(ApiError::BadRequest("`prompt` must not be empty".into()));
                }
                _ => return Err(ApiError::BadRequest("`prompt` must be a string".into())),
            },
            other => {
                return Err(ApiError::BadRequest(format!("unknown field `{other}`")));
            }
        }
    }
    prompt.ok_or_else(|| ApiError::BadRequest("`prompt` is required".into()))
}

fn safe_relative(path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    if path.is_absolute() {
        return None;
    }
    if path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(path.to_path_buf())
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn parse_uuid(id: &str, kind: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(id).map_err(|_| ApiError::BadRequest(format!("invalid {kind} id: {id}")))
}

pub enum ApiError {
    BadRequest(String),
    NotFound(String),
    Internal(String),
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::ProjectNotFound(id) => ApiError::NotFound(format!("project not found: {id}")),
            Error::AttemptNotFound(id) => ApiError::NotFound(format!("attempt not found: {id}")),
            Error::InvalidRequest(message) => ApiError::BadRequest(message),
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ApiError::BadRequest(message) => (StatusCode::BAD_REQUEST, message),
            ApiError::NotFound(message) => (StatusCode::NOT_FOUND, message),
            ApiError::Internal(message) => {
                tracing::error!(error = %message, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal server error".to_string(),
                )
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast;
    use workbench_core::Event;

    fn deployment_event(seq: u64) -> PublishedEvent {
        PublishedEvent {
            seq,
            event: Event::DeploymentActivated {
                project_id: Uuid::new_v4(),
                attempt_id: Uuid::new_v4(),
                url: format!("/apps/projects/lag-{seq}/"),
            },
        }
    }

    #[tokio::test]
    async fn a_lagging_subscriber_is_told_to_resync() {
        let (sender, receiver) = broadcast::channel(1);
        sender.send(deployment_event(1)).unwrap();
        sender.send(deployment_event(2)).unwrap();

        let mut stream = BroadcastStream::new(receiver);
        let item = stream.next().await.expect("a lag report");
        assert!(matches!(item, Err(BroadcastStreamRecvError::Lagged(_))));

        let frame = String::from_utf8(event_frame(item, 2).to_vec()).unwrap();
        assert!(frame.starts_with("event: resync\nid: 2\n"), "{frame}");
        assert!(frame.contains(r#""seq":2"#), "{frame}");
    }
}
