use async_trait::async_trait;
use reqwest::{Client, Method, Url};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Cursor, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tracing::warn;
use uuid::Uuid;
use workbench_core::ports::{
    Sandbox, SandboxCommand, SandboxError, SandboxExecutionResult, SandboxFile, SandboxLimits,
    SandboxOutput, SandboxRequest, SandboxResult, SandboxRuntimeConfig, SandboxRuntimeMode,
    SandboxSession,
};

const API_VERSION: &str = "v1.45";
const ENTRYPOINT: &str = "/usr/local/bin/opencode";
const WORKSPACE: &str = "/workspace";

/// Docker API and egress settings for disposable coding-agent containers.
#[derive(Clone, Debug)]
pub struct DockerSandboxConfig {
    endpoint: Url,
    runtime: SandboxRuntimeConfig,
    image: String,
    network_name: String,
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
        if !image.contains("@sha256:") {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox image must be pinned by digest".into(),
            ));
        }
        let network_name = network_name.trim().to_owned();
        if network_name.is_empty() {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox network name is required".into(),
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
            allowed_destinations,
        })
    }

    /// Reads the Docker endpoint, runtime, image, network, and host allowlist
    /// from the `WORKBENCH_*` sandbox environment variables.
    pub fn from_env() -> SandboxResult<Self> {
        let value = |name: &str| {
            std::env::var(name)
                .map_err(|_| SandboxError::InvalidConfiguration(format!("{name} is required")))
        };
        let mode = match std::env::var("WORKBENCH_SANDBOX_MODE").as_deref() {
            Ok("production") | Err(_) => SandboxRuntimeMode::Production,
            Ok("development") | Ok("test") => SandboxRuntimeMode::Development,
            Ok(_) => {
                return Err(SandboxError::InvalidConfiguration(
                    "WORKBENCH_SANDBOX_MODE must be production, development, or test".into(),
                ))
            }
        };
        let destinations = value("WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS")?;
        Self::new(
            &value("WORKBENCH_DOCKER_API_URL")?,
            &value("WORKBENCH_SANDBOX_RUNTIME")?,
            mode,
            &value("WORKBENCH_SANDBOX_IMAGE")?,
            &value("WORKBENCH_SANDBOX_NETWORK")?,
            destinations.split(',').map(str::trim).map(str::to_owned),
        )
    }

    pub fn allowed_destinations(&self) -> &[String] {
        &self.allowed_destinations
    }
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
        let client = Client::builder().build().map_err(unavailable)?;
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
        self.sessions.lock().await.insert(
            id,
            Container {
                id: container_id,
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
            Ok(result) => result.map(|exit_code| SandboxExecutionResult { exit_code }),
            Err(_) => {
                self.api.stop(&container.id).await?;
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
            .remove(&session.id)
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown sandbox session".into()))?;
        self.api.remove(&container.id).await
    }
}

#[async_trait]
trait DockerApi: Send + Sync {
    async fn runtimes(&self) -> SandboxResult<Vec<String>>;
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
            let detail = response.text().await.unwrap_or_default();
            return Err(if status.as_u16() == 404 && detail.contains("runtime") {
                SandboxError::RuntimeUnavailable {
                    name: "configured runtime".into(),
                }
            } else {
                SandboxError::Unavailable(format!("Docker API returned {status}: {detail}"))
            });
        }
        Ok(response)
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
    async fn create(
        &self,
        config: &DockerSandboxConfig,
        limits: &SandboxLimits,
        environment: &BTreeMap<String, String>,
    ) -> SandboxResult<String> {
        let nano_cpus = limits
            .millicpus()
            .checked_mul(1_000_000)
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(SandboxError::LimitExceeded(
                workbench_core::ports::SandboxLimitKind::Cpu,
            ))?;
        let name = format!("workbench-sandbox-{}", Uuid::new_v4());
        let env = environment
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>();
        let value = self
            .request(
                Method::POST,
                &format!("/containers/create?name={name}"),
                Some(
                    serde_json::to_vec(&json!({
                        "Image": config.image,
                        "Entrypoint": [ENTRYPOINT],
                        "Cmd": ["serve", "--hostname", "127.0.0.1"],
                        "Env": env,
                        "WorkingDir": WORKSPACE,
                        "HostConfig": {
                            "Runtime": config.runtime.runtime_name(),
                            "NanoCpus": nano_cpus,
                            "Memory": limits.memory_bytes(),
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
                    .map_err(unavailable)?,
                ),
                "application/json",
            )
            .await?
            .json::<Value>()
            .await
            .map_err(unavailable)?;
        value
            .get("Id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                SandboxError::Unavailable("Docker create response omitted container id".into())
            })
    }
    async fn start(&self, id: &str) -> SandboxResult<()> {
        self.request(Method::POST, &format!("/containers/{id}/start"), None, "")
            .await?;
        Ok(())
    }
    async fn upload(&self, id: &str, path: &str, archive: Vec<u8>) -> SandboxResult<()> {
        self.request(
            Method::PUT,
            &format!("/containers/{id}/archive?path={path}"),
            Some(archive),
            "application/x-tar",
        )
        .await?;
        Ok(())
    }
    async fn execute(&self, id: &str, args: &[String]) -> SandboxResult<i32> {
        let value = self.request(Method::POST, &format!("/containers/{id}/exec"), Some(serde_json::to_vec(&json!({"AttachStdout":false,"AttachStderr":false,"Cmd":std::iter::once(ENTRYPOINT.to_owned()).chain(args.iter().cloned()).collect::<Vec<_>>()})).map_err(unavailable)?), "application/json").await?.json::<Value>().await.map_err(unavailable)?;
        let exec_id = value
            .get("Id")
            .and_then(Value::as_str)
            .ok_or_else(|| SandboxError::Unavailable("Docker exec response omitted id".into()))?;
        self.request(
            Method::POST,
            &format!("/exec/{exec_id}/start"),
            Some(b"{}".to_vec()),
            "application/json",
        )
        .await?;
        loop {
            let state = self
                .request(Method::GET, &format!("/exec/{exec_id}/json"), None, "")
                .await?
                .json::<Value>()
                .await
                .map_err(unavailable)?;
            if !state["Running"].as_bool().unwrap_or(false) {
                return Ok(state["ExitCode"].as_i64().unwrap_or(1) as i32);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    async fn download(&self, id: &str, path: &str, max_bytes: u64) -> SandboxResult<Vec<u8>> {
        let mut response = self
            .request(
                Method::GET,
                &format!("/containers/{id}/archive?path={path}"),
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
        self.request(
            Method::POST,
            &format!("/containers/{id}/stop?t=1"),
            None,
            "",
        )
        .await?;
        Ok(())
    }
    async fn remove(&self, id: &str) -> SandboxResult<()> {
        self.request(
            Method::DELETE,
            &format!("/containers/{id}?force=true"),
            None,
            "",
        )
        .await?;
        Ok(())
    }
}

fn pack(files: &[SandboxFile]) -> SandboxResult<Vec<u8>> {
    let mut archive = tar::Builder::new(Vec::new());
    for file in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(file.contents().len() as u64);
        header.set_mode(0o600);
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
        if entry.header().entry_type().is_dir() {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err(SandboxError::TransferRejected(
                "sandbox output contains a non-file entry".into(),
            ));
        }
        let path = entry.path().map_err(unavailable)?.into_owned();
        let mut contents = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut contents).map_err(unavailable)?;
        files.push(SandboxFile::new(path, contents)?);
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
    }

    #[async_trait]
    impl DockerApi for FakeDockerApi {
        async fn runtimes(&self) -> SandboxResult<Vec<String>> {
            Ok(self.runtimes.clone())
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
            Ok(())
        }
        async fn upload(&self, _: &str, _: &str, _: Vec<u8>) -> SandboxResult<()> {
            self.actions.lock().await.push("upload".into());
            Ok(())
        }
        async fn execute(&self, _: &str, _: &[String]) -> SandboxResult<i32> {
            tokio::time::sleep(self.execute_delay).await;
            Ok(0)
        }
        async fn download(&self, _: &str, _: &str, _: u64) -> SandboxResult<Vec<u8>> {
            Ok(pack(&[SandboxFile::new("result.txt", b"ok".to_vec())?])?)
        }
        async fn stop(&self, _: &str) -> SandboxResult<()> {
            self.actions.lock().await.push("stop".into());
            Ok(())
        }
        async fn remove(&self, _: &str) -> SandboxResult<()> {
            self.actions.lock().await.push("remove".into());
            Ok(())
        }
    }

    fn config() -> DockerSandboxConfig {
        DockerSandboxConfig::new(
            "http://localhost:2375",
            "runsc",
            SandboxRuntimeMode::Production,
            "registry.example/opencode@sha256:0123456789abcdef",
            "workbench-sandbox",
            ["gateway.internal", "code.example.org"],
        )
        .unwrap()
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
        assert_eq!(unpack(pack(&files).unwrap(), &limits).unwrap(), files);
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
