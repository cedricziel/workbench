use async_trait::async_trait;
use reqwest::Method;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use workbench_core::{AppSpec, Artifact, Deployer, OciDigest, OciImageDescriptor, Project, Result};

#[derive(Clone)]
struct RecordedRequest {
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    body: Option<Value>,
    auth_disabled: bool,
}

#[derive(Default)]
struct FakeDocker {
    requests: Mutex<Vec<RecordedRequest>>,
    create_count: AtomicUsize,
    wait_count: AtomicUsize,
    timeout_wait: bool,
}

#[async_trait]
impl crate::DockerEngine for FakeDocker {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        registry_auth: crate::DockerRegistryAuth<'_>,
    ) -> Result<Value> {
        self.requests.lock().unwrap().push(RecordedRequest {
            method: method.clone(),
            path: path.into(),
            query: query
                .iter()
                .map(|(k, v)| ((*k).into(), v.clone()))
                .collect(),
            body: body.clone(),
            auth_disabled: registry_auth == crate::DockerRegistryAuth::None,
        });
        match (method, path) {
            (Method::GET, "/info") => Ok(json!({"Runtimes": {"runsc": {}}})),
            (Method::POST, "/networks/create") => Ok(json!({"Id": "network-id"})),
            (Method::GET, path) if path.starts_with("/networks/") => Ok(json!({"Internal": true})),
            (Method::POST, "/images/create") => Ok(Value::Null),
            (Method::GET, path) if path.starts_with("/images/") => {
                Ok(json!({"Config": {"Volumes": null}}))
            }
            (Method::POST, "/containers/create") => {
                let id = self.create_count.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(json!({"Id": format!("container-{id}")}))
            }
            (Method::GET, path) if path.starts_with("/containers/") => {
                Ok(json!({"State": {"Running": true}}))
            }
            (Method::POST, path) if path.ends_with("/wait") => {
                let number = self.wait_count.fetch_add(1, Ordering::SeqCst);
                if self.timeout_wait {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok(json!({"StatusCode": 0}))
                } else {
                    Ok(json!({"StatusCode": if number == 0 { 1 } else { 0 }}))
                }
            }
            _ => Ok(Value::Null),
        }
    }
}

fn artifact() -> Artifact {
    Artifact {
        dir: std::path::PathBuf::new(),
        image: OciImageDescriptor {
            repository: "registry.local/org/app".into(),
            digest: OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
            app_spec: AppSpec::default(),
        },
    }
}

fn probe_config(requests: &[RecordedRequest]) -> (String, Value) {
    let (name, body) = requests
        .iter()
        .find_map(|request| {
            (request.method == Method::POST && request.path == "/containers/create")
                .then(|| {
                    request
                        .body
                        .as_ref()
                        .filter(|body| body.get("Cmd").is_some())
                        .map(|body| {
                            (
                                request
                                    .query
                                    .iter()
                                    .find(|(key, _)| key == "name")
                                    .unwrap()
                                    .1
                                    .clone(),
                                body.clone(),
                            )
                        })
                })
                .flatten()
        })
        .unwrap();
    (name, body)
}

fn assert_removed_with_volumes(requests: &[RecordedRequest], ids: &[&str]) {
    let removals = requests
        .iter()
        .filter(|request| {
            request.method == Method::DELETE && request.path.starts_with("/containers/")
        })
        .collect::<Vec<_>>();
    assert!(!removals.is_empty());
    assert!(removals.iter().all(|request| request
        .query
        .iter()
        .any(|(key, value)| key == "v" && value == "true")));
    for id in ids {
        let removal = removals
            .iter()
            .find(|request| request.path == format!("/containers/{id}"))
            .unwrap();
        assert_eq!(removal.method, Method::DELETE);
    }
}

#[tokio::test]
async fn retry_uses_hardened_isolated_probe_and_removes_each_probe() {
    let api = Arc::new(FakeDocker::default());
    let deployer = crate::DockerDeployer::new(
        api.clone(),
        Duration::from_secs(2),
        format!("probe@sha256:{}", "b".repeat(64)),
        "factory-one",
    )
    .unwrap();
    let project = Project::new("probe-test", "Probe Test", "file:///probe.git");
    let deployment = deployer
        .stage(&artifact(), &project, uuid::Uuid::new_v4())
        .await
        .unwrap();
    assert_eq!(deployment.target, "container-1");
    assert_eq!(api.wait_count.load(Ordering::SeqCst), 2);

    let requests = api.requests.lock().unwrap();
    let (probe_name, probe) = probe_config(&requests);
    let network = probe
        .pointer("/HostConfig/NetworkMode")
        .unwrap()
        .as_str()
        .unwrap();
    assert!(network.starts_with("workbench-factory-one-project-"));
    let candidate = requests
        .iter()
        .find(|request| {
            request.method == Method::POST
                && request.path == "/containers/create"
                && request
                    .body
                    .as_ref()
                    .is_some_and(|body| body.get("Cmd").is_none())
        })
        .unwrap();
    assert_eq!(
        candidate.body.as_ref().unwrap()["HostConfig"]["NetworkMode"],
        network
    );
    assert_eq!(
        probe.pointer("/NetworkingConfig/EndpointsConfig").unwrap()[network]["Aliases"][0],
        probe_name
    );
    assert_eq!(
        probe.pointer("/HostConfig/Memory").unwrap(),
        64 * 1024 * 1024
    );
    assert_eq!(probe.pointer("/HostConfig/NanoCpus").unwrap(), 100_000_000);
    assert_eq!(probe.pointer("/HostConfig/PidsLimit").unwrap(), 32);
    assert_eq!(probe.pointer("/HostConfig/StorageOpt/size").unwrap(), "64m");
    assert!(probe["HostConfig"]["Tmpfs"]["/tmp"]
        .as_str()
        .unwrap()
        .contains("size=16m"));
    assert_eq!(probe.pointer("/HostConfig/Privileged").unwrap(), false);
    assert_eq!(probe.pointer("/HostConfig/CapDrop/0").unwrap(), "ALL");
    assert_eq!(
        probe.pointer("/HostConfig/SecurityOpt/0").unwrap(),
        "no-new-privileges:true"
    );
    assert_eq!(probe.pointer("/HostConfig/ReadonlyRootfs").unwrap(), true);
    assert_eq!(probe.pointer("/User").unwrap(), "65532:65532");
    assert_eq!(probe.pointer("/HostConfig/Runtime").unwrap(), "runsc");
    let pulls = requests
        .iter()
        .filter(|request| request.method == Method::POST && request.path == "/images/create")
        .collect::<Vec<_>>();
    assert_eq!(pulls.len(), 2);
    assert!(!pulls[0].auth_disabled);
    assert!(pulls[1].auth_disabled);
    assert_removed_with_volumes(&requests, &["container-2", "container-3"]);
}

#[tokio::test]
async fn health_timeout_removes_candidate_and_probe() {
    let api = Arc::new(FakeDocker {
        timeout_wait: true,
        ..Default::default()
    });
    let deployer = crate::DockerDeployer::new(
        api.clone(),
        Duration::from_millis(30),
        format!("probe@sha256:{}", "b".repeat(64)),
        "factory-one",
    )
    .unwrap();
    let project = Project::new("probe-test", "Probe Test", "file:///probe.git");
    assert!(deployer
        .stage(&artifact(), &project, uuid::Uuid::new_v4())
        .await
        .is_err());
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let removed = {
                let requests = api.requests.lock().unwrap();
                ["container-1", "container-2"].iter().all(|id| {
                    requests.iter().any(|request| {
                        request.method == Method::DELETE
                            && request.path == format!("/containers/{id}")
                    })
                })
            };
            if removed {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("timeout cleanup did not remove the candidate and probe");
    let requests = api.requests.lock().unwrap();
    assert_removed_with_volumes(&requests, &["container-1", "container-2"]);
}
