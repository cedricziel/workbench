use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::any;
use axum::Router;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use workbench_adapters::{ForgejoRegistry, ForgejoRegistryConfig};
use workbench_core::{
    AppSpec, HealthCheck, HealthCheckKind, OciDigest, OciImageDescriptor, Registry, RuntimeKind,
};

#[derive(Default)]
struct StateData {
    calls: AtomicUsize,
    retry_once: bool,
    wrong_digest: bool,
}

async fn respond(
    State(state): State<Arc<StateData>>,
    request: Request<Body>,
) -> (StatusCode, HeaderMap) {
    state.calls.fetch_add(1, Ordering::SeqCst);
    if request.headers().get("authorization").is_none() {
        return (StatusCode::UNAUTHORIZED, HeaderMap::new());
    }
    if state.retry_once && state.calls.load(Ordering::SeqCst) == 1 {
        return (StatusCode::SERVICE_UNAVAILABLE, HeaderMap::new());
    }

    let path = request.uri().path();
    let method = request.method();
    if path == "/v2/team/app/manifests/sha256:1111111111111111111111111111111111111111111111111111111111111111"
        && method == Method::HEAD
    {
        return (StatusCode::OK, HeaderMap::new());
    }
    if path.contains("/blobs/") && method == Method::HEAD {
        return (StatusCode::NOT_FOUND, HeaderMap::new());
    }
    if path.ends_with("/blobs/uploads/") && method == Method::POST {
        let mut headers = HeaderMap::new();
        headers.insert("location", "/upload/1".parse().unwrap());
        return (StatusCode::ACCEPTED, headers);
    }
    if path == "/upload/1" && method == Method::PATCH {
        let mut headers = HeaderMap::new();
        headers.insert("location", "/upload/1".parse().unwrap());
        return (StatusCode::ACCEPTED, headers);
    }
    if path == "/upload/1" && method == Method::PUT {
        return (StatusCode::CREATED, HeaderMap::new());
    }
    if path.contains("/manifests/") && method == Method::PUT {
        let mut headers = HeaderMap::new();
        let digest = if state.wrong_digest {
            "sha256:0000000000000000000000000000000000000000000000000000000000000000"
        } else {
            "sha256:1111111111111111111111111111111111111111111111111111111111111111"
        };
        headers.insert("docker-content-digest", digest.parse().unwrap());
        return (StatusCode::CREATED, headers);
    }
    (StatusCode::NOT_FOUND, HeaderMap::new())
}

async fn server(state: Arc<StateData>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new().fallback(any(respond)).with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), task)
}

fn registry(endpoint: &str) -> ForgejoRegistry {
    ForgejoRegistry::new(
        ForgejoRegistryConfig::new(endpoint, "control-plane", "secret-token").unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn lookup_retries_transient_server_errors() {
    let state = Arc::new(StateData {
        retry_once: true,
        ..Default::default()
    });
    let (endpoint, server) = server(state.clone()).await;
    let digest = OciDigest::parse(format!("sha256:{}", "1".repeat(64))).unwrap();
    assert!(registry(&endpoint)
        .lookup("team/app", &digest)
        .await
        .unwrap());
    assert_eq!(state.calls.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn push_rejects_registry_digest_mismatch() {
    let state = Arc::new(StateData {
        wrong_digest: true,
        ..Default::default()
    });
    let (endpoint, server) = server(state).await;
    let (layout, image) = layout();
    let error = registry(&endpoint)
        .push(layout.path(), &image)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("different image digest"));
    server.abort();
}

fn layout() -> (tempfile::TempDir, OciImageDescriptor) {
    let root = tempfile::tempdir().unwrap();
    let config = b"{}";
    let config_digest = content_digest(config);
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "config": { "digest": config_digest, "size": config.len() },
        "layers": []
    }))
    .unwrap();
    let digest = content_digest(&manifest);
    for (digest, bytes) in [
        (&config_digest, config.as_slice()),
        (&digest, manifest.as_slice()),
    ] {
        let path = root
            .path()
            .join("blobs/sha256")
            .join(digest.strip_prefix("sha256:").unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let image = OciImageDescriptor {
        repository: "team/app".into(),
        digest: OciDigest::parse(digest).unwrap(),
        app_spec: AppSpec {
            version: 1,
            kind: RuntimeKind::Web,
            port: 3000,
            health_check: HealthCheck {
                kind: HealthCheckKind::Http,
                path: Some("/".into()),
            },
            env: Vec::new(),
            resources: Default::default(),
        },
    };
    (root, image)
}

fn content_digest(bytes: &[u8]) -> String {
    let hex = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("sha256:{hex}")
}
