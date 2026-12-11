use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use workbench_core::{
    Agent, AgentResult, AppKind, AttemptCredentialClaims, AttemptCredentialVerifier, AttemptScope,
    Error, GeneratedProject, GenerationRequest, HmacAttemptCredentialVerifier, Manifest, Sandbox,
    SandboxCommand, SandboxError, SandboxFile, SandboxLimits, SandboxRequest,
};

const PROMPT_PATH: &str = ".workbench/prompt.txt";
const OUTPUT_INDEX_PATH: &str = ".workbench-output.json";

#[derive(Clone)]
/// Runs opencode in a disposable sandbox and validates its complete output tree.
pub struct OpencodeAgent {
    sandbox: Arc<dyn Sandbox>,
    verifier: Arc<dyn AttemptCredentialVerifier>,
    gateway_url: String,
    model: String,
    limits: SandboxLimits,
}

impl OpencodeAgent {
    /// Creates an agent that routes model requests through the configured gateway.
    pub fn new(
        sandbox: Arc<dyn Sandbox>,
        verifier: Arc<HmacAttemptCredentialVerifier>,
        gateway_url: impl Into<String>,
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
        let model = model.into();
        if model.trim().is_empty() {
            return Err(Error::Config("model gateway model must be set".into()));
        }
        Ok(Self {
            sandbox,
            verifier,
            gateway_url,
            model,
            limits,
        })
    }

    async fn run(
        &self,
        request: &GenerationRequest,
        dir: &Path,
        scope: AttemptScope,
    ) -> workbench_core::Result<GeneratedProject> {
        let now = Utc::now().timestamp();
        let token = self.verifier.issue(
            AttemptCredentialClaims::new(scope, now.saturating_add(300)),
            now,
        )?;
        let mut environment = BTreeMap::new();
        environment.insert("OPENAI_BASE_URL".into(), self.gateway_url.clone());
        environment.insert("OPENAI_API_KEY".into(), token);
        environment.insert("OPENCODE_MODEL".into(), self.model.clone());
        let sandbox_request =
            SandboxRequest::new(self.limits.clone(), environment).map_err(sandbox_error)?;
        let session = self
            .sandbox
            .start(sandbox_request)
            .await
            .map_err(sandbox_error)?;
        let outcome = async {
            let mut files = read_project_tree(dir, &self.limits)?;
            let prompt = format!(
                "{}\n\nProject name: {}\n\n{}\n\nWhen done, write a complete snapshot of the project and `.workbench-output.json`. The index must be JSON with `version: 1`, `files` (every regular project file except this index and `.workbench/prompt.txt`, each with `path` and lowercase SHA-256 `sha256`), and `agent_result` containing required `decisions` and `spec_mismatches` arrays.",
                request.prompt,
                request.name.as_deref().unwrap_or("app"),
                if request.result_contract.is_empty() {
                    workbench_core::AGENT_RESULT_CONTRACT
                } else {
                    &request.result_contract
                }
            );
            files.push(SandboxFile::new(PROMPT_PATH, prompt.into_bytes()).map_err(sandbox_error)?);
            self.limits.validate_tree(&files).map_err(sandbox_error)?;
            self.sandbox.transfer(&session, &files).await.map_err(sandbox_error)?;
            let command = SandboxCommand::new(
                "opencode",
                [
                    "run",
                    "--format",
                    "json",
                    "--file",
                    PROMPT_PATH,
                    "Implement the requirements in .workbench/prompt.txt and write the complete output index described there.",
                ],
            )
            .map_err(sandbox_error)?;
            let execution = self.sandbox.execute(&session, command).await.map_err(sandbox_error)?;
            if execution.exit_code != 0 {
                return Err(Error::Agent(format!("opencode exited with code {}", execution.exit_code)));
            }
            let output = self.sandbox.collect(&session).await.map_err(sandbox_error)?;
            install_output(dir, output.files, &self.limits)
        }
        .await;
        let cleanup = self.sandbox.destroy(session).await.map_err(sandbox_error);
        match (outcome, cleanup) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(project), Ok(())) => Ok(project),
        }
    }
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
                .is_some_and(|part| part.as_os_str() == ".git")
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
                    SandboxFile::new(relative, std::fs::read(&path)?).map_err(sandbox_error)?,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputIndex {
    version: u8,
    files: Vec<OutputFile>,
    agent_result: AgentResult,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputFile {
    path: PathBuf,
    sha256: String,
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
        file.validate().map_err(sandbox_error)?;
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
    let mut declared = BTreeSet::new();
    for item in &index.files {
        SandboxFile::new(&item.path, Vec::new()).map_err(sandbox_error)?;
        if item.path == Path::new(OUTPUT_INDEX_PATH)
            || item.path == Path::new(PROMPT_PATH)
            || !declared.insert(item.path.clone())
        {
            return Err(Error::Agent(format!(
                "invalid sandbox output path {}",
                item.path.display()
            )));
        }
    }
    by_path.remove(Path::new(PROMPT_PATH));
    let actual = by_path.keys().cloned().collect::<BTreeSet<_>>();
    if actual != declared {
        return Err(Error::Agent(
            "sandbox output is partial or contains undeclared files".into(),
        ));
    }
    for entry in &index.files {
        let file = by_path.get(&entry.path).expect("output index set checked");
        if hex_digest(file.contents()) != entry.sha256 {
            return Err(Error::Agent(format!(
                "sandbox output digest mismatch for {}",
                entry.path.display()
            )));
        }
    }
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
        std::fs::write(destination, file.contents())?;
    }
    Ok(GeneratedProject {
        dir: dir.to_path_buf(),
        manifest,
        result: index.agent_result,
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

fn hex_digest(contents: &[u8]) -> String {
    hex::encode(Sha256::digest(contents))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, sync::Arc, time::Duration};
    use uuid::Uuid;
    use workbench_core::{
        testing::FakeSandbox, Agent, AgentResult, AppKind, AttemptScope, GenerationRequest,
        HmacAttemptCredentialVerifier, SandboxError, SandboxFile, SandboxLimits,
    };

    fn limits() -> SandboxLimits {
        SandboxLimits::new(1_000, 1024, 1024, 10, Duration::from_secs(30), 1024, 20).unwrap()
    }

    fn verifier() -> Arc<HmacAttemptCredentialVerifier> {
        Arc::new(HmacAttemptCredentialVerifier::new(vec![7; 32]).unwrap())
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
            ("index.html", b"<!doctype html><title>ok</title>".to_vec()),
        ];
        let files = project_files
            .iter()
            .map(|(path, bytes)| serde_json::json!({"path": path, "sha256": hex_digest(bytes)}))
            .collect::<Vec<_>>();
        let index = serde_json::json!({
            "version": 1,
            "files": files,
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

    fn hex_digest(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(bytes))
    }

    fn agent(sandbox: Arc<FakeSandbox>) -> OpencodeAgent {
        OpencodeAgent::new(
            sandbox,
            verifier(),
            "http://workbench:8787/model-gateway/v1",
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
        let command = sandbox.command().unwrap();
        assert_eq!(command.program(), "opencode");
        assert_eq!(command.args(), [
            "run",
            "--format",
            "json",
            "--file",
            PROMPT_PATH,
            "Implement the requirements in .workbench/prompt.txt and write the complete output index described there.",
        ]);
        let files = sandbox.transferred_files();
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
}
