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
    reject_auth: bool,
    persistent_503: bool,
    requests: std::sync::Mutex<Vec<RequestRecord>>,
}

struct RequestRecord {
    method: Method,
    path: String,
    content_type: Option<String>,
    accept: Option<String>,
}

async fn respond(
    State(state): State<Arc<StateData>>,
    request: Request<Body>,
) -> (StatusCode, HeaderMap) {
    let call = state.calls.fetch_add(1, Ordering::SeqCst) + 1;
    let path = request.uri().path().to_string();
    let content_type = request
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let accept = request
        .headers()
        .get("accept")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    state.requests.lock().unwrap().push(RequestRecord {
        method: request.method().clone(),
        path: path.clone(),
        content_type,
        accept,
    });
    if state.persistent_503 {
        return (StatusCode::SERVICE_UNAVAILABLE, HeaderMap::new());
    }
    if state.reject_auth {
        return (StatusCode::UNAUTHORIZED, HeaderMap::new());
    }
    if request.headers().get("authorization").is_none() {
        return (StatusCode::UNAUTHORIZED, HeaderMap::new());
    }
    if state.retry_once && call == 1 {
        return (StatusCode::SERVICE_UNAVAILABLE, HeaderMap::new());
    }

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
            path.rsplit('/').next().unwrap()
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

#[tokio::test]
async fn push_rejects_a_tampered_local_blob_before_contacting_the_registry() {
    let state = Arc::new(StateData::default());
    let (endpoint, server) = server(state.clone()).await;
    let (layout, image) = layout();
    let config_digest = content_digest(b"{}");
    std::fs::write(
        layout
            .path()
            .join("blobs/sha256")
            .join(config_digest.strip_prefix("sha256:").unwrap()),
        b"!!",
    )
    .unwrap();

    let error = registry(&endpoint)
        .push(layout.path(), &image)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("digest mismatch"));
    assert_eq!(state.calls.load(Ordering::SeqCst), 0);
    server.abort();
}

#[tokio::test]
async fn authentication_rejection_is_not_retried() {
    let state = Arc::new(StateData {
        reject_auth: true,
        ..Default::default()
    });
    let (endpoint, server) = server(state.clone()).await;
    let digest = OciDigest::parse(format!("sha256:{}", "1".repeat(64))).unwrap();

    assert!(registry(&endpoint)
        .lookup("team/app", &digest)
        .await
        .is_err());
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn persistent_server_errors_stop_after_the_retry_limit() {
    let state = Arc::new(StateData {
        persistent_503: true,
        ..Default::default()
    });
    let (endpoint, server) = server(state.clone()).await;
    let digest = OciDigest::parse(format!("sha256:{}", "1".repeat(64))).unwrap();

    assert!(registry(&endpoint)
        .lookup("team/app", &digest)
        .await
        .is_err());
    assert_eq!(state.calls.load(Ordering::SeqCst), 3);
    server.abort();
}

#[tokio::test]
async fn push_uses_manifest_media_type_and_index_accept_header() {
    let state = Arc::new(StateData::default());
    let (endpoint, server) = server(state.clone()).await;
    let (layout, child_image) = layout();
    let child_manifest = std::fs::read(
        layout
            .path()
            .join("blobs/sha256")
            .join(child_image.digest.as_str().strip_prefix("sha256:").unwrap()),
    )
    .unwrap();
    let index = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [{
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "digest": child_image.digest.as_str(),
            "size": child_manifest.len()
        }]
    }))
    .unwrap();
    let index_digest = content_digest(&index);
    std::fs::write(
        layout
            .path()
            .join("blobs/sha256")
            .join(index_digest.strip_prefix("sha256:").unwrap()),
        index,
    )
    .unwrap();
    let image = OciImageDescriptor {
        digest: OciDigest::parse(index_digest).unwrap(),
        ..child_image
    };

    registry(&endpoint)
        .push(layout.path(), &image)
        .await
        .unwrap();

    let requests = state.requests.lock().unwrap();
    let manifests: Vec<_> = requests
        .iter()
        .filter(|request| request.method == Method::PUT && request.path.contains("/manifests/"))
        .collect();
    assert_eq!(manifests.len(), 2);
    assert!(manifests.iter().any(|request| {
        request.content_type.as_deref() == Some("application/vnd.oci.image.manifest.v1+json")
    }));
    assert!(manifests.iter().any(|request| {
        request.content_type.as_deref() == Some("application/vnd.oci.image.index.v1+json")
    }));
    assert!(manifests.iter().all(|request| {
        request.accept.as_deref()
            == Some("application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json")
    }));
    server.abort();
}

fn layout() -> (tempfile::TempDir, OciImageDescriptor) {
    let root = tempfile::tempdir().unwrap();
    let config = b"{}";
    let config_digest = content_digest(config);
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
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
            services: Vec::new(),
            secrets: Vec::new(),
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
