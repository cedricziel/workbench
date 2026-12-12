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

    if let Some(index) = path.strip_prefix(&format!("{ROUTES_PATH}/")) {
        if method == axum::http::Method::PUT {
            let Ok(index) = index.parse::<usize>() else {
                return (StatusCode::NOT_FOUND, Json(json!({"error":"not found"})));
            };
            let id = body.get("@id").and_then(Value::as_str).unwrap_or_default();
            if state.routes.iter().any(|route| route["@id"] == id) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":"duplicate ID"})),
                );
            }
            if index > state.routes.len() {
                return (StatusCode::NOT_FOUND, Json(json!({"error":"index"})));
            }
            state.routes.insert(index, body);
            return (StatusCode::OK, Json(json!({"ok":true})));
        }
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
    state.0.lock().unwrap().routes.push(json!({
        "@id": "operator-catch-all",
        "match": [],
        "handle": [{"handler":"static_response","body":"fallback"}],
        "terminal": true
    }));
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
    {
        let state = state.0.lock().unwrap();
        assert_eq!(
            state.routes[0]["@id"],
            "workbench-shop--acme.apps.example.net"
        );
        assert_eq!(state.routes[1]["@id"], "operator-catch-all");
    }
    ingress.remove(&replacement).await.unwrap();
    ingress.remove(&replacement).await.unwrap();

    let state = state.0.lock().unwrap();
    assert_eq!(state.routes.len(), 1);
    assert_eq!(state.routes[0]["@id"], "operator-catch-all");
    assert_eq!(state.calls[0].0, format!("GET {ROUTES_PATH}"));
    assert_eq!(
        state.calls[1].0,
        "PATCH id/workbench-shop--acme.apps.example.net"
    );
    assert_eq!(state.calls[2].0, format!("PUT {ROUTES_PATH}/0"));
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
    assert!(!state
        .calls
        .iter()
        .any(|(call, _)| call.starts_with("POST ")));
}

#[tokio::test]
async fn production_and_preview_routes_must_use_the_configured_base_domain() {
    let (url, _state) = server().await;
    let ingress = ingress(url);
    let production = route(
        "shop--acme.example.net",
        1,
        IngressRouteKind::Production,
        "http://10.1.0.2:8080",
    );
    let preview = route(
        "attempt--shop--acme.example.net",
        1,
        IngressRouteKind::Preview,
        "http://10.1.0.2:8080",
    );

    assert!(ingress.switch(&production).await.is_err());
    assert!(ingress.switch(&preview).await.is_err());
}

#[tokio::test]
async fn tls_readiness_does_not_depend_on_the_admin_api() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_address = listener.local_addr().unwrap();
    drop(listener);
    let ingress = CaddyIngress::new(
        format!("http://{admin_address}"),
        format!("/{ROUTES_PATH}"),
        "apps.example.net",
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();

    assert!(!ingress
        .tls_ready("shop--acme.apps.example.net")
        .await
        .unwrap());
}

#[tokio::test]
async fn accepts_default_http_port_and_rejects_bad_routes_path_or_target() {
    let (url, state) = server().await;
    let ingress = ingress(url);
    let port_80 = route(
        "shop--acme.apps.example.net",
        1,
        IngressRouteKind::Production,
        "http://localhost:80",
    );
    ingress.switch(&port_80).await.unwrap();
    assert_eq!(
        state.0.lock().unwrap().routes[0]["handle"][0]["upstreams"][0]["dial"],
        "localhost:80"
    );

    let bad = CaddyIngress::new(
        "http://127.0.0.1:2019",
        "/config/apps/http/servers/srv0/handlers",
        "apps.example.net",
        "127.0.0.1:443".parse().unwrap(),
    );
    assert!(bad.is_err());
    let invalid_target = route(
        "shop--acme.apps.example.net",
        1,
        IngressRouteKind::Production,
        "http://10.1.0.2:8080/private",
    );
    assert!(ingress.switch(&invalid_target).await.is_err());
}

#[tokio::test]
async fn checks_the_configured_proxy_for_a_valid_hostname_certificate() {
    let (url, _) = server().await;
    let ingress = CaddyIngress::new(
        url,
        format!("/{ROUTES_PATH}"),
        "apps.example.net",
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    assert!(!ingress
        .tls_ready("shop--acme.apps.example.net")
        .await
        .unwrap());
    assert!(!ingress
        .tls_ready("shop.acme.apps.example.net")
        .await
        .unwrap_or(false));
    assert!(!ingress
        .tls_ready("Shop--acme.apps.example.net")
        .await
        .unwrap());
}

#[tokio::test]
async fn admin_request_errors_do_not_include_the_admin_url() {
    let ingress = ingress("http://admin-secret.invalid:1".into());
    let error = ingress
        .switch(&route(
            "shop--acme.apps.example.net",
            1,
            IngressRouteKind::Production,
            "http://10.1.0.2:8080",
        ))
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("admin-secret.invalid"));
}

#[tokio::test]
async fn admin_fake_rejects_put_for_missing_ids_and_duplicate_route_ids() {
    let (url, _) = server().await;
    let _ingress = ingress(url.clone());
    let client = reqwest::Client::new();
    let missing = client
        .put(format!("{url}/id/missing"))
        .json(&json!({"@id":"missing"}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let route = json!({"@id":"same-id","match":[],"handle":[]});
    assert!(client
        .put(format!("{url}/{ROUTES_PATH}/0"))
        .json(&route)
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    let duplicate = client
        .put(format!("{url}/{ROUTES_PATH}/0"))
        .json(&route)
        .send()
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);
    assert!(duplicate.text().await.unwrap().contains("duplicate ID"));
}

#[tokio::test]
async fn real_caddy_admin_integration_is_opt_in() {
    let Ok(admin_url) = std::env::var("WORKBENCH_TEST_CADDY_ADMIN_URL") else {
        eprintln!("skipping Caddy integration: set WORKBENCH_TEST_CADDY_ADMIN_URL to enable");
        return;
    };
    let Ok(base_domain) = std::env::var("WORKBENCH_APPS_BASE_DOMAIN") else {
        panic!("WORKBENCH_APPS_BASE_DOMAIN is required with WORKBENCH_TEST_CADDY_ADMIN_URL");
    };
    let routes_path =
        std::env::var("WORKBENCH_CADDY_ROUTES_PATH").unwrap_or_else(|_| format!("/{ROUTES_PATH}"));
    let proxy_address = std::env::var("WORKBENCH_APPS_PROXY_ADDRESS")
        .unwrap_or_else(|_| "127.0.0.1:443".into())
        .parse::<SocketAddr>()
        .expect("WORKBENCH_APPS_PROXY_ADDRESS must be a socket address");
    let backend_host = std::env::var("WORKBENCH_TEST_CADDY_BACKEND_HOST")
        .expect("WORKBENCH_TEST_CADDY_BACKEND_HOST must be reachable from Caddy");
    let ingress =
        CaddyIngress::new(admin_url, routes_path, base_domain.clone(), proxy_address).unwrap();
    let backend = Router::new().route(
        "/",
        axum::routing::get(|| async { "workbench-caddy-route-ok" }),
    );
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let backend_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, backend).await.unwrap();
    });
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let hostname = Hostname::parse(format!("caddytest-{}.{}", &suffix[..12], base_domain)).unwrap();
    let route = IngressRoute {
        project_id: uuid::Uuid::new_v4(),
        hostname,
        kind: IngressRouteKind::Production,
        attempt_id: None,
        target: format!("http://{backend_host}:{backend_port}"),
    };
    ingress.switch(&route).await.unwrap();
    ingress.switch(&route).await.unwrap();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .resolve(route.hostname.as_str(), proxy_address)
        .build()
        .unwrap();
    let response = match client
        .get(format!("https://{}/", route.hostname))
        .send()
        .await
    {
        Ok(response) => Ok((response.status(), response.text().await)),
        Err(error) => Err(error),
    };
    ingress.remove(&route).await.unwrap();
    ingress.remove(&route).await.unwrap();
    let (status, body) = response.expect("Caddy should route the request to the test backend");
    assert!(status.is_success());
    assert_eq!(body.unwrap(), "workbench-caddy-route-ok");
}
