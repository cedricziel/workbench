use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tracing::Instrument;
use workbench_core::{
    Agent, AgentResult, AppKind, AttemptCredentialClaims, AttemptCredentialVerifier, AttemptScope,
    Error, GeneratedProject, GenerationRequest, Manifest, Sandbox, SandboxCommand, SandboxError,
    SandboxFile, SandboxLimits, SandboxRequest,
};

const PROMPT_PATH: &str = ".workbench/prompt.txt";
const OUTPUT_INDEX_PATH: &str = ".workbench-output.json";
const OPENCODE_CONFIG_PATH: &str = ".opencode/opencode.json";

#[derive(Clone)]
/// Runs opencode in a disposable sandbox and validates its complete output tree.
pub struct OpencodeAgent {
    sandbox: Arc<dyn Sandbox>,
    verifier: Arc<dyn AttemptCredentialVerifier>,
    gateway_url: String,
    provider: String,
    model: String,
    limits: SandboxLimits,
    credential_lifetime: Duration,
}

impl OpencodeAgent {
    /// Creates an agent that routes model requests through the configured gateway.
    pub fn new(
        sandbox: Arc<dyn Sandbox>,
        verifier: Arc<dyn AttemptCredentialVerifier>,
        gateway_url: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        limits: SandboxLimits,
    ) -> workbench_core::Result<Self> {
        let gateway_url = gateway_url.into();
        let url = url::Url::parse(&gateway_url)
            .map_err(|error| Error::Config(format!("model gateway URL: {error}")))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(Error::Config(
                "model gateway URL must be an HTTP URL".into(),
            ));
        }
        let provider = provider.into();
        if provider.trim().is_empty() {
            return Err(Error::Config("model gateway provider must be set".into()));
        }
        let model = model.into();
        if model.trim().is_empty() {
            return Err(Error::Config("model gateway model must be set".into()));
        }
        let required_lifetime = limits.wall_clock().saturating_add(Duration::from_secs(
            workbench_core::SANDBOX_CREDENTIAL_STARTUP_MARGIN_SECS,
        ));
        if verifier.max_lifetime() != required_lifetime {
            return Err(Error::Config(format!(
                "model gateway credential lifetime must equal {} seconds for the sandbox wall-clock limit and startup margin",
                required_lifetime.as_secs()
            )));
        }
        Ok(Self {
            sandbox,
            verifier,
            gateway_url,
            provider,
            model,
            limits,
            credential_lifetime: required_lifetime,
        })
    }

    #[tracing::instrument(
        name = "opencode.execution",
        skip_all,
        fields(
            workbench.attempt.id = %scope.attempt_id,
            workbench.project.id = %scope.project_id,
            workbench.org.id = %scope.org_id,
            workbench.model.provider = %self.provider,
            workbench.model.name = %self.model,
            workbench.outcome = tracing::field::Empty,
        )
    )]
    async fn run(
        &self,
        request: &GenerationRequest,
        dir: &Path,
        scope: AttemptScope,
    ) -> workbench_core::Result<GeneratedProject> {
        let agent_span = tracing::Span::current();
        let now = Utc::now().timestamp();
        let token = self.verifier.issue(
            AttemptCredentialClaims::new(
                scope,
                now.saturating_add(self.credential_lifetime.as_secs() as i64),
            ),
            now,
        )?;
        let mut environment = BTreeMap::new();
        environment.insert("OPENAI_API_KEY".into(), token.clone());
        environment.insert("OPENAI_BASE_URL".into(), self.gateway_url.clone());
        let sandbox_request =
            SandboxRequest::new(self.limits.clone(), environment).map_err(sandbox_error)?;
        let start_span = tracing::info_span!(
            "sandbox.start",
            workbench.attempt.id = %scope.attempt_id,
            workbench.project.id = %scope.project_id,
            workbench.org.id = %scope.org_id,
            workbench.outcome = tracing::field::Empty,
        );
        let session = match self
            .sandbox
            .start(sandbox_request)
            .instrument(start_span.clone())
            .await
        {
            Ok(session) => {
                start_span.record("workbench.outcome", "success");
                session
            }
            Err(error) => {
                start_span.record("workbench.outcome", "failed");
                agent_span.record("workbench.outcome", "failed");
                start_span.record("otel.status_code", "error");
                agent_span.record("otel.status_code", "error");
                return Err(sandbox_error(error));
            }
        };
        let mut session = SandboxSessionGuard::new(Arc::clone(&self.sandbox), session);
        let sandbox_session = session.session().clone();
        let outcome = async {
            let mut files = read_project_tree(dir, &self.limits)?;
            let prompt = format!(
                "{}\n\nProject name: {}\n\n{}\n\nWhen done, write a complete snapshot of the project and `.workbench-output.json`. The index must be JSON with `version: 1` and `agent_result` containing required `decisions` and `spec_mismatches` arrays.",
                request.prompt,
                request.name.as_deref().unwrap_or("app"),
                if request.result_contract.is_empty() {
                    workbench_core::AGENT_RESULT_CONTRACT
                } else {
                    &request.result_contract
                }
            );
            files.push(SandboxFile::new(PROMPT_PATH, prompt.into_bytes()).map_err(sandbox_error)?);
            let opencode_config = serde_json::json!({
                "$schema": "https://opencode.ai/config.json",
                "model": format!("{}/{}", self.provider, self.model),
                "provider": {
                    (self.provider.as_str()): {
                        "npm": "@ai-sdk/openai-compatible",
                        "name": self.provider,
                        "models": {(self.model.as_str()): {"name": self.model}},
                        "options": {
                            "baseURL": self.gateway_url.clone(),
                            "apiKey": "{env:OPENAI_API_KEY}"
                        }
                    }
                }
            });
            files.push(
                SandboxFile::new(OPENCODE_CONFIG_PATH, serde_json::to_vec(&opencode_config).unwrap())
                    .map_err(sandbox_error)?,
            );
            self.limits.validate_tree(&files).map_err(sandbox_error)?;
            self.sandbox.transfer(&sandbox_session, &files).await.map_err(sandbox_error)?;
            let selected_model = format!("{}/{}", self.provider, self.model);
            let command = SandboxCommand::new(
                "opencode",
                [
                    "run",
                    "--model",
                    selected_model.as_str(),
                    "--file",
                    PROMPT_PATH,
                    "Implement the requirements in .workbench/prompt.txt and write the complete output index described there.",
                ],
            )
            .map_err(sandbox_error)?;
            let execution_span = tracing::info_span!(
                "opencode.run",
                workbench.attempt.id = %scope.attempt_id,
                workbench.project.id = %scope.project_id,
                workbench.org.id = %scope.org_id,
                workbench.model.provider = %self.provider,
                workbench.model.name = %self.model,
                workbench.exit_code = tracing::field::Empty,
                workbench.outcome = tracing::field::Empty,
            );
            let execution = self
                .sandbox
                .execute(&sandbox_session, command)
                .instrument(execution_span.clone())
                .await
                .map_err(|error| {
                    execution_span.record("workbench.outcome", "failed");
                    execution_span.record("otel.status_code", "error");
                    sandbox_error(error)
                })?;
            execution_span.record("workbench.exit_code", execution.exit_code);
            if execution.exit_code != 0 {
                execution_span.record("workbench.outcome", "failed");
                execution_span.record("otel.status_code", "error");
                return Err(Error::Agent(format!("opencode exited with code {}", execution.exit_code)));
            }
            execution_span.record("workbench.outcome", "success");
            let output = self.sandbox.collect(&sandbox_session).await.map_err(sandbox_error)?;
            if contains_credential(&output.files, &token) {
                return Err(Error::Agent("sandbox output contains the gateway credential".into()));
            }
            install_output(dir, output.files, &self.limits)
        }
        .await;
        let cleanup_span = tracing::info_span!(
            "sandbox.cleanup",
            workbench.attempt.id = %scope.attempt_id,
            workbench.project.id = %scope.project_id,
            workbench.org.id = %scope.org_id,
            workbench.outcome = tracing::field::Empty,
        );
        let cleanup = session.destroy().instrument(cleanup_span.clone()).await;
        cleanup_span.record(
            "workbench.outcome",
            if cleanup.is_ok() { "success" } else { "failed" },
        );
        if cleanup.is_err() {
            cleanup_span.record("otel.status_code", "error");
        }
        let outcome = outcome.and_then(|project| cleanup.map(|()| project));
        agent_span.record(
            "workbench.outcome",
            if outcome.is_ok() { "success" } else { "failed" },
        );
        if outcome.is_err() {
            agent_span.record("otel.status_code", "error");
        }
        outcome
    }
}

fn contains_credential(files: &[SandboxFile], credential: &str) -> bool {
    !credential.is_empty()
        && files.iter().any(|file| {
            file.contents()
                .windows(credential.len())
                .any(|bytes| bytes == credential.as_bytes())
        })
}

#[async_trait]
impl Agent for OpencodeAgent {
    fn name(&self) -> &'static str {
        "opencode"
    }

    async fn generate(
        &self,
        request: &GenerationRequest,
        dir: &Path,
        scope: AttemptScope,
    ) -> workbench_core::Result<GeneratedProject> {
        self.run(request, dir, scope).await
    }
}

fn sandbox_error(error: SandboxError) -> Error {
    Error::Agent(format!("sandbox operation failed: {error}"))
}

struct SandboxSessionGuard {
    sandbox: Arc<dyn Sandbox>,
    session: Option<workbench_core::SandboxSession>,
}

impl SandboxSessionGuard {
    fn new(sandbox: Arc<dyn Sandbox>, session: workbench_core::SandboxSession) -> Self {
        Self {
            sandbox,
            session: Some(session),
        }
    }

    fn session(&self) -> &workbench_core::SandboxSession {
        self.session.as_ref().expect("session guard is active")
    }

    async fn destroy(&mut self) -> workbench_core::Result<()> {
        let Some(session) = self.session.take() else {
            return Ok(());
        };
        self.sandbox.destroy(session).await.map_err(|error| {
            tracing::error!(target: "workbench::sandbox", error = %error, "failed to destroy sandbox session");
            sandbox_error(error)
        })
    }
}

impl Drop for SandboxSessionGuard {
    fn drop(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        let sandbox = Arc::clone(&self.sandbox);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = sandbox.destroy(session).await {
                    tracing::error!(target: "workbench::sandbox", error = %error, "failed to destroy cancelled sandbox session");
                }
            });
        }
    }
}

fn read_project_tree(
    root: &Path,
    limits: &SandboxLimits,
) -> workbench_core::Result<Vec<SandboxFile>> {
    fn visit(
        root: &Path,
        current: &Path,
        limits: &SandboxLimits,
        total_bytes: &mut u64,
        files: &mut Vec<SandboxFile>,
    ) -> workbench_core::Result<()> {
        for entry in std::fs::read_dir(current)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .map_err(|error| Error::Agent(error.to_string()))?;
            if relative == Path::new(OUTPUT_INDEX_PATH) || relative == Path::new(PROMPT_PATH) {
                return Err(Error::Agent(format!(
                    "repository contains a reserved sandbox path: {}",
                    relative.display()
                )));
            }
            if relative
                .components()
                .next()
                .is_some_and(|part| part.as_os_str() == ".git" || part.as_os_str() == ".opencode")
            {
                continue;
            }
            let metadata = std::fs::symlink_metadata(&path)?;
            if metadata.file_type().is_symlink() {
                return Err(Error::Agent(format!(
                    "repository contains a symlink: {}",
                    relative.display()
                )));
            }
            if metadata.is_dir() {
                visit(root, &path, limits, total_bytes, files)?;
            } else if metadata.is_file() {
                *total_bytes = total_bytes.saturating_add(metadata.len());
                if *total_bytes > limits.archive_bytes() {
                    return Err(Error::Agent(
                        "repository exceeds the sandbox archive byte limit".into(),
                    ));
                }
                if files.len() >= limits.archive_files() {
                    return Err(Error::Agent(
                        "repository exceeds the sandbox archive file limit".into(),
                    ));
                }
                files.push(
                    SandboxFile::new(relative, std::fs::read(&path)?)
                        .map_err(sandbox_error)?
                        .with_mode(file_mode(&metadata)),
                );
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    let mut total_bytes = 0;
    visit(root, root, limits, &mut total_bytes, &mut files)?;
    Ok(files)
}

#[cfg(unix)]
fn file_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn file_mode(_: &std::fs::Metadata) -> u32 {
    0o644
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputIndex {
    version: u8,
    agent_result: AgentResult,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictManifest {
    name: String,
    kind: AppKind,
    entry: String,
    #[serde(default)]
    description: Option<String>,
}

fn install_output(
    dir: &Path,
    files: Vec<SandboxFile>,
    limits: &SandboxLimits,
) -> workbench_core::Result<GeneratedProject> {
    limits.validate_tree(&files).map_err(sandbox_error)?;
    let mut by_path = BTreeMap::new();
    for file in files {
        let path = file.path().to_path_buf();
        if by_path.insert(path.clone(), file).is_some() {
            return Err(Error::Agent(format!(
                "sandbox returned duplicate file {}",
                path.display()
            )));
        }
    }
    let index_file = by_path
        .remove(Path::new(OUTPUT_INDEX_PATH))
        .ok_or_else(|| Error::Agent("sandbox output is missing .workbench-output.json".into()))?;
    let index: OutputIndex = serde_json::from_slice(index_file.contents())
        .map_err(|error| Error::Agent(format!("invalid sandbox output index: {error}")))?;
    if index.version != 1 {
        return Err(Error::Agent(
            "unsupported sandbox output index version".into(),
        ));
    }
    by_path.remove(Path::new(PROMPT_PATH));
    by_path.retain(|path, _| {
        path.components()
            .next()
            .is_none_or(|part| part.as_os_str() != ".opencode")
    });
    let manifest_file = by_path
        .get(Path::new("app.json"))
        .ok_or_else(|| Error::Agent("sandbox output is missing app.json".into()))?;
    let strict: StrictManifest = serde_json::from_slice(manifest_file.contents())
        .map_err(|error| Error::Agent(format!("invalid app.json: {error}")))?;
    let entry = safe_relative_path(&strict.entry)
        .ok_or_else(|| Error::Agent("app.json entry must be a safe relative path".into()))?;
    if !by_path.contains_key(&entry) {
        return Err(Error::Agent(format!(
            "app.json entry {} is missing",
            strict.entry
        )));
    }
    if strict.name.trim().is_empty() {
        return Err(Error::Agent("app.json name must not be empty".into()));
    }
    let manifest = Manifest {
        name: strict.name,
        kind: strict.kind,
        entry: strict.entry,
        description: strict.description,
    };

    let original_files = read_project_tree(dir, limits)?
        .into_iter()
        .map(|file| {
            (
                file.path().to_path_buf(),
                (file.contents().to_vec(), file.mode()),
            )
        })
        .collect::<BTreeMap<_, _>>();
    for existing in std::fs::read_dir(dir)? {
        let existing = existing?;
        let path = existing.path();
        if existing.file_name() == ".git" {
            continue;
        }
        if existing.file_type()?.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
    }
    for (relative, file) in &by_path {
        let destination = dir.join(relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&destination, file.contents())?;
        let mode = original_files
            .get(relative)
            .filter(|(contents, _)| contents.as_slice() == file.contents())
            .map(|(_, mode)| *mode)
            .unwrap_or(0o644);
        set_file_mode(&destination, mode)?;
    }
    Ok(GeneratedProject {
        dir: dir.to_path_buf(),
        manifest,
        result: index.agent_result,
        app_spec: workbench_core::AppSpec::default(),
    })
}

fn safe_relative_path(value: &str) -> Option<PathBuf> {
    let path = Path::new(value);
    if value.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        None
    } else {
        Some(path.to_path_buf())
    }
}

#[cfg(unix)]
fn set_file_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_file_mode(_: &Path, _: u32) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, sync::Arc, time::Duration};
    use uuid::Uuid;
    use workbench_core::{
        testing::FakeSandbox, Agent, AgentResult, AppKind, AttemptCredentialClaims,
        AttemptCredentialVerifier, AttemptScope, GenerationRequest, HmacAttemptCredentialVerifier,
        SandboxError, SandboxFile, SandboxLimits,
    };

    fn limits() -> SandboxLimits {
        SandboxLimits::new(
            1_000,
            1024,
            1024,
            10,
            Duration::from_secs(workbench_core::DEFAULT_SANDBOX_WALL_CLOCK_SECS),
            1024,
            20,
        )
        .unwrap()
    }

    fn verifier() -> Arc<HmacAttemptCredentialVerifier> {
        Arc::new(
            HmacAttemptCredentialVerifier::with_max_lifetime(
                vec![7; 32],
                Duration::from_secs(workbench_core::SANDBOX_CREDENTIAL_LIFETIME_SECS),
            )
            .unwrap(),
        )
    }

    fn scope() -> AttemptScope {
        AttemptScope {
            attempt_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            org_id: Uuid::new_v4(),
        }
    }

    fn output_files() -> Vec<SandboxFile> {
        output_files_with_manifest(
            br#"{"name":"demo","kind":"static","entry":"index.html","description":null}"#,
        )
    }

    fn output_files_with_manifest(manifest: &[u8]) -> Vec<SandboxFile> {
        let project_files = vec![
            ("app.json", manifest.to_vec()),
            (
                "workbench.app.toml",
                b"version = 1\nkind = \"static\"\nport = 8080\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n".to_vec(),
            ),
            ("index.html", b"<!doctype html><title>ok</title>".to_vec()),
            (
                "extra.txt",
                b"unlisted files belong to the collected snapshot".to_vec(),
            ),
        ];
        let index = serde_json::json!({
            "version": 1,
            "agent_result": {"decisions": [], "spec_mismatches": []}
        });
        project_files
            .into_iter()
            .map(|(path, contents)| SandboxFile::new(path, contents).unwrap())
            .chain(std::iter::once(
                SandboxFile::new(
                    ".workbench-output.json",
                    serde_json::to_vec(&index).unwrap(),
                )
                .unwrap(),
            ))
            .collect()
    }

    fn agent(sandbox: Arc<FakeSandbox>) -> OpencodeAgent {
        agent_with_verifier(sandbox, verifier())
    }

    fn agent_with_verifier(
        sandbox: Arc<FakeSandbox>,
        verifier: Arc<dyn AttemptCredentialVerifier>,
    ) -> OpencodeAgent {
        OpencodeAgent::new(
            sandbox,
            verifier,
            "http://workbench:8787/model-gateway/v1",
            "provider",
            "openai/test-model",
            limits(),
        )
        .unwrap()
    }

    fn sandbox_with_files(files: Vec<SandboxFile>) -> Arc<FakeSandbox> {
        let sandbox = FakeSandbox::new();
        sandbox.set_output(files);
        sandbox
    }

    fn request() -> GenerationRequest {
        GenerationRequest {
            prompt: "create a green page; $(touch /tmp/pwned)".into(),
            name: Some("demo".into()),
            result_contract: "Return both arrays".into(),
        }
    }

    struct MarkerVerifier;

    impl AttemptCredentialVerifier for MarkerVerifier {
        fn max_lifetime(&self) -> Duration {
            Duration::from_secs(workbench_core::SANDBOX_CREDENTIAL_LIFETIME_SECS)
        }

        fn issue(&self, _: AttemptCredentialClaims, _: i64) -> workbench_core::Result<String> {
            Ok("gateway token marker".into())
        }

        fn verify(&self, _: &str, _: i64) -> workbench_core::Result<AttemptCredentialClaims> {
            Err(workbench_core::Error::Config(
                "unused verifier method".into(),
            ))
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn sandbox_and_opencode_spans_omit_prompt_and_gateway_token() {
        let telemetry = crate::model_gateway::tests::span_telemetry();
        let sandbox = sandbox_with_files(output_files());
        let root = tempfile::tempdir().unwrap();
        let request = GenerationRequest {
            prompt: "private prompt marker".into(),
            name: Some("demo".into()),
            result_contract: "Return both arrays".into(),
        };
        agent_with_verifier(sandbox, Arc::new(MarkerVerifier))
            .generate(&request, root.path(), scope())
            .await
            .unwrap();

        telemetry.provider.force_flush().unwrap();
        let spans = telemetry.exporter.get_finished_spans().unwrap();
        let expected = [
            "opencode.execution",
            "sandbox.start",
            "opencode.run",
            "sandbox.cleanup",
        ];
        for name in expected {
            let span = spans
                .iter()
                .find(|span| span.name == name)
                .unwrap_or_else(|| panic!("missing span {name}"));
            crate::model_gateway::tests::assert_safe_attributes(span);
            crate::model_gateway::tests::assert_safe_events(span);
        }
    }

    #[tokio::test]
    async fn successful_output_is_validated_written_and_uses_data_prompt() {
        let sandbox = sandbox_with_files(output_files());
        let root = tempfile::tempdir().unwrap();
        let expected_scope = scope();
        let output = agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), expected_scope)
            .await
            .unwrap();

        assert_eq!(output.manifest.name, "demo");
        assert_eq!(output.manifest.kind, AppKind::Static);
        assert_eq!(output.result, AgentResult::empty());
        assert_eq!(
            tokio::fs::read(root.path().join("index.html"))
                .await
                .unwrap(),
            b"<!doctype html><title>ok</title>"
        );
        assert_eq!(
            std::fs::read(root.path().join("extra.txt")).unwrap(),
            b"unlisted files belong to the collected snapshot"
        );
        let command = sandbox.command().unwrap();
        assert_eq!(command.program(), "opencode");
        assert_eq!(command.args(), [
            "run",
            "--model",
            "provider/openai/test-model",
            "--file",
            PROMPT_PATH,
            "Implement the requirements in .workbench/prompt.txt and write the complete output index described there.",
        ]);
        let files = sandbox.transferred_files();
        assert!(files
            .iter()
            .any(|file| file.path() == Path::new(OPENCODE_CONFIG_PATH)));
        assert!(files
            .iter()
            .any(|file| file.path() == Path::new(".workbench/prompt.txt")));
        let prompt = files
            .iter()
            .find(|file| file.path() == Path::new(".workbench/prompt.txt"))
            .unwrap();
        assert!(String::from_utf8_lossy(prompt.contents()).contains("$(touch /tmp/pwned)"));
        let request = sandbox.start_request().unwrap();
        let env = request.environment();
        assert_eq!(
            env.get("OPENAI_BASE_URL").unwrap(),
            "http://workbench:8787/model-gateway/v1"
        );
        let token = env.get("OPENAI_API_KEY").unwrap();
        assert!(!command
            .args()
            .iter()
            .any(|argument| argument.contains(token)));
        assert!(files.iter().all(|file| !file
            .contents()
            .windows(token.len())
            .any(|bytes| bytes == token.as_bytes())));
        let claims = verifier()
            .verify(token, chrono::Utc::now().timestamp())
            .unwrap();
        assert_eq!(claims.attempt, expected_scope.attempt_id);
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn invalid_manifest_is_rejected_without_writing_output() {
        let files = output_files_with_manifest(
            br#"{"name":"demo","kind":"static","entry":"../outside","description":null}"#,
        );
        let sandbox = sandbox_with_files(files);
        let root = tempfile::tempdir().unwrap();
        let result = agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), scope())
            .await;
        assert!(result.is_err());
        assert!(!root.path().join("index.html").exists());
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn timeout_destroys_session() {
        let sandbox = sandbox_with_files(output_files());
        sandbox.fail_execute(SandboxError::Timeout);
        let root = tempfile::tempdir().unwrap();
        let result = agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), scope())
            .await;
        assert!(result.is_err());
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn nonzero_exit_destroys_session() {
        let sandbox = sandbox_with_files(output_files());
        sandbox.fail_execute(SandboxError::NonZeroExit { code: 9 });
        let root = tempfile::tempdir().unwrap();
        let result = agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), scope())
            .await;
        assert!(result.is_err());
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn nonzero_execution_result_is_rejected() {
        let sandbox = sandbox_with_files(output_files());
        sandbox.set_execute_exit_code(9);
        let root = tempfile::tempdir().unwrap();
        let error = agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), scope())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("exited with code 9"));
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn partial_output_is_rejected_without_writing_files() {
        let mut files = output_files();
        files.retain(|file| file.path() != Path::new("index.html"));
        let sandbox = sandbox_with_files(files);
        let root = tempfile::tempdir().unwrap();
        assert!(agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), scope())
            .await
            .is_err());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn collect_failure_destroys_the_session() {
        let sandbox = sandbox_with_files(output_files());
        sandbox.fail_collect(SandboxError::Unavailable("collect failed".into()));
        let root = tempfile::tempdir().unwrap();
        assert!(agent(Arc::clone(&sandbox))
            .generate(&request(), root.path(), scope())
            .await
            .is_err());
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[tokio::test]
    async fn dropping_session_guard_schedules_destroy() {
        let sandbox = FakeSandbox::new();
        let request = SandboxRequest::new(limits(), BTreeMap::new()).unwrap();
        let session = sandbox.start(request).await.unwrap();
        drop(SandboxSessionGuard::new(sandbox.clone(), session));
        tokio::task::yield_now().await;
        assert!(sandbox
            .lifecycle()
            .iter()
            .any(|(call, _)| *call == "destroy"));
    }

    #[test]
    fn credential_lifetime_must_cover_sandbox_deadline_and_margin() {
        let short = Arc::new(HmacAttemptCredentialVerifier::new(vec![7; 32]).unwrap());
        let result = OpencodeAgent::new(
            FakeSandbox::new(),
            short,
            "http://workbench:8787/model-gateway/v1",
            "provider",
            "model",
            limits(),
        );
        assert!(result
            .err()
            .unwrap()
            .to_string()
            .contains("credential lifetime"));
    }

    #[test]
    fn output_with_gateway_credential_is_rejected() {
        let files = vec![SandboxFile::new("leak.txt", b"prefix secret suffix".to_vec()).unwrap()];
        assert!(contains_credential(&files, "secret"));
        assert!(!contains_credential(&files, "another-secret"));
    }

    #[test]
    fn sandbox_paths_reject_git_traversal_and_reserved_files() {
        for path in [".git/config", "../outside"] {
            let result = SandboxFile::new(path, Vec::new());
            assert!(result.is_err(), "{path}");
        }
    }

    #[test]
    fn repository_reserved_paths_are_rejected_by_name() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(OUTPUT_INDEX_PATH), b"reserved").unwrap();
        let error = read_project_tree(root.path(), &limits())
            .unwrap_err()
            .to_string();
        assert!(error.contains(OUTPUT_INDEX_PATH));
    }

    #[test]
    fn repository_archive_limit_is_enforced() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("large.txt"), b"more than one byte").unwrap();
        let small = SandboxLimits::new(1, 1, 1, 1, Duration::from_secs(1), 1, 1).unwrap();
        assert!(read_project_tree(root.path(), &small)
            .unwrap_err()
            .to_string()
            .contains("byte limit"));
    }

    #[cfg(unix)]
    #[test]
    fn repository_symlink_is_rejected_with_its_path() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        symlink("outside", root.path().join("linked.txt")).unwrap();
        let error = read_project_tree(root.path(), &limits())
            .unwrap_err()
            .to_string();
        assert!(error.contains("symlink"));
        assert!(error.contains("linked.txt"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unchanged_files_keep_mode_and_new_files_default_to_0644() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let unchanged = b"<!doctype html><title>ok</title>";
        std::fs::write(root.path().join("index.html"), unchanged).unwrap();
        std::fs::set_permissions(
            root.path().join("index.html"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let files = output_files();
        agent(sandbox_with_files(files))
            .generate(&request(), root.path(), scope())
            .await
            .unwrap();
        assert_eq!(
            std::fs::metadata(root.path().join("index.html"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        assert_eq!(
            std::fs::metadata(root.path().join("extra.txt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
    }
}
