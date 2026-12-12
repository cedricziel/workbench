use crate::auth;
use crate::build_info::BuildInfo;
use crate::chat::{ChatFrame, ChatRequest, ChatService};
use axum::body::{to_bytes, Body, Bytes};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Extension, Json, Router};
use base64::Engine as _;
use include_dir::{include_dir, Dir};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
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
use workbench_core::{
    Actor, AgentDefinition, AgentPatch, AttemptArtifactMetadata, AuthService, ChatRole,
    CheckResult, CodeWorkspace, CodeWorkspaceDeletion, CodeWorkspaceFile, CodeWorkspaceId,
    CodeWorkspaceListing, CodeWorkspaceWriteResult, ConversationStore, CreatedApiToken,
    CreatedInvite, CreatedWorkerToken, Delivery, DiscoveryRevision, Error, Factory, Forge,
    Identity, Job, JobContent, LeaseClaim, Origin, Persona, PersonaContent, PersonaVersion,
    Priority, PublicView, PublishedEvent, PublishedWorkspace, RepoDiff, Role, RosterEntry, Run,
    Skill, SkillFileContent, SkillPatch, Stage, StagePatch, Store, Thread, ThreadDetail, ThreadId,
    Trigger, TriggerPatch, UserStory, UserStoryContent, WebhookEventKind, WebhookProvider,
    WebhookRequest, WorkItemInput, WorkItemPatch, WorkerIdentity,
};

const INDEX_HTML: &str = include_str!("../static/index.html");
static UI_ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/static");
/// Stable-named files must revalidate so a deploy is picked up immediately.
const REVALIDATE: &str = "no-cache";
/// Vite content-hashes everything under `assets/`; `private` because it sits behind auth.
const IMMUTABLE: &str = "private, max-age=31536000, immutable";
const MAX_WEBHOOK_BODY: usize = 1024 * 1024;
const MAX_MODEL_GATEWAY_BODY: usize = 1024 * 1024;
const MAX_CUSTOMER_INTAKE_BODY: usize = 2 * 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub factory: Arc<Factory>,
    /// Root of `deployments/<project-id>/<attempt-id>/...` version trees.
    pub deployments_dir: PathBuf,
    pub artifact_dir: PathBuf,
    pub artifact_max_bytes: usize,
    pub chat: Option<Arc<ChatService>>,
    pub conversations: Arc<dyn ConversationStore>,
    pub auth: Option<Arc<AuthService>>,
    pub operator_group: Option<String>,
    pub store: Arc<dyn Store>,
    pub webhooks: Vec<Arc<dyn WebhookProvider>>,
    pub tasks: rmcp::task_manager::TaskManager,
    pub relay: Arc<crate::relay::Relay>,
    /// The console page, with the browser telemetry settings when active.
    pub console_html: Arc<str>,
}

pub fn router(state: AppState) -> Router {
    let middleware_state = state.clone();
    let public = state.factory.public().clone();
    let gateway_enabled = state.factory.model_gateway_enabled();
    let mut router = Router::new()
        .route("/", get(index))
        .route("/projects/{slug}", get(index))
        .route("/projects/{slug}/board", get(index))
        .route("/projects/{slug}/chat", get(index))
        .route("/projects/{slug}/attempts", get(index))
        .route("/projects/{slug}/attempts/{attempt_id}", get(index))
        .route("/assets/{*path}", get(ui_asset))
        .route("/manifest.webmanifest", get(web_manifest))
        .route("/sw.js", get(service_worker))
        .route("/icons/{*path}", get(ui_icon))
        .route("/mcp", post(mcp_http))
        .route("/mcp/server-card", get(server_card))
        .route("/.well-known/ai-catalog.json", get(ai_catalog))
        .route(
            "/.well-known/oauth-protected-resource",
            get(oauth_protected_resource),
        )
        .route("/openapi.json", get(openapi))
        .route("/auth/login", get(auth::login))
        .route("/auth/callback", get(auth::callback))
        .route("/auth/logout", get(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/api/health", get(health))
        .route("/api/orgs", post(create_org).get(list_orgs))
        .route(
            "/api/orgs/{org_id}",
            get(get_org).patch(rename_org).delete(delete_org),
        )
        .route("/api/orgs/{org_id}/members", get(list_members))
        .route(
            "/api/orgs/{org_id}/workflow-policy",
            get(get_workflow_policy).patch(update_workflow_policy),
        )
        .route(
            "/api/orgs/{org_id}/personas",
            get(list_personas).post(create_persona),
        )
        .route(
            "/api/orgs/{org_id}/personas/{id}",
            get(get_persona)
                .patch(update_persona)
                .delete(archive_persona),
        )
        .route(
            "/api/orgs/{org_id}/personas/{id}/versions/{version}",
            get(get_persona_version),
        )
        .route(
            "/api/orgs/{org_id}/members/{subject}",
            patch(update_member).delete(remove_member),
        )
        .route(
            "/api/orgs/{org_id}/invites",
            post(create_invite).get(list_invites),
        )
        .route(
            "/api/orgs/{org_id}/invites/{invite_id}",
            delete(delete_invite),
        )
        .route("/api/invites/{token}/accept", post(accept_invite))
        .route("/api/tokens", post(create_token).get(list_tokens))
        .route("/api/tokens/{id}", delete(delete_token))
        .route(
            "/api/operators/workers",
            get(list_workers).post(create_worker),
        )
        .route(
            "/api/operators/workers/{worker_id}/tokens",
            post(issue_worker_token),
        )
        .route(
            "/api/operators/workers/{worker_id}/tokens/{token_id}",
            delete(revoke_worker_token),
        )
        .route("/api/workers/v1/leases", post(worker_lease))
        .route(
            "/api/workers/v1/leases/{lease_id}/heartbeat",
            post(worker_heartbeat),
        )
        .route(
            "/api/workers/v1/leases/{lease_id}/reports",
            post(worker_report),
        )
        .route(
            "/api/workers/v1/leases/{lease_id}/artifacts/{kind}",
            get(worker_get_artifact).put(worker_put_artifact),
        )
        .route("/api/workers/v1/leases/{lease_id}", delete(worker_release))
        .route("/otlp/v1/traces", post(crate::relay::traces))
        .route("/otlp/v1/logs", post(crate::relay::logs))
        .route("/api/events", get(events))
        .route("/api/chat", post(chat_turn))
        .route(
            "/api/orgs/{org_id}/projects",
            post(create_project).get(list_projects),
        )
        .route("/api/orgs/{org_id}/decision-inbox", get(get_decision_inbox))
        .route(
            "/api/orgs/{org_id}/decisions/{decision_id}/history",
            get(get_decision_history),
        )
        .route(
            "/api/orgs/{org_id}/decisions/{decision_id}/answer",
            post(answer_decision),
        )
        .route(
            "/api/orgs/{org_id}/decision-answers",
            post(answer_decisions),
        )
        .route("/api/overview", get(overview))
        .route(
            "/api/projects/{id}",
            get(get_project)
                .patch(rename_project)
                .delete(delete_project),
        )
        .route(
            "/api/projects/{id}/workflow-gates",
            get(get_project_workflow_gates).patch(update_project_workflow_gates),
        )
        .route("/api/projects/{id}/board", get(get_board))
        .route(
            "/api/projects/{id}/customer-contacts",
            get(list_customer_contacts).post(create_customer_contact),
        )
        .route(
            "/api/projects/{id}/customer-sheets",
            get(list_customer_sheets).post(create_customer_sheet),
        )
        .route(
            "/api/projects/{id}/customer-contacts/{contact_id}",
            patch(update_customer_contact),
        )
        .route(
            "/api/projects/{id}/customer-sheets/{sheet_id}",
            get(read_customer_sheet),
        )
        .route(
            "/api/projects/{id}/customer-sheets/{sheet_id}/link",
            post(replace_customer_sheet_link),
        )
        .route(
            "/api/projects/{id}/customer-sheets/{sheet_id}/revoke",
            post(revoke_customer_sheet_link),
        )
        .route(
            "/api/projects/{id}/customer-intake/profile",
            get(get_customer_intake_profile).put(set_customer_intake_profile),
        )
        .route(
            "/api/projects/{id}/customer-intakes",
            get(list_customer_intakes),
        )
        .route(
            "/api/projects/{id}/customer-intakes/{intake_id}",
            get(get_customer_intake),
        )
        .route("/customer/sheets/{token}", get(read_public_customer_sheet))
        .route(
            "/customer/sheets/{token}/decisions/{decision_id}/answer",
            post(answer_public_customer_decision),
        )
        .route(
            "/customer/sheets/{token}/intake",
            post(submit_public_customer_intake),
        )
        .route(
            "/api/projects/{id}/roster",
            get(get_roster).post(attach_persona),
        )
        .route(
            "/api/projects/{id}/roster/{persona_id}",
            delete(detach_persona),
        )
        .route(
            "/api/projects/{id}/stories",
            get(list_stories).post(create_story),
        )
        .route(
            "/api/projects/{id}/stories/{story_id}",
            patch(update_story).delete(archive_story),
        )
        .route("/api/projects/{id}/jobs", get(list_jobs).post(create_job))
        .route(
            "/api/projects/{id}/jobs/{job_id}",
            patch(update_job).delete(archive_job),
        )
        .route("/api/projects/{id}/discovery", get(get_discovery))
        .route(
            "/api/projects/{id}/discovery/revisions",
            get(list_discovery_revisions).post(approve_discovery_revision),
        )
        .route(
            "/api/projects/{id}/discovery/revisions/{counter}",
            get(get_discovery_revision),
        )
        .route(
            "/api/projects/{id}/discovery/operations",
            post(write_discovery_batch),
        )
        .route("/api/projects/{id}/stages", post(create_stage))
        .route(
            "/api/projects/{id}/stages/{stage_id}",
            axum::routing::patch(update_stage).delete(delete_stage),
        )
        .route("/api/projects/{id}/work-items", post(create_work_item))
        .route(
            "/api/projects/{id}/work-items/{item_id}",
            get(get_work_item)
                .patch(update_work_item)
                .delete(delete_work_item),
        )
        .route(
            "/api/projects/{id}/work-items/{item_id}/move",
            post(move_work_item),
        )
        .route(
            "/api/projects/{id}/work-items/{item_id}/start",
            post(start_work_item),
        )
        .route(
            "/api/projects/{id}/attempts",
            post(submit_attempt).get(list_attempts),
        )
        .route("/api/attempts/{id}", get(get_attempt))
        .route("/api/threads", get(list_threads).post(create_thread))
        .route(
            "/api/threads/{id}",
            get(get_thread).patch(update_thread).delete(delete_thread),
        )
        .route("/api/deliveries", get(list_deliveries))
        .route("/api/deliveries/{id}", get(get_delivery))
        .route("/api/agents", post(create_agent).get(list_agents))
        .route(
            "/api/agents/{name}",
            get(get_agent).patch(update_agent).delete(delete_agent),
        )
        .route("/api/skills", post(create_skill).get(list_skills))
        .route(
            "/api/skills/{name}",
            get(get_skill).patch(update_skill).delete(delete_skill),
        )
        .route("/api/skills/{name}/file", get(read_skill_file))
        .route("/api/triggers", post(create_trigger).get(list_triggers))
        .route(
            "/api/triggers/{id}",
            get(get_trigger)
                .patch(update_trigger)
                .delete(delete_trigger),
        )
        .route("/api/runs", get(list_runs))
        .route("/api/runs/{id}", get(get_run))
        .route("/webhooks/forgejo", post(receive_forgejo))
        .route("/webhooks/github", post(receive_github))
        .route("/api/workspaces", post(open_workspace))
        .route("/api/workspaces/{id}", delete(close_workspace))
        .route("/api/workspaces/{id}/files", get(list_workspace_files))
        .route(
            "/api/workspaces/{id}/file",
            get(read_workspace_file)
                .put(write_workspace_file)
                .delete(delete_workspace_file),
        )
        .route("/api/workspaces/{id}/diff", get(get_workspace_diff))
        .route("/api/workspaces/{id}/checks", post(run_workspace_check))
        .route("/api/workspaces/{id}/publish", post(publish_workspace))
        .route("/apps/{org_slug}/{project_slug}", get(redirect_app))
        .route("/apps/{org_slug}/{project_slug}/", get(serve_app_index))
        .route(
            "/apps/{org_slug}/{project_slug}/{*path}",
            get(serve_app_file),
        );
    if gateway_enabled {
        router = router.route(
            "/model-gateway/v1/chat/completions",
            post(model_gateway_completion),
        );
    }
    router
        .layer(axum::middleware::from_fn(mcp_guard))
        .layer(axum::middleware::from_fn_with_state(
            middleware_state.clone(),
            authorize_project_access,
        ))
        .layer(axum::middleware::from_fn_with_state(
            public,
            scrub_json_responses,
        ))
        .with_state(state)
        .layer(axum::middleware::from_fn_with_state(
            middleware_state,
            auth::require_auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            crate::telemetry::HttpMetrics::global(),
            crate::telemetry::instrument_request,
        ))
}

async fn model_gateway_completion(
    State(state): State<AppState>,
    request: axum::extract::Request,
) -> Response {
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(auth::bearer_value)
        .map(str::to_owned);
    let Some(token) = token else {
        return unauthorized_gateway_response();
    };
    let body = match to_bytes(request.into_body(), MAX_MODEL_GATEWAY_BODY).await {
        Ok(body) => body,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let request: Value = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    match state
        .factory
        .complete_model_request(&token, now, request)
        .await
    {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(Error::InvalidRequest(_)) => StatusCode::BAD_REQUEST.into_response(),
        Err(Error::BudgetExhausted) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Err(Error::Auth(_)) => unauthorized_gateway_response(),
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

fn unauthorized_gateway_response() -> Response {
    let mut response = StatusCode::UNAUTHORIZED.into_response();
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

async fn authorize_project_access(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path();
    let scoped_id = path
        .strip_prefix("/api/projects/")
        .and_then(|tail| tail.split('/').next())
        .filter(|id| !id.is_empty());
    let attempt_id = path
        .strip_prefix("/api/attempts/")
        .filter(|tail| !tail.contains('/'));
    let app_scope = path.strip_prefix("/apps/").and_then(|tail| {
        let mut segments = tail.split('/');
        Some((segments.next()?, segments.next()?))
    });
    if scoped_id.is_none() && attempt_id.is_none() && app_scope.is_none() {
        return next.run(request).await;
    }
    let Some(actor) = request.extensions().get::<Actor>() else {
        return ApiError::Internal("request actor was not resolved".into()).into_response();
    };

    let access = if let Some(raw_id) = scoped_id {
        let id = match parse_uuid(raw_id, "project") {
            Ok(id) => id,
            Err(error) => return error.into_response(),
        };
        state
            .factory
            .get_project_for_subject(id, &actor.subject)
            .await
            .map(|_| ())
    } else if let Some(raw_id) = attempt_id {
        let id = match parse_uuid(raw_id, "attempt") {
            Ok(id) => id,
            Err(error) => return error.into_response(),
        };
        state
            .factory
            .get_attempt_for_subject(id, &actor.subject)
            .await
            .map(|_| ())
    } else if let Some((org_slug, project_slug)) = app_scope {
        match state
            .factory
            .get_project_by_org_and_slug(org_slug, project_slug)
            .await
        {
            Ok(Some(project))
                if actor.local
                    || actor
                        .memberships
                        .iter()
                        .any(|membership| membership.org_id == project.org_id) =>
            {
                Ok(())
            }
            Ok(None) if actor.local => Ok(()),
            Ok(_) => Err(Error::ProjectSlugNotFound(format!(
                "{org_slug}/{project_slug}"
            ))),
            Err(error) => Err(error),
        }
    } else {
        Ok(())
    };
    if let Err(error) = access {
        return ApiError::from(error).into_response();
    }
    next.run(request).await
}

async fn mcp_http(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    request: axum::extract::Request,
) -> Response {
    use tower::ServiceExt;

    let response = crate::mcp::http_service(Arc::clone(&state.factory), state.tasks.clone(), actor)
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {});
    let (parts, body) = response.into_parts();
    Response::from_parts(parts, Body::new(body))
}

pub async fn serve(state: AppState, addr: SocketAddr) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("workbench listening on http://{addr}");
    axum::serve(listener, router(state)).await?;
    Ok(())
}

/// Last line of defense for the invariant that no response whose content type
/// starts with `application/json` carries the internal forge address: JSON
/// bodies are redacted on the way out, which also covers attempt logs and
/// errors stored before the writer stopped emitting the address. Project repository URLs are derived earlier; see
/// [`PublicView::project`]. The scrub runs over serialized text, so a JSON
/// string escape (`\n`, `\t`, `\uXXXX`) before the address counts as a
/// boundary: a log line or error that stores the address at the start of a
/// line is covered too.
async fn scrub_json_responses(
    State(public): State<PublicView>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let response = next.run(request).await;
    if !public.hides_forge() {
        return response;
    }
    let is_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !is_json {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let body = match std::str::from_utf8(&bytes) {
        Ok(text) => Bytes::from(public.scrub(text)),
        Err(_) => bytes,
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(body))
}

async fn index(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, REVALIDATE)],
        Html(state.console_html.to_string()),
    )
}

/// The console page; when a browser signal is active, the telemetry settings
/// are embedded as `<script type="application/json" id="workbench-telemetry">`.
pub fn console_html(config: &crate::telemetry::TelemetryConfig) -> String {
    let Some(browser) = config.browser_settings() else {
        return INDEX_HTML.to_string();
    };
    // `<` is escaped so no value can close the script element.
    let json = browser.to_string().replace('<', "\\u003c");
    let script =
        format!(r#"<script type="application/json" id="workbench-telemetry">{json}</script>"#);
    INDEX_HTML.replacen("</head>", &format!("{script}</head>"), 1)
}

async fn ui_asset(AxumPath(path): AxumPath<String>) -> Response {
    embedded_file(&UI_ASSETS, &format!("assets/{path}"), IMMUTABLE)
}

async fn ui_icon(AxumPath(path): AxumPath<String>) -> Response {
    embedded_file(&UI_ASSETS, &format!("icons/{path}"), REVALIDATE)
}

async fn web_manifest() -> Response {
    embedded_file(&UI_ASSETS, "manifest.webmanifest", REVALIDATE)
}

async fn service_worker() -> Response {
    embedded_file(&UI_ASSETS, "sw.js", REVALIDATE)
}

/// Serves a file from the embedded UI build; the cache policy applies only to hits.
fn embedded_file(dir: &Dir<'static>, path: &str, cache_control: &'static str) -> Response {
    let Some(file) = dir.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Response::builder()
        .header(header::CONTENT_TYPE, content_type(Path::new(path)))
        .header(header::CACHE_CONTROL, cache_control)
        .body(Body::from(file.contents()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Not published: the route stays so discovery probes get a clean 404 instead
/// of falling through the auth middleware to the HTML login redirect.
async fn oauth_protected_resource() -> StatusCode {
    StatusCode::NOT_FOUND
}

/// Public, cacheable identity and connection metadata for this server.
async fn server_card(headers: HeaderMap) -> Response {
    let Some(base) = public_base(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let card = json!({
        "$schema": "https://static.modelcontextprotocol.io/schemas/v1/server-card.schema.json",
        "name": "org.58lab/workbench",
        "title": "Workbench",
        "description": "A software factory: projects, build attempts, boards, and deployments.",
        "version": BuildInfo::CURRENT.display_version(),
        "repository": {
            "url": "https://code.58lab.org/cedricziel/workbench",
            "source": "forgejo"
        },
        "remotes": [{
            "type": "streamable-http",
            "url": format!("{base}/mcp"),
            "supportedProtocolVersions": ["2026-07-28"]
        }]
    });
    public_json(&headers, "application/mcp-server-card+json", card)
}

/// AI Catalog pointing at this server's card for domain-level discovery.
async fn ai_catalog(headers: HeaderMap) -> Response {
    let Some(base) = public_base(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let catalog = json!({
        "specVersion": "1.0",
        "entries": [{
            "identifier": "urn:air:58lab.org:mcp:workbench",
            "type": "application/mcp-server-card+json",
            "url": format!("{base}/mcp/server-card")
        }]
    });
    public_json(&headers, "application/ai-catalog+json", catalog)
}

/// The request's origin, preferring the proxy's forwarded scheme.
fn public_base(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("https");
    Some(format!("{scheme}://{host}"))
}

fn public_json(headers: &HeaderMap, content_type: &str, body: Value) -> Response {
    let etag = BuildInfo::CURRENT.etag();
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        == Some(etag.as_str())
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    let body = serde_json::to_vec(&body).unwrap_or_default();
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CACHE_CONTROL, "public, max-age=3600")
        .header(header::ETAG, etag)
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Guard the MCP endpoint before the SDK service sees it: reject a browser
/// request whose `Origin` does not match the request host, and answer the
/// methods the stateless transport does not define.
async fn mcp_guard(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if request.uri().path() == "/mcp" {
        if !origin_allowed(request.headers()) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "cross-origin request rejected" })),
            )
                .into_response();
        }
        if !matches!(*request.method(), Method::POST) {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
    }
    next.run(request).await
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
    Extension(actor): Extension<Actor>,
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
    match state.conversations.get_thread(request.thread_id).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return ApiError::NotFound(format!("thread not found: {}", request.thread_id))
                .into_response()
        }
        Err(err) => return ApiError::from(err).into_response(),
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
        service.run(request, frames, actor).await;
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

async fn list_customer_contacts(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    Ok(Json(json!(
        state.factory.list_customer_contacts(project).await?
    )))
}

async fn create_customer_contact(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["label", "language_tag"])?;
    let label = optional_text(&object, "label")?;
    let language = optional_text(&object, "language_tag")?;
    let contact = state
        .factory
        .create_customer_contact(project, label, language.as_deref())
        .await?;
    Ok((StatusCode::CREATED, Json(json!(contact))))
}

async fn list_customer_sheets(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    Ok(Json(json!(
        state.factory.list_customer_sheets(project).await?
    )))
}

async fn update_customer_contact(
    State(state): State<AppState>,
    AxumPath((id, contact_id)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let contact = parse_uuid(&contact_id, "customer contact")?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["label", "language_tag"])?;
    let existing = state
        .factory
        .customer_contact(project, contact)
        .await?
        .ok_or_else(|| ApiError::NotFound("customer contact not found".into()))?;
    let label = if object.contains_key("label") {
        optional_text(&object, "label")?
    } else {
        existing.label
    };
    let language = optional_text(&object, "language_tag")?.unwrap_or(existing.language_tag);
    Ok(Json(json!(
        state
            .factory
            .update_customer_contact(project, contact, label, &language)
            .await?
    )))
}

async fn create_customer_sheet(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(
        &object,
        &["contact_id", "decision_ids", "intake_profile_id"],
    )?;
    let contact = required_uuid(&object, "contact_id")?;
    let decisions = object
        .get("decision_ids")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::BadRequest("`decision_ids` must be an array".into()))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| ApiError::BadRequest("decision ids must be UUID strings".into()))
                .and_then(|value| parse_uuid(value, "decision"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let profile = optional_uuid(&object, "intake_profile_id")?;
    let (sheet, token) =
        match state
            .factory
            .create_customer_sheet(project, contact, &decisions, profile)
            .await
        {
            Ok(result) => result,
            Err(Error::Config(_)) => return Err(ApiError::Unavailable(
                "customer sheet links are disabled because WORKBENCH_CUSTOMER_LINK_SECRET is unset"
                    .into(),
            )),
            Err(error) => return Err(ApiError::from(error)),
        };
    Ok((
        StatusCode::CREATED,
        Json(json!({"sheet":sheet,"token":token.as_str()})),
    ))
}

async fn read_customer_sheet(
    State(state): State<AppState>,
    AxumPath((id, sheet_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let sheet = parse_uuid(&sheet_id, "customer sheet")?;
    state
        .factory
        .read_customer_sheet(project, sheet)
        .await?
        .map(|sheet| Json(json!(sheet)))
        .ok_or_else(|| ApiError::NotFound("customer sheet not found".into()))
}

async fn replace_customer_sheet_link(
    State(state): State<AppState>,
    AxumPath((id, sheet_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let sheet = parse_uuid(&sheet_id, "customer sheet")?;
    let token =
        match state
            .factory
            .replace_customer_sheet_link(project, sheet)
            .await
        {
            Ok(token) => token,
            Err(Error::Config(_)) => return Err(ApiError::Unavailable(
                "customer sheet links are disabled because WORKBENCH_CUSTOMER_LINK_SECRET is unset"
                    .into(),
            )),
            Err(error) => return Err(ApiError::from(error)),
        };
    Ok(Json(json!({"token":token.as_str()})))
}

async fn revoke_customer_sheet_link(
    State(state): State<AppState>,
    AxumPath((id, sheet_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let sheet = parse_uuid(&sheet_id, "customer sheet")?;
    if !state
        .factory
        .revoke_customer_sheet_link(project, sheet)
        .await?
    {
        return Err(ApiError::NotFound("customer sheet link not found".into()));
    }
    Ok(Json(json!({"deleted":true})))
}

async fn get_customer_intake_profile(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    state
        .factory
        .customer_intake_profile(project)
        .await?
        .map(|profile| Json(json!(profile)))
        .ok_or_else(|| ApiError::NotFound("customer intake profile not found".into()))
}

async fn set_customer_intake_profile(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["required_fields"])?;
    let fields = object
        .get("required_fields")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::BadRequest("`required_fields` must be an array".into()))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| ApiError::BadRequest("required fields must be strings".into()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!(
        state
            .factory
            .set_customer_intake_profile(project, fields)
            .await?
    )))
}

async fn get_customer_intake(
    State(state): State<AppState>,
    AxumPath((id, intake_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let intake = parse_uuid(&intake_id, "intake")?;
    state
        .factory
        .customer_intake_status(project, intake)
        .await?
        .map(|result| Json(json!(result)))
        .ok_or_else(|| ApiError::NotFound("customer intake not found".into()))
}

async fn list_customer_intakes(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    Ok(Json(json!(
        state.factory.list_customer_intakes(project).await?
    )))
}

async fn read_public_customer_sheet(
    State(state): State<AppState>,
    AxumPath(token): AxumPath<String>,
) -> Response {
    match state.factory.customer_sheet_for_link(&token).await {
        Ok(sheet) => match translated_customer_sheet(&state.factory, sheet).await {
            Ok(sheet) => public_html(render_customer_sheet(&token, &sheet)),
            Err(error) => public_customer_error(error),
        },
        Err(error) => public_customer_error(error),
    }
}

async fn answer_public_customer_decision(
    State(state): State<AppState>,
    AxumPath((token, decision_id)): AxumPath<(String, String)>,
    request: axum::extract::Request,
) -> Response {
    let decision = match parse_uuid(&decision_id, "decision") {
        Ok(id) => id,
        Err(error) => return public_api_error(error),
    };
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = match to_bytes(request.into_body(), 16 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => return public_api_error(ApiError::BadRequest("answer body is too large".into())),
    };
    let answer = if content_type.starts_with("application/x-www-form-urlencoded") {
        let fields = url::form_urlencoded::parse(&bytes)
            .into_owned()
            .collect::<Vec<_>>();
        if fields.iter().any(|(key, _)| key != "answer")
            || fields.iter().filter(|(key, _)| key == "answer").count() != 1
        {
            return public_api_error(ApiError::BadRequest("expected one `answer` field".into()));
        }
        fields
            .into_iter()
            .find(|(key, _)| key == "answer")
            .map(|(_, value)| value)
            .unwrap_or_default()
    } else if content_type.starts_with("application/json") {
        let value: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => return public_api_error(ApiError::BadRequest("invalid JSON body".into())),
        };
        let object = match body_object(value) {
            Ok(object) => object,
            Err(error) => return public_api_error(error),
        };
        if let Err(error) = reject_unknown(&object, &["answer"]) {
            return public_api_error(error);
        }
        match object.get("answer").and_then(Value::as_str) {
            Some(answer) => answer.to_owned(),
            None => {
                return public_api_error(ApiError::BadRequest("`answer` must be a string".into()))
            }
        }
    } else {
        return public_status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "expected JSON or a URL-encoded answer",
        );
    };
    match state
        .factory
        .answer_customer_decision(&token, decision, &answer)
        .await
    {
        Ok(answer) => {
            let Some(actor) = answer.event.actor_context else {
                return public_status(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "answer attribution unavailable",
                );
            };
            match state
                .factory
                .read_customer_sheet(answer.project_id, actor.sheet_id)
                .await
            {
                Ok(Some(sheet)) => match translated_customer_sheet(&state.factory, sheet).await {
                    Ok(sheet) => public_html(render_customer_sheet(&token, &sheet)),
                    Err(error) => public_customer_error(error),
                },
                Ok(None) => public_status(StatusCode::NOT_FOUND, "not found"),
                Err(error) => public_customer_error(error),
            }
        }
        Err(error) => public_customer_error(error),
    }
}

async fn submit_public_customer_intake(
    State(state): State<AppState>,
    AxumPath(token): AxumPath<String>,
    request: axum::extract::Request,
) -> Response {
    let authorization = match state.factory.authorize_customer_intake(&token).await {
        Ok(authorization) => authorization,
        Err(error) => return public_customer_error(error),
    };
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !content_type.eq_ignore_ascii_case("text/csv")
        && !content_type.to_ascii_lowercase().starts_with("text/csv;")
    {
        return public_status(StatusCode::UNSUPPORTED_MEDIA_TYPE, "expected text/csv");
    }
    let bytes = match to_bytes(request.into_body(), MAX_CUSTOMER_INTAKE_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return public_status(StatusCode::PAYLOAD_TOO_LARGE, "customer CSV exceeds 2 MiB")
        }
    };
    match state
        .factory
        .submit_customer_intake_authorized(authorization, &bytes)
        .await
    {
        Ok(result) => {
            let missing = result
                .gaps
                .iter()
                .map(|gap| format!("<li>{}</li>", escape_html(&gap.field)))
                .collect::<String>();
            public_html(format!("<!doctype html><meta charset=utf-8><title>File received</title><p>File received. {} missing fields recorded.</p><ul>{missing}</ul>", result.gaps.len()))
        }
        Err(error) => public_customer_error(error),
    }
}

async fn translated_customer_sheet(
    factory: &Factory,
    sheet: workbench_core::store::CustomerSheet,
) -> Result<workbench_core::store::CustomerSheet, Error> {
    let mut strings = Vec::new();
    for decision in &sheet.decisions {
        strings.push(decision.question.clone());
        strings.extend(decision.options.iter().map(|option| option.label.clone()));
    }
    let translation = factory
        .translate_customer_strings(&strings, &sheet.language_tag)
        .await?;
    apply_customer_translation(sheet, translation)
}

fn apply_customer_translation(
    mut sheet: workbench_core::store::CustomerSheet,
    translation: workbench_core::customer::CustomerTranslation,
) -> Result<workbench_core::store::CustomerSheet, Error> {
    let expected = sheet
        .decisions
        .iter()
        .map(|decision| 1 + decision.options.len())
        .sum::<usize>();
    if translation.strings.len() != expected {
        return Err(Error::Store(
            "customer translator returned an unexpected number of strings".into(),
        ));
    }
    let mut translated = translation.strings.into_iter();
    for decision in &mut sheet.decisions {
        decision.question = translated.next().expect("translation count checked");
        for option in &mut decision.options {
            option.label = translated.next().expect("translation count checked");
        }
    }
    sheet.language_tag = translation.language_tag;
    Ok(sheet)
}

fn render_customer_sheet(token: &str, sheet: &workbench_core::store::CustomerSheet) -> String {
    let questions = sheet
        .decisions
        .iter()
        .map(|decision| {
            let answer_state = decision.answer_state.as_deref().unwrap_or("open");
            let state = escape_html(answer_state);
            let default = decision.default_applied.as_deref().map(|value| {
                let display = decision.options.iter().find(|option| option.value == value)
                    .map(|option| option.label.as_str()).unwrap_or(value);
                format!("<p>Default: {}</p>", escape_html(display))
            }).unwrap_or_default();
            let form = if answer_state == "open" {
                let input = if decision.options.is_empty() {
                    "<textarea name=\"answer\" required maxlength=\"4000\"></textarea>".to_owned()
                } else {
                    decision.options.iter().map(|option| {
                        let checked = if decision.default_applied.as_deref() == Some(option.value.as_str()) { " checked" } else { "" };
                        format!("<label><input type=\"radio\" name=\"answer\" value=\"{}\" required{checked}>{}</label>", escape_html(&option.value), escape_html(&option.label))
                    }).collect::<String>()
                };
                format!("<form method=\"post\" action=\"/customer/sheets/{}/decisions/{}/answer\">{input}<button type=\"submit\">Submit answer</button></form>", escape_html(token), decision.decision_id)
            } else { String::new() };
            format!("<li><h2>{}</h2><p>Answer state: {state}</p>{default}{form}</li>", escape_html(&decision.question))
        })
        .collect::<String>();
    format!("<!doctype html><meta charset=utf-8><title>Questions</title><main lang=\"{}\"><h1>Questions</h1><ol>{questions}</ol></main>", escape_html(&sheet.language_tag))
}

fn public_html(body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Html(body),
    )
        .into_response()
}

fn public_status(status: StatusCode, message: &str) -> Response {
    (
        status,
        [(header::REFERRER_POLICY, "no-referrer")],
        message.to_owned(),
    )
        .into_response()
}

fn public_api_error(error: ApiError) -> Response {
    let response = error.into_response();
    let (mut parts, body) = response.into_parts();
    parts.headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Response::from_parts(parts, body)
}

fn public_customer_error(error: workbench_core::Error) -> Response {
    if let workbench_core::Error::RateLimited { retry_after } = error {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [
                (header::RETRY_AFTER, retry_after.to_string()),
                (header::REFERRER_POLICY, "no-referrer".into()),
            ],
            Json(json!({"error":"rate limited"})),
        )
            .into_response();
    }
    if matches!(
        error,
        workbench_core::Error::Config(_) | workbench_core::Error::WorkItemNotFound(_)
    ) {
        return public_status(StatusCode::NOT_FOUND, "not found");
    }
    public_api_error(ApiError::from(error))
}

async fn create_org(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["name"])?;
    let name = match object.get("name") {
        None => None,
        Some(Value::String(name)) => Some(name.as_str()),
        Some(_) => return Err(ApiError::BadRequest("`name` must be a string".into())),
    };
    let org = state
        .factory
        .create_org(name, &actor.subject, &actor.username)
        .await?;
    Ok((StatusCode::CREATED, Json(json!(org))))
}

async fn list_orgs(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    let orgs = state.factory.list_orgs(&actor.subject).await?;
    Ok(Json(json!(orgs)))
}

async fn get_org(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    let org = state
        .factory
        .get_org(id, &actor.subject)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("org not found: {id}")))?;
    Ok(Json(json!(org)))
}

async fn rename_org(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    let name = parse_rename_body(extract_body(body)?)?;
    let org = state
        .factory
        .rename_org(id, &actor.subject, &name)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("org not found: {id}")))?;
    Ok(Json(json!(org)))
}

async fn delete_org(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    if !state.factory.soft_delete_org(id, &actor.subject).await? {
        return Err(ApiError::NotFound(format!("org not found: {id}")));
    }
    Ok(Json(json!({"deleted": true})))
}

async fn list_members(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    Ok(Json(json!(
        state.factory.list_memberships(id, &actor.subject).await?
    )))
}

async fn update_member(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath((org_id, subject)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["role"])?;
    let role = required_string(&object, "role")?;
    let role = Role::parse(&role).ok_or_else(|| ApiError::BadRequest("invalid role".into()))?;
    let membership = state
        .factory
        .change_membership_role(id, &actor.subject, &subject, role)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("member not found: {subject}")))?;
    Ok(Json(json!(membership)))
}

async fn remove_member(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath((org_id, subject)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    if !state
        .factory
        .remove_membership(id, &actor.subject, &subject)
        .await?
    {
        return Err(ApiError::NotFound(format!("member not found: {subject}")));
    }
    Ok(Json(json!({"deleted": true})))
}

async fn create_invite(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<CreatedInvite>), ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["role"])?;
    let role = match object.get("role") {
        None => Role::Member,
        Some(Value::String(value)) => Role::parse(value)
            .filter(|role| *role != Role::Owner)
            .ok_or_else(|| ApiError::BadRequest("invite role must be member or admin".into()))?,
        Some(_) => return Err(ApiError::BadRequest("`role` must be a string".into())),
    };
    let invite = state
        .factory
        .create_invite(id, &actor.subject, role)
        .await?;
    Ok((StatusCode::CREATED, Json(invite)))
}

async fn list_invites(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&org_id, "org")?;
    Ok(Json(json!(
        state.factory.list_invites(id, &actor.subject).await?
    )))
}

async fn delete_invite(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath((org_id, invite_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let invite_id = parse_uuid(&invite_id, "invite")?;
    if !state
        .factory
        .revoke_invite(org_id, &actor.subject, invite_id)
        .await?
    {
        return Err(ApiError::NotFound(format!("invite not found: {invite_id}")));
    }
    Ok(Json(json!({"deleted": true})))
}

async fn accept_invite(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(token): AxumPath<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let membership = state
        .factory
        .redeem_invite(&token, &actor.subject, &actor.username)
        .await?;
    Ok((StatusCode::CREATED, Json(json!(membership))))
}

async fn create_token(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<CreatedApiToken>), ApiError> {
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["name"])?;
    let name = required_string(&object, "name")?;
    let token = state
        .factory
        .create_api_token(&actor.subject, &actor.username, &name)
        .await?;
    Ok((StatusCode::CREATED, Json(token)))
}

async fn list_tokens(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        state.factory.list_api_tokens(&actor.subject).await?
    )))
}

async fn delete_token(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_uuid(&id, "token")?;
    if !state.factory.revoke_api_token(&actor.subject, id).await? {
        return Err(ApiError::NotFound(format!("token not found: {id}")));
    }
    Ok(Json(json!({"deleted": true})))
}

fn require_operator(group: Option<&str>, identity: Option<&Identity>) -> Result<(), ApiError> {
    if group.is_some_and(|group| {
        identity.is_some_and(|identity| identity.groups.iter().any(|g| g == group))
    }) {
        Ok(())
    } else {
        Err(ApiError::NotFound("not found".into()))
    }
}

async fn list_workers(
    State(state): State<AppState>,
    identity: Option<Extension<Identity>>,
) -> Result<Json<Value>, ApiError> {
    require_operator(state.operator_group.as_deref(), identity.as_deref())?;
    Ok(Json(json!(state.factory.list_workers().await?)))
}

async fn create_worker(
    State(state): State<AppState>,
    identity: Option<Extension<Identity>>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<WorkerIdentity>), ApiError> {
    require_operator(state.operator_group.as_deref(), identity.as_deref())?;
    let object = body_object(extract_body(body)?)?;
    reject_unknown(&object, &["name"])?;
    let worker = state
        .factory
        .create_worker(&required_string(&object, "name")?)
        .await?;
    Ok((StatusCode::CREATED, Json(worker)))
}

async fn issue_worker_token(
    State(state): State<AppState>,
    identity: Option<Extension<Identity>>,
    AxumPath(worker_id): AxumPath<String>,
) -> Result<(StatusCode, Json<CreatedWorkerToken>), ApiError> {
    require_operator(state.operator_group.as_deref(), identity.as_deref())?;
    let worker_id = parse_uuid(&worker_id, "worker")?;
    let token = state
        .factory
        .issue_worker_token(worker_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("worker not found".into()))?;
    Ok((StatusCode::CREATED, Json(token)))
}

async fn revoke_worker_token(
    State(state): State<AppState>,
    identity: Option<Extension<Identity>>,
    AxumPath((worker_id, token_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    require_operator(state.operator_group.as_deref(), identity.as_deref())?;
    let worker_id = parse_uuid(&worker_id, "worker")?;
    let token_id = parse_uuid(&token_id, "token")?;
    if !state
        .factory
        .revoke_worker_token(worker_id, token_id)
        .await?
    {
        return Err(ApiError::NotFound("worker token not found".into()));
    }
    Ok(Json(json!({"deleted": true})))
}

const WORKER_LEASE_TTL_SECS: i64 = 90;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerLeaseRef {
    attempt_id: Uuid,
    fencing_value: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerReport {
    attempt_id: Uuid,
    fencing_value: i64,
    stage: String,
    message: String,
    #[serde(default)]
    agent_result: Option<workbench_core::AgentResult>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactMetadataQuery {
    attempt_id: Uuid,
    fencing_value: i64,
}

fn worker_claim(
    lease_id: &str,
    reference: &WorkerLeaseRef,
    worker: &WorkerIdentity,
) -> Result<LeaseClaim, ApiError> {
    Ok(LeaseClaim {
        id: parse_uuid(lease_id, "lease")?,
        attempt_id: reference.attempt_id,
        worker_id: worker.id,
        fencing_value: reference.fencing_value,
    })
}

fn extract_typed_body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    body.map(|Json(value)| value)
        .map_err(|rejection| ApiError::BadRequest(rejection.body_text()))
}

async fn worker_lease(
    State(state): State<AppState>,
    Extension(worker): Extension<WorkerIdentity>,
) -> Result<Json<Value>, ApiError> {
    let leased = state
        .factory
        .lease_next_attempt(worker.id, WORKER_LEASE_TTL_SECS)
        .await?;
    let response = match leased {
        Some((attempt, lease)) => {
            let source = match state.factory.worker_source_snapshot(attempt.id).await {
                Ok(source) => source,
                Err(error) => {
                    let claim = LeaseClaim::from(&lease);
                    state
                        .factory
                        .fail_worker_source_snapshot(&claim, error.to_string())
                        .await?;
                    return Err(ApiError::Internal(format!(
                        "source snapshot failed and the attempt was marked failed: {error}"
                    )));
                }
            };
            let validation_source = source.clone();
            let artifact_max_bytes = state.artifact_max_bytes;
            tokio::task::spawn_blocking(move || {
                workbench_adapters::validate_artifact_archive(
                    &validation_source,
                    artifact_max_bytes,
                    artifact_max_bytes,
                )
            })
            .await
            .map_err(|error| {
                ApiError::Internal(format!("source archive validation task failed: {error}"))
            })?
            .map_err(|error| ApiError::Internal(error.to_string()))?;
            let digest = hex::encode(Sha256::digest(&source));
            json!({
                "lease": lease,
                "attempt": attempt,
                "source_archive": base64::engine::general_purpose::STANDARD.encode(source),
                "source_digest": digest
            })
        }
        None => {
            json!({"lease": null, "attempt": null, "source_archive": null, "source_digest": null})
        }
    };
    Ok(Json(response))
}

async fn worker_heartbeat(
    State(state): State<AppState>,
    Extension(worker): Extension<WorkerIdentity>,
    AxumPath(lease_id): AxumPath<String>,
    body: Result<Json<WorkerLeaseRef>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let claim = worker_claim(&lease_id, &extract_typed_body(body)?, &worker)?;
    let lease = state
        .factory
        .heartbeat_lease(&claim, WORKER_LEASE_TTL_SECS)
        .await?
        .ok_or_else(|| ApiError::Conflict("lease is foreign, expired, or stale".into()))?;
    Ok(Json(json!({"lease": lease})))
}

async fn worker_report(
    State(state): State<AppState>,
    Extension(worker): Extension<WorkerIdentity>,
    AxumPath(lease_id): AxumPath<String>,
    body: Result<Json<WorkerReport>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let report = extract_typed_body(body)?;
    if report.message.trim().is_empty() || report.message.chars().count() > 4000 {
        return Err(ApiError::BadRequest(
            "message must contain 1 to 4000 characters".into(),
        ));
    }
    let reference = WorkerLeaseRef {
        attempt_id: report.attempt_id,
        fencing_value: report.fencing_value,
    };
    let claim = worker_claim(&lease_id, &reference, &worker)?;
    let stage = Stage::parse(&report.stage)
        .ok_or_else(|| ApiError::Conflict("worker report has an invalid stage".into()))?;
    if report.error.is_some() && stage != Stage::Failed {
        return Err(ApiError::BadRequest(
            "error is only valid for a failed report".into(),
        ));
    }
    let attempt = state
        .factory
        .report_for_lease(
            &claim,
            stage,
            report.message,
            report.agent_result,
            report.error,
        )
        .await?
        .ok_or_else(|| ApiError::Conflict("lease is foreign, expired, stale, or invalid".into()))?;
    Ok(Json(json!({"attempt": attempt})))
}

async fn worker_get_artifact(
    State(state): State<AppState>,
    Extension(worker): Extension<WorkerIdentity>,
    AxumPath((lease_id, kind)): AxumPath<(String, String)>,
    Query(query): Query<ArtifactMetadataQuery>,
) -> Result<Json<AttemptArtifactMetadata>, ApiError> {
    validate_artifact_kind(&kind)?;
    let claim = worker_claim(
        &lease_id,
        &WorkerLeaseRef {
            attempt_id: query.attempt_id,
            fencing_value: query.fencing_value,
        },
        &worker,
    )?;
    let metadata = state
        .factory
        .get_artifact_metadata_for_lease(&claim, &kind)
        .await?
        .ok_or_else(|| ApiError::NotFound("artifact metadata not found".into()))?;
    Ok(Json(metadata))
}

async fn worker_put_artifact(
    State(state): State<AppState>,
    Extension(worker): Extension<WorkerIdentity>,
    AxumPath((lease_id, kind)): AxumPath<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    validate_artifact_kind(&kind)?;
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/gzip")
    {
        return Err(ApiError::BadRequest(
            "artifact uploads must use application/gzip".into(),
        ));
    }
    let attempt_id = headers
        .get("x-workbench-attempt-id")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::BadRequest("x-workbench-attempt-id is required".into()))?;
    let attempt_id = parse_uuid(attempt_id, "attempt")?;
    let fencing_value = headers
        .get("x-workbench-fencing-value")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| ApiError::BadRequest("x-workbench-fencing-value must be positive".into()))?;
    let digest = headers
        .get("x-workbench-sha256")
        .and_then(|value| value.to_str().ok())
        .map(str::to_ascii_lowercase)
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| {
            ApiError::BadRequest("x-workbench-sha256 must be a SHA-256 digest".into())
        })?;
    let claim = worker_claim(
        &lease_id,
        &WorkerLeaseRef {
            attempt_id,
            fencing_value,
        },
        &worker,
    )?;
    if !state.factory.validate_worker_lease(&claim).await? {
        return Err(ApiError::Conflict(
            "lease is foreign, expired, or stale".into(),
        ));
    }
    let bytes = to_bytes(body, state.artifact_max_bytes)
        .await
        .map_err(|_| {
            ApiError::BadRequest("artifact archive exceeds the compressed size limit".into())
        })?;
    if digest != hex::encode(Sha256::digest(&bytes)) {
        return Err(ApiError::BadRequest(
            "artifact SHA-256 digest does not match the request body".into(),
        ));
    }
    let validation_bytes = bytes.clone();
    let artifact_max_bytes = state.artifact_max_bytes;
    tokio::task::spawn_blocking(move || {
        workbench_adapters::validate_artifact_archive(
            &validation_bytes,
            artifact_max_bytes,
            artifact_max_bytes,
        )
    })
    .await
    .map_err(|error| ApiError::Internal(format!("artifact validation task failed: {error}")))?
    .map_err(|error| ApiError::BadRequest(error.to_string()))?;
    let artifact_dir = state.artifact_dir.join(attempt_id.to_string());
    tokio::fs::create_dir_all(&artifact_dir)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let final_path = artifact_dir.join(format!("{digest}.tar.gz"));
    let temporary_path = artifact_dir.join(format!(".{digest}-{}.tmp", Uuid::new_v4()));
    if let Err(error) = tokio::fs::write(&temporary_path, &bytes).await {
        let _ = tokio::fs::remove_file(&temporary_path).await;
        return Err(ApiError::Internal(error.to_string()));
    }
    if let Err(error) = tokio::fs::rename(&temporary_path, &final_path).await {
        let _ = tokio::fs::remove_file(&temporary_path).await;
        return Err(ApiError::Internal(error.to_string()));
    }

    let storage_key = format!("artifacts/{attempt_id}/{digest}.tar.gz");
    if !state
        .factory
        .put_artifact_metadata_for_lease(&claim, &kind, &digest, bytes.len() as i64, &storage_key)
        .await?
    {
        return Err(ApiError::Conflict(
            "lease is foreign, expired, or stale".into(),
        ));
    }
    if kind == "source" {
        state
            .factory
            .commit_worker_source(attempt_id, &bytes, state.artifact_max_bytes)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"accepted": true, "kind": kind, "digest": digest, "byte_size": bytes.len()})),
    ))
}

fn validate_artifact_kind(kind: &str) -> Result<(), ApiError> {
    if matches!(kind, "source" | "build") {
        Ok(())
    } else {
        Err(ApiError::BadRequest(
            "artifact kind must be source or build".into(),
        ))
    }
}

async fn worker_release(
    State(state): State<AppState>,
    Extension(worker): Extension<WorkerIdentity>,
    AxumPath(lease_id): AxumPath<String>,
    body: Result<Json<WorkerLeaseRef>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let claim = worker_claim(&lease_id, &extract_typed_body(body)?, &worker)?;
    let build_metadata = state
        .factory
        .get_artifact_metadata_for_lease(&claim, "build")
        .await?;
    let mut restored = None;
    let mut artifact_error = None;
    if let Some(metadata) = build_metadata {
        let archive_path = state
            .artifact_dir
            .join(claim.attempt_id.to_string())
            .join(format!("{}.tar.gz", metadata.digest));
        match tokio::fs::read(&archive_path).await {
            Ok(bytes) => {
                let artifact_dir = tempfile::Builder::new()
                    .prefix("workbench-worker-build-")
                    .tempdir()
                    .map_err(|error| ApiError::Internal(error.to_string()))?;
                let restore_path = artifact_dir.path().to_path_buf();
                let digest = metadata.digest;
                let artifact_max_bytes = state.artifact_max_bytes;
                match tokio::task::spawn_blocking(move || {
                    workbench_adapters::restore_build_artifact(
                        &bytes,
                        &restore_path,
                        &digest,
                        artifact_max_bytes,
                    )
                    .map(|artifact| (artifact, artifact_dir))
                })
                .await
                {
                    Ok(Ok(artifact)) => restored = Some(artifact),
                    Ok(Err(error)) => artifact_error = Some(error.to_string()),
                    Err(error) => {
                        artifact_error = Some(format!("artifact restore task failed: {error}"))
                    }
                }
            }
            Err(error) => {
                artifact_error = Some(format!(
                    "accepted build artifact could not be read: {error}"
                ))
            }
        }
    }
    if !state
        .factory
        .release_worker_lease(&claim, restored, artifact_error)
        .await?
    {
        return Err(ApiError::Conflict(
            "lease is foreign, expired, or stale".into(),
        ));
    }
    Ok(Json(json!({"released": true})))
}

async fn health(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let counts = state.factory.counts().await?;
    Ok(Json(BuildInfo::CURRENT.health(counts)))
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
    let public = factory.public().clone();
    let receiver = factory.subscribe();
    let seq = factory.current_sequence();

    let initial = tokio_stream::once(Ok::<_, Infallible>(live_frame(
        "resync",
        seq,
        json!({ "seq": seq }),
    )));
    let changes = BroadcastStream::new(receiver).map(move |item| {
        Ok::<_, Infallible>(event_frame(item, factory.current_sequence(), &public))
    });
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
    public: &PublicView,
) -> Bytes {
    match item {
        Ok(event) => live_frame(event.name(), event.seq, public.event_payload(&event.event)),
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PersonaBody {
    name: String,
    role: String,
    #[serde(default)]
    goals: Vec<String>,
    #[serde(default)]
    pains: Vec<String>,
    #[serde(default)]
    constraints: Vec<String>,
}
impl From<PersonaBody> for PersonaContent {
    fn from(v: PersonaBody) -> Self {
        Self {
            name: v.name,
            role: v.role,
            goals: v.goals,
            pains: v.pains,
            constraints: v.constraints,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatePersonaBody {
    name: String,
    role: String,
    #[serde(default)]
    goals: Vec<String>,
    #[serde(default)]
    pains: Vec<String>,
    #[serde(default)]
    constraints: Vec<String>,
    base_version: i32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AttachPersonaBody {
    pub(crate) persona_id: Uuid,
    pub(crate) version: Option<i32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoryBody {
    pub(crate) persona_id: Uuid,
    pub(crate) title: String,
    pub(crate) as_a: String,
    pub(crate) i_want: String,
    pub(crate) so_that: String,
    pub(crate) acceptance_criteria: Vec<String>,
    pub(crate) priority: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct StoryPatchBody {
    persona_id: Option<Uuid>,
    title: Option<String>,
    as_a: Option<String>,
    i_want: Option<String>,
    so_that: Option<String>,
    acceptance_criteria: Option<Vec<String>>,
    priority: Option<String>,
}
impl TryFrom<StoryBody> for UserStoryContent {
    type Error = ApiError;
    fn try_from(v: StoryBody) -> Result<Self, Self::Error> {
        let priority = Priority::parse(v.priority.as_deref().unwrap_or("should"))
            .filter(|p| matches!(p, Priority::Must | Priority::Should | Priority::Could))
            .ok_or_else(|| {
                ApiError::BadRequest("story priority must be must, should or could".into())
            })?;
        Ok(Self {
            persona_id: v.persona_id,
            title: v.title,
            as_a: v.as_a,
            i_want: v.i_want,
            so_that: v.so_that,
            acceptance_criteria: v.acceptance_criteria,
            priority,
        })
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobBody {
    pub(crate) persona_id: Option<Uuid>,
    pub(crate) situation: String,
    pub(crate) motivation: String,
    pub(crate) outcome: String,
    pub(crate) workaround: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct JobPatchBody {
    #[serde(default, deserialize_with = "deserialize_present")]
    persona_id: Option<Option<Uuid>>,
    situation: Option<String>,
    motivation: Option<String>,
    outcome: Option<String>,
    #[serde(default, deserialize_with = "deserialize_present")]
    workaround: Option<Option<String>>,
}

fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}
impl From<JobBody> for JobContent {
    fn from(v: JobBody) -> Self {
        Self {
            persona_id: v.persona_id,
            situation: v.situation,
            motivation: v.motivation,
            outcome: v.outcome,
            workaround: v.workaround,
        }
    }
}

pub(crate) fn decode_body<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, ApiError> {
    serde_json::from_value(value)
        .map_err(|error| ApiError::BadRequest(format!("malformed request body: {error}")))
}

async fn require_org_member(state: &AppState, org_id: Uuid, subject: &str) -> Result<(), ApiError> {
    if state.factory.get_org(org_id, subject).await?.is_some() {
        Ok(())
    } else {
        Err(ApiError::NotFound(format!("org not found: {org_id}")))
    }
}

async fn list_personas(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath(org): AxumPath<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Vec<Persona>>, ApiError> {
    let org = parse_uuid(&org, "org")?;
    require_org_member(&s, org, &a.subject).await?;
    let include_archived = match q.get("include_archived").map(String::as_str) {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(ApiError::BadRequest(
                "include_archived must be true or false".into(),
            ))
        }
    };
    Ok(Json(
        s.factory
            .search_personas(
                org,
                q.get("query").map(String::as_str),
                include_archived,
                i64::MAX,
            )
            .await?,
    ))
}
async fn create_persona(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath(org): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Persona>), ApiError> {
    let org = parse_uuid(&org, "org")?;
    require_org_member(&s, org, &a.subject).await?;
    let v: PersonaBody = decode_body(extract_body(body)?)?;
    Ok((
        StatusCode::CREATED,
        Json(
            s.factory
                .create_persona(org, v.into(), &a.subject, Origin::Human)
                .await?,
        ),
    ))
}
async fn get_persona(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((org, id)): AxumPath<(String, String)>,
) -> Result<Json<Persona>, ApiError> {
    let org = parse_uuid(&org, "org")?;
    let id = parse_uuid(&id, "persona")?;
    require_org_member(&s, org, &a.subject).await?;
    s.factory
        .get_persona(org, id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("persona not found: {id}")))
}
async fn update_persona(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((org, id)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Persona>, ApiError> {
    let org = parse_uuid(&org, "org")?;
    let id = parse_uuid(&id, "persona")?;
    require_org_member(&s, org, &a.subject).await?;
    let v: UpdatePersonaBody = decode_body(extract_body(body)?)?;
    let content = PersonaContent {
        name: v.name,
        role: v.role,
        goals: v.goals,
        pains: v.pains,
        constraints: v.constraints,
    };
    Ok(Json(
        s.factory
            .update_persona(org, id, v.base_version, content, &a.subject)
            .await?,
    ))
}
async fn archive_persona(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((org, id)): AxumPath<(String, String)>,
) -> Result<Json<Persona>, ApiError> {
    let org = parse_uuid(&org, "org")?;
    let id = parse_uuid(&id, "persona")?;
    require_org_member(&s, org, &a.subject).await?;
    Ok(Json(s.factory.archive_persona(org, id, &a.subject).await?))
}
async fn get_persona_version(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((org, id, version)): AxumPath<(String, String, String)>,
) -> Result<Json<PersonaVersion>, ApiError> {
    let org = parse_uuid(&org, "org")?;
    let id = parse_uuid(&id, "persona")?;
    let version = version
        .parse::<i32>()
        .map_err(|_| ApiError::BadRequest("version must be an integer".into()))?;
    require_org_member(&s, org, &a.subject).await?;
    s.factory
        .get_persona_version(org, id, version)
        .await?
        .map(Json)
        .ok_or_else(|| {
            ApiError::NotFound(format!("persona version not found: {id} version {version}"))
        })
}
async fn get_roster(
    State(s): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<RosterEntry>>, ApiError> {
    Ok(Json(
        s.factory
            .list_project_roster(parse_uuid(&id, "project")?)
            .await?,
    ))
}
async fn attach_persona(
    State(s): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<RosterEntry>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let v: AttachPersonaBody = decode_body(extract_body(body)?)?;
    let (entry, created) = s
        .factory
        .attach_persona(project, v.persona_id, v.version)
        .await?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(entry),
    ))
}
async fn detach_persona(
    State(s): State<AppState>,
    AxumPath((id, pid)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    s.factory
        .detach_persona(parse_uuid(&id, "project")?, parse_uuid(&pid, "persona")?)
        .await?;
    Ok(Json(json!({"deleted":true})))
}
async fn list_stories(
    State(s): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<UserStory>>, ApiError> {
    Ok(Json(
        s.factory
            .list_user_stories(parse_uuid(&id, "project")?)
            .await?,
    ))
}
async fn create_story(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<UserStory>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let v: StoryBody = decode_body(extract_body(body)?)?;
    Ok((
        StatusCode::CREATED,
        Json(
            s.factory
                .create_user_story(project, v.try_into()?, &a.subject)
                .await?,
        ),
    ))
}
async fn update_story(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((id, sid)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<UserStory>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let sid = parse_uuid(&sid, "story")?;
    let v: StoryPatchBody = decode_body(extract_body(body)?)?;
    let current = s
        .factory
        .list_user_stories(project)
        .await?
        .into_iter()
        .find(|story| story.id == sid)
        .ok_or_else(|| ApiError::NotFound(format!("user story not found: {sid}")))?;
    let content = UserStoryContent {
        persona_id: v.persona_id.unwrap_or(current.persona_id),
        title: v.title.unwrap_or(current.title),
        as_a: v.as_a.unwrap_or(current.as_a),
        i_want: v.i_want.unwrap_or(current.i_want),
        so_that: v.so_that.unwrap_or(current.so_that),
        acceptance_criteria: v.acceptance_criteria.unwrap_or(current.acceptance_criteria),
        priority: Priority::parse(v.priority.as_deref().unwrap_or(current.priority.as_str()))
            .filter(|priority| {
                matches!(
                    priority,
                    Priority::Must | Priority::Should | Priority::Could
                )
            })
            .ok_or_else(|| {
                ApiError::BadRequest("story priority must be must, should or could".into())
            })?,
    };
    Ok(Json(
        s.factory
            .update_user_story(project, sid, content, &a.subject)
            .await?,
    ))
}
async fn archive_story(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((id, sid)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    s.factory
        .archive_user_story(
            parse_uuid(&id, "project")?,
            parse_uuid(&sid, "story")?,
            &a.subject,
        )
        .await?;
    Ok(Json(json!({"deleted":true})))
}
async fn list_jobs(
    State(s): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<Job>>, ApiError> {
    Ok(Json(
        s.factory.list_jobs(parse_uuid(&id, "project")?).await?,
    ))
}
async fn create_job(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Job>), ApiError> {
    let p = parse_uuid(&id, "project")?;
    let v: JobBody = decode_body(extract_body(body)?)?;
    Ok((
        StatusCode::CREATED,
        Json(s.factory.create_job(p, v.into(), &a.subject).await?),
    ))
}
async fn update_job(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((id, jid)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Job>, ApiError> {
    let p = parse_uuid(&id, "project")?;
    let jid = parse_uuid(&jid, "job")?;
    let v: JobPatchBody = decode_body(extract_body(body)?)?;
    let current = s
        .factory
        .list_jobs(p)
        .await?
        .into_iter()
        .find(|job| job.id == jid)
        .ok_or_else(|| ApiError::NotFound(format!("job not found: {jid}")))?;
    let content = JobContent {
        persona_id: v.persona_id.unwrap_or(current.persona_id),
        situation: v.situation.unwrap_or(current.situation),
        motivation: v.motivation.unwrap_or(current.motivation),
        outcome: v.outcome.unwrap_or(current.outcome),
        workaround: v.workaround.unwrap_or(current.workaround),
    };
    Ok(Json(
        s.factory.update_job(p, jid, content, &a.subject).await?,
    ))
}
async fn archive_job(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath((id, jid)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    s.factory
        .archive_job(
            parse_uuid(&id, "project")?,
            parse_uuid(&jid, "job")?,
            &a.subject,
        )
        .await?;
    Ok(Json(json!({"deleted":true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerDecisionRequest {
    answer: String,
    #[serde(default)]
    action: Option<workbench_core::domain::DecisionAnswerAction>,
    #[serde(default)]
    work_items: Vec<workbench_core::domain::DecisionWorkItemDraft>,
    #[serde(default)]
    operations: Vec<Value>,
}

#[derive(Serialize)]
struct DecisionAnswerResponse {
    #[serde(flatten)]
    event: workbench_core::DecisionAnswerEvent,
    attempt: Option<workbench_core::Attempt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkflowPolicyPatch {
    spec: Option<workbench_core::GateSetting>,
    preview: Option<workbench_core::GateSetting>,
    #[serde(rename = "operator-review")]
    operator_review: Option<workbench_core::GateSetting>,
    promote: Option<workbench_core::GateSetting>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerDecisionsRequest {
    decision_ids: Vec<Uuid>,
    kind: String,
}

async fn get_decision_inbox(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<workbench_core::store::DecisionInbox>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    Ok(Json(
        state
            .factory
            .decision_inbox(org_id, &actor.subject, true)
            .await?,
    ))
}

async fn get_decision_history(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath((org_id, decision_id)): AxumPath<(String, String)>,
) -> Result<Json<workbench_core::store::DecisionHistory>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let decision_id = parse_uuid(&decision_id, "decision")?;
    Ok(Json(
        state
            .factory
            .decision_history(org_id, &actor.subject, decision_id)
            .await?,
    ))
}

async fn answer_decision(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath((org_id, decision_id)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<DecisionAnswerResponse>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let decision_id = parse_uuid(&decision_id, "decision")?;
    let request: AnswerDecisionRequest = serde_json::from_value(extract_body(body)?)
        .map_err(|error| ApiError::BadRequest(format!("invalid answer body: {error}")))?;
    let result =
        if request.action == Some(workbench_core::domain::DecisionAnswerAction::DiscoveryBatch) {
            let project_id = state
                .factory
                .decision_project_id(org_id, &actor.subject, decision_id)
                .await?;
            let operations = crate::discovery::parse_discovery_batch(
                &state.factory,
                &actor,
                project_id,
                json!({"operations": request.operations}),
                true,
            )
            .await?;
            state
                .factory
                .answer_decision_with_discovery_operations(
                    org_id,
                    &actor.subject,
                    decision_id,
                    &request.answer,
                    request.action,
                    &request.work_items,
                    &operations,
                )
                .await?
        } else {
            if !request.operations.is_empty() {
                return Err(ApiError::BadRequest(
                    "`operations` require the discovery_batch action".into(),
                ));
            }
            state
                .factory
                .answer_decision(
                    org_id,
                    &actor.subject,
                    decision_id,
                    &request.answer,
                    request.action,
                    &request.work_items,
                )
                .await?
        };
    Ok(Json(DecisionAnswerResponse {
        event: result.event,
        attempt: result.attempt,
    }))
}

async fn get_workflow_policy(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<workbench_core::WorkflowPolicy>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    state
        .factory
        .workflow_policy(org_id, &actor.subject)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::from(Error::OrgNotFound(org_id)))
}

async fn update_workflow_policy(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<workbench_core::WorkflowPolicy>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let value = extract_body(body)?;
    let object = value
        .as_object()
        .ok_or_else(|| ApiError::BadRequest("workflow policy patch must be an object".into()))?;
    if object.values().any(Value::is_null) {
        return Err(ApiError::BadRequest(
            "workflow policy values cannot be null".into(),
        ));
    }
    let patch: WorkflowPolicyPatch = serde_json::from_value(value)
        .map_err(|error| ApiError::BadRequest(format!("invalid workflow policy: {error}")))?;
    Ok(Json(
        state
            .factory
            .update_workflow_policy(
                org_id,
                &actor,
                workbench_core::WorkflowPolicyPatch {
                    spec: patch.spec,
                    preview: patch.preview,
                    operator_review: patch.operator_review,
                    promote: patch.promote,
                },
            )
            .await?,
    ))
}

async fn get_project_workflow_gates(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::WorkflowSettings>, ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    Ok(Json(
        state
            .factory
            .workflow_settings_for_subject(project_id, &actor.subject)
            .await?,
    ))
}

async fn update_project_workflow_gates(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<workbench_core::WorkflowSettings>, ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    let body = extract_body(body)?;
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::BadRequest("workflow gate patch must be an object".into()))?;
    let mut patch = workbench_core::ProjectWorkflowGatePatch::default();
    for (name, value) in object {
        let parsed = if value.is_null() {
            None
        } else if let Some(enabled) = value.as_bool() {
            Some(enabled)
        } else {
            return Err(ApiError::BadRequest(format!(
                "workflow gate {name} must be a boolean or null"
            )));
        };
        match name.as_str() {
            "spec" => patch.spec = Some(parsed),
            "preview" => patch.preview = Some(parsed),
            "operator-review" => patch.operator_review = Some(parsed),
            "promote" => patch.promote = Some(parsed),
            _ => {
                return Err(ApiError::BadRequest(format!(
                    "unknown workflow gate {name}"
                )))
            }
        }
    }
    Ok(Json(
        state
            .factory
            .update_project_workflow_overrides(project_id, &actor, patch)
            .await?,
    ))
}

async fn answer_decisions(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Vec<workbench_core::DecisionAnswerEvent>>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let request: AnswerDecisionsRequest = serde_json::from_value(extract_body(body)?)
        .map_err(|error| ApiError::BadRequest(format!("invalid bulk answer body: {error}")))?;
    Ok(Json(
        state
            .factory
            .answer_decisions(org_id, &actor.subject, &request.decision_ids, &request.kind)
            .await?,
    ))
}

async fn get_discovery(
    State(s): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<crate::discovery::DiscoveryView>, ApiError> {
    let (view, _) =
        crate::discovery::discovery_view(&s.factory, parse_uuid(&id, "project")?).await?;
    Ok(Json(view))
}
async fn list_discovery_revisions(
    State(s): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<DiscoveryRevision>>, ApiError> {
    Ok(Json(
        s.factory
            .list_discovery_revisions(parse_uuid(&id, "project")?)
            .await?,
    ))
}
async fn get_discovery_revision(
    State(s): State<AppState>,
    AxumPath((id, c)): AxumPath<(String, String)>,
) -> Result<Json<DiscoveryRevision>, ApiError> {
    let p = parse_uuid(&id, "project")?;
    let c = c
        .parse::<i64>()
        .map_err(|_| ApiError::BadRequest("counter must be an integer".into()))?;
    s.factory
        .get_discovery_revision(p, c)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("discovery revision not found: {c}")))
}
async fn approve_discovery_revision(
    State(s): State<AppState>,
    Extension(a): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
) -> Result<(StatusCode, Json<DiscoveryRevision>), ApiError> {
    let p = parse_uuid(&id, "project")?;
    let (r, created) = s.factory.approve_discovery_revision(p, &a.subject).await?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(r),
    ))
}
async fn write_discovery_batch(
    State(s): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let value = extract_body(body)?;
    Ok(Json(
        crate::discovery::apply_discovery_batch(&s.factory, &actor, project, value).await?,
    ))
}

async fn create_project(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<workbench_core::Project>), ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let (name, repository_url) = parse_project_body(extract_body(body)?)?;
    let project = match repository_url.as_deref() {
        Some(url) => {
            state
                .factory
                .create_project_from_repository(org_id, &actor.subject, Some(&name), url)
                .await?
        }
        None => {
            state
                .factory
                .create_project(org_id, &actor.subject, Some(&name))
                .await?
        }
    };
    Ok((
        StatusCode::CREATED,
        Json(state.factory.public().project(&project)),
    ))
}

async fn list_projects(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    AxumPath(org_id): AxumPath<String>,
) -> Result<Json<Vec<workbench_core::Project>>, ApiError> {
    let org_id = parse_uuid(&org_id, "org")?;
    let projects = state
        .factory
        .list_projects_in_org(org_id, &actor.subject)
        .await?;
    Ok(Json(state.factory.public().projects(&projects)))
}

async fn get_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::Project>, ApiError> {
    let id = parse_uuid(&id, "project")?;
    let project = state.factory.get_project(id).await?;
    Ok(Json(state.factory.public().project(&project)))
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
    let project = state.factory.rename_project(project_id, &name).await?;
    Ok(Json(state.factory.public().project(&project)))
}

async fn delete_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::Project>, ApiError> {
    let project_id = parse_uuid(&id, "project")?;
    let project = state.factory.delete_project(project_id).await?;
    Ok(Json(state.factory.public().project(&project)))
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

async fn overview(
    State(state): State<AppState>,
) -> Result<Json<workbench_core::Overview>, ApiError> {
    Ok(Json(state.factory.overview().await?))
}

async fn get_board(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<workbench_core::Board>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    Ok(Json(state.factory.board(project).await?))
}

async fn create_stage(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<workbench_core::BoardStage>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let input = parse_create_stage(extract_body(body)?)?;
    let stage = state
        .factory
        .create_stage(
            project,
            &input.name,
            input.auto_start,
            input.on_success_stage_id,
            input.max_retries,
            input.position,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(stage)))
}

async fn update_stage(
    State(state): State<AppState>,
    AxumPath((id, stage_id)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<workbench_core::BoardStage>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let stage = parse_uuid(&stage_id, "stage")?;
    let patch = parse_update_stage(extract_body(body)?)?;
    Ok(Json(
        state.factory.update_stage(project, stage, patch).await?,
    ))
}

async fn delete_stage(
    State(state): State<AppState>,
    AxumPath((id, stage_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let stage = parse_uuid(&stage_id, "stage")?;
    state.factory.delete_stage(project, stage).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn create_work_item(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<workbench_core::WorkItem>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let input = parse_create_work_item(extract_body(body)?)?;
    let item = state.factory.create_work_item(project, input).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

async fn get_work_item(
    State(state): State<AppState>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
) -> Result<Json<workbench_core::WorkItemDetail>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let item = parse_uuid(&item_id, "work item")?;
    Ok(Json(state.factory.work_item(project, item).await?))
}

async fn update_work_item(
    State(state): State<AppState>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<workbench_core::WorkItem>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let item = parse_uuid(&item_id, "work item")?;
    let patch = parse_update_work_item(extract_body(body)?)?;
    Ok(Json(
        state.factory.update_work_item(project, item, patch).await?,
    ))
}

async fn move_work_item(
    State(state): State<AppState>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<workbench_core::WorkItem>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let item = parse_uuid(&item_id, "work item")?;
    let (stage, position) = parse_move_work_item(extract_body(body)?)?;
    Ok(Json(
        state
            .factory
            .move_work_item(project, item, stage, position)
            .await?,
    ))
}

async fn delete_work_item(
    State(state): State<AppState>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let project = parse_uuid(&id, "project")?;
    let item = parse_uuid(&item_id, "work item")?;
    state.factory.delete_work_item(project, item).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn start_work_item(
    State(state): State<AppState>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
) -> Result<(StatusCode, Json<workbench_core::Attempt>), ApiError> {
    let project = parse_uuid(&id, "project")?;
    let item = parse_uuid(&item_id, "work item")?;
    let attempt = state.factory.start_work_item(project, item).await?;
    Ok((StatusCode::CREATED, Json(attempt)))
}

#[derive(Debug, Deserialize)]
struct ThreadQuery {
    project_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
struct CreateThread {
    title: Option<String>,
    project_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
struct UpdateThread {
    title: Option<String>,
    project_id: Option<Uuid>,
}

async fn list_threads(
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<ThreadQuery>,
) -> Result<Json<Vec<Thread>>, ApiError> {
    Ok(Json(
        state.conversations.list_threads(query.project_id).await?,
    ))
}

async fn create_thread(
    State(state): State<AppState>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Thread>), ApiError> {
    let body = extract_body(body)?;
    let request: CreateThread = serde_json::from_value(body)
        .map_err(|err| ApiError::BadRequest(format!("invalid JSON body: {err}")))?;
    if let Some(project_id) = request.project_id {
        state.factory.get_project(project_id).await?;
    }
    let title = thread_title(request.title.as_deref())?;
    let thread = state
        .conversations
        .create_thread(&title, request.project_id)
        .await?;
    Ok((StatusCode::CREATED, Json(thread)))
}

async fn get_thread(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let id = parse_thread_id(&id)?;
    state
        .conversations
        .get_thread_detail(id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("thread not found: {id}")))
}

async fn update_thread(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Thread>, ApiError> {
    let id = parse_thread_id(&id)?;
    let body = extract_body(body)?;
    let request: UpdateThread = serde_json::from_value(body)
        .map_err(|err| ApiError::BadRequest(format!("invalid JSON body: {err}")))?;
    if let Some(project_id) = request.project_id {
        state.factory.get_project(project_id).await?;
    }
    let title = request
        .title
        .as_deref()
        .map(|title| thread_title(Some(title)))
        .transpose()?;
    let thread = state
        .conversations
        .update_thread(id, title.as_deref(), request.project_id)
        .await?;
    Ok(Json(thread))
}

async fn delete_thread(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_thread_id(&id)?;
    state.factory.close_workspace_for_thread(id).await?;
    if state.conversations.delete_thread(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!("thread not found: {id}")))
    }
}

/// Titles are trimmed and capped so a pasted message cannot bloat the list.
fn thread_title(title: Option<&str>) -> Result<String, ApiError> {
    const MAX_TITLE_LEN: usize = 60;
    let title = title.map(str::trim).unwrap_or_default();
    if title.is_empty() {
        return Ok("New conversation".into());
    }
    if title.chars().count() > MAX_TITLE_LEN {
        return Err(ApiError::BadRequest(format!(
            "a thread title may be at most {MAX_TITLE_LEN} characters"
        )));
    }
    Ok(title.to_owned())
}

fn parse_thread_id(value: &str) -> Result<ThreadId, ApiError> {
    Uuid::parse_str(value).map_err(|_| ApiError::BadRequest(format!("invalid thread id: {value}")))
}

async fn list_deliveries(State(state): State<AppState>) -> Result<Json<Vec<Delivery>>, ApiError> {
    Ok(Json(state.factory.list_deliveries().await?))
}

async fn get_delivery(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Delivery>, ApiError> {
    let id = parse_uuid(&id, "delivery")?;
    Ok(Json(state.factory.get_delivery(id).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateAgentBody {
    name: String,
    description: String,
    system_prompt: String,
    tools: Vec<String>,
    skills: Vec<String>,
    #[serde(default)]
    max_turns: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateAgentBody {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    tools: Option<Vec<String>>,
    #[serde(default)]
    skills: Option<Vec<String>>,
    #[serde(default)]
    max_turns: Option<u8>,
}

async fn list_agents(
    State(state): State<AppState>,
) -> Result<Json<Vec<AgentDefinition>>, ApiError> {
    Ok(Json(state.factory.list_agents().await?))
}

async fn create_agent(
    State(state): State<AppState>,
    body: Result<Json<CreateAgentBody>, JsonRejection>,
) -> Result<(StatusCode, Json<AgentDefinition>), ApiError> {
    let body = extract_json(body)?;
    let agent = AgentDefinition::new(
        body.name,
        body.description,
        body.system_prompt,
        body.tools,
        body.skills,
        body.max_turns,
    );
    Ok((
        StatusCode::CREATED,
        Json(state.factory.create_agent(agent).await?),
    ))
}

async fn get_agent(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<AgentDefinition>, ApiError> {
    Ok(Json(state.factory.get_agent(&name).await?))
}

async fn update_agent(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    body: Result<Json<UpdateAgentBody>, JsonRejection>,
) -> Result<Json<AgentDefinition>, ApiError> {
    let body = extract_json(body)?;
    let patch = AgentPatch {
        description: body.description,
        system_prompt: body.system_prompt,
        tools: body.tools,
        skills: body.skills,
        max_turns: body.max_turns,
    };
    Ok(Json(state.factory.update_agent(&name, patch).await?))
}

async fn delete_agent(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<AgentDefinition>, ApiError> {
    Ok(Json(state.factory.delete_agent(&name).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateSkillBody {
    name: String,
    description: String,
    body: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateSkillBody {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

async fn list_skills(State(state): State<AppState>) -> Result<Json<Vec<Skill>>, ApiError> {
    Ok(Json(state.factory.list_skills().await?))
}

async fn create_skill(
    State(state): State<AppState>,
    body: Result<Json<CreateSkillBody>, JsonRejection>,
) -> Result<(StatusCode, Json<Skill>), ApiError> {
    let body = extract_json(body)?;
    let skill = Skill::new(body.name, body.description, body.body);
    Ok((
        StatusCode::CREATED,
        Json(state.factory.create_skill(skill).await?),
    ))
}

async fn get_skill(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<Skill>, ApiError> {
    Ok(Json(state.factory.get_skill(&name).await?))
}

async fn read_skill_file(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    Query(query): Query<PathQuery>,
) -> Result<Json<SkillFileContent>, ApiError> {
    let path = query
        .path
        .ok_or_else(|| ApiError::BadRequest("`path` is required".into()))?;
    Ok(Json(state.factory.read_skill_file(&name, &path).await?))
}

async fn update_skill(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    body: Result<Json<UpdateSkillBody>, JsonRejection>,
) -> Result<Json<Skill>, ApiError> {
    let body = extract_json(body)?;
    let patch = SkillPatch {
        description: body.description,
        body: body.body,
    };
    Ok(Json(state.factory.update_skill(&name, patch).await?))
}

async fn delete_skill(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<Skill>, ApiError> {
    Ok(Json(state.factory.delete_skill(&name).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateTriggerBody {
    name: String,
    agent: String,
    provider: String,
    event: String,
    #[serde(default)]
    actions: Vec<String>,
    #[serde(default)]
    repositories: Vec<String>,
    prompt: String,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateTriggerBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    event: Option<String>,
    #[serde(default)]
    actions: Option<Vec<String>>,
    #[serde(default)]
    repositories: Option<Vec<String>>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
}

async fn list_triggers(State(state): State<AppState>) -> Result<Json<Vec<Trigger>>, ApiError> {
    Ok(Json(state.factory.list_triggers().await?))
}

async fn create_trigger(
    State(state): State<AppState>,
    body: Result<Json<CreateTriggerBody>, JsonRejection>,
) -> Result<(StatusCode, Json<Trigger>), ApiError> {
    let body = extract_json(body)?;
    let trigger = Trigger::new(
        body.name,
        body.agent,
        parse_forge(&body.provider)?,
        parse_event(&body.event)?,
        body.actions,
        body.repositories,
        body.prompt,
        body.enabled,
    );
    Ok((
        StatusCode::CREATED,
        Json(state.factory.create_trigger(trigger).await?),
    ))
}

async fn get_trigger(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Trigger>, ApiError> {
    let id = parse_uuid(&id, "trigger")?;
    Ok(Json(state.factory.get_trigger(id).await?))
}

async fn update_trigger(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<UpdateTriggerBody>, JsonRejection>,
) -> Result<Json<Trigger>, ApiError> {
    let id = parse_uuid(&id, "trigger")?;
    let body = extract_json(body)?;
    let provider = body.provider.as_deref().map(parse_forge).transpose()?;
    let event = body.event.as_deref().map(parse_event).transpose()?;
    let patch = TriggerPatch {
        name: body.name,
        agent: body.agent,
        provider,
        event,
        actions: body.actions,
        repositories: body.repositories,
        prompt: body.prompt,
        enabled: body.enabled,
    };
    Ok(Json(state.factory.update_trigger(id, patch).await?))
}

async fn delete_trigger(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Trigger>, ApiError> {
    let id = parse_uuid(&id, "trigger")?;
    Ok(Json(state.factory.delete_trigger(id).await?))
}

async fn list_runs(State(state): State<AppState>) -> Result<Json<Vec<Run>>, ApiError> {
    Ok(Json(state.factory.list_runs().await?))
}

async fn get_run(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Run>, ApiError> {
    let id = parse_uuid(&id, "run")?;
    Ok(Json(state.factory.get_run(id).await?))
}

async fn receive_forgejo(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    receive_webhook(&state, Forge::Forgejo, headers, body).await
}

async fn receive_github(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    receive_webhook(&state, Forge::Github, headers, body).await
}

/// Shared ingress path: resolve the configured provider, bound the body, verify
/// the raw bytes, normalize, then hand the event to the factory. The signature
/// is the credential, so this route is exempt from session auth but never from
/// verification.
async fn receive_webhook(
    state: &AppState,
    forge: Forge,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(provider) = state
        .webhooks
        .iter()
        .find(|provider| provider.forge() == forge)
        .cloned()
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "webhook provider is not configured" })),
        )
            .into_response();
    };
    if body.len() > MAX_WEBHOOK_BODY {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "webhook body exceeds 1 MiB" })),
        )
            .into_response();
    }

    let request = WebhookRequest::new(
        headers.iter().filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_string(), value.to_string()))
        }),
        body.to_vec(),
    );
    if let Err(err) = provider.verify(&request) {
        tracing::warn!(provider = forge.as_str(), error = %err, "webhook signature rejected");
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid webhook signature" })),
        )
            .into_response();
    }
    let event = match provider.normalize(&request) {
        Ok(event) => event,
        Err(err) => {
            tracing::warn!(provider = forge.as_str(), error = %err, "webhook payload rejected");
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid webhook payload" })),
            )
                .into_response();
        }
    };
    let payload = String::from_utf8_lossy(&request.body).to_string();
    match state
        .factory
        .receive_webhook(event, provider.owner(), &payload)
        .await
    {
        Ok((receipt, duplicate)) => {
            let status = if duplicate {
                StatusCode::OK
            } else {
                StatusCode::ACCEPTED
            };
            (status, Json(receipt)).into_response()
        }
        Err(err) => ApiError::from(err).into_response(),
    }
}

fn parse_workspace_id(value: &str) -> Result<CodeWorkspaceId, ApiError> {
    Uuid::parse_str(value)
        .map_err(|_| ApiError::BadRequest(format!("invalid workspace id: {value}")))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenWorkspace {
    thread_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteWorkspaceFile {
    path: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct PathQuery {
    path: Option<String>,
}

async fn open_workspace(
    State(state): State<AppState>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<CodeWorkspace>), ApiError> {
    let body = extract_body(body)?;
    let request: OpenWorkspace = serde_json::from_value(body)
        .map_err(|err| ApiError::BadRequest(format!("invalid JSON body: {err}")))?;
    let workspace = state.factory.open_workspace(request.thread_id).await?;
    Ok((StatusCode::CREATED, Json(workspace)))
}

async fn close_workspace(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<CodeWorkspace>, ApiError> {
    let id = parse_workspace_id(&id)?;
    Ok(Json(state.factory.close_workspace(id).await?))
}

async fn list_workspace_files(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
) -> Result<Json<CodeWorkspaceListing>, ApiError> {
    let id = parse_workspace_id(&id)?;
    let path = query.path.unwrap_or_default();
    Ok(Json(state.factory.list_workspace_files(id, &path).await?))
}

async fn read_workspace_file(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
) -> Result<Json<CodeWorkspaceFile>, ApiError> {
    let id = parse_workspace_id(&id)?;
    let path = query
        .path
        .ok_or_else(|| ApiError::BadRequest("`path` is required".into()))?;
    Ok(Json(state.factory.read_workspace_file(id, &path).await?))
}

async fn write_workspace_file(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<CodeWorkspaceWriteResult>, ApiError> {
    let id = parse_workspace_id(&id)?;
    let body = extract_body(body)?;
    let request: WriteWorkspaceFile = serde_json::from_value(body)
        .map_err(|err| ApiError::BadRequest(format!("invalid JSON body: {err}")))?;
    Ok(Json(
        state
            .factory
            .write_workspace_file(id, &request.path, &request.content)
            .await?,
    ))
}

async fn delete_workspace_file(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PathQuery>,
) -> Result<Json<CodeWorkspaceDeletion>, ApiError> {
    let id = parse_workspace_id(&id)?;
    let path = query
        .path
        .ok_or_else(|| ApiError::BadRequest("`path` is required".into()))?;
    Ok(Json(state.factory.delete_workspace_file(id, &path).await?))
}

async fn get_workspace_diff(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<RepoDiff>, ApiError> {
    let id = parse_workspace_id(&id)?;
    Ok(Json(state.factory.workspace_diff(id).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunWorkspaceCheck {
    check: String,
}

async fn run_workspace_check(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<CheckResult>, ApiError> {
    let id = parse_workspace_id(&id)?;
    let body = extract_body(body)?;
    let request: RunWorkspaceCheck = serde_json::from_value(body)
        .map_err(|err| ApiError::BadRequest(format!("invalid JSON body: {err}")))?;
    Ok(Json(
        state
            .factory
            .run_workspace_check(id, &request.check)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishWorkspace {
    title: String,
    #[serde(default)]
    body: Option<String>,
}

async fn publish_workspace(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<PublishedWorkspace>, ApiError> {
    let id = parse_workspace_id(&id)?;
    let body = extract_body(body)?;
    let request: PublishWorkspace = serde_json::from_value(body)
        .map_err(|err| ApiError::BadRequest(format!("invalid JSON body: {err}")))?;
    Ok(Json(
        state
            .factory
            .publish_workspace(
                id,
                &request.title,
                request.body.as_deref().unwrap_or_default(),
            )
            .await?,
    ))
}

async fn redirect_app(
    State(state): State<AppState>,
    AxumPath((org_slug, project_slug)): AxumPath<(String, String)>,
) -> Response {
    let exists = state
        .factory
        .get_project_by_org_and_slug(&org_slug, &project_slug)
        .await
        .ok()
        .flatten()
        .is_some();
    if exists {
        Redirect::permanent(&format!("/apps/{org_slug}/{project_slug}/")).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn serve_app_index(
    State(state): State<AppState>,
    AxumPath((org_slug, project_slug)): AxumPath<(String, String)>,
) -> Response {
    serve_app(&state, &org_slug, &project_slug, "").await
}

async fn serve_app_file(
    State(state): State<AppState>,
    AxumPath((org_slug, project_slug, path)): AxumPath<(String, String, String)>,
) -> Response {
    serve_app(&state, &org_slug, &project_slug, &path).await
}

/// Resolves `slug` through the store, then the project's `current` pointer, and
/// serves the requested file from that immutable version tree.
async fn serve_app(state: &AppState, org_slug: &str, slug: &str, path: &str) -> Response {
    let version = match current_version(state, org_slug, slug).await {
        Ok(version) => version,
        Err(missing) => return missing.into_response(),
    };
    let Ok(base) = tokio::fs::canonicalize(&version).await else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let relative = if path.trim().is_empty() {
        "index.html".to_string()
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

/// Why an app URL has nothing to serve.
enum AppMissing {
    UnknownProject(String),
    NoDeployment {
        org_slug: String,
        slug: String,
        name: String,
    },
}

impl IntoResponse for AppMissing {
    fn into_response(self) -> Response {
        let page = match self {
            Self::UnknownProject(slug) => error_page(
                "No such project",
                &format!(
                    "No project has the slug <code>{}</code>.",
                    escape_html(&slug)
                ),
                "/",
                "Back to the console",
            ),
            Self::NoDeployment {
                org_slug,
                slug,
                name,
            } => {
                let slug = escape_html(&slug);
                let org_slug = escape_html(&org_slug);
                error_page(
                    "No deployment yet",
                    &format!(
                        "<strong>{}</strong> has not been deployed. \
                         <code>/apps/{org_slug}/{slug}/</code> starts serving after the \
                         project's first successful deployment.",
                        escape_html(&name),
                    ),
                    &format!("/projects/{slug}/attempts"),
                    "See the project's attempts",
                )
            }
        };
        (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            page,
        )
            .into_response()
    }
}

/// The console's design tokens (`ui/src/styles/tokens.css`), inlined because
/// no stylesheet is served as a separate file.
const ERROR_PAGE_CSS: &str = "\
:root{color-scheme:light dark;--bg:#f6f8fa;--fg:#1f2328;--accent:#1a7f37;--panel-2:#f0f3f6;--fs-body:14px}\
@media (prefers-color-scheme:dark){:root{--bg:#0d1117;--fg:#e6edf3;--accent:#3fb950;--panel-2:#1c2128}}\
body{margin:0;padding:0 24px;background:var(--bg);color:var(--fg);font-family:system-ui,sans-serif;font-size:var(--fs-body);line-height:1.5}\
.error-page{max-width:36rem;margin:96px auto 0}\
.error-page p{margin:0}\
.error-page p+p{margin-top:8px}\
h1{font-size:24px;font-weight:600;line-height:1.25;margin:0 0 8px;color:var(--fg)}\
code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;background:var(--panel-2);padding:4px;border-radius:6px}\
.link{display:inline-flex;align-items:center;min-height:32px;color:var(--accent);text-decoration:underline}\
.link:hover{color:var(--fg)}\
.link:focus-visible{outline:2px solid var(--accent);outline-offset:2px}\
@media (max-width:720px){.error-page{margin-top:48px}}";

/// `body` and `link` must already be escaped.
fn error_page(title: &str, body: &str, link: &str, link_text: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title}</title><style>{ERROR_PAGE_CSS}</style></head>\
         <body><main class=\"error-page\">\
         <h1>{title}</h1><p>{body}</p>\
         <p><a class=\"link\" href=\"{link}\">{link_text}</a></p>\
         </main></body></html>"
    )
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The version directory the project currently serves, or why it has none.
async fn current_version(
    state: &AppState,
    org_slug: &str,
    project_slug: &str,
) -> Result<PathBuf, AppMissing> {
    let Some(project) = state
        .factory
        .get_project_by_org_and_slug(org_slug, project_slug)
        .await
        .ok()
        .flatten()
    else {
        return Err(AppMissing::UnknownProject(format!(
            "{org_slug}/{project_slug}"
        )));
    };
    let no_deployment = || AppMissing::NoDeployment {
        org_slug: org_slug.to_string(),
        slug: project.slug.clone(),
        name: project.name.clone(),
    };
    let project_dir = state.deployments_dir.join(project.id.to_string());
    let pointer = tokio::fs::read_to_string(project_dir.join("current"))
        .await
        .map_err(|_| no_deployment())?;
    // The pointer is written by `LocalDeployer`; parsing it as a UUID keeps a
    // corrupt or tampered pointer from becoming a path segment.
    let attempt = Uuid::parse_str(pointer.trim()).map_err(|_| no_deployment())?;
    Ok(project_dir.join(attempt.to_string()))
}

fn extract_body(body: Result<Json<Value>, JsonRejection>) -> Result<Value, ApiError> {
    body.map(|Json(value)| value)
        .map_err(|rejection| ApiError::BadRequest(format!("invalid JSON body: {rejection}")))
}

fn extract_json<T: serde::de::DeserializeOwned>(
    body: Result<Json<T>, JsonRejection>,
) -> Result<T, ApiError> {
    body.map(|Json(value)| value)
        .map_err(|rejection| ApiError::BadRequest(format!("invalid JSON body: {rejection}")))
}

/// Parses a project create body: `name` is required and must be a string with
/// visible characters, `repository_url` is optional, and no other fields are
/// accepted. Rejecting here keeps the factory, and so repository provisioning,
/// out of reach of an invalid request.
fn parse_project_body(value: Value) -> Result<(String, Option<String>), ApiError> {
    let Value::Object(object) = value else {
        return Err(ApiError::BadRequest(
            "request body must be a JSON object".into(),
        ));
    };
    let mut name = None;
    let mut repository_url = None;
    for (key, value) in object {
        match key.as_str() {
            "name" => match value {
                Value::String(text) => name = Some(text),
                _ => return Err(ApiError::BadRequest("`name` must be a string".into())),
            },
            "repository_url" => match value {
                Value::String(text) => repository_url = Some(text),
                _ => {
                    return Err(ApiError::BadRequest(
                        "`repository_url` must be a string".into(),
                    ))
                }
            },
            other => {
                return Err(ApiError::BadRequest(format!("unknown field `{other}`")));
            }
        }
    }
    match name {
        Some(text) if !text.trim().is_empty() => Ok((text, repository_url)),
        _ => Err(ApiError::BadRequest(
            "project name must not be empty".into(),
        )),
    }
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

struct CreateStageInput {
    name: String,
    auto_start: bool,
    on_success_stage_id: Option<Uuid>,
    max_retries: i32,
    position: Option<i32>,
}

pub(crate) fn body_object(value: Value) -> Result<serde_json::Map<String, Value>, ApiError> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(ApiError::BadRequest(
            "request body must be a JSON object".into(),
        )),
    }
}

pub(crate) fn reject_unknown(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<(), ApiError> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(ApiError::BadRequest(format!("unknown field `{key}`")));
    }
    Ok(())
}

fn required_string(object: &serde_json::Map<String, Value>, key: &str) -> Result<String, ApiError> {
    match object.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
        Some(Value::String(_)) => Err(ApiError::BadRequest(format!("`{key}` must not be empty"))),
        Some(_) => Err(ApiError::BadRequest(format!("`{key}` must be a string"))),
        None => Err(ApiError::BadRequest(format!("`{key}` is required"))),
    }
}

fn optional_text(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ApiError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(ApiError::BadRequest(format!("`{key}` must be a string"))),
    }
}

fn optional_uuid(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<Uuid>, ApiError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => parse_uuid(value, key).map(Some),
        Some(_) => Err(ApiError::BadRequest(format!("`{key}` must be a UUID"))),
    }
}

fn optional_bool(
    object: &serde_json::Map<String, Value>,
    key: &str,
    default: bool,
) -> Result<bool, ApiError> {
    match object.get(key) {
        None => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(ApiError::BadRequest(format!("`{key}` must be a boolean"))),
    }
}

fn optional_index(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<i32>, ApiError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Number(number)) => number
            .as_i64()
            .filter(|value| (0..=i32::MAX as i64).contains(value))
            .map(|value| Some(value as i32))
            .ok_or_else(|| ApiError::BadRequest(format!("`{key}` must be a non-negative integer"))),
        Some(_) => Err(ApiError::BadRequest(format!(
            "`{key}` must be a non-negative integer"
        ))),
    }
}

fn required_uuid(object: &serde_json::Map<String, Value>, key: &str) -> Result<Uuid, ApiError> {
    let raw = match object.get(key) {
        Some(Value::String(raw)) => raw,
        Some(_) => return Err(ApiError::BadRequest(format!("`{key}` must be a UUID"))),
        None => return Err(ApiError::BadRequest(format!("`{key}` is required"))),
    };
    parse_uuid(raw, key)
}

fn priority_field(object: &serde_json::Map<String, Value>) -> Result<Priority, ApiError> {
    match object.get("priority") {
        None => Ok(Priority::Normal),
        Some(Value::String(raw)) => {
            Priority::parse(raw).ok_or_else(|| ApiError::BadRequest("`priority` is invalid".into()))
        }
        Some(_) => Err(ApiError::BadRequest("`priority` must be a string".into())),
    }
}

fn labels_field(object: &serde_json::Map<String, Value>) -> Result<Vec<String>, ApiError> {
    match object.get("labels") {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| ApiError::BadRequest("`labels` must be strings".into()))
            })
            .collect(),
        Some(_) => Err(ApiError::BadRequest("`labels` must be an array".into())),
    }
}

fn parse_create_stage(value: Value) -> Result<CreateStageInput, ApiError> {
    let object = body_object(value)?;
    reject_unknown(
        &object,
        &[
            "name",
            "auto_start",
            "on_success_stage_id",
            "max_retries",
            "position",
        ],
    )?;
    let max_retries = optional_index(&object, "max_retries")?.unwrap_or(3);
    let on_success_stage_id = match object.get("on_success_stage_id") {
        None => None,
        Some(Value::Null) => None,
        Some(Value::String(raw)) => Some(parse_uuid(raw, "stage")?),
        Some(_) => {
            return Err(ApiError::BadRequest(
                "`on_success_stage_id` must be a UUID or null".into(),
            ))
        }
    };
    Ok(CreateStageInput {
        name: required_string(&object, "name")?,
        auto_start: optional_bool(&object, "auto_start", false)?,
        on_success_stage_id,
        max_retries,
        position: optional_index(&object, "position")?,
    })
}

fn parse_update_stage(value: Value) -> Result<StagePatch, ApiError> {
    let object = body_object(value)?;
    reject_unknown(
        &object,
        &[
            "name",
            "position",
            "auto_start",
            "on_success_stage_id",
            "max_retries",
        ],
    )?;
    let name = match object.get("name") {
        None => None,
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        Some(_) => {
            return Err(ApiError::BadRequest(
                "`name` must be a non-empty string".into(),
            ))
        }
    };
    let on_success_stage_id = match object.get("on_success_stage_id") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(raw)) => Some(Some(parse_uuid(raw, "stage")?)),
        Some(_) => {
            return Err(ApiError::BadRequest(
                "`on_success_stage_id` must be a UUID or null".into(),
            ))
        }
    };
    Ok(StagePatch {
        name,
        position: optional_index(&object, "position")?,
        auto_start: match object.get("auto_start") {
            None => None,
            Some(Value::Bool(value)) => Some(*value),
            Some(_) => {
                return Err(ApiError::BadRequest(
                    "`auto_start` must be a boolean".into(),
                ))
            }
        },
        on_success_stage_id,
        max_retries: optional_index(&object, "max_retries")?,
    })
}

fn parse_create_work_item(value: Value) -> Result<WorkItemInput, ApiError> {
    let object = body_object(value)?;
    reject_unknown(
        &object,
        &[
            "board_stage_id",
            "title",
            "description",
            "priority",
            "labels",
            "assignee",
            "position",
        ],
    )?;
    Ok(WorkItemInput {
        board_stage_id: required_uuid(&object, "board_stage_id")?,
        title: required_string(&object, "title")?,
        description: optional_text(&object, "description")?.unwrap_or_default(),
        priority: priority_field(&object)?,
        labels: labels_field(&object)?,
        assignee: optional_text(&object, "assignee")?,
        position: optional_index(&object, "position")?,
    })
}

fn parse_update_work_item(value: Value) -> Result<WorkItemPatch, ApiError> {
    let object = body_object(value)?;
    reject_unknown(
        &object,
        &["title", "description", "priority", "labels", "assignee"],
    )?;
    let title = match object.get("title") {
        None => None,
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        Some(_) => {
            return Err(ApiError::BadRequest(
                "`title` must be a non-empty string".into(),
            ))
        }
    };
    let priority = match object.get("priority") {
        None => None,
        Some(Value::String(raw)) => Some(
            Priority::parse(raw)
                .ok_or_else(|| ApiError::BadRequest("`priority` is invalid".into()))?,
        ),
        Some(_) => return Err(ApiError::BadRequest("`priority` must be a string".into())),
    };
    let labels = if object.contains_key("labels") {
        Some(labels_field(&object)?)
    } else {
        None
    };
    let assignee = if object.contains_key("assignee") {
        Some(optional_text(&object, "assignee")?)
    } else {
        None
    };
    Ok(WorkItemPatch {
        title,
        description: optional_text(&object, "description")?,
        priority,
        labels,
        assignee,
    })
}

fn parse_move_work_item(value: Value) -> Result<(Uuid, Option<i32>), ApiError> {
    let object = body_object(value)?;
    reject_unknown(&object, &["board_stage_id", "position"])?;
    Ok((
        required_uuid(&object, "board_stage_id")?,
        optional_index(&object, "position")?,
    ))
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
        Some("webmanifest") => "application/manifest+json",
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

fn parse_forge(value: &str) -> Result<Forge, ApiError> {
    Forge::parse(value).ok_or_else(|| ApiError::BadRequest(format!("unknown provider `{value}`")))
}

fn parse_event(value: &str) -> Result<WebhookEventKind, ApiError> {
    WebhookEventKind::parse(value)
        .ok_or_else(|| ApiError::BadRequest(format!("unknown event `{value}`")))
}

pub enum ApiError {
    BadRequest(String),
    NotFound(String),
    Forbidden(String),
    Conflict(String),
    DecisionBulkFailures {
        status: StatusCode,
        failures: Vec<workbench_core::DecisionBulkFailure>,
    },
    BatchOperation {
        index: usize,
        status: StatusCode,
        error: String,
    },
    PersonaConflict(Box<Persona>),
    Gone(String),
    Internal(String),
    Unavailable(String),
}

impl ApiError {
    pub(crate) fn message(self) -> String {
        match self {
            Self::BadRequest(message)
            | Self::NotFound(message)
            | Self::Forbidden(message)
            | Self::Conflict(message)
            | Self::Gone(message)
            | Self::Unavailable(message) => message,
            Self::DecisionBulkFailures { .. } => "bulk answer rejected".into(),
            Self::Internal(_) => "internal server error".into(),
            Self::BatchOperation { index, error, .. } => {
                format!("discovery operation {index} failed: {error}")
            }
            Self::PersonaConflict(_) => "persona version conflict".into(),
        }
    }
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::ProjectNotFound(id) => ApiError::NotFound(format!("project not found: {id}")),
            Error::CustomerContactNotFound(id) => {
                ApiError::NotFound(format!("customer contact not found: {id}"))
            }
            Error::AttemptNotFound(id) => ApiError::NotFound(format!("attempt not found: {id}")),
            Error::BoardStageNotFound(id) => {
                ApiError::NotFound(format!("board stage not found: {id}"))
            }
            Error::WorkItemNotFound(id) => ApiError::NotFound(format!("work item not found: {id}")),
            Error::ThreadNotFound(id) => ApiError::NotFound(format!("thread not found: {id}")),
            Error::DeliveryNotFound(id) => ApiError::NotFound(format!("delivery not found: {id}")),
            Error::AgentNotFound(name) => ApiError::NotFound(format!("agent not found: {name}")),
            Error::SkillNotFound(name) => ApiError::NotFound(format!("skill not found: {name}")),
            err @ Error::SkillFileNotFound { .. } => ApiError::NotFound(err.to_string()),
            Error::TriggerNotFound(id) => ApiError::NotFound(format!("trigger not found: {id}")),
            Error::RunNotFound(id) => ApiError::NotFound(format!("run not found: {id}")),
            Error::WorkspaceNotFound(id) => {
                ApiError::NotFound(format!("workspace not found: {id}"))
            }
            Error::PersonaNotFound(id) => ApiError::NotFound(format!("persona not found: {id}")),
            Error::UserStoryNotFound(id) => {
                ApiError::NotFound(format!("user story not found: {id}"))
            }
            Error::JobNotFound(id) => ApiError::NotFound(format!("job not found: {id}")),
            Error::PersonaVersionNotFound {
                persona_id,
                version,
            } => ApiError::NotFound(format!(
                "persona version not found: {persona_id} version {version}"
            )),
            Error::RosterEntryNotFound {
                project_id,
                persona_id,
            } => ApiError::NotFound(format!(
                "roster entry not found for project {project_id} and persona {persona_id}"
            )),
            Error::PersonaConflict { current } => ApiError::PersonaConflict(current),
            Error::DiscoveryBatchOperation { index, source } => {
                crate::discovery::batch_operation_error(index, ApiError::from(*source))
            }
            Error::OrgNotFound(id) => ApiError::NotFound(format!("org not found: {id}")),
            Error::ProjectSlugNotFound(slug) => {
                ApiError::NotFound(format!("project not found: {slug}"))
            }
            Error::InviteNotFound(id) => ApiError::NotFound(format!("invite not found: {id}")),
            Error::InviteTokenNotFound => ApiError::NotFound("invite not found".into()),
            Error::Forbidden(message) => ApiError::Forbidden(message),
            Error::Conflict(message) => ApiError::Conflict(message),
            Error::DecisionBulkFailures { failures, conflict } => ApiError::DecisionBulkFailures {
                status: if conflict {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::BAD_REQUEST
                },
                failures,
            },
            Error::Gone(message) => ApiError::Gone(message),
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
            ApiError::Forbidden(message) => (StatusCode::FORBIDDEN, message),
            ApiError::Conflict(message) => (StatusCode::CONFLICT, message),
            ApiError::DecisionBulkFailures { status, failures } => {
                return (
                    status,
                    Json(json!({"error": "bulk answer rejected", "failures": failures})),
                )
                    .into_response();
            }
            ApiError::BatchOperation {
                index,
                status,
                error,
            } => {
                return (
                    status,
                    Json(json!({"index": index, "status": status.as_u16(), "error": error})),
                )
                    .into_response();
            }
            ApiError::PersonaConflict(current) => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({"error": "persona version conflict", "current": current})),
                )
                    .into_response();
            }
            ApiError::Gone(message) => (StatusCode::GONE, message),
            ApiError::Unavailable(message) => (StatusCode::SERVICE_UNAVAILABLE, message),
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
    use include_dir::{DirEntry, File};
    use tokio::sync::broadcast;
    use workbench_core::Event;

    #[test]
    fn operator_group_must_match_an_identity_group() {
        let person_token_identity = Identity {
            subject: "person".into(),
            username: "person".into(),
            email: None,
            display_name: None,
            groups: Vec::new(),
        };
        for result in [
            require_operator(None, Some(&person_token_identity)),
            require_operator(Some("operators"), Some(&person_token_identity)),
        ] {
            assert_eq!(
                result.unwrap_err().into_response().status(),
                StatusCode::NOT_FOUND
            );
        }
        let operator = Identity {
            groups: vec!["operators".into()],
            ..person_token_identity
        };
        assert!(require_operator(Some("operators"), Some(&operator)).is_ok());
    }

    #[test]
    fn public_rate_limit_preserves_retry_after_and_customer_markup_is_escaped() {
        let response = public_customer_error(Error::RateLimited { retry_after: 19 });
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::RETRY_AFTER], "19");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        let sheet = workbench_core::store::CustomerSheet {
            id: Uuid::nil(),
            project_id: Uuid::nil(),
            contact_id: Uuid::nil(),
            language_tag: "en".into(),
            decisions: vec![workbench_core::store::CustomerSheetDecision {
                decision_id: Uuid::nil(),
                question: "<script>alert(1)</script>".into(),
                options: vec![workbench_core::domain::DecisionOption {
                    value: "yes\" onfocus=\"alert(1)".into(),
                    label: "<img src=x onerror=alert(1)>".into(),
                }],
                default_applied: Some("yes\" onfocus=\"alert(1)".into()),
                answer_state: Some("open".into()),
            }],
            intake_profile_id: None,
            created_at: workbench_core::domain::now(),
            expires_at: workbench_core::domain::now(),
            link_status: workbench_core::store::CustomerSheetLinkStatus::Active,
        };
        let html = render_customer_sheet("token", &sheet);
        assert!(html.contains("/customer/sheets/token/decisions/"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<img"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(html.contains("value=\"yes&quot; onfocus=&quot;alert(1)\""));
        assert!(!html.contains("value=\"yes\" onfocus"));
        assert!(html.contains("checked"));
        assert!(html.contains("Default: &lt;img src=x onerror=alert(1)&gt;"));
    }

    #[test]
    fn customer_translation_preserves_raw_defaults_and_rejects_count_mismatch() {
        let sheet = workbench_core::store::CustomerSheet {
            id: Uuid::nil(),
            project_id: Uuid::nil(),
            contact_id: Uuid::nil(),
            language_tag: "en".into(),
            decisions: vec![workbench_core::store::CustomerSheetDecision {
                decision_id: Uuid::nil(),
                question: "Choose?".into(),
                options: vec![workbench_core::domain::DecisionOption {
                    value: "yes".into(),
                    label: "Yes".into(),
                }],
                default_applied: Some("yes".into()),
                answer_state: Some("open".into()),
            }],
            intake_profile_id: None,
            created_at: workbench_core::domain::now(),
            expires_at: workbench_core::domain::now(),
            link_status: workbench_core::store::CustomerSheetLinkStatus::Active,
        };
        let translated = apply_customer_translation(
            sheet.clone(),
            workbench_core::customer::CustomerTranslation {
                language_tag: "de".into(),
                strings: vec!["Wähle?".into(), "Ja".into()],
                passthrough: false,
            },
        )
        .unwrap();
        assert_eq!(
            translated.decisions[0].default_applied.as_deref(),
            Some("yes")
        );
        let html = render_customer_sheet("token", &translated);
        assert!(html.contains(
            "<input type=\"radio\" name=\"answer\" value=\"yes\" required checked>Ja</label>"
        ));
        assert!(html.contains("Default: Ja"));

        assert!(apply_customer_translation(
            sheet,
            workbench_core::customer::CustomerTranslation {
                language_tag: "de".into(),
                strings: vec!["Wähle?".into()],
                passthrough: false,
            },
        )
        .is_err());
    }

    static FIXTURE: Dir<'static> = Dir::new(
        "",
        &[
            DirEntry::File(File::new("manifest.webmanifest", b"{}")),
            DirEntry::File(File::new("assets/index-abc.js", b"1")),
        ],
    );

    #[tokio::test]
    async fn discovery_not_found_errors_map_to_404_and_persona_conflicts_to_409() {
        assert_eq!(
            ApiError::from(Error::OrgNotFound(Uuid::nil()))
                .into_response()
                .status(),
            StatusCode::NOT_FOUND
        );
        for error in [
            Error::PersonaNotFound(Uuid::nil()),
            Error::PersonaVersionNotFound {
                persona_id: Uuid::nil(),
                version: 1,
            },
            Error::RosterEntryNotFound {
                project_id: Uuid::nil(),
                persona_id: Uuid::nil(),
            },
        ] {
            let response = ApiError::from(error).into_response();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }

        let current = workbench_core::Persona {
            id: Uuid::nil(),
            org_id: Uuid::nil(),
            name: "Alex".into(),
            role: "shop owner".into(),
            goals: vec![],
            pains: vec![],
            constraints: vec![],
            version: 2,
            origin: workbench_core::Origin::Human,
            created_by: "member-1".into(),
            updated_by: "member-2".into(),
            created_at: workbench_core::domain::now(),
            updated_at: workbench_core::domain::now(),
            archived_at: None,
        };
        let response = ApiError::from(Error::PersonaConflict {
            current: Box::new(current),
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["current"]["version"], 2);
    }

    fn cache_control(response: &Response) -> Option<&str> {
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok())
    }

    #[test]
    fn embedded_files_carry_their_type_and_cache_policy() {
        let manifest = embedded_file(&FIXTURE, "manifest.webmanifest", REVALIDATE);
        assert_eq!(manifest.status(), StatusCode::OK);
        assert_eq!(
            manifest.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/manifest+json"
        );
        assert_eq!(cache_control(&manifest), Some("no-cache"));

        let asset = embedded_file(&FIXTURE, "assets/index-abc.js", IMMUTABLE);
        assert_eq!(
            cache_control(&asset),
            Some("private, max-age=31536000, immutable")
        );

        let missing = embedded_file(&FIXTURE, "assets/missing.js", IMMUTABLE);
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(cache_control(&missing), None);
    }

    fn deployment_event(seq: u64) -> PublishedEvent {
        PublishedEvent {
            seq,
            event: Event::DeploymentActivated {
                project_id: Uuid::new_v4(),
                attempt_id: Uuid::new_v4(),
                url: format!("/apps/test/lag-{seq}/"),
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

        let frame =
            String::from_utf8(event_frame(item, 2, &PublicView::default()).to_vec()).unwrap();
        assert!(frame.starts_with("event: resync\nid: 2\n"), "{frame}");
        assert!(frame.contains(r#""seq":2"#), "{frame}");
    }
}
