use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;
use workbench_core::{BuildRequest, Error, Factory, Job};

const INDEX_HTML: &str = include_str!("../static/index.html");

#[derive(Clone)]
pub struct AppState {
    pub factory: Arc<Factory>,
    pub apps_dir: PathBuf,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/health", get(health))
        .route("/api/requests", post(create_request).get(list_requests))
        .route("/api/requests/{id}", get(get_request))
        .route("/apps/{id}", get(redirect_app))
        .route("/apps/{id}/", get(serve_app_index))
        .route("/apps/{id}/{*path}", get(serve_app_file))
        .with_state(state)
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

async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(
        json!({ "status": "ok", "jobs": state.factory.store().list().await.map(|j| j.len()).unwrap_or_default() }),
    )
}

#[derive(Debug, Deserialize)]
struct CreateRequest {
    prompt: String,
    #[serde(default)]
    name: Option<String>,
}

async fn create_request(
    State(state): State<AppState>,
    Json(body): Json<CreateRequest>,
) -> Result<(StatusCode, Json<Job>), ApiError> {
    let job = state
        .factory
        .submit(BuildRequest {
            prompt: body.prompt,
            name: body.name,
        })
        .await?;
    Ok((StatusCode::CREATED, Json(job)))
}

async fn list_requests(State(state): State<AppState>) -> Result<Json<Vec<Job>>, ApiError> {
    Ok(Json(state.factory.store().list().await?))
}

async fn get_request(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Job>, ApiError> {
    let id = parse_id(&id)?;
    let job = state
        .factory
        .store()
        .get(id)
        .await?
        .ok_or(ApiError::NotFound(id))?;
    Ok(Json(job))
}

async fn redirect_app(AxumPath(id): AxumPath<String>) -> Redirect {
    Redirect::temporary(&format!("/apps/{id}/"))
}

async fn serve_app_index(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    serve_file(&state, &id, "index.html").await
}

async fn serve_app_file(
    State(state): State<AppState>,
    AxumPath((id, path)): AxumPath<(String, String)>,
) -> Response {
    serve_file(&state, &id, &path).await
}

async fn serve_file(state: &AppState, id: &str, path: &str) -> Response {
    let id = match Uuid::parse_str(id) {
        Ok(id) => id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let rel = match safe_relative(path) {
        Some(rel) if !rel.as_os_str().is_empty() => rel,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };

    let base = state.apps_dir.join(id.to_string());
    let mut file = base.join(&rel);
    if file.is_dir() {
        file = file.join("index.html");
    }

    // Canonicalize so a symlink inside the deployed tree cannot escape it.
    let base = match tokio::fs::canonicalize(&base).await {
        Ok(base) => base,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let file = match tokio::fs::canonicalize(&file).await {
        Ok(file) => file,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if !file.starts_with(&base) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let bytes = match tokio::fs::read(&file).await {
        Ok(bytes) => bytes,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let content_type = content_type(&file);
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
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

fn parse_id(id: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(id).map_err(|_| ApiError::BadRequest(format!("invalid job id: {id}")))
}

pub enum ApiError {
    BadRequest(String),
    NotFound(Uuid),
    Internal(String),
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::NotFound(id) => ApiError::NotFound(id),
            Error::InvalidRequest(message) => ApiError::BadRequest(message),
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ApiError::BadRequest(message) => (StatusCode::BAD_REQUEST, message),
            ApiError::NotFound(id) => (StatusCode::NOT_FOUND, format!("job not found: {id}")),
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
