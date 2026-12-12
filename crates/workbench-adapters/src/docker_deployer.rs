use async_trait::async_trait;
use reqwest::{Client, Method, Url};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    sync::Arc,
    time::Duration,
};
use tokio::time::{sleep, timeout, Instant};
use workbench_core::{
    Artifact, Deployer, Deployment, DeploymentCandidate, DeploymentRollback, DesiredDeployment,
    Error, Project, ProjectId, Result, DEPLOYMENT_RETENTION_PER_PROJECT,
};

const MANAGED_LABEL: &str = "com.workbench.managed";
const PROJECT_LABEL: &str = "com.workbench.project";
const ATTEMPT_LABEL: &str = "com.workbench.attempt";
const DIGEST_LABEL: &str = "com.workbench.digest";
const INSTANCE_LABEL: &str = "workbench.instance";
const RUNTIME_NAME: &str = "docker-runsc";
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(200);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_CPU_MILLIS: u32 = 100;
const PROBE_MEMORY_MIB: u32 = 64;
const PROBE_PROCESSES: i64 = 32;
const PROBE_STORAGE_MIB: u32 = 64;

/// Injectable Docker Engine API boundary. Tests can assert requests without a daemon.
#[async_trait]
pub trait DockerEngine: Send + Sync {
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        registry_auth: DockerRegistryAuth<'_>,
    ) -> Result<Value>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockerRegistryAuth<'a> {
    #[default]
    Configured,
    None,
    Explicit(&'a str),
}

/// HTTP client for a Docker Engine API endpoint. Registry credentials are supplied only for pulls.
pub struct DockerHttpClient {
    endpoint: Url,
    client: Client,
    registry_auth: Option<String>,
}

impl DockerHttpClient {
    pub fn new(endpoint: &str, registry_auth: Option<String>) -> Result<Arc<Self>> {
        crate::crypto::install_provider();
        let endpoint = Url::parse(endpoint)
            .map_err(|error| Error::InvalidRequest(format!("Docker API endpoint: {error}")))?;
        if !matches!(endpoint.scheme(), "http" | "https") || endpoint.host_str().is_none() {
            return Err(Error::InvalidRequest(
                "Docker API endpoint must be an HTTP(S) URL".into(),
            ));
        }
        if endpoint.scheme() == "http" && !endpoint.host_str().is_some_and(is_loopback_host) {
            return Err(Error::InvalidRequest(
                "plain HTTP Docker API endpoints must use a loopback host".into(),
            ));
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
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
        registry_auth: DockerRegistryAuth<'_>,
    ) -> Result<Value> {
        let mut url = self.endpoint.clone();
        let base_path = url.path().trim_end_matches('/');
        url.set_path(&format!("{base_path}/v1.45{path}"));
        url.query_pairs_mut()
            .extend_pairs(query.iter().map(|(key, value)| (*key, value)));
        let mut request = self.client.request(method, url);
        let request_timeout = if path == "/images/create" || path.ends_with("/wait") {
            None
        } else {
            Some(Duration::from_secs(30))
        };
        if let Some(request_timeout) = request_timeout {
            request = request.timeout(request_timeout);
        }
        if path == "/images/create" {
            let auth = match registry_auth {
                DockerRegistryAuth::Configured => self.registry_auth.as_deref(),
                DockerRegistryAuth::None => None,
                DockerRegistryAuth::Explicit(auth) => Some(auth),
            };
            if let Some(auth) = auth {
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
        if path == "/images/create" {
            for line in bytes.split(|byte| *byte == b'\n') {
                if line.is_empty() {
                    continue;
                }
                let event: Value = serde_json::from_slice(line).map_err(|error| {
                    Error::Deploy(format!("invalid Docker image pull response: {error}"))
                })?;
                if let Some(message) = event.get("error").and_then(Value::as_str).or_else(|| {
                    event
                        .pointer("/errorDetail/message")
                        .and_then(Value::as_str)
                }) {
                    return Err(Error::Deploy(format!(
                        "Docker image pull failed: {message}"
                    )));
                }
            }
            Ok(Value::Null)
        } else if bytes.is_empty() {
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
    probe_image: String,
    instance_id: String,
    active: tokio::sync::Mutex<BTreeMap<ProjectId, String>>,
}

struct StageCleanupGuard {
    api: Arc<dyn DockerEngine>,
    container_id: Option<String>,
    probe_container_ids: BTreeSet<String>,
    network_name: Option<String>,
}

impl StageCleanupGuard {
    fn new(api: Arc<dyn DockerEngine>, network_name: String, remove_network: bool) -> Self {
        Self {
            api,
            container_id: None,
            probe_container_ids: BTreeSet::new(),
            network_name: remove_network.then_some(network_name),
        }
    }

    fn container(&mut self, id: String) {
        self.container_id = Some(id);
    }

    fn probe_container(&mut self, id: String) {
        self.probe_container_ids.insert(id);
    }

    fn probe_removed(&mut self, id: &str) {
        self.probe_container_ids.remove(id);
    }

    fn disarm(&mut self) {
        self.container_id = None;
        self.probe_container_ids.clear();
        self.network_name = None;
    }
}

impl Drop for StageCleanupGuard {
    fn drop(&mut self) {
        let containers = self
            .container_id
            .take()
            .into_iter()
            .chain(std::mem::take(&mut self.probe_container_ids))
            .collect::<Vec<_>>();
        let network_name = self.network_name.take();
        if containers.is_empty() && network_name.is_none() {
            return;
        }
        let api = self.api.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                for id in containers {
                    let stop_path = format!("/containers/{}/stop", encode_path(&id));
                    let _ = api
                        .request(
                            Method::POST,
                            &stop_path,
                            &[("t", "2".into())],
                            None,
                            DockerRegistryAuth::Configured,
                        )
                        .await;
                    let path = format!("/containers/{}", encode_path(&id));
                    if let Err(error) = api
                        .request(
                            Method::DELETE,
                            &path,
                            &[("force", "true".into()), ("v", "true".into())],
                            None,
                            DockerRegistryAuth::Configured,
                        )
                        .await
                    {
                        tracing::warn!(container = %id, error = %error, "failed to clean up staged Docker container");
                    }
                }
                if let Some(name) = network_name {
                    let path = format!("/networks/{}", encode_path(&name));
                    if let Err(error) = api
                        .request(
                            Method::DELETE,
                            &path,
                            &[],
                            None,
                            DockerRegistryAuth::Configured,
                        )
                        .await
                    {
                        tracing::warn!(network = %name, error = %error, "failed to clean up staged Docker network");
                    }
                }
            });
        }
    }
}

impl DockerDeployer {
    pub fn new(
        api: Arc<dyn DockerEngine>,
        health_timeout: Duration,
        probe_image: impl Into<String>,
        instance_id: impl Into<String>,
    ) -> Result<Self> {
        let probe_image = probe_image.into();
        let instance_id = instance_id.into();
        if !valid_digest_reference(&probe_image) {
            return Err(Error::InvalidRequest(
                "health probe image must be pinned by sha256 digest".into(),
            ));
        }
        if !valid_instance_id(&instance_id) {
            return Err(Error::InvalidRequest(
                "Docker instance id must use 1 to 128 ASCII letters, numbers, dots, underscores, or hyphens".into(),
            ));
        }
        Ok(Self {
            api,
            health_timeout,
            probe_image,
            instance_id,
            active: tokio::sync::Mutex::new(BTreeMap::new()),
        })
    }

    async fn ensure_runtime(&self) -> Result<()> {
        let info = self
            .api
            .request(
                Method::GET,
                "/info",
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        if info.pointer("/Runtimes/runsc").is_none_or(Value::is_null) {
            return Err(Error::Deploy(
                "Docker runsc runtime is not configured".into(),
            ));
        }
        Ok(())
    }

    async fn ensure_network(&self, project_id: ProjectId) -> Result<(String, bool)> {
        let name = network_name(&self.instance_id, project_id);
        let labels = json!({
            MANAGED_LABEL: "true",
            PROJECT_LABEL: project_id.to_string(),
            INSTANCE_LABEL: self.instance_id,
        });
        let created = match self
            .api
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
                DockerRegistryAuth::Configured,
            )
            .await
        {
            Ok(_) => true,
            Err(error) if error.to_string().contains("already exists") => false,
            Err(error) => return Err(error),
        };
        let inspect_path = format!("/networks/{}", encode_path(&name));
        let network = match self
            .api
            .request(
                Method::GET,
                &inspect_path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await
        {
            Ok(network) => network,
            Err(error) => {
                if created {
                    let _ = self
                        .api
                        .request(
                            Method::DELETE,
                            &inspect_path,
                            &[],
                            None,
                            DockerRegistryAuth::Configured,
                        )
                        .await;
                }
                return Err(error);
            }
        };
        if network.get("Internal") != Some(&Value::Bool(true)) {
            if created {
                let _ = self
                    .api
                    .request(
                        Method::DELETE,
                        &inspect_path,
                        &[],
                        None,
                        DockerRegistryAuth::Configured,
                    )
                    .await;
            }
            return Err(Error::Deploy(format!(
                "Docker network {name} must be internal"
            )));
        }
        Ok((name, created))
    }

    async fn remove_container(&self, id: &str) -> Result<()> {
        self.stop_container(id).await.ok();
        let path = format!("/containers/{}", encode_path(id));
        self.api
            .request(
                Method::DELETE,
                &path,
                &[("force", "true".into()), ("v", "true".into())],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        Ok(())
    }

    async fn container_running(&self, id: &str) -> Result<bool> {
        let path = format!("/containers/{}/json", encode_path(id));
        let inspect = self
            .api
            .request(
                Method::GET,
                &path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        Ok(inspect.pointer("/State/Running") == Some(&Value::Bool(true)))
    }

    async fn stop_container(&self, id: &str) -> Result<()> {
        if !self.container_running(id).await? {
            return Ok(());
        }
        let path = format!("/containers/{}/stop", encode_path(id));
        self.api
            .request(
                Method::POST,
                &path,
                &[("t", "2".into())],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        Ok(())
    }

    async fn start_container(&self, id: &str) -> Result<()> {
        if self.container_running(id).await? {
            return Ok(());
        }
        let path = format!("/containers/{}/start", encode_path(id));
        self.api
            .request(
                Method::POST,
                &path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        Ok(())
    }

    async fn retain_stopped_containers(
        &self,
        project_id: ProjectId,
        containers: &[Value],
    ) -> Result<()> {
        let project_id = project_id.to_string();
        let mut stopped = containers
            .iter()
            .filter(|container| {
                container
                    .pointer(&format!("/Labels/{PROJECT_LABEL}"))
                    .and_then(Value::as_str)
                    == Some(project_id.as_str())
                    && container.pointer("/State").and_then(Value::as_str) != Some("running")
            })
            .collect::<Vec<_>>();
        stopped.sort_by_key(|container| {
            std::cmp::Reverse(
                container
                    .get("Created")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            )
        });
        for container in stopped.into_iter().skip(DEPLOYMENT_RETENTION_PER_PROJECT) {
            let Some(id) = container.get("Id").and_then(Value::as_str) else {
                tracing::warn!(project = %project_id, "Docker container list omitted id during retention");
                continue;
            };
            if let Err(error) = self.remove_container(id).await {
                tracing::warn!(project = %project_id, container = %id, error = %error, "failed to remove expired stopped deployment");
            }
        }
        Ok(())
    }

    async fn pull_image(&self, image: &str, use_registry_auth: bool) -> Result<()> {
        self.api
            .request(
                Method::POST,
                "/images/create",
                &[("fromImage", image.to_owned())],
                None,
                if use_registry_auth {
                    DockerRegistryAuth::Configured
                } else {
                    DockerRegistryAuth::None
                },
            )
            .await?;
        Ok(())
    }

    async fn reject_image_volumes(&self, image: &str) -> Result<()> {
        let path = format!("/images/{}/json", encode_path(image));
        let inspect = self
            .api
            .request(
                Method::GET,
                &path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        if inspect
            .pointer("/Config/Volumes")
            .and_then(Value::as_object)
            .is_some_and(|volumes| !volumes.is_empty())
        {
            return Err(Error::Deploy(
                "Docker image declares VOLUME paths; generated app images must not declare volumes"
                    .into(),
            ));
        }
        Ok(())
    }

    async fn wait_healthy(
        &self,
        network: &str,
        container_name: &str,
        artifact: &Artifact,
        project_id: ProjectId,
        attempt: workbench_core::AttemptId,
        cleanup_guard: &mut StageCleanupGuard,
    ) -> Result<()> {
        let deadline = Instant::now() + self.health_timeout;
        let remaining = deadline.saturating_duration_since(Instant::now());
        timeout(remaining, self.pull_image(&self.probe_image, false))
            .await
            .map_err(|_| Error::Deploy("candidate health check timed out".into()))??;
        let probe_name = format!("workbench-probe-{}-{attempt}", project_id.simple());
        let labels = json!({
            MANAGED_LABEL: "true",
            PROJECT_LABEL: project_id.to_string(),
            ATTEMPT_LABEL: attempt.to_string(),
            INSTANCE_LABEL: self.instance_id,
        });
        let port = artifact.image.app_spec.port;
        let timeout_seconds = PROBE_TIMEOUT
            .as_secs()
            .min(self.health_timeout.as_secs())
            .max(1);
        let cmd = match artifact.image.app_spec.health_check.kind {
            workbench_core::HealthCheckKind::Http => {
                let path = artifact
                    .image
                    .app_spec
                    .health_check
                    .path
                    .as_deref()
                    .unwrap_or("/");
                vec![
                    "wget".to_owned(),
                    "-q".to_owned(),
                    "--no-proxy".to_owned(),
                    "--max-redirect=0".to_owned(),
                    "-T".to_owned(),
                    timeout_seconds.to_string(),
                    "-O".to_owned(),
                    "/dev/null".to_owned(),
                    format!("http://{container_name}:{port}{path}"),
                ]
            }
            workbench_core::HealthCheckKind::Tcp => vec![
                "nc".to_owned(),
                "-z".to_owned(),
                "-w".to_owned(),
                timeout_seconds.to_string(),
                container_name.to_owned(),
                port.to_string(),
            ],
        };
        let probe_config = json!({
            "Image": self.probe_image,
            "User": "65532:65532",
            "Cmd": cmd,
            "Env": ["HTTP_PROXY=", "HTTPS_PROXY=", "ALL_PROXY=", "http_proxy=", "https_proxy=", "all_proxy="],
            "Labels": labels,
            "HostConfig": {
                "Runtime": "runsc",
                "ReadonlyRootfs": true,
                "Privileged": false,
                "CapDrop": ["ALL"],
                "SecurityOpt": ["no-new-privileges:true"],
                "Tmpfs": {"/tmp": "rw,noexec,nosuid,size=16m"},
                "Memory": PROBE_MEMORY_MIB as u64 * 1024 * 1024,
                "NanoCpus": PROBE_CPU_MILLIS as i64 * 1_000_000,
                "PidsLimit": PROBE_PROCESSES,
                "StorageOpt": {"size": format!("{PROBE_STORAGE_MIB}m")},
                "NetworkMode": network,
            },
            "NetworkingConfig": {"EndpointsConfig": {network: {"Aliases": [probe_name]}}},
        });
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Deploy("candidate health check timed out".into()));
            }
            let created = self
                .api
                .request(
                    Method::POST,
                    "/containers/create",
                    &[("name", probe_name.clone())],
                    Some(probe_config.clone()),
                    DockerRegistryAuth::Configured,
                )
                .await?;
            let probe_id = created
                .get("Id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Deploy("Docker did not return a probe container id".into()))?
                .to_owned();
            cleanup_guard.probe_container(probe_id.clone());
            let probe_result = async {
                let start_path = format!("/containers/{}/start", encode_path(&probe_id));
                self.api
                    .request(
                        Method::POST,
                        &start_path,
                        &[],
                        None,
                        DockerRegistryAuth::Configured,
                    )
                    .await?;
                let wait_path = format!("/containers/{}/wait", encode_path(&probe_id));
                let remaining = deadline.saturating_duration_since(Instant::now());
                let wait = timeout(
                    remaining,
                    self.api.request(
                        Method::POST,
                        &wait_path,
                        &[("condition", "not-running".into())],
                        None,
                        DockerRegistryAuth::Configured,
                    ),
                )
                .await
                .map_err(|_| Error::Deploy("candidate health check timed out".into()))??;
                Ok::<bool, Error>(wait.get("StatusCode").and_then(Value::as_i64) == Some(0))
            }
            .await;
            match self.remove_container(&probe_id).await {
                Ok(()) => cleanup_guard.probe_removed(&probe_id),
                Err(error) => {
                    tracing::warn!(container = %probe_id, error = %error, "failed to remove health probe container")
                }
            }
            match probe_result {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(error) => return Err(error),
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Deploy("candidate health check timed out".into()));
            }
            sleep(HEALTH_POLL_INTERVAL.min(remaining)).await;
        }
    }

    async fn list_managed_containers(&self) -> Result<Vec<Value>> {
        let filters = serde_json::to_string(&json!({"label": [
            format!("{MANAGED_LABEL}=true"),
            format!("{INSTANCE_LABEL}={}", self.instance_id),
        ]}))
        .map_err(|error| Error::Deploy(error.to_string()))?;
        let value = self
            .api
            .request(
                Method::GET,
                "/containers/json",
                &[("all", "true".into()), ("filters", filters)],
                None,
                DockerRegistryAuth::Configured,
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
        validate_repository(&artifact.image.repository)?;
        let (network, network_created) = self.ensure_network(project.id).await?;
        let mut cleanup_guard =
            StageCleanupGuard::new(self.api.clone(), network.clone(), network_created);
        let image = format!(
            "{}@{}",
            artifact.image.repository,
            artifact.image.digest.as_str()
        );
        self.pull_image(&image, true).await?;
        self.reject_image_volumes(&image).await?;
        let container_name = format!("workbench-{}-{}-{attempt}", self.instance_id, project.id);
        let labels = json!({
            MANAGED_LABEL: "true",
            PROJECT_LABEL: project.id.to_string(),
            ATTEMPT_LABEL: attempt.to_string(),
            DIGEST_LABEL: artifact.image.digest.as_str(),
            INSTANCE_LABEL: self.instance_id,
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
                "Tmpfs": {"/tmp": format!("rw,noexec,nosuid,size={}m", artifact.image.app_spec.resources.limits.storage_mib)},
                "Memory": artifact.image.app_spec.resources.limits.memory_mib as u64 * 1024 * 1024,
                "NanoCpus": artifact.image.app_spec.resources.limits.cpu_millis as i64 * 1_000_000,
                "PidsLimit": artifact.image.app_spec.resources.limits.processes,
                "StorageOpt": {"size": format!("{}m", artifact.image.app_spec.resources.limits.storage_mib)},
                "NetworkMode": network,
            },
            "NetworkingConfig": {"EndpointsConfig": {network.clone(): {"Aliases": [container_name]}}},
        });
        let created = self
            .api
            .request(
                Method::POST,
                "/containers/create",
                &[("name", container_name.clone())],
                Some(container_config),
                DockerRegistryAuth::Configured,
            )
            .await?;
        let container_id = created
            .get("Id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Deploy("Docker did not return a container id".into()))?
            .to_owned();
        cleanup_guard.container(container_id.clone());
        let path = format!("/containers/{}/start", encode_path(&container_id));
        self.api
            .request(
                Method::POST,
                &path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await?;
        let path = format!("/containers/{}", encode_path(&container_id));
        let inspect = match self
            .api
            .request(
                Method::GET,
                &path,
                &[],
                None,
                DockerRegistryAuth::Configured,
            )
            .await
        {
            Ok(inspect) => inspect,
            Err(error) => return Err(error),
        };
        if inspect.pointer("/State/Running") != Some(&Value::Bool(true)) {
            return Err(Error::Deploy(
                "Docker candidate exited before health checking".into(),
            ));
        }
        self.wait_healthy(
            &network,
            &container_name,
            artifact,
            project.id,
            attempt,
            &mut cleanup_guard,
        )
        .await?;
        cleanup_guard.disarm();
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
                activated_at: None,
            }),
        })
    }

    async fn activate(
        &self,
        project: &Project,
        attempt: workbench_core::AttemptId,
        deployment: &Deployment,
    ) -> Result<()> {
        self.ensure_running(project, attempt, deployment).await?;
        let candidate = deployment.candidate.as_ref().ok_or_else(|| {
            Error::Deploy("Docker deployment is missing candidate identity".into())
        })?;
        let previous = self.active.lock().await.get(&project.id).cloned();
        if let Some(previous) = previous.filter(|previous| previous != &candidate.container_id) {
            self.stop_container(&previous).await?;
        }
        self.active
            .lock()
            .await
            .insert(project.id, candidate.container_id.clone());
        let containers = self.list_managed_containers().await?;
        self.retain_stopped_containers(project.id, &containers)
            .await?;
        Ok(())
    }

    async fn ensure_running(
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
        if !self.container_running(&candidate.container_id).await? {
            self.start_container(&candidate.container_id).await?;
        }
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
        let restore_result = match rollback.previous.as_ref() {
            Some(previous) => {
                let previous_id = previous
                    .deployment
                    .candidate
                    .as_ref()
                    .map(|candidate| candidate.container_id.as_str())
                    .unwrap_or(&previous.deployment.target);
                self.start_container(previous_id).await?;
                self.active
                    .lock()
                    .await
                    .insert(project.id, previous_id.to_owned());
                Ok(())
            }
            None => {
                self.active.lock().await.remove(&project.id);
                Ok(())
            }
        };
        remove_result.and(restore_result)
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
        let active_ids = active.values().cloned().collect::<BTreeSet<_>>();
        *self.active.lock().await = active;
        let containers = self.list_managed_containers().await?;
        for container in &containers {
            let id = container
                .get("Id")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Deploy("Docker container list omitted id".into()))?;
            if !keep.contains(id) {
                if let Err(error) = self.remove_container(id).await {
                    tracing::warn!(container = %id, error = %error, "failed to remove stale deployment during reconciliation");
                }
            } else if !active_ids.contains(id) {
                let pending_gate_candidate = desired.iter().any(|deployment| {
                    deployment
                        .deployment
                        .candidate
                        .as_ref()
                        .is_some_and(|candidate| {
                            candidate.container_id == id && candidate.activated_at.is_none()
                        })
                });
                if !pending_gate_candidate {
                    if let Err(error) = self.stop_container(id).await {
                        tracing::warn!(container = %id, error = %error, "failed to stop inactive deployment during reconciliation");
                    }
                }
            }
        }
        let projects = desired
            .iter()
            .map(|deployment| deployment.project_id)
            .collect::<BTreeSet<_>>();
        for project_id in projects {
            self.retain_stopped_containers(project_id, &containers)
                .await?;
        }
        Ok(())
    }
}

fn network_name(instance_id: &str, project_id: ProjectId) -> String {
    format!("workbench-{instance_id}-project-{}", project_id.simple())
}

fn is_loopback_host(host: &str) -> bool {
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn valid_instance_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_digest_reference(image: &str) -> bool {
    image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && !name.contains('@')
            && digest.len() == 64
            && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn validate_repository(repository: &str) -> Result<()> {
    let last = repository.rsplit('/').next().unwrap_or_default();
    if repository.is_empty() || repository.contains('@') || last.contains(':') {
        return Err(Error::InvalidRequest(
            "OCI repository must not contain a tag or digest".into(),
        ));
    }
    Ok(())
}

fn encode_path(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

#[cfg(test)]
#[path = "docker_deployer_tests.rs"]
mod lifecycle_tests;
