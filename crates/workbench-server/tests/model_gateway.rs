mod common;

use axum::body::Body;
use axum::{routing::post, Json, Router};
use common::{create_project, text};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;
use workbench_core::{
    hash_session_token, Attempt, AttemptCredentialClaims, AttemptCredentialVerifier, AttemptScope,
    AuthService, Config, HmacAttemptCredentialVerifier, Identity, ModelBudgetLimits,
    ModelGatewayConfig, PostgresStore, Session, SessionAuthenticator, SessionStore, Stage, Store,
};

#[derive(Clone)]
struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl Write for CaptureWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "current_thread")]
async fn gateway_authenticates_generating_attempts_without_logging_secrets() {
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(|Json(request): Json<Value>| async move {
            Json(json!({
                "id": "echo-response",
                "usage": {"prompt_tokens": 12, "completion_tokens": 8},
                "echo": request
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let _dir = tempfile::tempdir().unwrap();
    let _db = workbench_core::test_support::TestDatabase::start().await;
    let secret = "01234567890123456789012345678901";
    let config = Config::local(_dir.path(), _db.url()).with_model_gateway(
        ModelGatewayConfig::new(
            "fake-provider",
            "fixed-model",
            format!("http://{upstream_address}/v1"),
            "top-secret-provider-key",
            secret,
        )
        .unwrap(),
        ModelBudgetLimits::new(Some(1000), Some(10_000), Some(20_000)).unwrap(),
    );
    let server = workbench_server::Server::build_with_config(config)
        .await
        .unwrap();
    let state = server.state();
    let router = server.router();
    let project = create_project(&router, "Gateway Test").await;
    let project_record = state
        .store
        .get_project(common::uuid(&project["id"]))
        .await
        .unwrap()
        .unwrap();
    let mut attempt = Attempt::new(&project_record, "safe seed");
    attempt.stage = Stage::Generating;
    let stored = state
        .store
        .insert_attempt_with_revision(attempt, "gateway-test")
        .await
        .unwrap();
    let scope = AttemptScope {
        attempt_id: stored.id,
        project_id: stored.project_id,
        org_id: project_record.org_id,
    };
    let verifier = HmacAttemptCredentialVerifier::new(secret.as_bytes().to_vec()).unwrap();
    let router = server.router();

    let request_body = serde_json::json!({
        "model":"untrusted-model",
        "max_tokens":40,
        "messages":[{"role":"user","content":"private-prompt-marker"}]
    })
    .to_string();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let token = verifier
        .issue(AttemptCredentialClaims::new(scope, now + 300), now)
        .unwrap();
    let log_output = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE)
        .with_writer({
            let log_output = log_output.clone();
            move || CaptureWriter(log_output.clone())
        })
        .finish();
    let dispatch = tracing::Dispatch::new(subscriber);
    let _guard = tracing::dispatcher::set_default(&dispatch);
    tracing::info!("gateway-test-capture-marker");

    let oversized_marker = "oversized-request-marker";
    let oversized = router
        .clone()
        .oneshot(
            axum::http::Request::post("/model-gateway/v1/chat/completions")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    "{oversized_marker}{}",
                    "x".repeat(1_048_576)
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        oversized.status(),
        axum::http::StatusCode::PAYLOAD_TOO_LARGE
    );
    let oversized_response = text(oversized).await;
    assert!(!oversized_response.contains(oversized_marker));

    let wrong = router
        .clone()
        .oneshot(
            axum::http::Request::post("/model-gateway/v1/chat/completions")
                .header("authorization", "Bearer wrong-token")
                .header("content-type", "application/json")
                .body(Body::from(request_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong.status(), axum::http::StatusCode::UNAUTHORIZED);

    let expired = verifier
        .issue(AttemptCredentialClaims::new(scope, now + 1), now)
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let expired_response = router
        .clone()
        .oneshot(
            axum::http::Request::post("/model-gateway/v1/chat/completions")
                .header("authorization", format!("Bearer {expired}"))
                .header("content-type", "application/json")
                .body(Body::from(request_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        expired_response.status(),
        axum::http::StatusCode::UNAUTHORIZED
    );

    let token = format!("bEaReR {token}");
    let mut stored = server
        .state()
        .store
        .get_attempt(scope.attempt_id)
        .await
        .unwrap()
        .unwrap();
    stored.stage = Stage::Building;
    server
        .state()
        .store
        .update_attempt(stored.clone())
        .await
        .unwrap();
    let inactive = router
        .clone()
        .oneshot(
            axum::http::Request::post("/model-gateway/v1/chat/completions")
                .header("authorization", &token)
                .header("content-type", "application/json")
                .body(Body::from(request_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(inactive.status(), axum::http::StatusCode::UNAUTHORIZED);

    stored.stage = Stage::Generating;
    server.state().store.update_attempt(stored).await.unwrap();
    let response = router
        .oneshot(
            axum::http::Request::post("/model-gateway/v1/chat/completions")
                .header("authorization", &token)
                .header("content-type", "application/json")
                .body(Body::from(request_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let response = text(response).await;
    assert!(response.contains("private-prompt-marker"));
    assert!(!response.contains(&token));

    let logs = String::from_utf8(log_output.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("gateway-test-capture-marker"));
    assert!(!logs.contains("private-prompt-marker"));
    assert!(!logs.contains(oversized_marker));
    assert!(!logs.contains(&token));
    assert!(!logs.contains("wrong-token"));
}

#[tokio::test]
async fn disabled_gateway_route_is_not_mounted() {
    let (server, _dir, _db) = common::test_server().await;
    let response = server
        .router()
        .oneshot(
            axum::http::Request::post("/model-gateway/v1/chat/completions")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn oidc_gateway_rejects_sessions_api_tokens_and_missing_bearer() {
    let dir = tempfile::tempdir().unwrap();
    let db = workbench_core::test_support::TestDatabase::start().await;
    let config = Config::local(dir.path(), db.url()).with_model_gateway(
        ModelGatewayConfig::new(
            "fake-provider",
            "fixed-model",
            "http://127.0.0.1:9/v1",
            "provider-key",
            "01234567890123456789012345678901",
        )
        .unwrap(),
        ModelBudgetLimits::new(Some(1000), Some(10_000), Some(20_000)).unwrap(),
    );
    let server = workbench_server::Server::build_with_config(config)
        .await
        .unwrap();
    let store = PostgresStore::connect(db.url()).await.unwrap();
    let api_token = store
        .create_api_token("oidc-user", "alice", "gateway-test")
        .await
        .unwrap()
        .value;
    let sessions = workbench_core::testing::MemorySessionStore::new();
    let identity = Identity {
        subject: "oidc-user".into(),
        username: "alice".into(),
        email: None,
        display_name: None,
        groups: Vec::new(),
    };
    let provider = workbench_core::testing::ScriptedAuthProvider::new(identity.clone());
    let session_token = "existing-session";
    let created_at = chrono::Utc::now();
    sessions
        .insert_session(Session {
            token_hash: hash_session_token(session_token),
            identity,
            id_token: None,
            created_at,
            expires_at: created_at + chrono::Duration::hours(1),
        })
        .await
        .unwrap();
    let session_auth = Arc::new(SessionAuthenticator::new(Arc::new(store)));
    let auth = Arc::new(AuthService::new(
        provider,
        sessions.clone(),
        vec![session_auth],
        Duration::from_secs(3600),
        true,
    ));
    let mut state = server.state();
    state.auth = Some(auth);
    let router = workbench_server::web::router(state);

    for (authorization, cookie) in [
        (None, Some("workbench_session=existing-session")),
        (Some(format!("Bearer {api_token}")), None),
        (None, None),
    ] {
        let mut builder = axum::http::Request::post("/model-gateway/v1/chat/completions");
        if let Some(authorization) = authorization.as_deref() {
            builder = builder.header("authorization", authorization);
        }
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        let body = if authorization.is_some() {
            Body::from(r#"{"max_tokens":40,"messages":[]}"#)
        } else {
            Body::empty()
        };
        let response = router
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get("www-authenticate").unwrap(),
            "Bearer"
        );
    }
}
