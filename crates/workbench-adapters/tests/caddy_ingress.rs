use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::any,
    Json, Router,
};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use workbench_adapters::CaddyIngress;
use workbench_core::{ports::Ingress, Hostname, IngressRoute, IngressRouteKind};

const ROUTES_PATH: &str = "config/apps/http/servers/srv0/routes";

#[derive(Default)]
struct ApiData {
    calls: Vec<(String, Value)>,
    routes: Vec<Value>,
}

#[derive(Clone, Default)]
struct ApiState(Arc<Mutex<ApiData>>);

async fn admin(
    Path(path): Path<String>,
    State(state): State<ApiState>,
    method: axum::http::Method,
    body: Option<Json<Value>>,
) -> impl IntoResponse {
    let body = body.map(|v| v.0).unwrap_or(Value::Null);
    let mut state = state.0.lock().unwrap();
    state.calls.push((format!("{method} {path}"), body.clone()));

    if path == ROUTES_PATH {
        return match method.as_str() {
            "GET" => (StatusCode::OK, Json(Value::Array(state.routes.clone()))),
            "POST" => {
                let id = body.get("@id").and_then(Value::as_str).unwrap_or_default();
                if state.routes.iter().any(|route| route["@id"] == id) {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error":"duplicate ID"})),
                    );
                }
                state.routes.push(body);
                (StatusCode::OK, Json(json!({"ok":true})))
            }
            _ => (
                StatusCode::METHOD_NOT_ALLOWED,
                Json(json!({"error":"method"})),
            ),
        };
    }

    if let Some(id) = path.strip_prefix("id/") {
        if let Some(index) = state
            .routes
            .iter()
            .position(|route| route.get("@id").and_then(Value::as_str) == Some(id))
        {
            match method.as_str() {
                "PATCH" => {
                    state.routes[index] = body;
                    return (StatusCode::OK, Json(json!({"ok":true})));
                }
                "DELETE" => {
                    state.routes.remove(index);
                    return (StatusCode::OK, Json(json!({"ok":true})));
                }
                _ => {
                    return (
                        StatusCode::METHOD_NOT_ALLOWED,
                        Json(json!({"error":"method"})),
                    )
                }
            }
        }
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"unknown object ID"})),
        );
    }

    (StatusCode::NOT_FOUND, Json(json!({"error":"not found"})))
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

fn route(host: &str, project_id: u128, kind: IngressRouteKind, target: &str) -> IngressRoute {
    IngressRoute {
        project_id: uuid::Uuid::from_u128(project_id),
        hostname: Hostname::parse(host).unwrap(),
        kind,
        attempt_id: None,
        target: target.into(),
    }
}

fn ingress(url: String) -> CaddyIngress {
    CaddyIngress::new(
        url,
        format!("/{ROUTES_PATH}"),
        "apps.example.net",
        "127.0.0.1:443".parse().unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn creates_replaces_and_removes_routes_idempotently() {
    let (url, state) = server().await;
    let ingress = ingress(url);
    let production = route(
        "shop--acme.apps.example.net",
        1,
        IngressRouteKind::Production,
        "http://10.1.0.2:8080",
    );

    assert_eq!(
        ingress.switch(&production).await.unwrap(),
        production.hostname
    );
    let replacement = route(
        "shop--acme.apps.example.net",
        1,
        IngressRouteKind::Production,
        "http://10.1.0.4:8080",
    );
    ingress.switch(&replacement).await.unwrap();
    ingress.remove(&replacement).await.unwrap();
    ingress.remove(&replacement).await.unwrap();

    let state = state.0.lock().unwrap();
    assert_eq!(state.routes.len(), 0);
    assert_eq!(state.calls[0].0, format!("GET {ROUTES_PATH}"));
    assert_eq!(
        state.calls[1].0,
        "PATCH id/workbench-shop--acme.apps.example.net"
    );
    assert_eq!(state.calls[2].0, format!("POST {ROUTES_PATH}"));
    assert_eq!(
        state.calls[3].0,
        "PATCH id/workbench-shop--acme.apps.example.net"
    );
    assert_eq!(
        state.calls[3].1["handle"][0]["upstreams"][0]["dial"],
        "10.1.0.4:8080"
    );
    assert_eq!(
        state.calls[4].0,
        "DELETE id/workbench-shop--acme.apps.example.net"
    );
    assert_eq!(
        state.calls[5].0,
        "DELETE id/workbench-shop--acme.apps.example.net"
    );
    assert!(!state.calls.iter().any(|(call, _)| call.starts_with("PUT ")));
}
