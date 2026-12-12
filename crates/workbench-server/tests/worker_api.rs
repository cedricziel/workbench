mod common;

use axum::body::{Body, Bytes};
use axum::http::{header, Method, Request, StatusCode};
use base64::Engine as _;
use common::{json, test_server_without_dispatch};
use serde_json::{json, Value};
use sha2::Digest;
use tower::ServiceExt;
use uuid::Uuid;
use workbench_core::{Attempt, AttemptLease, LeaseClaim};

async fn worker_token(state: &workbench_server::web::AppState, name: &str) -> String {
    let worker = workbench_core::WorkerIdentity {
        id: Uuid::new_v4(),
        name: name.into(),
        created_at: chrono::Utc::now(),
        disabled_at: None,
    };
    state.store.create_worker(worker.clone()).await.unwrap();
    state
        .factory
        .issue_worker_token(worker.id)
        .await
        .unwrap()
        .unwrap()
        .value
}

async fn request(
    router: &axum::Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> axum::response::Response {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = if let Some(value) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(value.to_string())
    } else {
        Body::empty()
    };
    router
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap()
}

async fn queued_attempt(
    server: &workbench_server::Server,
    db: &workbench_core::test_support::TestDatabase,
    name: &str,
) -> Attempt {
    let project_json = common::create_project(&server.router(), name).await;
    let project = server
        .factory
        .get_project(Uuid::parse_str(project_json["id"].as_str().unwrap()).unwrap())
        .await
        .unwrap();
    let attempt = Attempt::new(&project, "worker API integration test");
    let pool = sqlx::PgPool::connect(db.url()).await.unwrap();
    sqlx::query(
        "INSERT INTO attempts
         (id, project_id, name, prompt, stage, logs, discovery_revision, created_at, updated_at)
         VALUES ($1,$2,$3,$4,'queued',$5::jsonb,$6,$7,$8)",
    )
    .bind(attempt.id)
    .bind(attempt.project_id)
    .bind(&attempt.name)
    .bind(&attempt.prompt)
    .bind(serde_json::to_string(&attempt.logs).unwrap())
    .bind(attempt.discovery_revision)
    .bind(attempt.created_at)
    .bind(attempt.updated_at)
    .execute(&pool)
    .await
    .unwrap();
    attempt
}

#[tokio::test]
async fn worker_http_api_leases_heartbeats_reports_releases_and_transfers_artifact_archive() {
    let (server, _dir, db) = test_server_without_dispatch().await;
    let state = server.state();
    let token = worker_token(&state, "worker-api-flow").await;
    let attempt = queued_attempt(&server, &db, "worker-api-flow").await;
    let router = server.router();

    let lease_response = request(
        &router,
        Method::POST,
        "/api/workers/v1/leases",
        &token,
        None,
    )
    .await;
    assert_eq!(lease_response.status(), StatusCode::OK);
    let lease_body = json(lease_response).await;
    let lease: AttemptLease = serde_json::from_value(lease_body["lease"].clone()).unwrap();
    let source_archive = base64::engine::general_purpose::STANDARD
        .decode(lease_body["source_archive"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        hex::encode(sha2::Sha256::digest(&source_archive)),
        lease_body["source_digest"]
    );
    assert!(!source_archive.is_empty());
    let claim = LeaseClaim::from(&lease);
    assert_eq!(claim.attempt_id, attempt.id);
    let reference = json!({
        "attempt_id": claim.attempt_id,
        "fencing_value": claim.fencing_value
    });

    let heartbeat = request(
        &router,
        Method::POST,
        &format!("/api/workers/v1/leases/{}/heartbeat", claim.id),
        &token,
        Some(reference.clone()),
    )
    .await;
    assert_eq!(heartbeat.status(), StatusCode::OK);

    let report = request(
        &router,
        Method::POST,
        &format!("/api/workers/v1/leases/{}/reports", claim.id),
        &token,
        Some(json!({
            "attempt_id": claim.attempt_id,
            "fencing_value": claim.fencing_value,
            "stage": "generating",
            "message": "worker started generation"
        })),
    )
    .await;
    let report_status = report.status();
    let report_body = json(report).await;
    assert_eq!(report_status, StatusCode::OK, "{report_body}");
    assert_eq!(report_body["attempt"]["stage"], "generating");

    let source_dir = tempfile::tempdir().unwrap();
    std::fs::write(source_dir.path().join("index.html"), "worker output").unwrap();
    let archive = workbench_adapters::create_source_snapshot(
        source_dir.path(),
        &json!({"prompt":"uploaded archive"}),
    )
    .unwrap();
    let digest = hex::encode(sha2::Sha256::digest(&archive));
    let bad_digest = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/workers/v1/leases/{}/artifacts/source",
                    claim.id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/gzip")
                .header("x-workbench-attempt-id", claim.attempt_id.to_string())
                .header("x-workbench-fencing-value", claim.fencing_value.to_string())
                .header("x-workbench-sha256", "0".repeat(64))
                .body(Body::from(archive.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_digest.status(), StatusCode::BAD_REQUEST);
    let put = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/workers/v1/leases/{}/artifacts/source",
                    claim.id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/gzip")
                .header("x-workbench-attempt-id", claim.attempt_id.to_string())
                .header("x-workbench-fencing-value", claim.fencing_value.to_string())
                .header("x-workbench-sha256", digest.as_str())
                .body(Body::from(archive.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::ACCEPTED);
    let duplicate_put = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/workers/v1/leases/{}/artifacts/source",
                    claim.id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/gzip")
                .header("x-workbench-attempt-id", claim.attempt_id.to_string())
                .header("x-workbench-fencing-value", claim.fencing_value.to_string())
                .header("x-workbench-sha256", digest.as_str())
                .body(Body::from(archive))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(duplicate_put.status(), StatusCode::ACCEPTED);
    let project = server
        .factory
        .get_project(attempt.project_id)
        .await
        .unwrap();
    let repo = project
        .repository_url
        .strip_prefix("file://")
        .expect("local repository URL")
        .to_string();
    let branch = format!("refs/heads/attempt/{}", attempt.id);
    let committed_source = std::process::Command::new("git")
        .args(["--git-dir"])
        .arg(&repo)
        .args(["show", &format!("{branch}:index.html")])
        .output()
        .unwrap();
    assert!(committed_source.status.success());
    assert_eq!(
        String::from_utf8_lossy(&committed_source.stdout),
        "worker output"
    );
    let get = request(
        &router,
        Method::GET,
        &format!(
            "/api/workers/v1/leases/{}/artifacts/source?attempt_id={}&fencing_value={}",
            claim.id, claim.attempt_id, claim.fencing_value
        ),
        &token,
        None,
    )
    .await;
    assert_eq!(get.status(), StatusCode::OK);
    assert_eq!(json(get).await["digest"], digest);

    let report_building = request(
        &router,
        Method::POST,
        &format!("/api/workers/v1/leases/{}/reports", claim.id),
        &token,
        Some(json!({
            "attempt_id": claim.attempt_id,
            "fencing_value": claim.fencing_value,
            "stage": "building",
            "message": "worker finished generation"
        })),
    )
    .await;
    assert_eq!(report_building.status(), StatusCode::OK);

    let build_dir = tempfile::tempdir().unwrap();
    std::fs::write(build_dir.path().join("index.html"), "worker build output").unwrap();
    std::fs::write(
        build_dir.path().join("workbench.app.toml"),
        "version = 1\nkind = \"static\"\nport = 8080\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n",
    )
    .unwrap();
    let build_archive = workbench_adapters::create_source_snapshot(
        build_dir.path(),
        &json!({"attempt_id": claim.attempt_id}),
    )
    .unwrap();
    let build_digest = hex::encode(sha2::Sha256::digest(&build_archive));
    let build_put = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/workers/v1/leases/{}/artifacts/build",
                    claim.id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/gzip")
                .header("x-workbench-attempt-id", claim.attempt_id.to_string())
                .header("x-workbench-fencing-value", claim.fencing_value.to_string())
                .header("x-workbench-sha256", build_digest.as_str())
                .body(Body::from(build_archive))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(build_put.status(), StatusCode::ACCEPTED);

    let release = request(
        &router,
        Method::DELETE,
        &format!("/api/workers/v1/leases/{}", claim.id),
        &token,
        Some(reference),
    )
    .await;
    assert_eq!(release.status(), StatusCode::OK);
    assert_eq!(json(release).await["released"], true);
    let after_release = server.factory.get_attempt(attempt.id).await.unwrap();
    assert!(matches!(
        after_release.stage,
        workbench_core::Stage::Deploying | workbench_core::Stage::Deployed
    ));
    let deployed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let current = server.factory.get_attempt(attempt.id).await.unwrap();
            if current.stage.is_terminal() {
                break current;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(deployed.stage, workbench_core::Stage::Deployed);
    let page = router
        .clone()
        .oneshot(Request::get(&project.url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let page = axum::body::to_bytes(page.into_body(), 4096).await.unwrap();
    assert!(String::from_utf8_lossy(&page).contains("worker build output"));

    let stale_put = router
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/workers/v1/leases/{}/artifacts/source",
                    claim.id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/gzip")
                .header("x-workbench-attempt-id", claim.attempt_id.to_string())
                .header("x-workbench-fencing-value", claim.fencing_value.to_string())
                .header("x-workbench-sha256", digest)
                .body(Body::from_stream(tokio_stream::iter([Err::<Bytes, _>(
                    std::io::Error::other("stale upload body must not be read"),
                )])))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_put.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn invalid_worker_reports_return_conflict_without_mutating_attempts() {
    let (server, _dir, db) = test_server_without_dispatch().await;
    let state = server.state();
    let token = worker_token(&state, "report-owner").await;
    let other_token = worker_token(&state, "report-foreign").await;
    let router = server.router();
    let pg = sqlx::PgPool::connect(db.url()).await.unwrap();

    let attempt = queued_attempt(&server, &db, "report-invalid-cases").await;
    let lease_response = request(
        &router,
        Method::POST,
        "/api/workers/v1/leases",
        &token,
        None,
    )
    .await;
    let lease_body = json(lease_response).await;
    let lease_id = lease_body["lease"]["id"].as_str().unwrap();
    let fencing = lease_body["lease"]["fencing_value"].as_i64().unwrap();
    assert_eq!(lease_body["lease"]["attempt_id"], attempt.id.to_string());
    for (mode, report_token, fencing_value, stage) in [
        ("foreign", &other_token, fencing, "generating"),
        ("stale", &token, fencing + 1, "generating"),
        ("transition", &token, fencing, "deployed"),
    ] {
        let response = request(
            &router,
            Method::POST,
            &format!("/api/workers/v1/leases/{lease_id}/reports"),
            report_token,
            Some(json!({
                "attempt_id": attempt.id,
                "fencing_value": fencing_value,
                "stage": stage,
                "message": "must not be stored"
            })),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT, "{mode}");
        let current = state.factory.get_attempt(attempt.id).await.unwrap();
        assert_eq!(current.stage, workbench_core::Stage::Specifying, "{mode}");
        assert_eq!(current.logs, attempt.logs, "{mode}");
        assert!(current.agent_result.is_none(), "{mode}");
    }
    sqlx::query("UPDATE attempt_leases SET expires_at=now()-interval '1 second' WHERE id=$1")
        .bind(Uuid::parse_str(lease_id).unwrap())
        .execute(&pg)
        .await
        .unwrap();
    let expired = request(
        &router,
        Method::POST,
        &format!("/api/workers/v1/leases/{lease_id}/reports"),
        &token,
        Some(json!({
            "attempt_id": attempt.id,
            "fencing_value": fencing,
            "stage": "generating",
            "message": "expired report"
        })),
    )
    .await;
    assert_eq!(expired.status(), StatusCode::CONFLICT, "expired");
    let current = state.factory.get_attempt(attempt.id).await.unwrap();
    assert_eq!(current.stage, workbench_core::Stage::Specifying);
    assert_eq!(current.logs, attempt.logs);
    assert!(current.agent_result.is_none());
}

#[tokio::test]
async fn worker_token_is_rejected_by_mcp_and_non_failed_error_is_bad_request() {
    let (server, _dir, db) = test_server_without_dispatch().await;
    let state = server.state();
    let token = worker_token(&state, "mcp-isolation").await;
    let router = server.router();
    let mcp = request(
        &router,
        Method::POST,
        "/mcp",
        &token,
        Some(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})),
    )
    .await;
    assert_eq!(mcp.status(), StatusCode::UNAUTHORIZED);

    let attempt = queued_attempt(&server, &db, "report-error-validation").await;
    let lease_response = request(
        &router,
        Method::POST,
        "/api/workers/v1/leases",
        &token,
        None,
    )
    .await;
    let lease = json(lease_response).await["lease"].clone();
    let response = request(
        &router,
        Method::POST,
        &format!(
            "/api/workers/v1/leases/{}/reports",
            lease["id"].as_str().unwrap()
        ),
        &token,
        Some(json!({
            "attempt_id": attempt.id,
            "fencing_value": lease["fencing_value"],
            "stage": "generating",
            "message": "invalid error field",
            "error": "only failed reports may include an error"
        })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let current = state.factory.get_attempt(attempt.id).await.unwrap();
    assert_eq!(current.stage, workbench_core::Stage::Specifying);
    assert_eq!(current.logs, attempt.logs);
}

#[test]
fn worker_api_request_examples_match_openapi_component_fields() {
    let docs = include_str!("../../../docs/worker-api.md");
    let examples = docs
        .split("```json\n")
        .skip(1)
        .filter_map(|block| block.split_once("\n```").map(|(json, _)| json));
    let schemas = ["WorkerLeaseRef", "WorkerReport"];
    let parsed = examples
        .map(|example| serde_json::from_str::<Value>(example).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(parsed.len(), schemas.len());
    for (schema_name, payload) in schemas.into_iter().zip(parsed) {
        let schema = workbench_core::api::component_schema(schema_name).unwrap();
        let properties = schema["properties"].as_object().unwrap();
        let payload = payload.as_object().unwrap();
        for (key, value) in payload {
            let property = properties
                .get(key)
                .unwrap_or_else(|| panic!("unknown {schema_name}.{key}"));
            let matches_type = match property["type"].as_str().unwrap() {
                "integer" => value.is_i64() || value.is_u64(),
                "string" => value.is_string(),
                kind => panic!("unsupported documented schema type {kind}"),
            };
            assert!(matches_type, "{schema_name}.{key} has the wrong type");
        }
        for required in schema["required"].as_array().unwrap() {
            assert!(
                payload.contains_key(required.as_str().unwrap()),
                "{schema_name} example omits {required}"
            );
        }
    }
}

#[tokio::test]
async fn worker_client_leases_reports_and_releases_through_axum() {
    workbench_adapters::install_crypto_provider();
    let (server, _dir, db) = test_server_without_dispatch().await;
    let state = server.state();
    let token = worker_token(&state, "worker-client-integration").await;
    let queued = queued_attempt(&server, &db, "worker-client-integration").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = server.router();
    let server_task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let api = workbench_adapters::WorkerApiClient::new(format!("http://{address}"), token).unwrap();

    let (attempt, lease) = api.lease().await.unwrap().unwrap();
    assert_eq!(attempt.id, queued.id);
    let claim = LeaseClaim::from(&lease);
    let reported = api
        .report(
            &claim,
            workbench_core::Stage::Generating,
            "generation started",
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(reported.stage, workbench_core::Stage::Generating);
    assert!(api.release(&claim).await.unwrap());
    server_task.abort();
}
