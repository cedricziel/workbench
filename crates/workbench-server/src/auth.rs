use crate::web::AppState;
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use workbench_core::{
    cookie_value, hash_session_token, Actor, Error, Identity, RequestCredentials, SESSION_COOKIE,
};

const BEARER_SCHEME: &str = "Bearer";

#[derive(Debug, Deserialize, Default)]
pub struct LoginQuery {
    pub return_to: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

/// `GET /auth/login` starts the provider flow. The return path is stored with
/// the state server-side; the provider only sees an opaque value.
pub async fn login(State(state): State<AppState>, Query(query): Query<LoginQuery>) -> Response {
    let Some(auth) = state.auth.as_ref() else {
        return redirect("/");
    };
    let return_to = query.return_to.as_deref().unwrap_or("/");
    match auth.begin_login(return_to).await {
        Ok(url) => redirect(&url),
        Err(err) => {
            tracing::warn!(error = %err, "could not start login");
            error_response(
                StatusCode::BAD_GATEWAY,
                "the identity provider is not reachable; try again shortly",
            )
        }
    }
}

/// `GET /auth/callback` validates the state, exchanges the code, and sets the
/// session cookie.
pub async fn callback(
    State(state): State<AppState>,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let Some(auth) = state.auth.as_ref() else {
        return redirect("/");
    };
    if let Some(error) = query.error {
        let detail = query.error_description.unwrap_or_default();
        let message = if detail.is_empty() {
            format!("login was not completed: {error}")
        } else {
            format!("login was not completed: {error} ({detail})")
        };
        return error_response(StatusCode::BAD_REQUEST, &message);
    }
    let (Some(code), Some(state_value)) = (query.code, query.state) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "login callback is missing the code or state",
        );
    };
    match auth.complete_login(&code, &state_value).await {
        Ok(completion) => {
            let ttl = auth.session_ttl().as_secs();
            let cookie = session_cookie(&completion.token, ttl, auth.cookie_secure());
            let mut response = redirect(&completion.return_to);
            if let Ok(value) = HeaderValue::from_str(&cookie) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            response
        }
        Err(Error::AuthState(message)) => {
            error_response(StatusCode::BAD_REQUEST, &format!("login failed: {message}"))
        }
        Err(err) => {
            tracing::warn!(error = %err, "login callback failed");
            error_response(
                StatusCode::BAD_GATEWAY,
                "the identity provider rejected the login; try again",
            )
        }
    }
}

/// `GET /auth/logout` deletes the local session and, when the provider
/// advertises an end-session endpoint, sends the browser there.
pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(auth) = state.auth.as_ref() else {
        return redirect("/");
    };
    let token = cookie_token(&headers);
    let id_token = match token {
        Some(token) => match auth.logout(&token).await {
            Ok(id_token) => id_token,
            Err(err) => {
                tracing::warn!(error = %err, "could not delete the session");
                None
            }
        },
        None => None,
    };
    let target = auth
        .logout_url(id_token.as_deref())
        .await
        .unwrap_or_else(|| "/".to_string());
    let mut response = redirect(&target);
    if let Ok(value) = HeaderValue::from_str(&clear_session_cookie(auth.cookie_secure())) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// `GET /auth/me` reports the authenticated identity. In disabled mode there
/// is no principal and the console shows local state.
pub async fn me(State(state): State<AppState>, identity: Option<Extension<Identity>>) -> Response {
    match (state.auth.as_ref(), identity) {
        (None, _) => Json(json!({ "authenticated": false, "mode": "disabled" })).into_response(),
        (Some(auth), Some(Extension(identity))) => Json(json!({
            "authenticated": true,
            "mode": auth.provider_name(),
            "subject": identity.subject,
            "username": identity.username,
            "email": identity.email,
            "display_name": identity.display_name,
            "groups": identity.groups,
        }))
        .into_response(),
        (Some(_), None) => unauthorized(),
    }
}

/// One middleware for the whole router. It is the only place that decides
/// whether a request is authenticated, so a new route is protected by default.
pub async fn require_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let worker_route = is_worker_route(path);
    let credentials = credentials(request.headers());
    let bearer = credentials.authorization.as_deref().and_then(bearer_value);

    if worker_route {
        let Some(token) = bearer.filter(|token| token.starts_with("wbw_")) else {
            return unauthorized();
        };
        return match state.store.authenticate_worker_token(token).await {
            Ok(Some(worker)) => {
                request.extensions_mut().insert(worker);
                next.run(request).await
            }
            Ok(None) => unauthorized(),
            Err(err) => {
                tracing::error!(error = %err, "worker authentication backend failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    axum::Json(json!({ "error": "authentication is temporarily unavailable" })),
                )
                    .into_response()
            }
        };
    }
    if bearer.is_some_and(is_worker_token) {
        return unauthorized();
    }

    let Some(auth) = state.auth.as_ref() else {
        request.extensions_mut().insert(Actor::local());
        return next.run(request).await;
    };
    if is_non_public_customer_path(request.uri().path()) {
        return (
            StatusCode::NOT_FOUND,
            [(header::REFERRER_POLICY, "no-referrer")],
            "not found",
        )
            .into_response();
    }
    if is_public(request.uri().path()) {
        return next.run(request).await;
    }

    let resolved = if let Some(token) = bearer {
        state
            .store
            .lookup_api_token(&hash_session_token(token))
            .await
            .map(|actor| actor.map(|actor| (actor, None)))
    } else {
        let session_credentials = RequestCredentials {
            authorization: None,
            cookie: credentials.cookie,
        };
        match auth.authenticate(&session_credentials).await {
            Ok(Some(identity)) => state
                .store
                .actor_for_subject(&identity.subject, &identity.username)
                .await
                .map(|actor| Some((actor, Some(identity)))),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    };
    match resolved {
        Ok(Some((actor, identity))) => {
            let identity = identity.unwrap_or_else(|| Identity {
                subject: actor.subject.clone(),
                username: actor.username.clone(),
                email: None,
                display_name: None,
                groups: Vec::new(),
            });
            request.extensions_mut().insert(actor);
            request.extensions_mut().insert(identity);
            next.run(request).await
        }
        Ok(None) => challenge(&request),
        Err(err) => {
            tracing::error!(error = %err, "authentication backend failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(json!({ "error": "authentication is temporarily unavailable" })),
            )
                .into_response()
        }
    }
}

fn is_worker_route(path: &str) -> bool {
    path.starts_with("/api/workers/v1/")
}

fn is_worker_token(token: &str) -> bool {
    token.starts_with("wbw_")
}

#[cfg(test)]
mod customer_path_tests {
    use super::*;

    #[test]
    fn only_exact_customer_routes_are_public() {
        assert!(is_public("/customer/sheets/token"));
        assert!(is_public("/customer/sheets/token/intake"));
        assert!(!is_public("/customer/sheets/token/"));
        assert!(!is_public("/customer/sheets/token/extra"));
        assert!(!is_customer_link_path("/customer/sheets/token/"));
        assert!(is_non_public_customer_path("/customer/sheets/token/"));
    }

    #[test]
    fn worker_routes_are_an_isolated_authentication_namespace() {
        assert!(is_worker_route("/api/workers/v1/leases"));
        assert!(is_worker_route("/api/workers/v1/leases/123/reports"));
        assert!(!is_worker_route("/api/workers/v1"));
        assert!(!is_worker_route("/api/operators/workers"));
        assert!(is_worker_token("wbw_issued-token"));
        assert!(!is_worker_token("wbp_person-token"));
    }
}

pub(super) fn bearer_value(header: &str) -> Option<&str> {
    let (scheme, value) = header.split_once(' ')?;
    (scheme.eq_ignore_ascii_case(BEARER_SCHEME) && !value.trim().is_empty()).then(|| value.trim())
}

fn credentials(headers: &HeaderMap) -> RequestCredentials {
    RequestCredentials {
        authorization: headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string),
        cookie: headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string),
    }
}

/// Install metadata is public: browsers fetch the manifest without cookies.
fn is_public(path: &str) -> bool {
    is_customer_link_path(path)
        || path.starts_with("/icons/")
        || matches!(
            path,
            "/api/health"
                | "/auth/login"
                | "/auth/callback"
                | "/auth/logout"
                | "/webhooks/forgejo"
                | "/webhooks/github"
                | "/mcp/server-card"
                | "/model-gateway/v1/chat/completions"
                | "/.well-known/ai-catalog.json"
                | "/.well-known/oauth-protected-resource"
                | "/manifest.webmanifest"
                | "/sw.js"
        )
}

fn is_customer_link_path(path: &str) -> bool {
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    let segments = path.split('/').collect::<Vec<_>>();
    matches!(segments.as_slice(), ["customer", "sheets", token] if !token.is_empty())
        || matches!(segments.as_slice(), ["customer", "sheets", token, "intake"] if !token.is_empty())
        || matches!(segments.as_slice(), ["customer", "sheets", token, "decisions", decision, "answer"] if !token.is_empty() && !decision.is_empty())
}

fn is_non_public_customer_path(path: &str) -> bool {
    path.starts_with("/customer/") && !is_customer_link_path(path)
}

fn wants_json(path: &str) -> bool {
    path == "/api"
        || path.starts_with("/api/")
        || path == "/mcp"
        || path.starts_with("/mcp/")
        || path.starts_with("/otlp/")
        || path == "/auth/me"
}

fn challenge(request: &Request) -> Response {
    let path = request.uri().path();
    let accepts_json = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|media_type| media_type.trim().starts_with("application/json"))
        });
    if wants_json(path) || accepts_json {
        return unauthorized();
    }
    let return_to = request
        .uri()
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("/");
    let encoded = url::form_urlencoded::byte_serialize(return_to.as_bytes()).collect::<String>();
    redirect(&format!("/auth/login?return_to={encoded}"))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, BEARER_SCHEME)],
        axum::Json(json!({ "error": "authentication required" })),
    )
        .into_response()
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|header| cookie_value(header, SESSION_COOKIE))
        .map(str::to_string)
}

fn session_cookie(token: &str, ttl_secs: u64, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={ttl_secs}{secure}")
}

fn clear_session_cookie(secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}")
}

fn redirect(location: &str) -> Response {
    (
        StatusCode::FOUND,
        [(header::LOCATION, location.to_string())],
    )
        .into_response()
}

fn error_response(status: StatusCode, message: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message.to_string(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request};

    #[test]
    fn only_health_and_auth_routes_are_public() {
        for path in [
            "/api/health",
            "/model-gateway/v1/chat/completions",
            "/auth/login",
            "/auth/callback",
            "/auth/logout",
            "/webhooks/forgejo",
            "/webhooks/github",
            "/.well-known/oauth-protected-resource",
            "/manifest.webmanifest",
            "/sw.js",
            "/icons/icon-192.png",
            "/customer/sheets/token",
            "/customer/sheets/token/decisions/00000000-0000-4000-8000-000000000001/answer",
            "/customer/sheets/token/intake",
        ] {
            assert!(is_public(path), "{path}");
        }
        for path in [
            "/",
            "/api/projects",
            "/model-gateway/v1/other",
            "/mcp",
            "/apps/projects/x/",
            "/auth/me",
            "/webhooks/gitlab",
            "/assets/index.js",
            "/icons",
            "/customer/sheets/token/other",
            "/customer/sheets/token/decisions/id",
            "/customer/sheets/token/decisions/id/answer/extra",
            "//customer/sheets/token",
            "/otlp/v1/traces",
            "/otlp/v1/logs",
        ] {
            assert!(!is_public(path), "{path}");
        }
    }

    #[test]
    fn api_and_mcp_want_json_errors() {
        assert!(wants_json("/api/projects"));
        assert!(wants_json("/mcp"));
        assert!(wants_json("/otlp/v1/traces"));
        assert!(wants_json("/otlp/v1/logs"));
        assert!(!wants_json("/"));
        assert!(!wants_json("/apps/projects/x/"));
    }

    #[test]
    fn session_cookie_has_the_required_attributes() {
        let cookie = session_cookie("token", 60, true);
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
        assert!(cookie.contains("Path=/"));
        assert!(cookie.contains("Max-Age=60"));
        assert!(cookie.contains("Secure"));
        assert!(!session_cookie("token", 60, false).contains("Secure"));
    }

    #[test]
    fn redirect_preserves_local_paths_and_encodes_queries() {
        let request = Request::builder()
            .method(Method::GET)
            .uri("/apps/projects/demo/?x=1&y=2")
            .body(Body::empty())
            .unwrap();
        let response = challenge(&request);
        assert_eq!(response.status(), StatusCode::FOUND);
        let location = response
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(
            location,
            "/auth/login?return_to=%2Fapps%2Fprojects%2Fdemo%2F%3Fx%3D1%26y%3D2"
        );
    }
}
