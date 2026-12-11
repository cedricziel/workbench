mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use axum::{Extension, Json, Router};
use chrono::Utc;
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;
use workbench_core::store::DecisionDraft;
use workbench_core::testing::{MemorySessionStore, ScriptedAuthProvider};
use workbench_core::{
    hash_session_token, Attempt, AuthService, Identity, PostgresStore, Session,
    SessionAuthenticator, SessionStore, Store, SESSION_COOKIE,
};
use workbench_server::web;

struct AuthFixture {
    server: workbench_server::Server,
    _dir: tempfile::TempDir,
    _db: workbench_core::test_support::TestDatabase,
    sessions: Arc<MemorySessionStore>,
    provider: Arc<ScriptedAuthProvider>,
    token: String,
    unmember_token: String,
    router: Router,
    actor_router: Router,
}

async fn auth_fixture() -> AuthFixture {
    let (server, dir, db) = customer_server().await;
    let provider = ScriptedAuthProvider::new(Identity {
        subject: "user-1".into(),
        username: "alice".into(),
        email: Some("alice@example.test".into()),
        display_name: Some("Alice".into()),
        groups: vec!["admins".into()],
    });
    let sessions = MemorySessionStore::new();
    let store = PostgresStore::connect(db.url()).await.unwrap();
    store
        .create_org(Some("Alice's org"), "user-1", "alice")
        .await
        .unwrap();
    let token = store
        .create_api_token("user-1", "alice", "ci")
        .await
        .unwrap()
        .value;
    let unmember_token = store
        .create_api_token("user-2", "bob", "unaffiliated")
        .await
        .unwrap()
        .value;
    let session = Arc::new(SessionAuthenticator::new(sessions.clone()));
    let auth = Arc::new(AuthService::new(
        provider.clone(),
        sessions.clone(),
        vec![session],
        Duration::from_secs(3600),
        true,
    ));
    let mut state = server.state();
    state.auth = Some(auth);
    let actor_state = state.clone();
    let router = web::router(state);
    let actor_router = Router::new()
        .route("/actor", axum::routing::get(current_actor))
        .with_state(actor_state.clone())
        .layer(axum::middleware::from_fn_with_state(
            actor_state,
            workbench_server::auth::require_auth,
        ));
    AuthFixture {
        server,
        _dir: dir,
        _db: db,
        sessions,
        provider,
        token,
        unmember_token,
        router,
        actor_router,
    }
}

async fn current_actor(
    Extension(actor): Extension<workbench_core::Actor>,
) -> Json<workbench_core::Actor> {
    Json(actor)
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

    let api = get(router, "/api/orgs", &[]).await;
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
async fn org_list_returns_the_callers_stored_role() {
    let fixture = auth_fixture().await;
    let org_id = fixture.server.factory.list_orgs("user-1").await.unwrap()[0]
        .org
        .id;
    let store = PostgresStore::connect(fixture._db.url()).await.unwrap();
    store
        .create_org(Some("Other org"), "owner-2", "owner")
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO memberships (org_id, subject, username, role, created_at)
         VALUES ($1, 'user-2', 'bob', 'member', now()),
                ($1, 'user-3', 'carol', 'admin', now())",
    )
    .bind(org_id)
    .execute(store.pool())
    .await
    .unwrap();
    let member_token = fixture.unmember_token.clone();
    let admin_token = store
        .create_api_token("user-3", "carol", "admin")
        .await
        .unwrap()
        .value;

    for (token, role) in [
        (fixture.token.as_str(), "owner"),
        (member_token.as_str(), "member"),
        (admin_token.as_str(), "admin"),
    ] {
        let response = get(
            &fixture.router,
            "/api/orgs",
            &[("authorization", &format!("Bearer {token}"))],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let orgs = json(response).await;
        let listed = orgs
            .as_array()
            .unwrap()
            .iter()
            .find(|listed| listed["id"] == org_id.to_string())
            .unwrap();
        assert_eq!(listed["role"], role);
    }
    assert_eq!(
        workbench_core::api::component_schema("OrgListItem").unwrap()["required"],
        json!([
            "id",
            "slug",
            "name",
            "created_by",
            "created_at",
            "updated_at",
            "deleted_at",
            "role"
        ])
    );
}

#[tokio::test]
async fn login_creates_a_session_and_reports_the_identity() {
    let fixture = auth_fixture().await;
    let state = login(&fixture, "/api/orgs").await;
    let response = callback(&fixture, &state, "good-code").await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), "/api/orgs");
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

    let projects = get(&fixture.router, "/api/orgs", &[("cookie", &cookie)]).await;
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
    let authorization_value = format!("Bearer {}", fixture.token);
    let authorization = ("authorization", authorization_value.as_str());

    let projects = get(&fixture.router, "/api/orgs", &[authorization]).await;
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
                    "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "0" },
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
    assert_eq!(me["username"], "alice");
    assert_eq!(me["subject"], "user-1");

    let state = login(&fixture, "/").await;
    let session = cookie(&callback(&fixture, &state, "good-code").await);
    let session_me = json(get(&fixture.router, "/auth/me", &[("cookie", &session)]).await).await;
    assert_eq!(session_me["subject"], me["subject"]);
    assert_eq!(session_me["username"], me["username"]);
    let token_actor = json(get(&fixture.actor_router, "/actor", &[authorization]).await).await;
    let session_actor =
        json(get(&fixture.actor_router, "/actor", &[("cookie", &session)]).await).await;
    assert_eq!(session_actor, token_actor);
    assert_eq!(session_actor["subject"], "user-1");
    assert_eq!(session_actor["memberships"].as_array().unwrap().len(), 1);

    let invalid = get(
        &fixture.router,
        "/api/orgs",
        &[("authorization", "Bearer wrong")],
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn http_mcp_rejects_project_creation_without_an_org_membership() {
    let fixture = auth_fixture().await;
    let org_id = fixture.server.factory.list_orgs("user-1").await.unwrap()[0]
        .org
        .id;
    let authorization_value = format!("Bearer {}", fixture.unmember_token);
    let response = post_json(
        &fixture.router,
        "/mcp",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "create_project",
                "arguments": { "org_id": org_id, "name": "Unscoped project" },
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        }),
        &[
            ("authorization", authorization_value.as_str()),
            ("host", "workbench.local"),
            ("MCP-Protocol-Version", "2026-07-28"),
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", "create_project"),
            ("Accept", "application/json, text/event-stream"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["result"]["isError"], true);
    assert!(body["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("org not found"));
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

    let projects = get(&fixture.router, "/api/orgs", &[("cookie", &cookie)]).await;
    assert_eq!(projects.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn deployed_apps_require_a_session() {
    let fixture = auth_fixture().await;
    let org = fixture
        .server
        .factory
        .list_orgs("user-1")
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let project = fixture
        .server
        .factory
        .create_project(org.org.id, "user-1", Some("Gated App"))
        .await
        .unwrap();
    let attempt = fixture
        .server
        .factory
        .submit_attempt(project.id, "gated page")
        .await
        .unwrap();
    wait_for_deployed(&fixture.server.factory, attempt.id).await;
    let app_url = project.url.as_str();

    let foreign = get(
        &fixture.router,
        app_url,
        &[(
            "authorization",
            &format!("Bearer {}", fixture.unmember_token),
        )],
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);

    let anonymous = get(&fixture.router, app_url, &[]).await;
    assert_eq!(anonymous.status(), StatusCode::FOUND);
    assert!(location(&anonymous).starts_with("/auth/login?return_to="));

    let api_style = request(
        &fixture.router,
        Method::GET,
        app_url,
        &[("accept", "application/json")],
        Body::empty(),
    )
    .await;
    assert_eq!(api_style.status(), StatusCode::UNAUTHORIZED);

    let state = login(&fixture, "/").await;
    let cookie = cookie(&callback(&fixture, &state, "good-code").await);
    // Deployment activation writes the `current` pointer just after the
    // attempt reaches `deployed`; retry until the version is servable.
    let mut authenticated = None;
    for _ in 0..50 {
        let response = get(&fixture.router, app_url, &[("cookie", &cookie)]).await;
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
async fn org_invite_smoke_uses_a_second_identity_and_org_app_url() {
    let fixture = auth_fixture().await;
    let owner = post_json(
        &fixture.router,
        "/api/orgs",
        json!({"name":"Smoke Org"}),
        &[("authorization", &format!("Bearer {}", fixture.token))],
    )
    .await;
    assert_eq!(owner.status(), StatusCode::CREATED);
    let org: Value = json(owner).await;
    let org_id = org["id"].as_str().unwrap();

    let invited = post_json(
        &fixture.router,
        &format!("/api/orgs/{org_id}/invites"),
        json!({"role":"member"}),
        &[("authorization", &format!("Bearer {}", fixture.token))],
    )
    .await;
    assert_eq!(invited.status(), StatusCode::CREATED);
    let invite: Value = json(invited).await;
    let token = invite["token"].as_str().unwrap();
    let accepted = post_json(
        &fixture.router,
        &format!("/api/invites/{token}/accept"),
        json!({}),
        &[(
            "authorization",
            &format!("Bearer {}", fixture.unmember_token),
        )],
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::CREATED);
    assert_eq!(json(accepted).await["subject"], "user-2");

    let project = post_json(
        &fixture.router,
        &format!("/api/orgs/{org_id}/projects"),
        json!({"name":"Smoke App"}),
        &[("authorization", &format!("Bearer {}", fixture.token))],
    )
    .await;
    assert_eq!(project.status(), StatusCode::CREATED);
    let project: Value = json(project).await;
    assert_eq!(project["org_id"], org_id);
    assert_eq!(
        project["url"],
        format!("/apps/{}/smoke-app/", org["slug"].as_str().unwrap())
    );
}

#[tokio::test]
async fn expired_sessions_are_rejected() {
    let fixture = auth_fixture().await;
    let token = "expired-token";
    fixture
        .sessions
        .insert_session(Session {
            token_hash: hash_session_token(token),
            identity: Identity {
                subject: "old".into(),
                username: "old".into(),
                email: None,
                display_name: None,
                groups: Vec::new(),
            },
            id_token: None,
            created_at: Utc::now() - chrono::Duration::hours(2),
            expires_at: Utc::now() - chrono::Duration::hours(1),
        })
        .await
        .unwrap();
    let response = get(
        &fixture.router,
        "/api/orgs",
        &[("cookie", &format!("{SESSION_COOKIE}={token}"))],
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(fixture.sessions.is_empty());
}

#[tokio::test]
async fn worker_tokens_authenticate_only_worker_routes() {
    let fixture = auth_fixture().await;
    let state = fixture.server.state();
    let worker = workbench_core::WorkerIdentity {
        id: Uuid::new_v4(),
        name: format!("worker-{}", Uuid::new_v4()),
        created_at: Utc::now(),
        disabled_at: None,
    };
    state.store.create_worker(worker.clone()).await.unwrap();
    let issued = state
        .factory
        .issue_worker_token(worker.id)
        .await
        .unwrap()
        .unwrap();
    let worker_header = format!("Bearer {}", issued.value);

    let lease = request(
        &fixture.router,
        Method::POST,
        "/api/workers/v1/leases",
        &[("authorization", &worker_header)],
        Body::empty(),
    )
    .await;
    assert_eq!(lease.status(), StatusCode::OK);

    let person_on_worker = request(
        &fixture.router,
        Method::POST,
        "/api/workers/v1/leases",
        &[("authorization", &format!("Bearer {}", fixture.token))],
        Body::empty(),
    )
    .await;
    assert_eq!(person_on_worker.status(), StatusCode::UNAUTHORIZED);

    let state_value = login(&fixture, "/").await;
    let session_response = callback(&fixture, &state_value, "good-code").await;
    let session_cookie = cookie(&session_response);
    let session_on_worker = request(
        &fixture.router,
        Method::POST,
        "/api/workers/v1/leases",
        &[("cookie", &session_cookie)],
        Body::empty(),
    )
    .await;
    assert_eq!(session_on_worker.status(), StatusCode::UNAUTHORIZED);

    let worker_on_person = get(
        &fixture.router,
        "/api/orgs",
        &[("authorization", &worker_header)],
    )
    .await;
    assert_eq!(worker_on_person.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn disabled_auth_keeps_the_surfaces_open() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    assert_eq!(
        get(&router, "/api/orgs", &[]).await.status(),
        StatusCode::OK
    );
    let me = get(&router, "/auth/me", &[]).await;
    assert_eq!(me.status(), StatusCode::OK);
    let me = json(me).await;
    assert_eq!(me["authenticated"], false);
    assert_eq!(me["mode"], "disabled");

    let project = create_project(&router, "Local App").await;
    let attempt =
        submit_attempt(&router, project["id"].as_str().unwrap(), "public local app").await;
    wait_for_deployed_and_live(&server, uuid(&attempt["id"])).await;
    let app = get(&router, project["url"].as_str().unwrap(), &[]).await;
    assert_eq!(app.status(), StatusCode::OK);
}

#[tokio::test]
async fn protected_resource_metadata_is_not_published() {
    let headers = [("host", "workbench.local"), ("x-forwarded-proto", "https")];
    let uri = "/.well-known/oauth-protected-resource";

    let (server, _dir, _db) = test_server().await;
    let disabled = get(&server.router(), uri, &headers).await;
    assert_eq!(disabled.status(), StatusCode::NOT_FOUND);

    let fixture = auth_fixture().await;
    let oidc = get(&fixture.router, uri, &headers).await;
    assert_eq!(oidc.status(), StatusCode::NOT_FOUND);
    assert!(oidc.headers().get(header::LOCATION).is_none());
}

#[tokio::test]
async fn oidc_exempts_only_the_three_customer_link_routes() {
    let fixture = auth_fixture().await;
    let public = [
        (
            Method::GET,
            "/customer/sheets/invalid",
            Vec::new(),
            Body::empty(),
        ),
        (
            Method::POST,
            "/customer/sheets/invalid/decisions/00000000-0000-0000-0000-000000000001/answer",
            vec![("content-type", "application/json")],
            Body::from(r#"{"answer":"yes"}"#),
        ),
        (
            Method::POST,
            "/customer/sheets/invalid/intake",
            vec![("content-type", "text/csv")],
            Body::from("name,email\nA,a@example.test\n"),
        ),
    ];
    for (method, path, headers, body) in public {
        let response = request(&fixture.router, method, path, &headers, body).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert!(response.headers().get(header::LOCATION).is_none());
        assert_eq!(
            response
                .headers()
                .get(header::REFERRER_POLICY)
                .and_then(|value| value.to_str().ok()),
            Some("no-referrer"),
            "{path} reached the customer route handler"
        );
    }

    let project_id = Uuid::new_v4();
    let private = get(
        &fixture.router,
        &format!("/api/projects/{project_id}/customer-contacts"),
        &[],
    )
    .await;
    assert_eq!(private.status(), StatusCode::UNAUTHORIZED);

    let lookalike = get(&fixture.router, "/customer/sheets/invalid/extra", &[]).await;
    assert_eq!(lookalike.status(), StatusCode::NOT_FOUND);
    assert!(lookalike.headers().get(header::LOCATION).is_none());
}

#[tokio::test]
async fn customer_sheet_token_cannot_authorize_mcp() {
    let fixture = auth_fixture().await;
    let org_id = fixture.server.factory.list_orgs("user-1").await.unwrap()[0]
        .org
        .id;
    let project = fixture
        .server
        .factory
        .create_project(org_id, "user-1", Some("Customer project"))
        .await
        .unwrap();
    let contact = fixture
        .server
        .factory
        .create_customer_contact(project.id, Some("Customer".into()), Some("en"))
        .await
        .unwrap();
    let stage = fixture
        .server
        .factory
        .list_stages(project.id)
        .await
        .unwrap()
        .into_iter()
        .find(|stage| !stage.auto_start)
        .unwrap();
    let attempt = Attempt::new(&project, "Customer token fixture");
    let attempt_id = attempt.id;
    let store = PostgresStore::connect(fixture._db.url()).await.unwrap();
    store.insert_attempt(attempt).await.unwrap();
    let decision_id = Uuid::new_v4();
    store
        .file_decision(&DecisionDraft {
            id: decision_id,
            project_id: project.id,
            board_stage_id: stage.id,
            question: "Share this detail?".into(),
            kind: "customer-question".into(),
            evidence: json!({"summary": "customer-facing fixture"}),
            attempt_id,
            options: Vec::new(),
            default_applied: None,
            blocking: "informational".into(),
            audience: "customer".into(),
            dedupe_key: format!("question:customer-question:{}", "a".repeat(64)),
            affected_work_item_ids: Vec::new(),
            created_at: workbench_core::domain::now(),
        })
        .await
        .unwrap();
    let (_, customer_token) = fixture
        .server
        .factory
        .create_customer_sheet(project.id, contact.id, &[decision_id], None)
        .await
        .unwrap();
    let authorization = format!("Bearer {}", customer_token.as_str());
    let response = post_json(
        &fixture.router,
        "/mcp",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "get_health",
                "arguments": {},
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        }),
        &[
            ("authorization", authorization.as_str()),
            ("host", "workbench.local"),
            ("MCP-Protocol-Version", "2026-07-28"),
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", "get_health"),
            ("Accept", "application/json, text/event-stream"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
