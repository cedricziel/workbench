mod common;

use async_trait::async_trait;
use axum::body::Body;
use common::{create_project, submit_attempt, text, wait_for_terminal};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;
use workbench_core::{
    AttemptCredentialClaims, AttemptCredentialVerifier, AttemptScope,
    HmacAttemptCredentialVerifier, ModelGateway, Result, Stage,
};

#[derive(Default)]
struct FakeGateway {
    requests: Mutex<Vec<serde_json::Value>>,
}

#[async_trait]
impl ModelGateway for FakeGateway {
    async fn complete(
        &self,
        _: workbench_core::VerifiedScope,
        _: i64,
        request: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.requests.lock().unwrap().push(request);
        Ok(serde_json::json!({"choices":[{"message":{"content":"model reply"}}]}))
    }
}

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
    let (server, _dir, _db) = common::test_server().await;
    let router = server.router();
    let project = create_project(&router, "Gateway Test").await;
    let attempt = submit_attempt(&router, project["id"].as_str().unwrap(), "safe seed").await;
    wait_for_terminal(&server.factory, common::uuid(&attempt["id"])).await;

    let mut state = server.state();
    let mut stored = state
        .store
        .get_attempt(common::uuid(&attempt["id"]))
        .await
        .unwrap()
        .unwrap();
    stored.stage = Stage::Generating;
    state.store.update_attempt(stored.clone()).await.unwrap();
    let project_record = state
        .store
        .get_project(stored.project_id)
        .await
        .unwrap()
        .unwrap();
    let scope = AttemptScope {
        attempt_id: stored.id,
        project_id: stored.project_id,
        org_id: project_record.org_id,
    };
    let verifier = Arc::new(HmacAttemptCredentialVerifier::new(vec![42; 32]).unwrap());
    let gateway = Arc::new(FakeGateway::default());
    state.model_gateway = Some(gateway.clone());
    state.model_gateway_verifier = Some(verifier.clone());
    let router = workbench_server::web::router(state);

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

    let token = format!("Bearer {token}");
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
    assert!(response.contains("model reply"));
    assert!(!response.contains("private-prompt-marker"));
    assert!(!response.contains(&token));
    assert_eq!(gateway.requests.lock().unwrap().len(), 1);
    assert_eq!(
        gateway.requests.lock().unwrap()[0]["messages"][0]["content"],
        "private-prompt-marker"
    );

    let logs = String::from_utf8(log_output.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("gateway-test-capture-marker"));
    assert!(!logs.contains("private-prompt-marker"));
    assert!(!logs.contains(oversized_marker));
    assert!(!logs.contains(&token));
    assert!(!logs.contains("wrong-token"));
}
