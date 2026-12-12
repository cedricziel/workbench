use super::*;
use std::sync::Mutex;
use workbench_core::OciDigest;

#[derive(Default)]
struct FakeDockerApi {
    calls: Mutex<Vec<(Method, String, Value)>>,
    list: Mutex<Value>,
    fail_runtime: bool,
    fail_wait: bool,
    create_count: Mutex<usize>,
}

#[async_trait]
impl DockerEngine for FakeDockerApi {
    async fn request(
        &self,
        method: Method,
        path: &str,
        _: &[(&str, String)],
        body: Option<Value>,
        _: DockerRegistryAuth<'_>,
    ) -> Result<Value> {
        self.calls.lock().unwrap().push((
            method.clone(),
            path.into(),
            body.clone().unwrap_or(Value::Null),
        ));
        if path == "/info" {
            return Ok(if self.fail_runtime {
                json!({"Runtimes": {"runc": {}}})
            } else {
                json!({"Runtimes": {"runsc": {}}})
            });
        }
        if path == "/containers/json" {
            return Ok(self.list.lock().unwrap().clone());
        }
        if path == "/networks/create" {
            return Ok(json!({"Id": "network-id"}));
        }
        if path.starts_with("/networks/") && method == Method::GET {
            return Ok(json!({"Internal": true}));
        }
        if path == "/images/create" {
            return Ok(Value::Null);
        }
        if path.starts_with("/images/") && method == Method::GET {
            return Ok(json!({"Config": {"Volumes": null}}));
        }
        if path == "/containers/create" {
            let mut count = self.create_count.lock().unwrap();
            *count += 1;
            return Ok(json!({"Id": format!("container-{}", *count)}));
        }
        if path.starts_with("/containers/container-") && method == Method::GET {
            return Ok(json!({"State": {"Running": true}}));
        }
        if path.ends_with("/wait") && method == Method::POST {
            return Ok(json!({"StatusCode": if self.fail_wait { 1 } else { 0 }}));
        }
        Ok(Value::Null)
    }
}

fn deployer(api: Arc<FakeDockerApi>, timeout: Duration) -> DockerDeployer {
    DockerDeployer::new(
        api,
        timeout,
        format!("probe@sha256:{}", "b".repeat(64)),
        "factory-one",
    )
    .unwrap()
}

#[tokio::test]
async fn staging_uses_digest_and_hardened_runsc_container_options() {
    let api = Arc::new(FakeDockerApi::default());
    let deployer = deployer(api.clone(), Duration::from_millis(10));
    let mut spec = workbench_core::AppSpec::default();
    spec.health_check.kind = workbench_core::HealthCheckKind::Tcp;
    spec.health_check.path = None;
    let artifact = Artifact {
        dir: std::path::PathBuf::new(),
        image: workbench_core::OciImageDescriptor {
            repository: "registry.example/app".into(),
            digest: OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
            app_spec: spec,
        },
    };
    let project = Project::with_org(
        uuid::Uuid::nil(),
        "org",
        "app",
        "app",
        "https://app.example/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let attempt = uuid::Uuid::new_v4();
    let deployment = deployer.stage(&artifact, &project, attempt).await.unwrap();
    assert_eq!(deployment.candidate.unwrap().attempt_id, attempt);
    let calls = api.calls.lock().unwrap();
    assert!(calls.iter().any(|(_, path, _)| path == "/images/create"));
    let create = calls
        .iter()
        .find(|(_, path, _)| path == "/containers/create")
        .unwrap();
    let body = &create.2;
    assert_eq!(
        body.pointer("/HostConfig/Runtime").and_then(Value::as_str),
        Some("runsc")
    );
    assert_eq!(
        body.pointer("/HostConfig/ReadonlyRootfs")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        body.pointer("/HostConfig/Privileged")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        body.pointer("/HostConfig/CapDrop/0")
            .and_then(Value::as_str),
        Some("ALL")
    );
    assert_eq!(
        body.pointer("/HostConfig/Memory").and_then(Value::as_u64),
        Some(512 * 1024 * 1024)
    );
    assert_eq!(
        body.pointer("/HostConfig/NanoCpus").and_then(Value::as_i64),
        Some(1_000_000_000)
    );
    assert_eq!(
        body.pointer("/HostConfig/PidsLimit")
            .and_then(Value::as_u64),
        Some(128)
    );
    assert_eq!(
        body.pointer("/HostConfig/StorageOpt/size")
            .and_then(Value::as_str),
        Some("1024m")
    );
    assert!(body.pointer("/HostConfig/Binds").is_none());
    assert!(body
        .pointer("/HostConfig/NetworkMode")
        .and_then(Value::as_str)
        .unwrap()
        .starts_with("workbench-factory-one-project-"));
}

#[tokio::test]
async fn runtime_without_runsc_fails_before_creating_a_container() {
    let api = Arc::new(FakeDockerApi {
        fail_runtime: true,
        ..Default::default()
    });
    let deployer = deployer(api.clone(), Duration::from_secs(1));
    assert!(deployer
        .ensure_runtime()
        .await
        .unwrap_err()
        .to_string()
        .contains("runsc"));
    assert_eq!(api.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unhealthy_candidate_is_removed_before_stage_returns_error() {
    let api = Arc::new(FakeDockerApi {
        fail_wait: true,
        ..Default::default()
    });
    let deployer = deployer(api.clone(), Duration::from_millis(50));
    let artifact = Artifact {
        dir: std::path::PathBuf::new(),
        image: workbench_core::OciImageDescriptor {
            repository: "registry.example/app".into(),
            digest: OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
            app_spec: workbench_core::AppSpec {
                health_check: workbench_core::HealthCheck {
                    kind: workbench_core::HealthCheckKind::Tcp,
                    path: None,
                },
                ..Default::default()
            },
        },
    };
    let project = Project::with_org(
        uuid::Uuid::new_v4(),
        "org",
        "app",
        "app",
        "https://app.example/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let error = deployer
        .stage(&artifact, &project, uuid::Uuid::new_v4())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("health check timed out"));
    let calls = api.calls.lock().unwrap();
    assert!(calls
        .iter()
        .any(|(method, path, _)| method == Method::DELETE && path == "/containers/container-1"));
}

#[tokio::test]
async fn rollback_removes_candidate_and_restores_previous_active_container() {
    let project_id = uuid::Uuid::new_v4();
    let previous_attempt = uuid::Uuid::new_v4();
    let failed_attempt = uuid::Uuid::new_v4();
    let api = Arc::new(FakeDockerApi::default());
    let deployer = deployer(api.clone(), Duration::from_secs(1));
    let mut project = Project::with_org(
        project_id,
        "org",
        "app",
        "app",
        "https://app.example/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    project.id = project_id;
    let previous = Deployment {
        url: "https://app.example/".into(),
        target: "container-previous".into(),
        adapter: RUNTIME_NAME.into(),
        candidate: None,
    };
    let failed = Deployment {
        url: "https://app.example/".into(),
        target: "container-failed".into(),
        adapter: RUNTIME_NAME.into(),
        candidate: None,
    };
    deployer
        .rollback(
            &project,
            &DeploymentRollback {
                failed_attempt,
                failed_candidate: failed,
                previous: Some(DesiredDeployment {
                    project_id,
                    attempt_id: previous_attempt,
                    deployment: previous,
                    active: true,
                }),
            },
        )
        .await
        .unwrap();

    assert_eq!(
        deployer.active.lock().await.get(&project_id).unwrap(),
        "container-previous"
    );
    assert!(api.calls.lock().unwrap().iter().any(|(method, path, _)| {
        method == Method::DELETE && path == "/containers/container-failed"
    }));
}

#[tokio::test]
async fn startup_reconciliation_adopts_retained_labels_and_removes_stale_containers() {
    let project_id = uuid::Uuid::new_v4();
    let api = Arc::new(FakeDockerApi {
        list: Mutex::new(json!([
            {"Id": "container-retained", "Labels": {MANAGED_LABEL: "true"}},
            {"Id": "container-stale", "Labels": {MANAGED_LABEL: "true"}}
        ])),
        ..Default::default()
    });
    let deployer = deployer(api.clone(), Duration::from_secs(1));
    let attempt_id = uuid::Uuid::new_v4();
    let desired = DesiredDeployment {
        project_id,
        attempt_id,
        deployment: Deployment {
            url: "https://app.example/".into(),
            target: "container-retained".into(),
            adapter: RUNTIME_NAME.into(),
            candidate: Some(DeploymentCandidate {
                project_id,
                attempt_id,
                container_id: "container-retained".into(),
                network: network_name("factory-one", project_id),
                image_digest: OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
                health_check: workbench_core::HealthCheck {
                    kind: workbench_core::HealthCheckKind::Tcp,
                    path: None,
                },
                resources: workbench_core::RuntimeResources {
                    cpu_millis: 1000,
                    memory_mib: 512,
                    processes: 128,
                    storage_mib: 1024,
                },
            }),
        },
        active: true,
    };
    deployer.reconcile(&[desired]).await.unwrap();
    assert_eq!(
        deployer.active.lock().await.get(&project_id).unwrap(),
        "container-retained"
    );
    let calls = api.calls.lock().unwrap();
    assert!(
        calls
            .iter()
            .any(|(method, path, _)| method == Method::DELETE
                && path == "/containers/container-stale")
    );
    assert!(!calls
        .iter()
        .any(|(method, path, _)| method == Method::DELETE
            && path == "/containers/container-retained"));
}
