mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use chrono::Utc;
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use url::Url;
use workbench_core::testing::{MemorySessionStore, ScriptedAuthProvider};
use workbench_core::{
    hash_session_token, ApiToken, AuthService, BearerAuthenticator, Identity, Session,
    SessionAuthenticator, SessionStore, SESSION_COOKIE,
};
use workbench_server::web;

struct AuthFixture {
    server: workbench_server::Server,
    _dir: tempfile::TempDir,
    _db: workbench_core::test_support::TestDatabase,
    sessions: Arc<MemorySessionStore>,
    provider: Arc<ScriptedAuthProvider>,
    router: Router,
}

async fn auth_fixture() -> AuthFixture {
    let (server, dir, db) = test_server().await;
    let provider = ScriptedAuthProvider::new(Identity {
        subject: "user-1".into(),
        username: "alice".into(),
        email: Some("alice@example.test".into()),
        display_name: Some("Alice".into()),
        groups: vec!["admins".into()],
    });
    let sessions = MemorySessionStore::new();
    let bearer = Arc::new(BearerAuthenticator::new(vec![ApiToken::new(
        "ci",
        "test-token",
    )]));
    let session = Arc::new(SessionAuthenticator::new(sessions.clone()));
    let auth = Arc::new(AuthService::new(
        provider.clone(),
        sessions.clone(),
        vec![bearer, session],
        Duration::from_secs(3600),
        true,
    ));
    let mut state = server.state();
    state.auth = Some(auth);
    let router = web::router(state);
    AuthFixture {
        server,
        _dir: dir,
        _db: db,
        sessions,
        provider,
        router,
    }
}

async fn request(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Body,
) -> Response {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    router
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap()
}

async fn get(router: &Router, uri: &str, headers: &[(&str, &str)]) -> Response {
    request(router, Method::GET, uri, headers, Body::empty()).await
}

async fn post_json(router: &Router, uri: &str, body: Value, headers: &[(&str, &str)]) -> Response {
    let mut all = vec![("content-type", "application/json")];
    all.extend_from_slice(headers);
    request(
        router,
        Method::POST,
        uri,
        &all,
        Body::from(body.to_string()),
    )
    .await
}

fn location(response: &Response) -> String {
    response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("location header")
        .to_string()
}

fn cookie(response: &Response) -> String {
    response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .expect("set-cookie header")
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn state_from_login(location: &str) -> String {
    Url::parse(location)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned())
        .expect("state in provider URL")
}

async fn login(fixture: &AuthFixture, return_to: &str) -> String {
    let response = get(
        &fixture.router,
        &format!("/auth/login?return_to={return_to}"),
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::FOUND);
    let location = location(&response);
    assert!(location.starts_with("https://idp.example.test/authorize"));
    state_from_login(&location)
}

async fn callback(fixture: &AuthFixture, state: &str, code: &str) -> Response {
    get(
        &fixture.router,
        &format!("/auth/callback?state={state}&code={code}"),
        &[],
    )
    .await
}

#[tokio::test]
async fn unauthenticated_surfaces_are_challenged() {
    let fixture = auth_fixture().await;
    let router = &fixture.router;

    let api = get(router, "/api/projects", &[]).await;
    assert_eq!(api.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        api.headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok()),
        Some("Bearer")
    );
    assert!(json(api).await["error"].is_string());

    let console = get(router, "/", &[]).await;
    assert_eq!(console.status(), StatusCode::FOUND);
    assert_eq!(location(&console), "/auth/login?return_to=%2F");

    let mcp = post_json(
        router,
        "/mcp",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        &[],
    )
    .await;
    assert_eq!(mcp.status(), StatusCode::UNAUTHORIZED);

    let me = get(router, "/auth/me", &[]).await;
    assert_eq!(me.status(), StatusCode::UNAUTHORIZED);

    let health = get(router, "/api/health", &[]).await;
    assert_eq!(health.status(), StatusCode::OK);

    // The UI may not be built here, so a public file can be 200 or 404.
    for path in ["/manifest.webmanifest", "/sw.js", "/icons/icon-192.png"] {
        let response = get(router, path, &[]).await;
        assert!(
            matches!(response.status(), StatusCode::OK | StatusCode::NOT_FOUND),
            "{path}: {}",
            response.status()
        );
    }
    let asset = get(router, "/assets/index.js", &[]).await;
    assert_eq!(asset.status(), StatusCode::FOUND);

    let login = get(router, "/auth/login", &[]).await;
    assert_eq!(login.status(), StatusCode::FOUND);
    assert!(location(&login).starts_with("https://idp.example.test/authorize"));
}

#[tokio::test]
async fn login_creates_a_session_and_reports_the_identity() {
    let fixture = auth_fixture().await;
    let state = login(&fixture, "/api/projects").await;
    let response = callback(&fixture, &state, "good-code").await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), "/api/projects");
    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(set_cookie.contains("Secure"));
    assert!(set_cookie.starts_with(&format!("{SESSION_COOKIE}=")));
    let cookie = cookie(&response);

    let projects = get(&fixture.router, "/api/projects", &[("cookie", &cookie)]).await;
    assert_eq!(projects.status(), StatusCode::OK);

    let me = get(&fixture.router, "/auth/me", &[("cookie", &cookie)]).await;
    assert_eq!(me.status(), StatusCode::OK);
    let me = json(me).await;
    assert_eq!(me["authenticated"], true);
    assert_eq!(me["username"], "alice");
    assert_eq!(me["subject"], "user-1");
    assert_eq!(me["groups"], json!(["admins"]));
    assert_eq!(fixture.sessions.len(), 1);
}

#[tokio::test]
async fn callback_state_is_single_use_and_unknown_state_is_rejected() {
    let fixture = auth_fixture().await;
    let state = login(&fixture, "/").await;
    assert_eq!(
        callback(&fixture, &state, "good-code").await.status(),
        StatusCode::FOUND
    );
    assert_eq!(
        callback(&fixture, &state, "good-code").await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        callback(&fixture, "missing", "good-code").await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(fixture.sessions.len(), 1);
}

#[tokio::test]
async fn provider_failure_is_reported_without_a_session() {
    let fixture = auth_fixture().await;
    fixture.provider.fail_complete();
    let state = login(&fixture, "/").await;
    let response = callback(&fixture, &state, "good-code").await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(fixture.sessions.is_empty());
}

#[tokio::test]
async fn unsafe_return_paths_fall_back_to_root() {
    let fixture = auth_fixture().await;
    let state = login(&fixture, "https://evil.example").await;
    let response = callback(&fixture, &state, "good-code").await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), "/");
}

#[tokio::test]
async fn bearer_authenticates_api_mcp_and_me() {
    let fixture = auth_fixture().await;
    let authorization = ("authorization", "Bearer test-token");

    let projects = get(&fixture.router, "/api/projects", &[authorization]).await;
    assert_eq!(projects.status(), StatusCode::OK);

    let mcp = post_json(
        &fixture.router,
        "/mcp",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        }),
        &[
            authorization,
            ("host", "workbench.local"),
            ("MCP-Protocol-Version", "2026-07-28"),
            ("Mcp-Method", "tools/list"),
            ("Accept", "application/json, text/event-stream"),
        ],
    )
    .await;
    assert_eq!(mcp.status(), StatusCode::OK);
    assert!(json(mcp).await["result"]["tools"].is_array());

    let me = get(&fixture.router, "/auth/me", &[authorization]).await;
    assert_eq!(me.status(), StatusCode::OK);
    let me = json(me).await;
    assert_eq!(me["username"], "ci");
    assert_eq!(me["subject"], "api:ci");

    let invalid = get(
        &fixture.router,
        "/api/projects",
        &[("authorization", "Bearer wrong")],
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn logout_deletes_the_session_and_expires_the_cookie() {
    let fixture = auth_fixture().await;
    let state = login(&fixture, "/").await;
    let cookie = cookie(&callback(&fixture, &state, "good-code").await);

    let response = get(&fixture.router, "/auth/logout", &[("cookie", &cookie)]).await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), "https://idp.example.test/logout");
    let cleared = response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cleared.contains("Max-Age=0"));
    assert!(fixture.sessions.is_empty());

    let projects = get(&fixture.router, "/api/projects", &[("cookie", &cookie)]).await;
    assert_eq!(projects.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn deployed_apps_require_a_session() {
    let fixture = auth_fixture().await;
    let project = fixture
        .server
        .factory
        .create_project(Some("Gated App"))
        .await
        .unwrap();
    let attempt = fixture
        .server
        .factory
        .submit_attempt(project.id, "gated page")
        .await
        .unwrap();
    wait_for_deployed(&fixture.server.factory, attempt.id).await;
    let slug = project.slug.as_str();

    let anonymous = get(&fixture.router, &format!("/apps/projects/{slug}/"), &[]).await;
    assert_eq!(anonymous.status(), StatusCode::FOUND);
    assert!(location(&anonymous).starts_with("/auth/login?return_to="));

    let state = login(&fixture, "/").await;
    let cookie = cookie(&callback(&fixture, &state, "good-code").await);
    // Deployment activation writes the `current` pointer just after the
    // attempt reaches `deployed`; retry until the version is servable.
    let mut authenticated = None;
    for _ in 0..50 {
        let response = get(
            &fixture.router,
            &format!("/apps/projects/{slug}/"),
            &[("cookie", &cookie)],
        )
        .await;
        if response.status() == StatusCode::OK {
            authenticated = Some(response);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let authenticated = authenticated.expect("deployed app becomes servable");
    assert!(text(authenticated).await.contains("gated page"));
}

#[tokio::test]
async fn expired_sessions_are_rejected() {
    let fixture = auth_fixture().await;
    let token = "expired-token";
    fixture
        .sessions
        .insert_session(Session {
            token_hash: hash_session_token(token),
            identity: Identity::api("old"),
            id_token: None,
            created_at: Utc::now() - chrono::Duration::hours(2),
            expires_at: Utc::now() - chrono::Duration::hours(1),
        })
        .await
        .unwrap();
    let response = get(
        &fixture.router,
        "/api/projects",
        &[("cookie", &format!("{SESSION_COOKIE}={token}"))],
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(fixture.sessions.is_empty());
}

#[tokio::test]
async fn disabled_auth_keeps_the_surfaces_open() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    assert_eq!(
        get(&router, "/api/projects", &[]).await.status(),
        StatusCode::OK
    );
    let me = get(&router, "/auth/me", &[]).await;
    assert_eq!(me.status(), StatusCode::OK);
    let me = json(me).await;
    assert_eq!(me["authenticated"], false);
    assert_eq!(me["mode"], "disabled");
}

#[tokio::test]
async fn protected_resource_metadata_names_the_issuer() {
    let fixture = auth_fixture().await;
    let response = get(
        &fixture.router,
        "/.well-known/oauth-protected-resource",
        &[("host", "workbench.local"), ("x-forwarded-proto", "https")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let document = json(response).await;
    assert_eq!(document["resource"], "https://workbench.local/mcp");
    assert_eq!(
        document["authorization_servers"],
        json!(["https://idp.example.test"])
    );
    assert_eq!(document["bearer_methods_supported"], json!(["header"]));
}
