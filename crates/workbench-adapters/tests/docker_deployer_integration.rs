use reqwest::Method;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::{sleep, Instant};
use workbench_adapters::{DockerDeployer, DockerEngine, DockerHttpClient};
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
    let client = DockerHttpClient::new(
        &endpoint,
        std::env::var("WORKBENCH_RUNTIME_TEST_REGISTRY_AUTH").ok(),
    )
    .unwrap();
    let deployer = DockerDeployer::new(client.clone(), Duration::from_secs(30));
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
    let inspect = client
        .request(
            Method::GET,
            &format!("/containers/{container_id}"),
            &[],
            None,
            None,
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
            None,
        )
        .await
        .unwrap();
    assert_eq!(network.get("Internal").and_then(Value::as_bool), Some(true));

    let exec = client
        .request(
            Method::POST,
            &format!("/containers/{container_id}/exec"),
            &[],
            Some(json!({"AttachStdout": true, "AttachStderr": true, "Cmd": ["sh", "-c", "wget -T 3 -qO- https://example.com"]})),
            None,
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
            None,
        )
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let exec_state = loop {
        let state = client
            .request(
                Method::GET,
                &format!("/exec/{exec_id}/json"),
                &[],
                None,
                None,
            )
            .await
            .unwrap();
        if state.get("Running").and_then(Value::as_bool) == Some(false) {
            break state;
        }
        assert!(
            Instant::now() < deadline,
            "network-denial probe did not finish"
        );
        sleep(Duration::from_millis(100)).await;
    };
    assert_ne!(exec_state.get("ExitCode").and_then(Value::as_i64), Some(0));

    let rollback = workbench_core::DeploymentRollback {
        failed_attempt: attempt,
        failed_candidate: candidate,
        previous: None,
    };
    deployer.rollback(&project, &rollback).await.unwrap();
    let after_cleanup = client
        .request(
            Method::GET,
            &format!("/containers/{container_id}"),
            &[],
            None,
            None,
        )
        .await;
    assert!(after_cleanup.is_err());
}
