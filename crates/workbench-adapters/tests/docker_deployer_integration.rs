use reqwest::{Method, Url};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::{sleep, Instant};
use workbench_adapters::{DockerDeployer, DockerEngine, DockerHttpClient, DockerRegistryAuth};
use workbench_core::{
    AppSpec, Artifact, Deployer, HealthCheck, HealthCheckKind, OciDigest, OciImageDescriptor,
    Project, RuntimeKind,
};

#[tokio::test]
#[ignore = "requires Docker with runsc and WORKBENCH_RUNTIME_INTEGRATION_TESTS=1"]
async fn runsc_limits_health_network_isolation_and_cleanup() {
    if std::env::var("WORKBENCH_RUNTIME_INTEGRATION_TESTS").as_deref() != Ok("1") {
        eprintln!(
            "SKIP Docker runtime integration: set WORKBENCH_RUNTIME_INTEGRATION_TESTS=1 to opt in"
        );
        return;
    }
    let Ok(endpoint) = std::env::var("WORKBENCH_RUNTIME_TEST_DOCKER_API_URL") else {
        eprintln!(
            "SKIP Docker runtime integration: WORKBENCH_RUNTIME_TEST_DOCKER_API_URL is unset"
        );
        return;
    };
    let Ok(image_ref) = std::env::var("WORKBENCH_RUNTIME_TEST_IMAGE") else {
        eprintln!("SKIP Docker runtime integration: WORKBENCH_RUNTIME_TEST_IMAGE is unset");
        return;
    };
    let Some((repository, digest)) = image_ref.rsplit_once('@') else {
        panic!("WORKBENCH_RUNTIME_TEST_IMAGE must be repository@sha256:<digest>");
    };
    let Ok(probe_image) = std::env::var("WORKBENCH_RUNTIME_TEST_PROBE_IMAGE") else {
        eprintln!("SKIP Docker runtime integration: WORKBENCH_RUNTIME_TEST_PROBE_IMAGE is unset");
        return;
    };
    let client = DockerHttpClient::new(
        &endpoint,
        std::env::var("WORKBENCH_RUNTIME_TEST_REGISTRY_AUTH").ok(),
    )
    .unwrap();
    let instance_id = format!("runtime-test-{}", uuid::Uuid::new_v4());
    let deployer = DockerDeployer::new(
        client.clone(),
        Duration::from_secs(30),
        probe_image,
        instance_id,
    )
    .unwrap();
    let digest = OciDigest::parse(digest.to_owned()).unwrap();
    let app_spec = AppSpec {
        version: 1,
        kind: RuntimeKind::Web,
        port: 8080,
        health_check: HealthCheck {
            kind: HealthCheckKind::Http,
            path: Some("/health".into()),
        },
        env: Vec::new(),
        services: Vec::new(),
        secrets: Vec::new(),
        resources: Default::default(),
    };
    let artifact = Artifact {
        dir: std::path::PathBuf::new(),
        image: OciImageDescriptor {
            repository: repository.into(),
            digest: digest.clone(),
            app_spec,
        },
    };
    let project = Project::with_org(
        uuid::Uuid::new_v4(),
        "runtime-test",
        "runtime-test",
        "runtime-test",
        "https://runtime-test.invalid/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let attempt = uuid::Uuid::new_v4();
    let candidate = deployer.stage(&artifact, &project, attempt).await.unwrap();
    let runtime = candidate.candidate.as_ref().unwrap();
    let container_id = runtime.container_id.clone();
    let network_name = runtime.network.clone();
    let mut cleanup =
        RuntimeCleanupGuard::new(client.clone(), container_id.clone(), network_name.clone());
    let inspect = client
        .request(
            Method::GET,
            &format!("/containers/{container_id}/json"),
            &[],
            None,
            DockerRegistryAuth::Configured,
        )
        .await
        .unwrap();
    assert_eq!(
        inspect
            .pointer("/HostConfig/Runtime")
            .and_then(Value::as_str),
        Some("runsc")
    );
    assert_eq!(
        inspect
            .pointer("/HostConfig/ReadonlyRootfs")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        inspect
            .pointer("/HostConfig/Privileged")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        inspect
            .pointer("/HostConfig/CapDrop/0")
            .and_then(Value::as_str),
        Some("ALL")
    );
    assert_eq!(
        inspect
            .pointer("/HostConfig/Memory")
            .and_then(Value::as_u64),
        Some(512 * 1024 * 1024)
    );
    assert_eq!(
        inspect
            .pointer("/HostConfig/PidsLimit")
            .and_then(Value::as_i64),
        Some(128)
    );
    assert!(inspect
        .get("Mounts")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty));

    let network = client
        .request(
            Method::GET,
            &format!("/networks/{network_name}"),
            &[],
            None,
            DockerRegistryAuth::Configured,
        )
        .await
        .unwrap();
    assert_eq!(network.get("Internal").and_then(Value::as_bool), Some(true));

    let network = client
        .request(
            Method::GET,
            &format!("/networks/{network_name}"),
            &[],
            None,
            DockerRegistryAuth::Configured,
        )
        .await
        .unwrap();
    assert_eq!(network["Internal"], true);
    let bridge_gateway = network
        .pointer("/IPAM/Config/0/Gateway")
        .and_then(Value::as_str)
        .expect("internal network includes its bridge gateway");
    let docker_endpoint = Url::parse(&endpoint).unwrap();
    let docker_host = docker_endpoint.host_str().unwrap();
    let docker_port = docker_endpoint.port_or_known_default().unwrap();
    let bridge_probe_host = if matches!(docker_host, "localhost" | "127.0.0.1" | "::1") {
        bridge_gateway
    } else {
        docker_host
    };
    assert_tcp_unreachable(&client, &container_id, bridge_gateway, "80").await;
    assert_tcp_unreachable(
        &client,
        &container_id,
        bridge_probe_host,
        &docker_port.to_string(),
    )
    .await;

    let other_project = Project::with_org(
        uuid::Uuid::new_v4(),
        "runtime-test",
        "runtime-test-other",
        "Runtime Test Other",
        "https://runtime-test-other.invalid/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let other_attempt = uuid::Uuid::new_v4();
    let other_candidate = deployer
        .stage(&artifact, &other_project, other_attempt)
        .await
        .unwrap();
    let other_runtime = other_candidate.candidate.as_ref().unwrap();
    let other_container_id = other_runtime.container_id.clone();
    let other_network_name = other_runtime.network.clone();
    let mut other_cleanup = RuntimeCleanupGuard::new(
        client.clone(),
        other_container_id.clone(),
        other_network_name,
    );
    let other_inspect = client
        .request(
            Method::GET,
            &format!("/containers/{other_container_id}/json"),
            &[],
            None,
            DockerRegistryAuth::Configured,
        )
        .await
        .unwrap();
    let other_ip = other_inspect
        .pointer(&format!(
            "/NetworkSettings/Networks/{network_name}/IPAddress"
        ))
        .and_then(Value::as_str)
        .or_else(|| {
            other_inspect
                .pointer("/NetworkSettings/Networks")
                .and_then(Value::as_object)
                .and_then(|networks| networks.values().next())
                .and_then(|network| network.get("IPAddress"))
                .and_then(Value::as_str)
        })
        .expect("candidate on the other project network has an IP address");
    assert_tcp_unreachable(&client, &container_id, other_ip, "8080").await;

    for (variable, fallback_port) in [
        ("WORKBENCH_RUNTIME_TEST_CONTROL_PLANE_ADDRESS", "443"),
        ("WORKBENCH_RUNTIME_TEST_METADATA_ADDRESS", "80"),
    ] {
        if let Ok(address) = std::env::var(variable) {
            let (host, port) = parse_tcp_address(&address, fallback_port);
            assert_tcp_unreachable(&client, &container_id, &host, &port).await;
        }
    }

    cleanup.destroy().await;
    other_cleanup.destroy().await;
    let after_cleanup = client
        .request(
            Method::GET,
            &format!("/containers/{container_id}"),
            &[],
            None,
            DockerRegistryAuth::Configured,
        )
        .await;
    assert!(after_cleanup.is_err());
}

struct RuntimeCleanupGuard {
    client: std::sync::Arc<workbench_adapters::DockerHttpClient>,
    container_id: Option<String>,
    network_name: Option<String>,
}

impl RuntimeCleanupGuard {
    fn new(
        client: std::sync::Arc<workbench_adapters::DockerHttpClient>,
        container_id: String,
        network_name: String,
    ) -> Self {
        Self {
            client,
            container_id: Some(container_id),
            network_name: Some(network_name),
        }
    }

    async fn destroy(&mut self) {
        cleanup_runtime_resources(
            self.client.clone(),
            self.container_id.take(),
            self.network_name.take(),
        )
        .await;
    }
}

impl Drop for RuntimeCleanupGuard {
    fn drop(&mut self) {
        let container_id = self.container_id.take();
        let network_name = self.network_name.take();
        let client = self.client.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(cleanup_runtime_resources(
                client,
                container_id,
                network_name,
            ));
        }
    }
}

async fn cleanup_runtime_resources(
    client: std::sync::Arc<workbench_adapters::DockerHttpClient>,
    container_id: Option<String>,
    network_name: Option<String>,
) {
    if let Some(container_id) = container_id {
        let path = format!("/containers/{container_id}");
        let _ = client
            .request(
                Method::DELETE,
                &path,
                &[("force", "true".into()), ("v", "true".into())],
                None,
                DockerRegistryAuth::Configured,
            )
            .await;
    }
    if let Some(network_name) = network_name {
        let path = format!("/networks/{network_name}");
        let _ = client
            .request(
                Method::DELETE,
                &path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await;
    }
}

async fn assert_tcp_unreachable(
    client: &std::sync::Arc<workbench_adapters::DockerHttpClient>,
    container_id: &str,
    host: &str,
    port: &str,
) {
    let exec = client
        .request(
            Method::POST,
            &format!("/containers/{container_id}/exec"),
            &[],
            Some(json!({
                "AttachStdout": true,
                "AttachStderr": true,
                "Cmd": ["nc", "-z", "-w", "2", host, port]
            })),
            DockerRegistryAuth::Configured,
        )
        .await
        .unwrap();
    let exec_id = exec.get("Id").and_then(Value::as_str).unwrap();
    client
        .request(
            Method::POST,
            &format!("/exec/{exec_id}/start"),
            &[],
            Some(json!({"Detach": true, "Tty": false})),
            DockerRegistryAuth::Configured,
        )
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let state = loop {
        let state = client
            .request(
                Method::GET,
                &format!("/exec/{exec_id}/json"),
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await
            .unwrap();
        if state.get("Running").and_then(Value::as_bool) == Some(false) {
            break state;
        }
        assert!(
            Instant::now() < deadline,
            "network denial probe timed out for {host}:{port}"
        );
        sleep(Duration::from_millis(100)).await;
    };
    assert_ne!(
        state.get("ExitCode").and_then(Value::as_i64),
        Some(0),
        "container could reach denied target {host}:{port}"
    );
}

fn parse_tcp_address(value: &str, fallback_port: &str) -> (String, String) {
    let value = if value.contains("://") {
        value.to_owned()
    } else {
        format!("tcp://{value}")
    };
    let parsed = Url::parse(&value).expect("test target address must be a URL or host:port");
    (
        parsed.host_str().unwrap().to_owned(),
        parsed
            .port()
            .map(|port| port.to_string())
            .unwrap_or_else(|| fallback_port.to_owned()),
    )
}
