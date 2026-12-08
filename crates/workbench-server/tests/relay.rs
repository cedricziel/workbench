//! Browser telemetry relay and console handoff.

mod common;

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::post;
use axum::Router;
use chrono::Utc;
use common::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;
use workbench_core::testing::{MemorySessionStore, ScriptedAuthProvider};
use workbench_core::{
    hash_session_token, AuthService, Identity, PostgresStore, Session, SessionAuthenticator,
    SessionStore, Store, SESSION_COOKIE,
};
use workbench_server::telemetry::TelemetryConfig;
use workbench_server::web;

#[derive(Clone, Default)]
struct Collector {
    received: Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>,
}

async fn collector() -> (String, Collector) {
    let collector = Collector::default();
    async fn receive(
        State(collector): State<Collector>,
        request: Request<Body>,
    ) -> (StatusCode, [(&'static str, &'static str); 1], &'static str) {
        let path = request.uri().path().to_string();
        let headers = request.headers().clone();
        let body = to_bytes(request.into_body(), usize::MAX).await.unwrap();
        collector
            .received
            .lock()
            .unwrap()
            .push((path, headers, body));
        (
            StatusCode::ACCEPTED,
            [("content-type", "application/json")],
            r#"{"partialSuccess":{}}"#,
        )
    }
    let app = Router::new()
        .route("/v1/traces", post(receive))
        .route("/v1/logs", post(receive))
        .with_state(collector.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), collector)
}

fn config(vars: &[(&str, &str)]) -> TelemetryConfig {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    TelemetryConfig::from_lookup(|name| vars.get(name).cloned()).unwrap()
}

fn export(uri: &str, content_type: &str, body: impl Into<Body>) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", content_type)
        .header("cookie", "workbench_session=browser-secret")
        .header("authorization", "Bearer browser-token")
        .body(body.into())
        .unwrap()
}

#[tokio::test]
async fn exports_reach_the_collector_unchanged_with_server_headers() {
    let (endpoint, collector) = collector().await;
    let (server, _dir, _db) = test_server().await;
    let router = server
        .with_telemetry(&config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
            (
                "OTEL_EXPORTER_OTLP_HEADERS",
                "authorization=Bearer%20secret",
            ),
        ]))
        .router();

    let payload = r#"{"resourceSpans":[]}"#;
    let response = router
        .clone()
        .oneshot(export("/otlp/v1/traces", "application/json", payload))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(&body[..], br#"{"partialSuccess":{}}"#);

    let response = router
        .oneshot(export(
            "/otlp/v1/logs",
            "application/x-protobuf",
            vec![1u8, 2, 3],
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let received = collector.received.lock().unwrap().clone();
    assert_eq!(received.len(), 2);
    let (path, headers, body) = &received[0];
    assert_eq!(path, "/v1/traces");
    assert_eq!(&body[..], payload.as_bytes());
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(headers["authorization"], "Bearer secret");
    assert!(headers.get("cookie").is_none());
    let (path, headers, body) = &received[1];
    assert_eq!(path, "/v1/logs");
    assert_eq!(&body[..], &[1u8, 2, 3]);
    assert_eq!(headers["content-type"], "application/x-protobuf");
}

#[tokio::test]
async fn relay_refuses_what_it_cannot_forward() {
    let (endpoint, collector) = collector().await;
    let (server, _dir, _db) = test_server().await;
    let router = server
        .with_telemetry(&config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
            ("OTEL_LOGS_EXPORTER", "none"),
        ]))
        .router();
    let status = |request: Request<Body>| {
        let router = router.clone();
        async move { router.oneshot(request).await.unwrap().status() }
    };

    assert_eq!(
        status(export("/otlp/v1/logs", "application/json", "{}")).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(export("/otlp/v1/traces", "text/plain", "{}")).await,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        status(export(
            "/otlp/v1/traces",
            "application/json",
            vec![b' '; 2 * 1024 * 1024]
        ))
        .await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert!(collector.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn relay_is_off_without_telemetry() {
    let (server, _dir, _db) = test_server().await;
    let response = server
        .router()
        .oneshot(export("/otlp/v1/traces", "application/json", "{}"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unreachable_collector_is_a_bad_gateway() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let (server, _dir, _db) = test_server().await;
    let response = tokio::time::timeout(
        Duration::from_secs(15),
        server
            .with_telemetry(&config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint)]))
            .router()
            .oneshot(export("/otlp/v1/traces", "application/json", "{}")),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
}

struct OidcRelay {
    router: Router,
    sessions: Arc<MemorySessionStore>,
    collector: Collector,
    token: String,
    _dir: tempfile::TempDir,
    _db: workbench_core::test_support::TestDatabase,
}

async fn oidc_relay() -> OidcRelay {
    let (endpoint, collector) = collector().await;
    let (server, dir, db) = test_server().await;
    let server = server.with_telemetry(&config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint)]));
    let sessions = MemorySessionStore::new();
    let store = PostgresStore::connect(db.url()).await.unwrap();
    let token = store
        .create_api_token("user-1", "alice", "ci")
        .await
        .unwrap()
        .value;
    let session = Arc::new(SessionAuthenticator::new(sessions.clone()));
    let mut state = server.state();
    state.auth = Some(Arc::new(AuthService::new(
        ScriptedAuthProvider::new(Identity {
            subject: "user-1".into(),
            username: "alice".into(),
            email: None,
            display_name: None,
            groups: vec![],
        }),
        sessions.clone(),
        vec![session],
        Duration::from_secs(3600),
        true,
    )));
    OidcRelay {
        router: web::router(state),
        sessions,
        collector,
        token,
        _dir: dir,
        _db: db,
    }
}

fn post_export(path: &str, credential: Option<(&str, &str)>) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json");
    if let Some((name, value)) = credential {
        builder = builder.header(name, value);
    }
    builder.body(Body::from("{}")).unwrap()
}

#[tokio::test]
async fn relay_needs_a_session_when_oidc_is_enabled() {
    let relay = oidc_relay().await;

    for path in ["/otlp/v1/traces", "/otlp/v1/logs"] {
        let response = relay
            .router
            .clone()
            .oneshot(post_export(path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(response.headers()["www-authenticate"], "Bearer", "{path}");
        assert!(response.headers().get("location").is_none(), "{path}");
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(body["error"].is_string(), "{path}");
    }
    assert!(relay.collector.received.lock().unwrap().is_empty());

    let protected = relay
        .router
        .oneshot(
            Request::builder()
                .uri("/api/projects")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(protected.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn authenticated_exports_reach_the_collector_when_oidc_is_enabled() {
    let relay = oidc_relay().await;
    let token = "browser-session";
    relay
        .sessions
        .insert_session(Session {
            token_hash: hash_session_token(token),
            identity: Identity {
                subject: "alice".into(),
                username: "alice".into(),
                email: None,
                display_name: None,
                groups: Vec::new(),
            },
            id_token: None,
            created_at: Utc::now(),
            expires_at: Utc::now() + chrono::Duration::hours(1),
        })
        .await
        .unwrap();
    let cookie = format!("{SESSION_COOKIE}={token}");

    let authorization = format!("Bearer {}", relay.token);
    let credentials = [
        ("/otlp/v1/traces", ("cookie", cookie.as_str())),
        ("/otlp/v1/logs", ("cookie", cookie.as_str())),
        ("/otlp/v1/traces", ("authorization", authorization.as_str())),
    ];
    for (index, (path, credential)) in credentials.into_iter().enumerate() {
        let response = relay
            .router
            .clone()
            .oneshot(post_export(path, Some(credential)))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::ACCEPTED,
            "{path} {credential:?}"
        );
        let received = relay.collector.received.lock().unwrap();
        assert_eq!(received.len(), index + 1, "{path} {credential:?}");
        assert_eq!(received[index].0, path.trim_start_matches("/otlp"));
        assert_eq!(&received[index].2[..], b"{}");
    }
}

fn telemetry_json(html: &str) -> Option<serde_json::Value> {
    let start = html.find(r#"<script type="application/json" id="workbench-telemetry">"#)?;
    let rest = &html[start..];
    let open = rest.find('>')? + 1;
    let close = rest.find("</script>")?;
    Some(serde_json::from_str(&rest[open..close]).unwrap())
}

#[test]
fn console_has_no_telemetry_settings_when_off() {
    let html = web::console_html(&TelemetryConfig::default());
    assert!(!html.contains("workbench-telemetry"));
}

#[test]
fn console_carries_browser_settings_without_credentials() {
    let html = web::console_html(&config(&[
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
        (
            "OTEL_EXPORTER_OTLP_HEADERS",
            "authorization=Bearer%20secret",
        ),
        ("OTEL_LOGS_EXPORTER", "none"),
        ("OTEL_SERVICE_NAME", "factory"),
        (
            "OTEL_RESOURCE_ATTRIBUTES",
            "deployment.environment.name=prod,service.name=ignored",
        ),
    ]));
    let settings = telemetry_json(&html).expect("telemetry settings");
    assert_eq!(settings["serviceName"], "factory-ui");
    assert_eq!(settings["serviceVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(settings["traces"], true);
    assert_eq!(settings["logs"], false);
    assert_eq!(
        settings["resourceAttributes"],
        serde_json::json!({ "deployment.environment.name": "prod" })
    );
    assert!(!html.contains("secret"));
    assert!(!html.contains("collector:4318"));
}

#[test]
fn settings_cannot_close_the_script_element() {
    let html = web::console_html(&config(&[
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
        ("OTEL_RESOURCE_ATTRIBUTES", "team=</script><script>alert(1)"),
    ]));
    let settings = telemetry_json(&html).expect("telemetry settings");
    assert_eq!(
        settings["resourceAttributes"]["team"],
        "</script><script>alert(1)"
    );
    assert!(!html.contains("</script><script>alert(1)"));
}
