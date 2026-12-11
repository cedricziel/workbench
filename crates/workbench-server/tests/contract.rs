mod common;

use axum::body::Body;
use axum::http::{header, Request};
use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use workbench_core::api;
use workbench_core::testing::{MemorySessionStore, ScriptedAuthProvider};
use workbench_core::{
    hash_session_token, Actor, AuthService, Identity, PostgresStore, Role, Session,
    SessionAuthenticator, SessionStore, Store,
};
use workbench_server::{mcp::Toolset, web};

async fn tool(server: &workbench_server::Server, name: &str, arguments: Value) -> Value {
    Toolset::new(server.factory.clone())
        .call(name, arguments)
        .await
        .expect("tool should be dispatched")
}

async fn authenticated_call(
    router: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    token: &str,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    router
        .clone()
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn authenticated_router(
    server: &workbench_server::Server,
    database_url: &str,
    subjects: &[&str],
) -> (axum::Router, PostgresStore, HashMap<String, String>) {
    let store = PostgresStore::connect(database_url).await.unwrap();
    let mut tokens = HashMap::new();
    for subject in subjects {
        tokens.insert(
            (*subject).to_string(),
            store
                .create_api_token(subject, subject, subject)
                .await
                .unwrap()
                .value,
        );
    }
    let sessions = MemorySessionStore::new();
    let auth = Arc::new(AuthService::new(
        ScriptedAuthProvider::new(Identity {
            subject: "unused".into(),
            username: "unused".into(),
            email: None,
            display_name: None,
            groups: Vec::new(),
        }),
        sessions.clone(),
        vec![Arc::new(SessionAuthenticator::new(sessions))],
        Duration::from_secs(3600),
        true,
    ));
    let mut state = server.state();
    state.auth = Some(auth);
    (web::router(state), store, tokens)
}

fn payload(result: &Value) -> Value {
    let text = result["content"][0]["text"].as_str().expect("text content");
    serde_json::from_str(text).expect("tool payload is JSON")
}

fn operation(id: &str) -> &'static api::Operation {
    api::OPERATIONS
        .iter()
        .find(|operation| operation.id == id)
        .unwrap_or_else(|| panic!("missing operation {id}"))
}

fn assert_status(actual: StatusCode, operation: &api::Operation) {
    assert!(
        operation.success_statuses.contains(&actual.as_u16()),
        "{} {} returned {actual}",
        operation.method.unwrap(),
        operation.path.unwrap()
    );
}

#[tokio::test]
async fn registry_operations_exist_on_http_mcp_and_openapi() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let document = json(call(&router, Method::GET, "/openapi.json", None).await).await;
    let tools = Toolset::new(server.factory.clone()).tools();
    let tool_names: Vec<String> = tools["tools"]
        .as_array()
        .expect("tool list")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();

    let distinct_tool_names: HashSet<_> = api::OPERATIONS
        .iter()
        .filter_map(|operation| operation.mcp.as_ref().map(|mcp| mcp.name))
        .collect();
    let listed_tool_names: HashSet<_> = tool_names.iter().map(String::as_str).collect();
    assert_eq!(
        tool_names.len(),
        listed_tool_names.len(),
        "MCP lists a tool more than once"
    );
    assert_eq!(listed_tool_names, distinct_tool_names);
    let expected_org_tools: HashSet<_> = [
        "create_org",
        "list_orgs",
        "get_org",
        "update_org",
        "delete_org",
        "list_members",
        "update_member",
        "remove_member",
    ]
    .into_iter()
    .collect();
    let org_tools: HashSet<_> = tool_names
        .iter()
        .filter(|name| expected_org_tools.contains(name.as_str()))
        .map(String::as_str)
        .collect();
    assert_eq!(org_tools, expected_org_tools);
    assert_eq!(
        &tool_names[..9],
        [
            "get_health",
            "create_org",
            "list_orgs",
            "get_org",
            "update_org",
            "delete_org",
            "list_members",
            "update_member",
            "remove_member",
        ]
    );
    for http_only in [
        "create_invite",
        "list_invites",
        "delete_invite",
        "accept_invite",
        "create_token",
        "list_tokens",
        "delete_token",
    ] {
        assert!(
            !tool_names.iter().any(|name| name == http_only),
            "HTTP-only operation {http_only} leaked into MCP"
        );
    }
    for path in [
        "/api/orgs",
        "/api/orgs/{org_id}",
        "/api/orgs/{org_id}/members",
        "/api/orgs/{org_id}/members/{subject}",
        "/api/orgs/{org_id}/invites",
        "/api/orgs/{org_id}/invites/{invite_id}",
        "/api/invites/{token}/accept",
        "/api/tokens",
        "/api/tokens/{id}",
    ] {
        assert!(
            document["paths"].get(path).is_some(),
            "missing tenancy path {path}"
        );
    }
    for operation in api::OPERATIONS {
        if let (Some(method), Some(path)) = (operation.method, operation.path) {
            assert!(
                document["paths"][path]
                    .get(method.to_ascii_lowercase())
                    .is_some(),
                "HTTP operation {} missing from openapi",
                operation.id
            );
        }
        if let Some(mcp) = operation.mcp.as_ref() {
            assert!(
                listed_tool_names.contains(mcp.name),
                "operation {} missing from MCP tools",
                operation.id
            );
        }
    }
}

#[tokio::test]
async fn operator_worker_routes_require_an_oidc_operator_session() {
    let (server, _dir, db) = test_server().await;
    let store = PostgresStore::connect(db.url()).await.unwrap();
    let person_token = store
        .create_api_token("oidc-person", "person", "test")
        .await
        .unwrap()
        .value;
    let sessions = MemorySessionStore::new();
    let operator_session = "operator-session-token";
    let member_session = "member-session-token";
    for (token, groups) in [
        (operator_session, vec!["workbench-operators".to_string()]),
        (member_session, vec!["employees".to_string()]),
    ] {
        let now = chrono::Utc::now();
        sessions
            .insert_session(Session {
                token_hash: hash_session_token(token),
                identity: Identity {
                    subject: token.into(),
                    username: token.into(),
                    email: None,
                    display_name: None,
                    groups,
                },
                id_token: Some("scripted-oidc-id-token".into()),
                created_at: now,
                expires_at: now + chrono::Duration::hours(1),
            })
            .await
            .unwrap();
    }
    let auth = Arc::new(AuthService::new(
        ScriptedAuthProvider::new(Identity {
            subject: "unused".into(),
            username: "unused".into(),
            email: None,
            display_name: None,
            groups: Vec::new(),
        }),
        sessions.clone(),
        vec![Arc::new(SessionAuthenticator::new(sessions))],
        Duration::from_secs(3600),
        true,
    ));
    let mut state = server.state();
    state.auth = Some(auth);
    state.operator_group = Some("workbench-operators".into());
    let router = web::router(state);

    for (method, path, body) in [
        (Method::GET, "/api/operators/workers".to_string(), None),
        (
            Method::POST,
            "/api/operators/workers".to_string(),
            Some(json!({"name":"person-worker"})),
        ),
        (
            Method::POST,
            format!("/api/operators/workers/{}/tokens", uuid::Uuid::new_v4()),
            None,
        ),
        (
            Method::DELETE,
            format!(
                "/api/operators/workers/{}/tokens/{}",
                uuid::Uuid::new_v4(),
                uuid::Uuid::new_v4()
            ),
            None,
        ),
    ] {
        let response = authenticated_call(&router, method, &path, body, &person_token).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }

    let create = Request::builder()
        .method(Method::POST)
        .uri("/api/operators/workers")
        .header(
            header::COOKIE,
            format!("workbench_session={operator_session}"),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"name":"operator-worker"}).to_string()))
        .unwrap();
    let created = router.clone().oneshot(create).await.unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let created: Value = serde_json::from_slice(
        &axum::body::to_bytes(created.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    let worker_id = created["id"].as_str().unwrap();
    let issued = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/operators/workers/{worker_id}/tokens"))
                .header(
                    header::COOKIE,
                    format!("workbench_session={operator_session}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(issued.status(), StatusCode::CREATED);

    let outside = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/operators/workers")
                .header(
                    header::COOKIE,
                    format!("workbench_session={member_session}"),
                )
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"name":"member-worker"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(outside.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn discovery_routes_hide_foreign_orgs_and_projects() {
    let (server, _dir, db) = test_server().await;
    let (router, store, tokens) =
        authenticated_router(&server, db.url(), &["member-a", "member-b"]).await;
    let foreign_org = store
        .create_org(Some("Foreign"), "member-b", "member-b")
        .await
        .unwrap();
    let created = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{}/projects", foreign_org.id),
        Some(json!({"name":"Private"})),
        &tokens["member-b"],
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let project_id = json(created).await["id"].as_str().unwrap().to_string();

    assert_eq!(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/discovery"),
            None,
            &tokens["member-a"]
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/orgs/{}/personas", foreign_org.id),
            None,
            &tokens["member-a"]
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn customer_management_routes_hide_foreign_projects() {
    let (server, _dir, db) = test_server().await;
    let (router, _store, tokens) =
        authenticated_router(&server, db.url(), &["member-a", "member-b"]).await;
    let org = server
        .factory
        .create_org(Some("Customer owner org"), "member-b", "member-b")
        .await
        .unwrap();
    let project = server
        .factory
        .create_project(org.id, "member-b", Some("Customer project"))
        .await
        .unwrap();
    let foreign = authenticated_call(
        &router,
        Method::GET,
        &format!("/api/projects/{}/customer-contacts", project.id),
        None,
        &tokens["member-a"],
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
    let member = authenticated_call(
        &router,
        Method::GET,
        &format!("/api/projects/{}/customer-contacts", project.id),
        None,
        &tokens["member-b"],
    )
    .await;
    assert_eq!(member.status(), StatusCode::OK);
}

#[tokio::test]
async fn org_and_member_http_routes_enforce_membership_and_roles() {
    let (server, _dir, db) = test_server().await;
    let (router, store, tokens) =
        authenticated_router(&server, db.url(), &["owner", "admin", "member", "stranger"]).await;
    let owner_token = &tokens["owner"];
    let admin_token = &tokens["admin"];
    let member_token = &tokens["member"];
    let stranger_token = &tokens["stranger"];

    assert_eq!(
        call(&router, Method::POST, "/api/orgs", Some(json!({})))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let response = authenticated_call(
        &router,
        Method::POST,
        "/api/orgs",
        Some(json!({"name":"Acme"})),
        owner_token,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let org = json(response).await;
    let org_id = org["id"].as_str().unwrap().to_string();
    assert_eq!(org["slug"], "acme");
    let orgs =
        json(authenticated_call(&router, Method::GET, "/api/orgs", None, owner_token).await).await;
    assert_eq!(orgs.as_array().unwrap().len(), 1);
    assert_eq!(
        authenticated_call(
            &router,
            Method::GET,
            "/api/orgs/not-a-uuid",
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/orgs/{org_id}"),
            None,
            stranger_token
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    let duplicate = authenticated_call(
        &router,
        Method::POST,
        "/api/orgs",
        Some(json!({"name":"Acme"})),
        owner_token,
    )
    .await;
    assert_eq!(json(duplicate).await["slug"], "acme-2");
    let unnamed = authenticated_call(
        &router,
        Method::POST,
        "/api/orgs",
        Some(json!({})),
        owner_token,
    )
    .await;
    assert_eq!(json(unnamed).await["slug"], "org");
    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            "/api/orgs",
            Some(json!({"name":42})),
            owner_token
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    let seeded_admin = store
        .create_invite(org_id.parse().unwrap(), "owner", Role::Admin)
        .await
        .unwrap();
    store
        .redeem_invite(&seeded_admin.token, "admin", "admin")
        .await
        .unwrap();
    let seeded_member = store
        .create_invite(org_id.parse().unwrap(), "owner", Role::Member)
        .await
        .unwrap();
    store
        .redeem_invite(&seeded_member.token, "member", "member")
        .await
        .unwrap();
    let members = json(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/orgs/{org_id}/members"),
            None,
            owner_token,
        )
        .await,
    )
    .await;
    assert_eq!(members.as_array().unwrap().len(), 3);
    assert_eq!(members[0]["role"], "owner");
    assert_eq!(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/orgs/{org_id}"),
            None,
            member_token
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/orgs/{org_id}/members"),
            None,
            member_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    let renamed = authenticated_call(
        &router,
        Method::PATCH,
        &format!("/api/orgs/{org_id}"),
        Some(json!({"name":"Acme Labs"})),
        admin_token,
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    assert_eq!(json(renamed).await["slug"], "acme");
    assert_eq!(
        authenticated_call(
            &router,
            Method::PATCH,
            &format!("/api/orgs/{org_id}"),
            Some(json!({"name":"Nope"})),
            member_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::PATCH,
            &format!("/api/orgs/{org_id}/members/member"),
            Some(json!({"role":"admin"})),
            admin_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}/members/owner"),
            None,
            admin_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}"),
            None,
            member_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    let promoted = authenticated_call(
        &router,
        Method::PATCH,
        &format!("/api/orgs/{org_id}/members/member"),
        Some(json!({"role":"admin"})),
        owner_token,
    )
    .await;
    assert_eq!(promoted.status(), StatusCode::OK);
    assert_eq!(json(promoted).await["role"], "admin");
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}/members/member"),
            None,
            admin_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::PATCH,
            &format!("/api/orgs/{org_id}/members/member"),
            Some(json!({"role":"member"})),
            owner_token
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}/members/member"),
            None,
            admin_token
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}/members/owner"),
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    let owner_again = store
        .create_invite(org_id.parse().unwrap(), "owner", Role::Member)
        .await
        .unwrap();
    store
        .redeem_invite(&owner_again.token, "member", "member")
        .await
        .unwrap();
    let project = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{org_id}/projects"),
        Some(json!({"name":"Delete conflict"})),
        owner_token,
    )
    .await;
    assert_eq!(project.status(), StatusCode::CREATED);
    let project = json(project).await;
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}"),
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/projects/{}", project["id"].as_str().unwrap()),
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::PATCH,
            &format!("/api/orgs/{org_id}/members/member"),
            Some(json!({"role":"owner"})),
            owner_token
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{org_id}/members/owner"),
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::OK
    );

    let empty = json(
        authenticated_call(
            &router,
            Method::POST,
            "/api/orgs",
            Some(json!({"name":"Empty"})),
            owner_token,
        )
        .await,
    )
    .await;
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/orgs/{}", empty["id"].as_str().unwrap()),
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn foreign_project_is_hidden_for_every_project_item_route() {
    let (server, _dir, db) = test_server().await;
    let (router, store, tokens) =
        authenticated_router(&server, db.url(), &["owner", "outsider"]).await;
    let org_a = store
        .create_org(Some("Acme"), "owner", "owner")
        .await
        .unwrap();
    let org_b = store
        .create_org(Some("Beta"), "outsider", "outsider")
        .await
        .unwrap();
    let created = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{}/projects", org_a.id),
        Some(json!({"name":"Private project"})),
        &tokens["owner"],
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let project = json(created).await;
    let id = project["id"].as_str().unwrap();

    for (method, path, body) in [
        (Method::GET, format!("/api/projects/{id}"), None),
        (
            Method::PATCH,
            format!("/api/projects/{id}"),
            Some(json!({"name":"Stolen"})),
        ),
        (Method::DELETE, format!("/api/projects/{id}"), None),
        (
            Method::POST,
            format!("/api/projects/{id}/attempts"),
            Some(json!({"prompt":"must not run"})),
        ),
    ] {
        let response =
            authenticated_call(&router, method.clone(), &path, body, &tokens["outsider"]).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }

    assert!(store.get_org(org_b.id, "outsider").await.unwrap().is_some());
    assert_eq!(server.factory.counts().await.unwrap().attempts, 0);
    let owner_view = authenticated_call(
        &router,
        Method::GET,
        &format!("/api/projects/{id}"),
        None,
        &tokens["owner"],
    )
    .await;
    assert_eq!(owner_view.status(), StatusCode::OK);
    assert_eq!(json(owner_view).await["name"], "Private project");
}

#[tokio::test]
async fn invite_and_token_routes_enforce_lifecycle_and_redact_values() {
    let (server, _dir, db) = test_server().await;
    let (router, store, tokens) =
        authenticated_router(&server, db.url(), &["owner", "admin", "member", "stranger"]).await;
    let owner_token = &tokens["owner"];
    let admin_token = &tokens["admin"];
    let member_token = &tokens["member"];
    let stranger_token = &tokens["stranger"];
    let org = store
        .create_org(Some("Invites"), "owner", "owner")
        .await
        .unwrap();
    let org_id = org.id.to_string();
    let admin_invite = store
        .create_invite(org.id, "owner", Role::Admin)
        .await
        .unwrap();
    store
        .redeem_invite(&admin_invite.token, "admin", "admin")
        .await
        .unwrap();
    let member_invite = store
        .create_invite(org.id, "owner", Role::Member)
        .await
        .unwrap();
    store
        .redeem_invite(&member_invite.token, "member", "member")
        .await
        .unwrap();

    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            &format!("/api/orgs/{org_id}/invites"),
            Some(json!({})),
            member_token
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            &format!("/api/orgs/{org_id}/invites"),
            Some(json!({"role":"owner"})),
            admin_token
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    let invite = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{org_id}/invites"),
        Some(json!({"role":"member"})),
        admin_token,
    )
    .await;
    assert_eq!(invite.status(), StatusCode::CREATED);
    let invite = json(invite).await;
    let raw_invite = invite["token"].as_str().unwrap().to_string();
    assert!(invite["invite"]["expires_at"].is_string());
    let invites = text(
        authenticated_call(
            &router,
            Method::GET,
            &format!("/api/orgs/{org_id}/invites"),
            None,
            admin_token,
        )
        .await,
    )
    .await;
    assert!(!invites.contains(&raw_invite));
    let accepted = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/invites/{raw_invite}/accept"),
        None,
        stranger_token,
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::CREATED);
    let membership = json(accepted).await;
    assert_eq!(membership["org_id"], org_id);
    assert_eq!(membership["role"], "member");
    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            &format!("/api/invites/{raw_invite}/accept"),
            None,
            stranger_token
        )
        .await
        .status(),
        StatusCode::GONE
    );

    let duplicate = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{org_id}/invites"),
        Some(json!({})),
        admin_token,
    )
    .await;
    let duplicate = json(duplicate).await;
    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            &format!(
                "/api/invites/{}/accept",
                duplicate["token"].as_str().unwrap()
            ),
            None,
            member_token
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    let expired = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{org_id}/invites"),
        Some(json!({})),
        admin_token,
    )
    .await;
    let expired = json(expired).await;
    let expired_id: uuid::Uuid = expired["invite"]["id"].as_str().unwrap().parse().unwrap();
    let pool = sqlx::PgPool::connect(db.url()).await.unwrap();
    sqlx::query("UPDATE invites SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(expired_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            &format!("/api/invites/{}/accept", expired["token"].as_str().unwrap()),
            None,
            stranger_token
        )
        .await
        .status(),
        StatusCode::GONE
    );

    let revoked = authenticated_call(
        &router,
        Method::POST,
        &format!("/api/orgs/{org_id}/invites"),
        Some(json!({})),
        admin_token,
    )
    .await;
    let revoked = json(revoked).await;
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!(
                "/api/orgs/{org_id}/invites/{}",
                revoked["invite"]["id"].as_str().unwrap()
            ),
            None,
            admin_token
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        authenticated_call(
            &router,
            Method::POST,
            &format!("/api/invites/{}/accept", revoked["token"].as_str().unwrap()),
            None,
            stranger_token
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    let token = authenticated_call(
        &router,
        Method::POST,
        "/api/tokens",
        Some(json!({"name":"deploy"})),
        owner_token,
    )
    .await;
    assert_eq!(token.status(), StatusCode::CREATED);
    let token = json(token).await;
    let raw_token = token["value"].as_str().unwrap().to_string();
    let token_list =
        text(authenticated_call(&router, Method::GET, "/api/tokens", None, owner_token).await)
            .await;
    assert!(!token_list.contains(&raw_token));
    assert_eq!(
        authenticated_call(
            &router,
            Method::DELETE,
            &format!("/api/tokens/{}", token["token"]["id"].as_str().unwrap()),
            None,
            owner_token
        )
        .await
        .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn org_mcp_tools_use_the_callers_actor_membership() {
    let (server, _dir, db) = test_server().await;
    let store = PostgresStore::connect(db.url()).await.unwrap();
    let org = store
        .create_org(Some("MCP org"), "owner", "owner")
        .await
        .unwrap();
    let member_actor = store.actor_for_subject("owner", "owner").await.unwrap();
    let stranger_actor = Actor::new("stranger", "stranger", Vec::new());
    let member_tools = Toolset::with_actor(server.factory.clone(), member_actor);
    let stranger_tools = Toolset::with_actor(server.factory.clone(), stranger_actor);

    let member_result = member_tools
        .call("get_org", json!({"org_id":org.id}))
        .await
        .unwrap();
    assert_eq!(member_result["isError"], false);
    let stranger_result = stranger_tools
        .call("get_org", json!({"org_id":org.id}))
        .await
        .unwrap();
    assert_eq!(stranger_result["isError"], true);
    assert_eq!(
        payload(&stranger_result)["error"],
        format!("org not found: {}", org.id)
    );
    let stranger_members = stranger_tools
        .call("list_members", json!({"org_id":org.id}))
        .await
        .unwrap();
    assert_eq!(stranger_members["isError"], true);

    let created = member_tools
        .call("create_org", json!({"name":"Created through MCP"}))
        .await
        .unwrap();
    assert_eq!(created["isError"], false);
    let created_org = payload(&created);
    let created_id: uuid::Uuid = created_org["id"].as_str().unwrap().parse().unwrap();
    for (name, args) in [
        ("list_orgs", json!({})),
        ("get_org", json!({"org_id":created_id})),
        (
            "update_org",
            json!({"org_id":created_id,"name":"MCP renamed"}),
        ),
        ("list_members", json!({"org_id":created_id})),
    ] {
        let result = member_tools.call(name, args).await.unwrap();
        assert_eq!(result["isError"], false, "{name} returned {result}");
    }
    let invite = store
        .create_invite(created_id, "owner", Role::Member)
        .await
        .unwrap();
    store
        .redeem_invite(&invite.token, "remove-me", "remove-me")
        .await
        .unwrap();
    let promoted = member_tools
        .call(
            "update_member",
            json!({"org_id":created_id,"subject":"remove-me","role":"admin"}),
        )
        .await
        .unwrap();
    assert_eq!(promoted["isError"], false);
    let demoted = member_tools
        .call(
            "update_member",
            json!({"org_id":created_id,"subject":"remove-me","role":"member"}),
        )
        .await
        .unwrap();
    assert_eq!(demoted["isError"], false);
    let removed = member_tools
        .call(
            "remove_member",
            json!({"org_id":created_id,"subject":"remove-me"}),
        )
        .await
        .unwrap();
    assert_eq!(removed["isError"], false);
    let deleted = member_tools
        .call("delete_org", json!({"org_id":created_id}))
        .await
        .unwrap();
    assert_eq!(deleted["isError"], false);
}

#[tokio::test]
async fn every_registry_operation_answers_over_http() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let created = call(
        &router,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Contract Shop" })),
    )
    .await;
    assert_status(created.status(), operation("create_project"));
    let created = json(created).await;
    let project_id = created["id"].as_str().unwrap().to_string();

    let project_schema = &document_schema("Project");
    for key in project_schema["properties"].as_object().unwrap().keys() {
        assert!(
            created.get(key).is_some(),
            "project payload missing schema key {key}"
        );
    }

    assert_status(
        call(&router, Method::GET, "/api/projects", None)
            .await
            .status(),
        operation("list_projects"),
    );
    assert_status(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}"),
            None,
        )
        .await
        .status(),
        operation("get_project"),
    );
    assert_status(
        call(&router, Method::GET, "/api/health", None)
            .await
            .status(),
        operation("get_health"),
    );
    assert_status(
        call(
            &router,
            Method::PATCH,
            &format!("/api/projects/{project_id}"),
            Some(json!({ "name": "Renamed Shop" })),
        )
        .await
        .status(),
        operation("update_project"),
    );

    let attempt = call(
        &router,
        Method::POST,
        &format!("/api/projects/{project_id}/attempts"),
        Some(json!({ "prompt": "add a contact page" })),
    )
    .await;
    assert_status(attempt.status(), operation("submit_attempt"));
    let attempt = json(attempt).await;
    let attempt_id = attempt["id"].as_str().unwrap().to_string();

    let attempt_schema = &document_schema("Attempt");
    for key in attempt_schema["properties"].as_object().unwrap().keys() {
        assert!(
            attempt.get(key).is_some(),
            "attempt payload missing schema key {key}"
        );
    }

    assert_status(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/attempts"),
            None,
        )
        .await
        .status(),
        operation("list_attempts"),
    );
    assert_status(
        call(
            &router,
            Method::GET,
            &format!("/api/attempts/{attempt_id}"),
            None,
        )
        .await
        .status(),
        operation("get_attempt"),
    );

    let disposable = create_project(&router, "Disposable").await;
    assert_status(
        call(
            &router,
            Method::DELETE,
            &format!("/api/projects/{}", disposable["id"].as_str().unwrap()),
            None,
        )
        .await
        .status(),
        operation("delete_project"),
    );
}

#[tokio::test]
async fn every_registry_operation_is_callable_over_mcp() {
    let (server, _dir, _db) = test_server().await;
    let org = server
        .factory
        .create_org(Some("MCP Contract Org"), "local", "local")
        .await
        .unwrap();

    let created = tool(
        &server,
        "create_project",
        json!({ "org_id": org.id, "name": "MCP Contract" }),
    )
    .await;
    assert_eq!(created["isError"], false);
    let project = payload(&created);
    let project_id = project["id"].as_str().unwrap().to_string();

    let attempt = tool(
        &server,
        "submit_attempt",
        json!({ "project_id": project_id, "prompt": "add a page" }),
    )
    .await;
    assert_eq!(attempt["isError"], false);
    let attempt_id = payload(&attempt)["id"].as_str().unwrap().to_string();

    for (name, arguments) in [
        ("get_health", json!({})),
        ("list_projects", json!({ "org_id": org.id })),
        ("get_project", json!({ "id": project_id })),
        (
            "update_project",
            json!({ "id": project_id, "name": "MCP Renamed" }),
        ),
        ("list_attempts", json!({ "id": project_id })),
        ("get_attempt", json!({ "id": attempt_id })),
        ("delete_project", json!({ "id": project_id })),
    ] {
        let result = tool(&server, name, arguments).await;
        assert_eq!(result["isError"], false, "{name} returned {result}");
    }
}

/// Reads one component schema from the live OpenAPI document, so the key check
/// uses the same source the endpoint publishes.
fn document_schema(name: &str) -> Value {
    api::openapi()["components"]["schemas"][name].clone()
}

fn seed_repository(dir: &std::path::Path) -> String {
    let bare = dir.join("contract-workspace.git");
    let work = dir.join("contract-workspace");
    let git = |cwd: &std::path::Path, args: &[&str]| {
        let status = std::process::Command::new("git")
            .current_dir(cwd)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?} failed");
    };
    git(
        dir,
        &[
            "init",
            "--bare",
            "--initial-branch=main",
            bare.to_str().unwrap(),
        ],
    );
    git(
        dir,
        &["init", "--initial-branch=main", work.to_str().unwrap()],
    );
    std::fs::write(work.join("README.md"), "# Contract\n").unwrap();
    git(&work, &["add", "--all"]);
    git(
        &work,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "seed",
        ],
    );
    git(
        &work,
        &[
            "push",
            &format!("file://{}", bare.display()),
            "HEAD:refs/heads/main",
        ],
    );
    format!("file://{}", bare.display())
}

#[tokio::test]
async fn workspace_operations_work_over_http_and_mcp() {
    let (server, dir, _db) = test_server().await;
    let router = server.router();
    let repository_url = seed_repository(dir.path());

    let project = call(
        &router,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Contract CodeWorkspace", "repository_url": repository_url })),
    )
    .await;
    assert_eq!(project.status(), StatusCode::CREATED);
    let project = json(project).await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let thread = call(
        &router,
        Method::POST,
        "/api/threads",
        Some(json!({ "title": "HTTP work", "project_id": project_id })),
    )
    .await;
    let thread = json(thread).await;
    let thread_id = thread["id"].as_str().unwrap().to_string();

    let opened = call(
        &router,
        Method::POST,
        "/api/workspaces",
        Some(json!({ "thread_id": thread_id })),
    )
    .await;
    assert_eq!(opened.status(), StatusCode::CREATED);
    let workspace = json(opened).await;
    let workspace_id = workspace["id"].as_str().unwrap().to_string();

    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/api/workspaces/{workspace_id}/files"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::PUT,
            &format!("/api/workspaces/{workspace_id}/file"),
            Some(json!({ "path": "src/lib.rs", "content": "pub fn v() -> u8 { 1 }\n" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/api/workspaces/{workspace_id}/file?path=src/lib.rs"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/api/workspaces/{workspace_id}/diff"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::POST,
            &format!("/api/workspaces/{workspace_id}/checks"),
            Some(json!({ "check": "fmt" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::POST,
            &format!("/api/workspaces/{workspace_id}/publish"),
            Some(json!({ "title": "Contract change" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::DELETE,
            &format!("/api/workspaces/{workspace_id}/file?path=src/lib.rs"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::DELETE,
            &format!("/api/workspaces/{workspace_id}"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );

    let project_id: uuid::Uuid = project_id.parse().unwrap();
    let mcp_thread = server
        .conversations()
        .create_thread("MCP work", Some(project_id))
        .await
        .unwrap();
    let opened = tool(
        &server,
        "open_workspace",
        json!({ "thread_id": mcp_thread.id }),
    )
    .await;
    assert_eq!(opened["isError"], false, "{opened}");
    let workspace_id = payload(&opened)["id"].as_str().unwrap().to_string();

    for (name, arguments) in [
        ("list_workspace_files", json!({ "id": workspace_id })),
        (
            "read_workspace_file",
            json!({ "id": workspace_id, "path": "README.md" }),
        ),
        (
            "write_workspace_file",
            json!({ "id": workspace_id, "path": "src/lib.rs", "content": "pub fn v() {}\n" }),
        ),
        ("get_workspace_diff", json!({ "id": workspace_id })),
        (
            "run_workspace_check",
            json!({ "id": workspace_id, "check": "fmt" }),
        ),
        (
            "publish_workspace",
            json!({ "id": workspace_id, "title": "MCP change" }),
        ),
        (
            "delete_workspace_file",
            json!({ "id": workspace_id, "path": "src/lib.rs" }),
        ),
        ("close_workspace", json!({ "id": workspace_id })),
    ] {
        let result = tool(&server, name, arguments).await;
        assert_eq!(result["isError"], false, "{name} returned {result}");
    }
}
