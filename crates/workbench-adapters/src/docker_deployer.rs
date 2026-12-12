use async_trait::async_trait;
use reqwest::{Client, Method, Url};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::{sleep, timeout, Instant};
use workbench_core::{
    Artifact, Deployer, Deployment, DeploymentCandidate, DeploymentRollback, DesiredDeployment,
    Error, Project, ProjectId, Result,
};

const MANAGED_LABEL: &str = "com.workbench.managed";
const PROJECT_LABEL: &str = "com.workbench.project";
const ATTEMPT_LABEL: &str = "com.workbench.attempt";
const DIGEST_LABEL: &str = "com.workbench.digest";
const RUNTIME_NAME: &str = "docker-runsc";
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(200);

/// Injectable Docker Engine API boundary. Tests can assert requests without a daemon.
#[async_trait]
pub trait DockerEngine: Send + Sync {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        registry_auth: Option<&str>,
    ) -> Result<Value>;
}

/// HTTP client for a Docker Engine API endpoint. Registry credentials are supplied only for pulls.
pub struct DockerHttpClient {
    endpoint: Url,
    client: Client,
    registry_auth: Option<String>,
}

impl DockerHttpClient {
    pub fn new(endpoint: &str, registry_auth: Option<String>) -> Result<Arc<Self>> {
        let endpoint = Url::parse(endpoint)
            .map_err(|error| Error::InvalidRequest(format!("Docker API endpoint: {error}")))?;
        if !matches!(endpoint.scheme(), "http" | "https") || endpoint.host_str().is_none() {
            return Err(Error::InvalidRequest(
                "Docker API endpoint must be an HTTP(S) URL".into(),
            ));
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|error| Error::Deploy(format!("Docker client: {error}")))?;
        Ok(Arc::new(Self {
            endpoint,
            client,
            registry_auth,
        }))
    }
}

#[async_trait]
impl DockerEngine for DockerHttpClient {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        registry_auth: Option<&str>,
    ) -> Result<Value> {
        let mut url = self.endpoint.clone();
        let base_path = url.path().trim_end_matches('/');
        url.set_path(&format!("{base_path}/v1.45{path}"));
        url.query_pairs_mut()
            .extend_pairs(query.iter().map(|(key, value)| (*key, value)));
        let mut request = self.client.request(method, url);
        let request_timeout = if path == "/images/create" {
            None
        } else if path.ends_with("/wait") {
            Some(Duration::from_secs(24 * 60 * 60))
        } else {
            Some(Duration::from_secs(30))
        };
        if let Some(request_timeout) = request_timeout {
            request = request.timeout(request_timeout);
        }
        if path == "/images/create" {
            if let Some(auth) = registry_auth.or(self.registry_auth.as_deref()) {
                request = request.header("X-Registry-Auth", auth);
            }
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| Error::Deploy(format!("Docker API request failed: {error}")))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| Error::Deploy(format!("Docker API response failed: {error}")))?;
        if !status.is_success() {
            let detail = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|value| {
                    value
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(Error::Deploy(format!(
                "Docker API rejected request: {detail}"
            )));
        }
        if path == "/images/create" || bytes.is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_slice(&bytes)
                .map_err(|error| Error::Deploy(format!("invalid Docker API response: {error}")))
        }
    }
}

/// Docker and runsc deployment adapter. The API client is injectable for unit tests.
pub struct DockerDeployer {
    api: Arc<dyn DockerEngine>,
    health_timeout: Duration,
    active: tokio::sync::Mutex<BTreeMap<ProjectId, String>>,
}

impl DockerDeployer {
    pub fn new(api: Arc<dyn DockerEngine>, health_timeout: Duration) -> Self {
        Self {
            api,
            health_timeout,
            active: tokio::sync::Mutex::new(BTreeMap::new()),
        }
    }

    async fn ensure_runtime(&self) -> Result<()> {
        let info = self
            .api
            .request(Method::GET, "/info", &[], None, None)
            .await?;
        if info.pointer("/Runtimes/runsc").is_none_or(Value::is_null) {
            return Err(Error::Deploy(
                "Docker runsc runtime is not configured".into(),
            ));
        }
        Ok(())
    }

    async fn ensure_network(&self, project_id: ProjectId) -> Result<String> {
        let name = network_name(project_id);
        let labels = json!({MANAGED_LABEL: "true", PROJECT_LABEL: project_id.to_string()});
        self.api
            .request(
                Method::POST,
                "/networks/create",
                &[],
                Some(json!({
                    "Name": name,
                    "CheckDuplicate": true,
                    "Driver": "bridge",
                    "Internal": true,
                    "Attachable": false,
                    "Labels": labels,
                })),
                None,
            )
            .await
            .or_else(|error| {
                if error.to_string().contains("already exists") {
                    Ok(Value::Null)
                } else {
                    Err(error)
                }
            })?;
        Ok(name)
    }

    async fn remove_container(&self, id: &str) -> Result<()> {
        let path = format!("/containers/{}/stop", encode_path(id));
        let _ = self
            .api
            .request(Method::POST, &path, &[("t", "2".into())], None, None)
            .await;
        let path = format!("/containers/{}", encode_path(id));
        self.api
            .request(
                Method::DELETE,
                &path,
                &[("force", "true".into()), ("v", "false".into())],
                None,
                None,
            )
            .await?;
        Ok(())
    }

    async fn wait_healthy(
        &self,
        container_id: &str,
        host_port: u16,
        artifact: &Artifact,
    ) -> Result<()> {
        let deadline = Instant::now() + self.health_timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let healthy = match artifact.image.app_spec.health_check.kind {
                workbench_core::HealthCheckKind::Http => {
                    let path = artifact
                        .image
                        .app_spec
                        .health_check
                        .path
                        .as_deref()
                        .unwrap_or("/");
                    timeout(
                        remaining,
                        reqwest::get(format!("http://127.0.0.1:{host_port}{path}")),
                    )
                    .await
                    .is_ok_and(|response| {
                        response.is_ok_and(|response| response.status().is_success())
                    })
                }
                workbench_core::HealthCheckKind::Tcp => timeout(
                    remaining,
                    tokio::net::TcpStream::connect(("127.0.0.1", host_port)),
                )
                .await
                .is_ok_and(|result| result.is_ok()),
            };
            if healthy {
                return Ok(());
            }
            if Instant::now() >= deadline {
                self.remove_container(container_id).await.map_err(|error| {
                    Error::Deploy(format!(
                        "candidate health check timed out and cleanup failed: {error}"
                    ))
                })?;
                return Err(Error::Deploy("candidate health check timed out".into()));
            }
            sleep(HEALTH_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())))
                .await;
        }
    }

    async fn list_managed_containers(&self) -> Result<Vec<Value>> {
        let filters = serde_json::to_string(&json!({"label": [format!("{MANAGED_LABEL}=true")]}))
            .map_err(|error| Error::Deploy(error.to_string()))?;
        let value = self
            .api
            .request(
                Method::GET,
                "/containers/json",
                &[("all", "true".into()), ("filters", filters)],
                None,
                None,
            )
            .await?;
        value
            .as_array()
            .cloned()
            .ok_or_else(|| Error::Deploy("Docker returned an invalid container list".into()))
    }
}

#[async_trait]
impl Deployer for DockerDeployer {
    fn name(&self) -> &'static str {
        RUNTIME_NAME
    }

    async fn stage(
        &self,
        artifact: &Artifact,
        project: &Project,
        attempt: workbench_core::AttemptId,
    ) -> Result<Deployment> {
        self.ensure_runtime().await?;
        let network = self.ensure_network(project.id).await?;
        let image = format!(
            "{}@{}",
            artifact.image.repository,
            artifact.image.digest.as_str()
        );
        self.api
            .request(
                Method::POST,
                "/images/create",
                &[("fromImage", image.clone())],
                None,
                None,
            )
            .await?;
        let container_name = format!("workbench-{}-{attempt}", project.id);
        let labels = json!({
            MANAGED_LABEL: "true",
            PROJECT_LABEL: project.id.to_string(),
            ATTEMPT_LABEL: attempt.to_string(),
            DIGEST_LABEL: artifact.image.digest.as_str(),
        });
        let container_config = json!({
            "Image": image,
            "User": "65532:65532",
            "Env": [],
            "ExposedPorts": {format!("{}/tcp", artifact.image.app_spec.port): {}},
            "Labels": labels,
            "HostConfig": {
                "Runtime": "runsc",
                "ReadonlyRootfs": true,
                "Privileged": false,
                "CapDrop": ["ALL"],
                "SecurityOpt": ["no-new-privileges:true"],
                "Binds": [],
                "Tmpfs": {"/tmp": format!("rw,noexec,nosuid,size={}m", artifact.image.app_spec.resources.limits.storage_mib)},
                "Memory": artifact.image.app_spec.resources.limits.memory_mib as u64 * 1024 * 1024,
                "NanoCpus": artifact.image.app_spec.resources.limits.cpu_millis as i64 * 1_000_000,
                "PidsLimit": artifact.image.app_spec.resources.limits.processes,
                "StorageOpt": {"size": format!("{}m", artifact.image.app_spec.resources.limits.storage_mib)},
                "NetworkMode": network,
                "PortBindings": {format!("{}/tcp", artifact.image.app_spec.port): [{"HostIp": "127.0.0.1", "HostPort": "0"}]},
            },
            "NetworkingConfig": {"EndpointsConfig": {network.clone(): {"Aliases": [container_name]}}},
        });
        let created = self
            .api
            .request(
                Method::POST,
                "/containers/create",
                &[("name", container_name)],
                Some(container_config),
                None,
            )
            .await?;
        let container_id = created
            .get("Id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Deploy("Docker did not return a container id".into()))?
            .to_owned();
        let path = format!("/containers/{}/start", encode_path(&container_id));
        if let Err(error) = self.api.request(Method::POST, &path, &[], None, None).await {
            let _ = self.remove_container(&container_id).await;
            return Err(error);
        }
        let path = format!("/containers/{}", encode_path(&container_id));
        let inspect = match self.api.request(Method::GET, &path, &[], None, None).await {
            Ok(inspect) => inspect,
            Err(error) => {
                let _ = self.remove_container(&container_id).await;
                return Err(error);
            }
        };
        let binding = format!("{}/tcp", artifact.image.app_spec.port);
        let binding_pointer = binding.replace('/', "~1");
        let host_port = inspect
            .pointer(&format!(
                "/NetworkSettings/Ports/{binding_pointer}/0/HostPort"
            ))
            .and_then(Value::as_str)
            .and_then(|port| port.parse::<u16>().ok())
            .ok_or_else(|| Error::Deploy("Docker did not publish the health-check port".into()));
        let host_port = match host_port {
            Ok(host_port) => host_port,
            Err(error) => {
                let _ = self.remove_container(&container_id).await;
                return Err(error);
            }
        };
        self.wait_healthy(&container_id, host_port, artifact)
            .await?;
        Ok(Deployment {
            url: project.url.clone(),
            target: container_id.clone(),
            adapter: self.name().into(),
            candidate: Some(DeploymentCandidate {
                project_id: project.id,
                attempt_id: attempt,
                container_id,
                network,
                image_digest: artifact.image.digest.clone(),
                health_check: artifact.image.app_spec.health_check.clone(),
                resources: (&artifact.image.app_spec.resources.limits).into(),
            }),
        })
    }

    async fn activate(
        &self,
        project: &Project,
        attempt: workbench_core::AttemptId,
        deployment: &Deployment,
    ) -> Result<()> {
        let candidate = deployment.candidate.as_ref().ok_or_else(|| {
            Error::Deploy("Docker deployment is missing candidate identity".into())
        })?;
        if candidate.project_id != project.id || candidate.attempt_id != attempt {
            return Err(Error::Deploy(
                "Docker candidate labels do not match deployment".into(),
            ));
        }
        self.active
            .lock()
            .await
            .insert(project.id, candidate.container_id.clone());
        Ok(())
    }

    async fn deactivate(&self, project: &Project) -> Result<()> {
        self.active.lock().await.remove(&project.id);
        Ok(())
    }

    async fn rollback(&self, project: &Project, rollback: &DeploymentRollback) -> Result<()> {
        let id = rollback
            .failed_candidate
            .candidate
            .as_ref()
            .map(|candidate| candidate.container_id.as_str())
            .unwrap_or(&rollback.failed_candidate.target);
        let remove_result = self.remove_container(id).await;
        match rollback.previous.as_ref() {
            Some(previous) => {
                self.active
                    .lock()
                    .await
                    .insert(project.id, previous.deployment.target.clone());
            }
            None => {
                self.active.lock().await.remove(&project.id);
            }
        }
        remove_result
    }

    async fn reconcile(&self, desired: &[DesiredDeployment]) -> Result<()> {
        let mut keep = BTreeSet::new();
        for desired in desired {
            if let Some(candidate) = &desired.deployment.candidate {
                keep.insert(candidate.container_id.clone());
            }
        }
        let active = desired
            .iter()
            .filter(|deployment| deployment.active)
            .filter_map(|deployment| {
                deployment
                    .deployment
                    .candidate
                    .as_ref()
                    .map(|candidate| (deployment.project_id, candidate.container_id.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        *self.active.lock().await = active;
        for container in self.list_managed_containers().await? {
            let id = container
                .get("Id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Deploy("Docker container list omitted id".into()))?;
            if !keep.contains(id) {
                self.remove_container(id).await?;
            }
        }
        Ok(())
    }
}

fn network_name(project_id: ProjectId) -> String {
    format!("workbench-project-{}", project_id.simple())
}

fn encode_path(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}
