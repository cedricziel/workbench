use async_trait::async_trait;
use reqwest::{Client, Method, Url};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Cursor, net::IpAddr, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tracing::warn;
use uuid::Uuid;
use workbench_core::ports::{
    Sandbox, SandboxCommand, SandboxError, SandboxExecutionResult, SandboxFile, SandboxLimits,
    SandboxOutput, SandboxRequest, SandboxResult, SandboxRuntimeConfig, SandboxRuntimeMode,
    SandboxSession,
};
use workbench_core::{
    DOCKER_API_URL_ENV, SANDBOX_ALLOWED_DESTINATIONS_ENV, SANDBOX_IMAGE_ENV, SANDBOX_MODE_ENV,
    SANDBOX_NETWORK_ENV, SANDBOX_RUNTIME_ENV,
};

const API_VERSION: &str = "v1.45";
const ENTRYPOINT: &str = "/usr/local/bin/opencode";
const WORKSPACE: &str = "/workspace";
const CONTAINER_USER: &str = "1000:1000";
const API_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const API_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const CONTAINER_DEADLINE_MARGIN: Duration = Duration::from_secs(15);

/// Docker API and egress settings for disposable coding-agent containers.
#[derive(Clone, Debug)]
pub struct DockerSandboxConfig {
    endpoint: Url,
    runtime: SandboxRuntimeConfig,
    image: String,
    network_name: String,
    instance_id: String,
    allowed_destinations: Vec<String>,
}

impl DockerSandboxConfig {
    /// Validates Docker settings. `allowed_destinations` must list the gateway
    /// and Forge hosts permitted by the Docker host's egress policy.
    pub fn new<I, S>(
        endpoint: &str,
        runtime_name: &str,
        runtime_mode: SandboxRuntimeMode,
        image: &str,
        network_name: &str,
        allowed_destinations: I,
    ) -> SandboxResult<Self>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let endpoint = Url::parse(endpoint).map_err(|error| {
            SandboxError::InvalidConfiguration(format!("Docker API endpoint: {error}"))
        })?;
        if !matches!(endpoint.scheme(), "http" | "https") || endpoint.host_str().is_none() {
            return Err(SandboxError::InvalidConfiguration(
                "Docker API endpoint must be an HTTP URL".into(),
            ));
        }
        let runtime = SandboxRuntimeConfig::new(runtime_name, runtime_mode)?;
        if !valid_image_digest(image) {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox image must be pinned by digest".into(),
            ));
        }
        let network_name = network_name.trim().to_owned();
        if network_name.is_empty()
            || ["host", "bridge", "none", "default"].contains(&network_name.as_str())
            || network_name.contains(':')
        {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox network must name a dedicated user-defined network".into(),
            ));
        }
        if runtime.mode() == SandboxRuntimeMode::Production
            && endpoint.scheme() == "http"
            && !endpoint.host_str().is_some_and(is_loopback_host)
        {
            return Err(SandboxError::InvalidConfiguration(
                "production Docker API endpoints must use HTTPS unless loopback".into(),
            ));
        }
        let allowed_destinations = allowed_destinations
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        if allowed_destinations.len() < 2
            || allowed_destinations
                .iter()
                .any(|host| host.trim().is_empty())
        {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox allowed destinations must include the gateway and Forge hosts".into(),
            ));
        }
        if runtime.runtime_name() == "runc" {
            warn!(target: "workbench::sandbox", "gVisor isolation is disabled: using runc in explicit development or test mode");
        }
        Ok(Self {
            endpoint,
            runtime,
            image: image.into(),
            network_name,
            instance_id: Uuid::new_v4().to_string(),
            allowed_destinations,
        })
    }

    /// Sets the factory instance id used to scope container labels and cleanup.
    pub fn with_instance_id(mut self, instance_id: impl Into<String>) -> SandboxResult<Self> {
        let instance_id = instance_id.into();
        if instance_id.is_empty()
            || instance_id.len() > 128
            || !instance_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox instance id must use 1 to 128 ASCII letters, numbers, dots, underscores, or hyphens".into(),
            ));
        }
        self.instance_id = instance_id;
        Ok(self)
    }

    /// Reads the Docker endpoint, runtime, image, network, and host allowlist
    /// from the `WORKBENCH_*` sandbox environment variables.
    pub fn from_env() -> SandboxResult<Self> {
        let value = |name: &str| {
            std::env::var(name)
                .map_err(|_| SandboxError::InvalidConfiguration(format!("{name} is required")))
        };
        let mode = match std::env::var(SANDBOX_MODE_ENV).as_deref() {
            Ok("production") | Err(_) => SandboxRuntimeMode::Production,
            Ok("development") | Ok("test") => SandboxRuntimeMode::Development,
            Ok(_) => {
                return Err(SandboxError::InvalidConfiguration(format!(
                    "{SANDBOX_MODE_ENV} must be production, development, or test"
                )))
            }
        };
        let destinations = value(SANDBOX_ALLOWED_DESTINATIONS_ENV)?;
        let config = Self::new(
            &value(DOCKER_API_URL_ENV)?,
            &value(SANDBOX_RUNTIME_ENV)?,
            mode,
            &value(SANDBOX_IMAGE_ENV)?,
            &value(SANDBOX_NETWORK_ENV)?,
            destinations.split(',').map(str::trim).map(str::to_owned),
        )?;
        match std::env::var("WORKBENCH_INSTANCE_ID") {
            Ok(instance_id) => config.with_instance_id(instance_id),
            Err(_) => Ok(config),
        }
    }

    pub fn allowed_destinations(&self) -> &[String] {
        &self.allowed_destinations
    }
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

fn valid_image_digest(image: &str) -> bool {
    image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && !name.contains('@')
            && digest.len() == 64
            && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[derive(Clone)]
pub struct DockerSandbox {
    api: Arc<dyn DockerApi>,
    config: DockerSandboxConfig,
    sessions: Arc<Mutex<BTreeMap<Uuid, Container>>>,
}

#[derive(Clone, Debug)]
struct Container {
    id: String,
    limits: SandboxLimits,
}

impl DockerSandbox {
    /// Creates an adapter backed by the configured Docker HTTP API.
    pub fn new(config: DockerSandboxConfig) -> SandboxResult<Self> {
        crate::crypto::install_provider();
        let client = Client::builder()
            .connect_timeout(API_CONNECT_TIMEOUT)
            .timeout(API_REQUEST_TIMEOUT)
            .build()
            .map_err(unavailable)?;
        Ok(Self {
            api: Arc::new(HttpDockerApi {
                client,
                endpoint: config.endpoint.clone(),
            }),
            config,
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    /// Confirms that Docker has the configured runtime before dispatch starts.
    pub async fn check_runtime(&self) -> SandboxResult<()> {
        let name = self.config.runtime.runtime_name();
        if self
            .api
            .runtimes()
            .await?
            .iter()
            .any(|runtime| runtime == name)
        {
            Ok(())
        } else {
            Err(SandboxError::RuntimeUnavailable {
                name: name.to_owned(),
            })
        }
    }

    /// Removes containers left behind by a factory crash.
    pub async fn reap_leftovers(&self) {
        for result in [
            self.api
                .list_running_sandboxes(&self.config.instance_id)
                .await,
            self.api.list_exited_sandboxes().await,
        ] {
            match result {
                Ok(containers) => {
                    for id in containers {
                        if let Err(error) = self.api.remove(&id).await {
                            warn!(target: "workbench::sandbox", container_id = %id, error = %error, "failed to remove leftover sandbox");
                        }
                    }
                }
                Err(error) => {
                    warn!(target: "workbench::sandbox", error = %error, "failed to list leftover sandboxes")
                }
            }
        }
    }

    async fn container(&self, session: &SandboxSession) -> SandboxResult<Container> {
        self.sessions
            .lock()
            .await
            .get(&session.id)
            .cloned()
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown sandbox session".into()))
    }
}

#[async_trait]
impl Sandbox for DockerSandbox {
    async fn start(&self, request: SandboxRequest) -> SandboxResult<SandboxSession> {
        let id = Uuid::new_v4();
        let limits = request.limits().clone();
        let container_id = self
            .api
            .create(&self.config, &limits, request.environment())
            .await?;
        if let Err(error) = self.api.start(&container_id).await {
            let _ = self.api.remove(&container_id).await;
            return Err(error);
        }
        let mut sessions = self.sessions.lock().await;
        if sessions.contains_key(&id) {
            drop(sessions);
            let _ = self.api.remove(&container_id).await;
            return Err(SandboxError::InvalidLifecycle(
                "sandbox session id collision".into(),
            ));
        }
        sessions.insert(
            id,
            Container {
                id: container_id.clone(),
                limits,
            },
        );
        Ok(SandboxSession { id })
    }

    async fn transfer(&self, session: &SandboxSession, files: &[SandboxFile]) -> SandboxResult<()> {
        let container = self.container(session).await?;
        container.limits.validate_tree(files)?;
        self.api
            .upload(&container.id, WORKSPACE, pack(files)?)
            .await
    }

    async fn execute(
        &self,
        session: &SandboxSession,
        command: SandboxCommand,
    ) -> SandboxResult<SandboxExecutionResult> {
        if command.program() != "opencode" {
            return Err(SandboxError::InvalidCommand(
                "sandbox executable must be opencode".into(),
            ));
        }
        let container = self.container(session).await?;
        let result = tokio::time::timeout(
            container.limits.wall_clock(),
            self.api.execute(&container.id, command.args()),
        )
        .await;
        match result {
            Ok(result) => {
                let exit_code = result?;
                if exit_code == 0 {
                    Ok(SandboxExecutionResult { exit_code })
                } else if self.api.oom_killed(&container.id).await? {
                    Err(SandboxError::LimitExceeded(
                        workbench_core::ports::SandboxLimitKind::Memory,
                    ))
                } else {
                    Err(SandboxError::NonZeroExit { code: exit_code })
                }
            }
            Err(_) => {
                match tokio::time::timeout(STOP_TIMEOUT, self.api.stop(&container.id)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        warn!(target: "workbench::sandbox", container_id = %container.id, error = %error, "failed to stop timed out sandbox")
                    }
                    Err(error) => {
                        warn!(target: "workbench::sandbox", container_id = %container.id, error = %error, "timed out while stopping sandbox")
                    }
                }
                Err(SandboxError::Timeout)
            }
        }
    }

    async fn collect(&self, session: &SandboxSession) -> SandboxResult<SandboxOutput> {
        let container = self.container(session).await?;
        let archive_limit = container
            .limits
            .archive_bytes()
            .saturating_add(container.limits.archive_files() as u64 * 1024)
            .saturating_add(10 * 1024);
        let archive = self
            .api
            .download(&container.id, WORKSPACE, archive_limit)
            .await?;
        let files = unpack(archive, &container.limits)?;
        Ok(SandboxOutput { files })
    }

    async fn destroy(&self, session: SandboxSession) -> SandboxResult<()> {
        let container = self
            .sessions
            .lock()
            .await
            .get(&session.id)
            .cloned()
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown sandbox session".into()))?;
        self.api.remove(&container.id).await?;
        self.sessions.lock().await.remove(&session.id);
        Ok(())
    }
}

#[async_trait]
trait DockerApi: Send + Sync {
    async fn runtimes(&self) -> SandboxResult<Vec<String>>;
    async fn list_running_sandboxes(&self, instance_id: &str) -> SandboxResult<Vec<String>>;
    async fn list_exited_sandboxes(&self) -> SandboxResult<Vec<String>>;
    async fn network_is_user_defined(&self, name: &str) -> SandboxResult<bool>;
    async fn create(
        &self,
        config: &DockerSandboxConfig,
        limits: &SandboxLimits,
        environment: &BTreeMap<String, String>,
    ) -> SandboxResult<String>;
    async fn start(&self, id: &str) -> SandboxResult<()>;
    async fn upload(&self, id: &str, path: &str, archive: Vec<u8>) -> SandboxResult<()>;
    async fn execute(&self, id: &str, args: &[String]) -> SandboxResult<i32>;
    async fn download(&self, id: &str, path: &str, max_bytes: u64) -> SandboxResult<Vec<u8>>;
    async fn stop(&self, id: &str) -> SandboxResult<()>;
    async fn remove(&self, id: &str) -> SandboxResult<()>;
    async fn oom_killed(&self, id: &str) -> SandboxResult<bool>;
}

struct HttpDockerApi {
    client: Client,
    endpoint: Url,
}

impl HttpDockerApi {
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        content_type: &str,
    ) -> SandboxResult<reqwest::Response> {
        let url = self
            .endpoint
            .join(&format!("{API_VERSION}{path}"))
            .map_err(unavailable)?;
        let mut request = self.client.request(method, url);
        if let Some(body) = body {
            request = request.header("content-type", content_type).body(body);
        }
        let response = request.send().await.map_err(unavailable)?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = bounded_error_body(response).await;
            return Err(SandboxError::Unavailable(format!(
                "Docker API returned {status}: {detail}"
            )));
        }
        Ok(response)
    }
}

impl HttpDockerApi {
    async fn list_sandboxes(
        &self,
        filters: Value,
        instance_id: Option<&str>,
    ) -> SandboxResult<Vec<String>> {
        let filters = url_encode(&filters.to_string());
        let value = self
            .request(
                Method::GET,
                &format!("/containers/json?all=1&filters={filters}"),
                None,
                "",
            )
            .await?
            .json::<Value>()
            .await
            .map_err(unavailable)?;
        Ok(sandbox_container_ids(&value, instance_id))
    }
}

#[async_trait]
impl DockerApi for HttpDockerApi {
    async fn runtimes(&self) -> SandboxResult<Vec<String>> {
        let value = self
            .request(Method::GET, "/info", None, "")
            .await?
            .json::<Value>()
            .await
            .map_err(unavailable)?;
        Ok(value["Runtimes"]
            .as_object()
            .map(|runtimes| runtimes.keys().cloned().collect())
            .unwrap_or_default())
    }
    async fn list_running_sandboxes(&self, instance_id: &str) -> SandboxResult<Vec<String>> {
        let filters = json!({
            "label": ["workbench.sandbox=true", format!("workbench.instance={instance_id}")],
            "status": ["running"]
        });
        self.list_sandboxes(filters, Some(instance_id)).await
    }
    async fn list_exited_sandboxes(&self) -> SandboxResult<Vec<String>> {
        let filters = json!({
            "label": ["workbench.sandbox=true"],
            "status": ["exited"]
        });
        self.list_sandboxes(filters, None).await
    }
    async fn network_is_user_defined(&self, name: &str) -> SandboxResult<bool> {
        let value = self
            .request(
                Method::GET,
                &format!("/networks/{}", url_encode(name)),
                None,
                "",
            )
            .await?
            .json::<Value>()
            .await
            .map_err(unavailable)?;
        Ok(
            value.get("Driver").and_then(Value::as_str) == Some("bridge")
                && value.get("Name").and_then(Value::as_str) == Some(name),
        )
    }
    async fn create(
        &self,
        config: &DockerSandboxConfig,
        limits: &SandboxLimits,
        environment: &BTreeMap<String, String>,
    ) -> SandboxResult<String> {
        if !self.network_is_user_defined(&config.network_name).await? {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox network is not a user-defined bridge network".into(),
            ));
        }
        let name = format!("workbench-sandbox-{}", Uuid::new_v4());
        let env = environment
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>();
        let response = self
            .request(
                Method::POST,
                &format!("/containers/create?name={}", url_encode(&name)),
                Some(serde_json::to_vec(&create_body(config, limits, &env)?).map_err(unavailable)?),
                "application/json",
            )
            .await?;
        let value = match response.json::<Value>().await {
            Ok(value) => value,
            Err(error) => {
                let _ = self.remove(&name).await;
                return Err(unavailable(error));
            }
        };
        if let Some(id) = value.get("Id").and_then(Value::as_str) {
            Ok(id.to_owned())
        } else {
            let _ = self.remove(&name).await;
            Err(SandboxError::Unavailable(
                "Docker create response omitted container id".into(),
            ))
        }
    }
    async fn start(&self, id: &str) -> SandboxResult<()> {
        self.request(
            Method::POST,
            &format!("/containers/{}/start", url_encode(id)),
            None,
            "",
        )
        .await?;
        Ok(())
    }
    async fn upload(&self, id: &str, path: &str, archive: Vec<u8>) -> SandboxResult<()> {
        self.request(
            Method::PUT,
            &format!(
                "/containers/{}/archive?path={}",
                url_encode(id),
                url_encode(path)
            ),
            Some(archive),
            "application/x-tar",
        )
        .await?;
        Ok(())
    }
    async fn execute(&self, id: &str, args: &[String]) -> SandboxResult<i32> {
        let value = self.request(Method::POST, &format!("/containers/{}/exec", url_encode(id)), Some(serde_json::to_vec(&json!({"AttachStdout":false,"AttachStderr":false,"AttachStdin":false,"Cmd":std::iter::once(ENTRYPOINT.to_owned()).chain(args.iter().cloned()).collect::<Vec<_>>()})).map_err(unavailable)?), "application/json").await?.json::<Value>().await.map_err(unavailable)?;
        let exec_id = value
            .get("Id")
            .and_then(Value::as_str)
            .ok_or_else(|| SandboxError::Unavailable("Docker exec response omitted id".into()))?;
        self.request(
            Method::POST,
            &format!("/exec/{}/start", url_encode(exec_id)),
            Some(serde_json::to_vec(&json!({"Detach":true})).map_err(unavailable)?),
            "application/json",
        )
        .await?;
        loop {
            let state = self
                .request(
                    Method::GET,
                    &format!("/exec/{}/json", url_encode(exec_id)),
                    None,
                    "",
                )
                .await?
                .json::<Value>()
                .await
                .map_err(unavailable)?;
            if let Some(exit_code) = exec_exit_code(&state)? {
                return Ok(exit_code);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    async fn download(&self, id: &str, path: &str, max_bytes: u64) -> SandboxResult<Vec<u8>> {
        let mut response = self
            .request(
                Method::GET,
                &format!(
                    "/containers/{}/archive?path={}",
                    url_encode(id),
                    url_encode(path)
                ),
                None,
                "",
            )
            .await?;
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes)
        {
            return Err(SandboxError::LimitExceeded(
                workbench_core::ports::SandboxLimitKind::ArchiveBytes,
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(unavailable)? {
            if bytes.len() as u64 + chunk.len() as u64 > max_bytes {
                return Err(SandboxError::LimitExceeded(
                    workbench_core::ports::SandboxLimitKind::ArchiveBytes,
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    async fn stop(&self, id: &str) -> SandboxResult<()> {
        tokio::time::timeout(
            STOP_TIMEOUT,
            self.request(
                Method::POST,
                &format!("/containers/{}/stop?t=1", url_encode(id)),
                None,
                "",
            ),
        )
        .await
        .map_err(unavailable)??;
        Ok(())
    }
    async fn remove(&self, id: &str) -> SandboxResult<()> {
        self.request(
            Method::DELETE,
            &format!("/containers/{}?force=true&v=true", url_encode(id)),
            None,
            "",
        )
        .await?;
        Ok(())
    }
    async fn oom_killed(&self, id: &str) -> SandboxResult<bool> {
        let value = self
            .request(
                Method::GET,
                &format!("/containers/{}/json", url_encode(id)),
                None,
                "",
            )
            .await?
            .json::<Value>()
            .await
            .map_err(unavailable)?;
        value
            .pointer("/State/OOMKilled")
            .and_then(Value::as_bool)
            .ok_or_else(|| {
                SandboxError::Unavailable("Docker response omitted State.OOMKilled".into())
            })
    }
}

fn exec_exit_code(state: &Value) -> SandboxResult<Option<i32>> {
    let running = state
        .get("Running")
        .and_then(Value::as_bool)
        .ok_or_else(|| SandboxError::Unavailable("Docker exec response omitted Running".into()))?;
    if running {
        return Ok(None);
    }
    state
        .get("ExitCode")
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok())
        .map(Some)
        .ok_or_else(|| SandboxError::Unavailable("Docker exec response omitted ExitCode".into()))
}

fn sandbox_container_ids(value: &Value, instance_id: Option<&str>) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|container| {
            container
                .pointer("/Labels/workbench.sandbox")
                .and_then(Value::as_str)
                == Some("true")
                && instance_id.is_none_or(|instance_id| {
                    container
                        .pointer("/Labels/workbench.instance")
                        .and_then(Value::as_str)
                        == Some(instance_id)
                })
        })
        .filter_map(|container| {
            container
                .get("Id")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect()
}

fn url_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

async fn bounded_error_body(response: reqwest::Response) -> String {
    const MAX_ERROR_BODY: usize = 512;
    let mut response = response;
    let mut bytes = Vec::with_capacity(MAX_ERROR_BODY);
    while bytes.len() < MAX_ERROR_BODY {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                let remaining = MAX_ERROR_BODY - bytes.len();
                bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            }
            _ => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn create_body(
    config: &DockerSandboxConfig,
    limits: &SandboxLimits,
    env: &[String],
) -> SandboxResult<Value> {
    let nano_cpus = limits
        .millicpus()
        .checked_mul(1_000_000)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(SandboxError::LimitExceeded(
            workbench_core::ports::SandboxLimitKind::Cpu,
        ))?;
    let deadline_duration = limits
        .wall_clock()
        .saturating_add(CONTAINER_DEADLINE_MARGIN);
    let deadline = deadline_duration
        .as_secs()
        .saturating_add(u64::from(deadline_duration.subsec_nanos() > 0))
        .max(1);
    Ok(json!({
        "Image": config.image,
        "Entrypoint": ["/bin/sleep"],
        "Cmd": [deadline.to_string()],
        "User": CONTAINER_USER,
        "Labels": {
            "workbench.sandbox": "true",
            "workbench.instance": config.instance_id.clone()
        },
        "Env": env,
        "WorkingDir": WORKSPACE,
        "HostConfig": {
            "Runtime": config.runtime.runtime_name(),
            "NanoCpus": nano_cpus,
            "Memory": limits.memory_bytes(),
            "MemorySwap": limits.memory_bytes(),
            "PidsLimit": limits.process_count(),
            "StorageOpt": {"size": format!("{}b", limits.disk_bytes())},
            "NetworkMode": config.network_name,
            "AutoRemove": false,
            "ReadonlyRootfs": false,
            "Binds": [],
            "CapDrop": ["ALL"],
            "SecurityOpt": ["no-new-privileges"]
        }
    }))
}

fn pack(files: &[SandboxFile]) -> SandboxResult<Vec<u8>> {
    let mut archive = tar::Builder::new(Vec::new());
    for file in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(file.contents().len() as u64);
        header.set_mode(file.mode());
        header.set_uid(1000);
        header.set_gid(1000);
        header.set_cksum();
        archive
            .append_data(&mut header, file.path(), file.contents())
            .map_err(unavailable)?;
    }
    archive.into_inner().map_err(unavailable)
}

fn unpack(bytes: Vec<u8>, limits: &SandboxLimits) -> SandboxResult<Vec<SandboxFile>> {
    let mut files = Vec::new();
    let mut archive = tar::Archive::new(Cursor::new(bytes));
    for entry in archive.entries().map_err(unavailable)? {
        let mut entry = entry.map_err(unavailable)?;
        let path = entry.path().map_err(unavailable)?.into_owned();
        let mut components = path.components();
        if !matches!(components.next(), Some(std::path::Component::Normal(root)) if root == "workspace")
        {
            return Err(SandboxError::TransferRejected(
                "sandbox output archive entry is outside workspace".into(),
            ));
        }
        let relative = components.as_path();
        if relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return Err(SandboxError::TransferRejected(
                "sandbox output archive contains an unsafe path".into(),
            ));
        }
        if entry.header().entry_type().is_dir() {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err(SandboxError::TransferRejected(
                "sandbox output contains a non-file entry".into(),
            ));
        }
        let mut contents = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut contents).map_err(unavailable)?;
        files.push(
            SandboxFile::new(relative, contents)?
                .with_mode(entry.header().mode().map_err(unavailable)? & 0o777),
        );
    }
    limits.validate_tree(&files)?;
    Ok(files)
}

fn unavailable(error: impl std::fmt::Display) -> SandboxError {
    SandboxError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeDockerApi {
        actions: Mutex<Vec<String>>,
        config: Mutex<Option<DockerSandboxConfig>>,
        limits: Mutex<Option<SandboxLimits>>,
        execute_delay: Duration,
        runtimes: Vec<String>,
        exit_code: i32,
        oom_killed: bool,
        fail_start: bool,
        fail_remove: bool,
        fail_stop: bool,
        running_leftovers: Vec<String>,
        exited_leftovers: Vec<String>,
        reaped_instance: Mutex<Option<String>>,
        removed: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl DockerApi for FakeDockerApi {
        async fn runtimes(&self) -> SandboxResult<Vec<String>> {
            Ok(self.runtimes.clone())
        }
        async fn list_running_sandboxes(&self, instance_id: &str) -> SandboxResult<Vec<String>> {
            *self.reaped_instance.lock().await = Some(instance_id.to_owned());
            Ok(if instance_id == "test-instance" {
                self.running_leftovers.clone()
            } else {
                Vec::new()
            })
        }
        async fn list_exited_sandboxes(&self) -> SandboxResult<Vec<String>> {
            Ok(self.exited_leftovers.clone())
        }
        async fn network_is_user_defined(&self, _: &str) -> SandboxResult<bool> {
            Ok(true)
        }
        async fn create(
            &self,
            config: &DockerSandboxConfig,
            limits: &SandboxLimits,
            _: &BTreeMap<String, String>,
        ) -> SandboxResult<String> {
            *self.config.lock().await = Some(config.clone());
            *self.limits.lock().await = Some(limits.clone());
            self.actions.lock().await.push("create".into());
            Ok("container-1".into())
        }
        async fn start(&self, _: &str) -> SandboxResult<()> {
            self.actions.lock().await.push("start".into());
            if self.fail_start {
                Err(SandboxError::Unavailable("start failed".into()))
            } else {
                Ok(())
            }
        }
        async fn upload(&self, _: &str, _: &str, _: Vec<u8>) -> SandboxResult<()> {
            self.actions.lock().await.push("upload".into());
            Ok(())
        }
        async fn execute(&self, _: &str, _: &[String]) -> SandboxResult<i32> {
            tokio::time::sleep(self.execute_delay).await;
            Ok(self.exit_code)
        }
        async fn download(&self, _: &str, _: &str, _: u64) -> SandboxResult<Vec<u8>> {
            Ok(pack_rooted(&[("workspace/result.txt", b"ok")])?)
        }
        async fn stop(&self, _: &str) -> SandboxResult<()> {
            self.actions.lock().await.push("stop".into());
            if self.fail_stop {
                Err(SandboxError::Unavailable("stop failed".into()))
            } else {
                Ok(())
            }
        }
        async fn remove(&self, id: &str) -> SandboxResult<()> {
            self.actions.lock().await.push("remove".into());
            self.removed.lock().await.push(id.to_owned());
            if self.fail_remove {
                Err(SandboxError::Unavailable("remove failed".into()))
            } else {
                Ok(())
            }
        }
        async fn oom_killed(&self, _: &str) -> SandboxResult<bool> {
            Ok(self.oom_killed)
        }
    }

    fn pack_rooted(files: &[(&str, &[u8])]) -> SandboxResult<Vec<u8>> {
        let mut archive = tar::Builder::new(Vec::new());
        for (path, contents) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive
                .append_data(&mut header, path, *contents)
                .map_err(unavailable)?;
        }
        archive.into_inner().map_err(unavailable)
    }

    fn config() -> DockerSandboxConfig {
        DockerSandboxConfig::new(
            "http://localhost:2375",
            "runsc",
            SandboxRuntimeMode::Production,
            "registry.example/opencode@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "workbench-sandbox",
            ["gateway.internal", "code.example.org"],
        )
        .unwrap()
        .with_instance_id("test-instance")
        .unwrap()
    }

    #[tokio::test]
    async fn startup_reaps_running_containers_for_this_instance() {
        let api = Arc::new(FakeDockerApi {
            running_leftovers: vec!["running-container".into()],
            ..FakeDockerApi::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        sandbox.reap_leftovers().await;
        assert_eq!(api.removed.lock().await.as_slice(), ["running-container"]);
        assert_eq!(
            api.reaped_instance.lock().await.as_deref(),
            Some("test-instance")
        );
    }

    #[tokio::test]
    async fn startup_reaps_exited_containers_from_any_instance() {
        let api = Arc::new(FakeDockerApi {
            exited_leftovers: vec!["expired-other-instance".into()],
            ..FakeDockerApi::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        sandbox.reap_leftovers().await;
        assert_eq!(
            api.removed.lock().await.as_slice(),
            ["expired-other-instance"]
        );
    }

    fn request(timeout: Duration) -> SandboxRequest {
        SandboxRequest::new(
            SandboxLimits::new(
                500,
                512 * 1024 * 1024,
                1024 * 1024 * 1024,
                64,
                timeout,
                1024,
                10,
            )
            .unwrap(),
            BTreeMap::new(),
        )
        .unwrap()
    }

    #[test]
    fn archive_round_trip_preserves_files() {
        let files = vec![SandboxFile::new("src/main.rs", b"fn main() {}".to_vec()).unwrap()];
        let limits =
            SandboxLimits::new(1000, 1024, 1024, 10, Duration::from_secs(2), 1024, 10).unwrap();
        let archive = pack_rooted(&[("workspace/src/main.rs", b"fn main() {}")]).unwrap();
        assert_eq!(unpack(archive, &limits).unwrap(), files);
        let mut archive = tar::Archive::new(Cursor::new(pack(&files).unwrap()));
        let entry = archive.entries().unwrap().next().unwrap().unwrap();
        assert_eq!(entry.header().mode().unwrap(), 0o644);
        assert_eq!(entry.header().uid().unwrap(), 1000);
        assert_eq!(entry.header().gid().unwrap(), 1000);
    }

    #[test]
    fn unpack_rejects_entries_outside_workspace_and_symlinks() {
        let limits =
            SandboxLimits::new(1000, 1024, 1024, 10, Duration::from_secs(2), 1024, 10).unwrap();
        assert!(matches!(
            unpack(pack_rooted(&[("result.txt", b"outside")]).unwrap(), &limits),
            Err(SandboxError::TransferRejected(_))
        ));

        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_path("workspace/outside.txt").unwrap();
        header.set_size(1);
        header.set_mode(0o644);
        let name = b"workspace/../outside.txt";
        header.as_mut_bytes()[..100].fill(0);
        header.as_mut_bytes()[..name.len()].copy_from_slice(name);
        header.set_cksum();
        archive.append(&header, b"x".as_slice()).unwrap();
        assert!(matches!(
            unpack(archive.into_inner().unwrap(), &limits),
            Err(SandboxError::TransferRejected(_))
        ));

        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_link_name("/etc/passwd").unwrap();
        header.set_cksum();
        archive
            .append_data(&mut header, "workspace/link", std::io::empty())
            .unwrap();
        assert!(matches!(
            unpack(archive.into_inner().unwrap(), &limits),
            Err(SandboxError::TransferRejected(_))
        ));
    }

    #[test]
    fn create_body_sets_sandbox_boundaries() {
        let body = create_body(&config(), request(Duration::from_secs(30)).limits(), &[]).unwrap();
        assert_eq!(body["HostConfig"]["Runtime"], "runsc");
        assert_eq!(body["HostConfig"]["CapDrop"], json!(["ALL"]));
        assert_eq!(body["HostConfig"]["Binds"], json!([]));
        assert_eq!(body["HostConfig"]["NetworkMode"], "workbench-sandbox");
        assert_eq!(body["Entrypoint"], json!(["/bin/sleep"]));
        assert_eq!(body["User"], CONTAINER_USER);
        assert_eq!(
            body["HostConfig"]["MemorySwap"],
            body["HostConfig"]["Memory"]
        );
        assert_eq!(body["Labels"]["workbench.sandbox"], "true");
        assert_eq!(body["Labels"]["workbench.instance"], "test-instance");
    }

    #[test]
    fn leftover_filter_keeps_other_factory_instances_running() {
        let containers = json!([
            {
                "Id": "same-instance",
                "Labels": {
                    "workbench.sandbox": "true",
                    "workbench.instance": "factory-a"
                }
            },
            {
                "Id": "other-instance",
                "Labels": {
                    "workbench.sandbox": "true",
                    "workbench.instance": "factory-b"
                }
            },
            {
                "Id": "unscoped-sandbox",
                "Labels": {"workbench.sandbox": "true"}
            },
            {
                "Id": "not-a-sandbox",
                "Labels": {"workbench.instance": "factory-a"}
            }
        ]);
        assert_eq!(
            sandbox_container_ids(&containers, Some("factory-a")),
            ["same-instance"]
        );
        assert_eq!(
            sandbox_container_ids(&containers, None),
            ["same-instance", "other-instance", "unscoped-sandbox"]
        );
    }

    #[test]
    fn exec_state_requires_running_and_exit_code_fields() {
        assert_eq!(exec_exit_code(&json!({"Running":true})).unwrap(), None);
        assert_eq!(
            exec_exit_code(&json!({"Running":false,"ExitCode":7})).unwrap(),
            Some(7)
        );
        assert!(matches!(
            exec_exit_code(&json!({"ExitCode":0})),
            Err(SandboxError::Unavailable(_))
        ));
        assert!(matches!(
            exec_exit_code(&json!({"Running":false})),
            Err(SandboxError::Unavailable(_))
        ));
    }

    #[test]
    fn configuration_rejects_bad_digests_networks_and_remote_http() {
        assert!(DockerSandboxConfig::new(
            "http://[::1]:2375",
            "runsc",
            SandboxRuntimeMode::Production,
            &format!("registry.example/opencode@sha256:{}", "a".repeat(64)),
            "workbench-sandbox",
            ["gateway", "forge"],
        )
        .is_ok());
        for network in ["host", "bridge", "none", "default", "name:tag"] {
            assert!(DockerSandboxConfig::new(
                "http://localhost:2375",
                "runsc",
                SandboxRuntimeMode::Production,
                &format!("registry.example/opencode@sha256:{}", "a".repeat(64)),
                network,
                ["gateway", "forge"],
            )
            .is_err());
        }
        assert!(DockerSandboxConfig::new(
            "http://docker.internal:2375",
            "runsc",
            SandboxRuntimeMode::Production,
            &format!("registry.example/opencode@sha256:{}", "a".repeat(64)),
            "workbench-sandbox",
            ["gateway", "forge"],
        )
        .is_err());
        assert!(DockerSandboxConfig::new(
            "https://docker.internal:2376",
            "runsc",
            SandboxRuntimeMode::Production,
            "registry.example/opencode@sha256:0123456789abcdef",
            "workbench-sandbox",
            ["gateway", "forge"],
        )
        .is_err());
    }

    #[tokio::test]
    async fn lifecycle_uses_configured_network_and_removes_container() {
        let api = Arc::new(FakeDockerApi {
            runtimes: vec!["runsc".into()],
            ..Default::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        sandbox.check_runtime().await.unwrap();
        let session = sandbox
            .start(request(Duration::from_secs(2)))
            .await
            .unwrap();
        sandbox
            .transfer(
                &session,
                &[SandboxFile::new("src/main.rs", b"source".to_vec()).unwrap()],
            )
            .await
            .unwrap();
        sandbox
            .execute(
                &session,
                SandboxCommand::new("opencode", ["run", "--prompt-file", "prompt.txt"]).unwrap(),
            )
            .await
            .unwrap();
        let output = sandbox.collect(&session).await.unwrap();
        assert_eq!(output.files[0].contents(), b"ok");
        sandbox.destroy(session).await.unwrap();
        assert_eq!(
            api.config.lock().await.as_ref().unwrap().network_name,
            "workbench-sandbox"
        );
        let limits = api.limits.lock().await.clone().unwrap();
        assert_eq!(
            (
                limits.millicpus(),
                limits.memory_bytes(),
                limits.disk_bytes(),
                limits.process_count()
            ),
            (500, 512 * 1024 * 1024, 1024 * 1024 * 1024, 64)
        );
        assert_eq!(
            *api.actions.lock().await,
            ["create", "start", "upload", "remove"]
        );
    }

    #[tokio::test]
    async fn timeout_stops_container_and_destroy_removes_it() {
        let api = Arc::new(FakeDockerApi {
            execute_delay: Duration::from_secs(1),
            fail_stop: true,
            ..Default::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        let session = sandbox
            .start(request(Duration::from_millis(1)))
            .await
            .unwrap();
        let error = sandbox
            .execute(&session, SandboxCommand::new("opencode", ["run"]).unwrap())
            .await
            .unwrap_err();
        assert_eq!(error, SandboxError::Timeout);
        sandbox.destroy(session).await.unwrap();
        assert_eq!(
            *api.actions.lock().await,
            ["create", "start", "stop", "remove"]
        );
    }

    #[tokio::test]
    async fn start_failure_removes_created_container() {
        let api = Arc::new(FakeDockerApi {
            fail_start: true,
            ..Default::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        assert!(sandbox
            .start(request(Duration::from_secs(2)))
            .await
            .is_err());
        assert_eq!(*api.actions.lock().await, ["create", "start", "remove"]);
        assert!(sandbox.sessions.lock().await.is_empty());
    }

    #[tokio::test]
    async fn destroy_keeps_session_when_remove_fails() {
        let api = Arc::new(FakeDockerApi {
            fail_remove: true,
            ..Default::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        let session = sandbox
            .start(request(Duration::from_secs(2)))
            .await
            .unwrap();
        assert!(sandbox.destroy(session.clone()).await.is_err());
        assert!(sandbox.sessions.lock().await.contains_key(&session.id));
    }

    #[tokio::test]
    async fn execute_rejects_non_opencode_and_maps_nonzero_and_oom() {
        let api = Arc::new(FakeDockerApi {
            exit_code: 23,
            ..Default::default()
        });
        let sandbox = DockerSandbox {
            api: api.clone(),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        let session = sandbox
            .start(request(Duration::from_secs(2)))
            .await
            .unwrap();
        assert!(matches!(
            sandbox
                .execute(&session, SandboxCommand::new("sh", ["-c", "true"]).unwrap())
                .await,
            Err(SandboxError::InvalidCommand(_))
        ));
        assert_eq!(
            sandbox
                .execute(&session, SandboxCommand::new("opencode", ["run"]).unwrap())
                .await
                .unwrap_err(),
            SandboxError::NonZeroExit { code: 23 }
        );
        let oom_api = Arc::new(FakeDockerApi {
            exit_code: 137,
            oom_killed: true,
            ..Default::default()
        });
        let oom_sandbox = DockerSandbox {
            api: oom_api,
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        let oom_session = oom_sandbox
            .start(request(Duration::from_secs(2)))
            .await
            .unwrap();
        assert_eq!(
            oom_sandbox
                .execute(
                    &oom_session,
                    SandboxCommand::new("opencode", ["run"]).unwrap()
                )
                .await
                .unwrap_err(),
            SandboxError::LimitExceeded(workbench_core::ports::SandboxLimitKind::Memory)
        );
    }

    #[tokio::test]
    async fn http_boundary_downloads_docker_archive_and_detaches_exec() {
        crate::crypto::install_provider();
        use axum::{
            body::Bytes,
            extract::State,
            routing::{get, post},
            Json, Router,
        };

        #[derive(Clone)]
        struct HttpState {
            archive: Vec<u8>,
            requests: Arc<Mutex<Vec<(String, Value)>>>,
        }

        async fn archive(State(state): State<HttpState>) -> Bytes {
            Bytes::from(state.archive)
        }
        async fn create_exec(State(state): State<HttpState>, body: Bytes) -> Json<Value> {
            state
                .requests
                .lock()
                .await
                .push(("create".into(), serde_json::from_slice(&body).unwrap()));
            Json(json!({"Id":"exec-1"}))
        }
        async fn start_exec(State(state): State<HttpState>, body: Bytes) -> Bytes {
            state
                .requests
                .lock()
                .await
                .push(("start".into(), serde_json::from_slice(&body).unwrap()));
            Bytes::new()
        }
        async fn exec_state() -> Json<Value> {
            Json(json!({"Running":false,"ExitCode":0}))
        }

        let requests = Arc::new(Mutex::new(Vec::new()));
        let state = HttpState {
            archive: pack_rooted(&[("workspace/generated.txt", b"generated")]).unwrap(),
            requests: requests.clone(),
        };
        let app = Router::new()
            .route("/v1.45/containers/{id}/archive", get(archive))
            .route("/v1.45/containers/{id}/exec", post(create_exec))
            .route("/v1.45/exec/{id}/start", post(start_exec))
            .route("/v1.45/exec/{id}/json", get(exec_state))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let api = HttpDockerApi {
            client: Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
            endpoint: Url::parse(&endpoint).unwrap(),
        };
        let downloaded = api.download("container-1", WORKSPACE, 4096).await.unwrap();
        assert!(matches!(
            api.download("container-1", WORKSPACE, 10).await,
            Err(SandboxError::LimitExceeded(
                workbench_core::ports::SandboxLimitKind::ArchiveBytes
            ))
        ));
        let limits = request(Duration::from_secs(2)).limits().clone();
        let output = unpack(downloaded, &limits).unwrap();
        assert_eq!(output[0].path(), std::path::Path::new("generated.txt"));
        assert_eq!(output[0].contents(), b"generated");
        assert_eq!(
            api.execute("container-1", &["run".into()]).await.unwrap(),
            0
        );
        let requests = requests.lock().await;
        assert_eq!(requests[0].0, "create");
        assert_eq!(requests[0].1["AttachStdin"], false);
        assert_eq!(requests[0].1["Cmd"], json!([ENTRYPOINT, "run"]));
        assert_eq!(requests[1], ("start".into(), json!({"Detach":true})));
        server.abort();
    }

    #[tokio::test]
    async fn runtime_check_names_missing_runsc() {
        let sandbox = DockerSandbox {
            api: Arc::new(FakeDockerApi::default()),
            config: config(),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        };
        assert_eq!(
            sandbox.check_runtime().await.unwrap_err(),
            SandboxError::RuntimeUnavailable {
                name: "runsc".into()
            }
        );
    }
}
