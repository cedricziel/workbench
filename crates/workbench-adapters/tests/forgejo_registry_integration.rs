use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use workbench_adapters::{ForgejoRegistry, ForgejoRegistryConfig};
use workbench_core::{
    AppSpec, HealthCheck, HealthCheckKind, ImageReferences, OciDigest, OciImageDescriptor,
    Registry, RuntimeKind,
};

#[tokio::test]
#[ignore = "requires registry URL, username, token, and WORKBENCH_REGISTRY_INTEGRATION_TESTS=1"]
async fn forgejo_registry_push_lookup_and_delete() {
    if std::env::var("WORKBENCH_REGISTRY_INTEGRATION_TESTS").as_deref() != Ok("1") {
        eprintln!("SKIP forgejo registry integration: set WORKBENCH_REGISTRY_INTEGRATION_TESTS=1 to opt in");
        return;
    }
    let Ok(endpoint) = std::env::var("WORKBENCH_REGISTRY_URL") else {
        eprintln!("SKIP forgejo registry integration: WORKBENCH_REGISTRY_URL is unset");
        return;
    };
    let Ok(username) = std::env::var("WORKBENCH_REGISTRY_USERNAME") else {
        eprintln!("SKIP forgejo registry integration: WORKBENCH_REGISTRY_USERNAME is unset");
        return;
    };
    let Ok(token) = std::env::var("WORKBENCH_REGISTRY_TOKEN") else {
        eprintln!("SKIP forgejo registry integration: WORKBENCH_REGISTRY_TOKEN is unset");
        return;
    };

    let repository = format!(
        "{}/workbench-registry-test-{}",
        username.to_lowercase(),
        uuid::Uuid::new_v4().simple()
    );
    let (layout, image) = layout(&repository);
    let registry =
        ForgejoRegistry::new(ForgejoRegistryConfig::new(endpoint, username, token).unwrap())
            .unwrap();
    registry.push(layout.path(), &image).await.unwrap();
    assert!(registry.lookup(&repository, &image.digest).await.unwrap());
    assert!(registry
        .delete(&repository, &image.digest, ImageReferences::default())
        .await
        .unwrap());
    assert!(!registry.lookup(&repository, &image.digest).await.unwrap());
}

fn layout(repository: &str) -> (tempfile::TempDir, OciImageDescriptor) {
    let root = tempfile::tempdir().unwrap();
    let config = b"{}";
    let config_digest = content_digest(config);
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": { "mediaType": "application/vnd.oci.image.config.v1+json", "digest": config_digest, "size": config.len() },
        "layers": []
    })).unwrap();
    let digest = content_digest(&manifest);
    write_blob(root.path(), &config_digest, config);
    write_blob(root.path(), &digest, &manifest);
    let image = OciImageDescriptor {
        repository: repository.into(),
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

fn write_blob(root: &Path, digest: &str, bytes: &[u8]) {
    let path = root
        .join("blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn content_digest(bytes: &[u8]) -> String {
    let hex = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("sha256:{hex}")
}
