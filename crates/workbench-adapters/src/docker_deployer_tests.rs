use super::*;
use std::{collections::BTreeSet, sync::Mutex, time::Duration};
use workbench_core::OciDigest;

type RecordedDockerCalls = Vec<(Method, String, Vec<(String, String)>, Value)>;

struct FakeDockerApi {
    calls: Mutex<RecordedDockerCalls>,
    list: Mutex<Value>,
    fail_runtime: bool,
    probe_status: i64,
    wait_forever: bool,
    not_running: Mutex<BTreeSet<String>>,
    fail_delete: BTreeSet<String>,
    create_count: Mutex<usize>,
}

impl Default for FakeDockerApi {
    fn default() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            list: Mutex::new(json!([])),
            fail_runtime: false,
            probe_status: 0,
            wait_forever: false,
            not_running: Mutex::new(BTreeSet::new()),
            fail_delete: BTreeSet::new(),
            create_count: Mutex::new(0),
        }
    }
}

#[async_trait]
impl DockerEngine for FakeDockerApi {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        _: DockerRegistryAuth<'_>,
    ) -> Result<Value> {
        self.calls.lock().unwrap().push((
            method.clone(),
            path.into(),
            query
                .iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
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
            return Ok(json!({"Id": "network-1"}));
        }
        if path.starts_with("/networks/") {
            return Ok(json!({"Internal": true}));
        }
        if path == "/images/create" {
            return Ok(Value::Null);
        }
        if path.starts_with("/images/") {
            return Ok(json!({"Config": {"Volumes": null}}));
        }
        if path == "/containers/create" {
            let mut count = self.create_count.lock().unwrap();
            *count += 1;
            return Ok(json!({"Id": format!("container-{}", *count)}));
        }
        if path.ends_with("/wait") {
            if self.wait_forever {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            return Ok(json!({"StatusCode": self.probe_status}));
        }
        if method == Method::GET && path.starts_with("/containers/") {
            let id = path
                .trim_start_matches("/containers/")
                .trim_end_matches("/json");
            return Ok(
                json!({"State": {"Running": !self.not_running.lock().unwrap().contains(id)}}),
            );
        }
        if method == Method::POST && path.ends_with("/start") {
            let id = path
                .trim_start_matches("/containers/")
                .trim_end_matches("/start");
            self.not_running.lock().unwrap().remove(id);
            return Ok(Value::Null);
        }
        if method == Method::POST && path.ends_with("/stop") {
            let id = path
                .trim_start_matches("/containers/")
                .trim_end_matches("/stop");
            self.not_running.lock().unwrap().insert(id.into());
            return Ok(Value::Null);
        }
        if method == Method::DELETE && path.starts_with("/containers/") {
            let id = path.trim_start_matches("/containers/");
            if self.fail_delete.contains(id) {
                return Err(Error::Deploy("fake removal failure".into()));
            }
            return Ok(Value::Null);
        }
        Ok(Value::Null)
    }
}

fn new_deployer(api: Arc<FakeDockerApi>, timeout: Duration) -> DockerDeployer {
    DockerDeployer::new(
        api,
        timeout,
        format!("probe@sha256:{}", "b".repeat(64)),
        "test-instance",
    )
    .unwrap()
}

#[tokio::test]
async fn staging_uses_digest_and_hardened_runsc_container_options() {
    let api = Arc::new(FakeDockerApi::default());
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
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
    assert!(calls.iter().any(|(_, path, _, _)| path == "/images/create"));
    let create = calls
        .iter()
        .find(|(_, path, _, _)| path == "/containers/create")
        .unwrap();
    let body = &create.3;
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
    assert!(body.pointer("/HostConfig/Mounts").is_none());
    assert!(body.pointer("/HostConfig/PortBindings").is_none());
    assert!(body
        .pointer("/HostConfig/NetworkMode")
        .and_then(Value::as_str)
        .unwrap()
        .starts_with("workbench-test-instance-project-"));
}

#[tokio::test]
async fn runtime_without_runsc_fails_before_creating_a_container() {
    let api = Arc::new(FakeDockerApi {
        fail_runtime: true,
        ..Default::default()
    });
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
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
        probe_status: 1,
        ..Default::default()
    });
    let deployer = new_deployer(api.clone(), Duration::from_millis(75));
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
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (candidate_removed, probe_removed) = {
                let calls = api.calls.lock().unwrap();
                (
                    calls.iter().any(|(method, path, _, _)| {
                        *method == Method::DELETE && path == "/containers/container-1"
                    }),
                    calls.iter().any(|(method, path, _, _)| {
                        *method == Method::DELETE && path == "/containers/container-2"
                    }),
                )
            };
            if candidate_removed && probe_removed {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("candidate and probe cleanup did not finish");
}

#[tokio::test]
async fn rollback_removes_candidate_and_restores_previous_active_container() {
    let project_id = uuid::Uuid::new_v4();
    let previous_attempt = uuid::Uuid::new_v4();
    let failed_attempt = uuid::Uuid::new_v4();
    let api = Arc::new(FakeDockerApi {
        not_running: Mutex::new(BTreeSet::from(["container-previous".into()])),
        ..Default::default()
    });
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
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
    assert!(api
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(method, path, _, _)| {
            method == Method::DELETE && path == "/containers/container-failed"
        }));
    assert!(api
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(method, path, _, _)| {
            method == Method::POST && path == "/containers/container-previous/start"
        }));
}

#[tokio::test]
async fn successful_activation_stops_previous_and_rollback_restarts_it() {
    let api = Arc::new(FakeDockerApi::default());
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
    let project = Project::with_org(
        uuid::Uuid::new_v4(),
        "org",
        "app",
        "app",
        "https://app.example/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let first_attempt = uuid::Uuid::new_v4();
    let first = deployer
        .stage(
            &Artifact {
                dir: std::path::PathBuf::new(),
                image: workbench_core::OciImageDescriptor {
                    repository: "registry.example/app".into(),
                    digest: OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
                    app_spec: workbench_core::AppSpec::default(),
                },
            },
            &project,
            first_attempt,
        )
        .await
        .unwrap();
    let first_id = first.candidate.as_ref().unwrap().container_id.clone();
    deployer
        .activate(&project, first_attempt, &first)
        .await
        .unwrap();

    let second_attempt = uuid::Uuid::new_v4();
    let second = deployer
        .stage(
            &Artifact {
                dir: std::path::PathBuf::new(),
                image: workbench_core::OciImageDescriptor {
                    repository: "registry.example/app".into(),
                    digest: OciDigest::parse(format!("sha256:{}", "c".repeat(64))).unwrap(),
                    app_spec: workbench_core::AppSpec::default(),
                },
            },
            &project,
            second_attempt,
        )
        .await
        .unwrap();
    let second_id = second.candidate.as_ref().unwrap().container_id.clone();
    deployer
        .activate(&project, second_attempt, &second)
        .await
        .unwrap();
    assert!(api
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(method, path, _, _)| {
            method == Method::POST && path == &format!("/containers/{first_id}/stop")
        }));

    deployer
        .rollback(
            &project,
            &DeploymentRollback {
                failed_attempt: second_attempt,
                failed_candidate: second,
                previous: Some(DesiredDeployment {
                    project_id: project.id,
                    attempt_id: first_attempt,
                    deployment: first,
                    active: true,
                }),
            },
        )
        .await
        .unwrap();
    assert!(api
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(method, path, _, _)| {
            method == Method::POST && path == &format!("/containers/{first_id}/start")
        }));
    assert_eq!(
        deployer.active.lock().await.get(&project.id),
        Some(&first_id)
    );
    assert_ne!(first_id, second_id);
}

#[tokio::test]
async fn stopped_retention_removes_only_entries_older_than_three() {
    let project = Project::with_org(
        uuid::Uuid::new_v4(),
        "org",
        "retention",
        "Retention",
        "https://retention.example/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let ids = (1..=4)
        .map(|index| format!("stopped-{index}"))
        .collect::<Vec<_>>();
    let api = Arc::new(FakeDockerApi {
        list: Mutex::new(json!(ids
            .iter()
            .enumerate()
            .map(|(index, id)| json!({
                "Id": id,
                "Created": (index + 1) as i64,
                "State": "exited",
                "Labels": {PROJECT_LABEL: project.id.to_string()}
            }))
            .collect::<Vec<_>>())),
        not_running: Mutex::new(ids.iter().cloned().collect()),
        ..Default::default()
    });
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
    let containers = deployer.list_managed_containers().await.unwrap();
    deployer
        .retain_stopped_containers(project.id, &containers)
        .await
        .unwrap();
    let removed = api
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, path, _, _)| {
            *method == Method::DELETE && path.starts_with("/containers/")
        })
        .map(|(_, path, _, _)| path.clone())
        .collect::<Vec<_>>();
    assert_eq!(removed, vec!["/containers/stopped-1"]);
}

#[tokio::test]
async fn reconcile_continues_after_one_container_removal_fails() {
    let api = Arc::new(FakeDockerApi {
        list: Mutex::new(json!([
            {"Id": "stale-one", "State": "running", "Labels": {}},
            {"Id": "stale-two", "State": "running", "Labels": {}}
        ])),
        fail_delete: BTreeSet::from(["stale-one".into()]),
        ..Default::default()
    });
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
    deployer.reconcile(&[]).await.unwrap();
    let deleted = api
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, path, _, _)| {
            *method == Method::DELETE && path.starts_with("/containers/")
        })
        .map(|(_, path, _, _)| path.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        deleted,
        vec!["/containers/stale-one", "/containers/stale-two"]
    );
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
    let deployer = new_deployer(api.clone(), Duration::from_secs(3));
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
                network: network_name("test-instance", project_id),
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
                activated_at: Some(workbench_core::domain::now()),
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
    assert!(calls
        .iter()
        .any(|(method, path, _, _)| method == Method::DELETE
            && path == "/containers/container-stale"));
    assert!(!calls
        .iter()
        .any(|(method, path, _, _)| method == Method::DELETE
            && path == "/containers/container-retained"));
}

#[tokio::test]
async fn cancelled_staging_removes_candidate_and_probe_containers() {
    let api = Arc::new(FakeDockerApi {
        wait_forever: true,
        ..Default::default()
    });
    let deployer = new_deployer(api.clone(), Duration::from_secs(30));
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
        "cancelled",
        "Cancelled",
        "https://cancelled.example/",
        workbench_core::domain::RepositoryOrigin::Managed,
    );
    let task_api = api.clone();
    let task_project = project.clone();
    let task = tokio::spawn(async move {
        deployer
            .stage(&artifact, &task_project, uuid::Uuid::new_v4())
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if api
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(_, path, _, _)| path.ends_with("/wait"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("probe did not start");
    task.abort();
    let _ = task.await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (removed_candidate, removed_probe, removals_use_volumes) = {
                let calls = task_api.calls.lock().unwrap();
                let removed_candidate = calls.iter().any(|(method, path, _, _)| {
                    *method == Method::DELETE && path == "/containers/container-1"
                });
                let removed_probe = calls.iter().any(|(method, path, _, _)| {
                    *method == Method::DELETE && path == "/containers/container-2"
                });
                let removals_use_volumes = calls
                    .iter()
                    .filter(|(method, path, _, _)| {
                        *method == Method::DELETE && path.starts_with("/containers/")
                    })
                    .all(|(_, _, query, _)| {
                        query
                            .iter()
                            .any(|(key, value)| key == "v" && value == "true")
                    });
                (removed_candidate, removed_probe, removals_use_volumes)
            };
            if removed_candidate && removed_probe {
                assert!(removals_use_volumes);
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("stage cleanup guard did not remove candidate and probe");
}
