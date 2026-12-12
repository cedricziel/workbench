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
}

#[derive(Default)]
struct FakeDocker {
    requests: Mutex<Vec<RecordedRequest>>,
    create_count: AtomicUsize,
    wait_count: AtomicUsize,
}

#[async_trait]
impl crate::DockerEngine for FakeDocker {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        _registry_auth: crate::DockerRegistryAuth<'_>,
    ) -> Result<Value> {
        self.requests.lock().unwrap().push(RecordedRequest {
            method: method.clone(),
            path: path.into(),
            query: query
                .iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
            body: body.clone(),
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
                Ok(json!({"StatusCode": if number == 0 { 1 } else { 0 }}))
            }
            _ => Ok(Value::Null),
        }
    }
}

#[tokio::test]
async fn retries_failed_probe_until_candidate_becomes_healthy() {
    let api = Arc::new(FakeDocker::default());
    let deployer = crate::DockerDeployer::new(
        api.clone(),
        Duration::from_secs(2),
        format!("probe@sha256:{}", "b".repeat(64)),
        "factory-one",
    )
    .unwrap();
    let artifact = Artifact {
        dir: std::path::PathBuf::new(),
        image: OciImageDescriptor {
            repository: "registry.local/org/app".into(),
            digest: OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
            app_spec: AppSpec::default(),
        },
    };
    let project = Project::new("probe-test", "Probe Test", "file:///probe.git");

    let deployment = deployer
        .stage(&artifact, &project, uuid::Uuid::new_v4())
        .await
        .unwrap();

    assert_eq!(deployment.target, "container-1");
    assert_eq!(api.wait_count.load(Ordering::SeqCst), 2);
    let requests = api.requests.lock().unwrap();
    let probe_ids = requests
        .iter()
        .filter(|request| {
            request.method == Method::POST
                && request.path == "/containers/create"
                && request
                    .body
                    .as_ref()
                    .is_some_and(|body| body.get("Cmd").is_some())
        })
        .map(|request| {
            request
                .query
                .iter()
                .find(|(key, _)| key == "name")
                .unwrap()
                .1
                .clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(probe_ids.len(), 2);
    let removed = requests
        .iter()
        .filter(|request| request.method == Method::DELETE)
        .map(|request| (request.path.clone(), request.query.clone()))
        .collect::<Vec<_>>();
    assert_eq!(removed.len(), 2);
    assert!(removed.iter().all(|(_, query)| query
        .iter()
        .any(|(key, value)| { key == "v" && value == "true" })));
}
