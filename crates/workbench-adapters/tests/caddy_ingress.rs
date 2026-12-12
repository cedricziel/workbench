use axum::{
    extract::{Path, State},
    routing::any,
    Json, Router,
};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use workbench_adapters::CaddyIngress;
use workbench_core::{ports::Ingress, IngressRoute};

#[derive(Clone, Default)]
struct ApiState(Arc<Mutex<Vec<(String, Value)>>>);

async fn admin(
    Path(path): Path<String>,
    State(state): State<ApiState>,
    method: axum::http::Method,
    body: Option<Json<Value>>,
) -> Json<Value> {
    state.0.lock().unwrap().push((
        format!("{method} {path}"),
        body.map(|v| v.0).unwrap_or(Value::Null),
    ));
    if path == "config/apps/tls/automation/policies" {
        Json(json!([{"subjects":["*.apps.example.net"]}]))
    } else {
        Json(json!({"ok":true}))
    }
}

async fn server() -> (String, ApiState) {
    let state = ApiState::default();
    let app = Router::new()
        .route("/{*path}", any(admin))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), state)
}

fn route(attempt_id: Option<uuid::Uuid>, target: &str) -> IngressRoute {
    IngressRoute {
        project_id: uuid::Uuid::from_u128(1),
        org_label: "acme".into(),
        project_label: "shop".into(),
        attempt_id,
        target: target.into(),
    }
}

#[tokio::test]
async fn switches_production_and_attempt_routes_and_checks_wildcard_tls_policy() {
    let (url, state) = server().await;
    let ingress = CaddyIngress::new(url, "apps.example.net").unwrap();
    let production = route(None, "http://10.1.0.2:8080");
    let preview = route(Some(uuid::Uuid::from_u128(2)), "http://10.1.0.3:8080");
    ingress.switch(&production).await.unwrap();
    ingress
        .switch(&route(None, "http://10.1.0.4:8080"))
        .await
        .unwrap();
    ingress.switch(&preview).await.unwrap();
    assert!(ingress
        .tls_ready("shop.acme.apps.example.net")
        .await
        .unwrap());
    assert!(!ingress.tls_ready("outside.example.org").await.unwrap());
    let calls = state.0.lock().unwrap();
    assert_eq!(calls.len(), 4);
    let body = &calls[0].1;
    assert_eq!(body["match"][0]["host"][0], "shop.acme.apps.example.net");
    assert_eq!(
        calls[2].1["match"][0]["host"][0],
        "00000000-0000-0000-0000-000000000002.shop.acme.apps.example.net"
    );
    assert_eq!(
        calls[0].1["handle"][0]["upstreams"][0]["dial"],
        "10.1.0.2:8080"
    );
    assert_eq!(
        calls[1].1["handle"][0]["upstreams"][0]["dial"],
        "10.1.0.4:8080"
    );
}

#[tokio::test]
async fn rejects_unvalidated_route_labels_and_targets_before_admin_request() {
    let (url, state) = server().await;
    let ingress = CaddyIngress::new(url, "apps.example.net").unwrap();
    let mut bad = route(None, "http://10.1.0.2:8080");
    bad.org_label = "acme\".evil".into();
    assert!(ingress.switch(&bad).await.is_err());
    bad = route(None, "http://10.1.0.2:8080/evil");
    assert!(ingress.switch(&bad).await.is_err());
    assert!(state.0.lock().unwrap().is_empty());
}
