use crate::{Error, Result};
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_DATA_DIR: &str = ".workbench";
pub const DEFAULT_REPO_PREFIX: &str = "workbench-";
pub const DATA_DIR_ENV: &str = "WORKBENCH_DATA_DIR";
pub const FORGEJO_HOST_ENV: &str = "WORKBENCH_FORGEJO_HOST";
pub const FORGEJO_OWNER_ENV: &str = "WORKBENCH_FORGEJO_OWNER";
pub const FORGEJO_PREFIX_ENV: &str = "WORKBENCH_FORGEJO_REPO_PREFIX";
pub const FORGEJO_TOKEN_ENV: &str = "WORKBENCH_FORGEJO_TOKEN";
pub const MODEL_BASE_URL_ENV: &str = "WORKBENCH_MODEL_BASE_URL";
pub const MODEL_NAME_ENV: &str = "WORKBENCH_MODEL";
pub const MODEL_API_KEY_ENV: &str = "WORKBENCH_MODEL_API_KEY";
pub const MODEL_TIMEOUT_ENV: &str = "WORKBENCH_MODEL_TIMEOUT";
pub const DEFAULT_MODEL_TIMEOUT_SECS: u64 = 60;

/// Forgejo settings. `owner` is the organization that owns generated
/// repositories; the token is deliberately unreadable through `Debug` so a
/// logged config cannot leak it.
#[derive(Clone)]
pub struct ForgejoConfig {
    host: String,
    owner: String,
    repo_prefix: String,
    token: String,
}

impl ForgejoConfig {
    pub fn new(
        host: impl Into<String>,
        owner: impl Into<String>,
        repo_prefix: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into().trim_end_matches('/').to_string(),
            owner: owner.into(),
            repo_prefix: repo_prefix.into(),
            token: token.into(),
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn repo_prefix(&self) -> &str {
        &self.repo_prefix
    }

    pub fn token(&self) -> &str {
        &self.token
    }
}

impl fmt::Debug for ForgejoConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgejoConfig")
            .field("host", &self.host)
            .field("owner", &self.owner)
            .field("repo_prefix", &self.repo_prefix)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// OpenAI-compatible chat model settings. The key is deliberately unreadable
/// through `Debug` so a logged config cannot leak it.
#[derive(Clone)]
pub struct ModelConfig {
    base_url: String,
    model: String,
    api_key: String,
    timeout: Duration,
}

impl ModelConfig {
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
        timeout: Duration,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key: api_key.into(),
            timeout,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

impl fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &"<redacted>")
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Runtime configuration read once at startup.
#[derive(Clone, Debug)]
pub struct Config {
    data_dir: PathBuf,
    forgejo: Option<ForgejoConfig>,
    model: Option<ModelConfig>,
}

/// Reads the model settings. All three required variables must be present or
/// absent together; a partial set is a startup error rather than a silently
/// disabled chat.
fn model_config(lookup: &impl Fn(&str) -> Option<String>) -> Result<Option<ModelConfig>> {
    match (
        lookup(MODEL_BASE_URL_ENV),
        lookup(MODEL_NAME_ENV),
        lookup(MODEL_API_KEY_ENV),
    ) {
        (None, None, None) => Ok(None),
        (Some(base_url), Some(model), Some(api_key)) => {
            let timeout = match lookup(MODEL_TIMEOUT_ENV) {
                None => Duration::from_secs(DEFAULT_MODEL_TIMEOUT_SECS),
                Some(value) => {
                    let secs = value.parse::<u64>().map_err(|_| {
                        Error::Config(format!(
                            "{MODEL_TIMEOUT_ENV} must be a whole number of seconds"
                        ))
                    })?;
                    if secs == 0 {
                        return Err(Error::Config(format!(
                            "{MODEL_TIMEOUT_ENV} must be greater than zero"
                        )));
                    }
                    Duration::from_secs(secs)
                }
            };
            Ok(Some(ModelConfig::new(base_url, model, api_key, timeout)))
        }
        _ => Err(Error::Config(format!(
            "{MODEL_BASE_URL_ENV}, {MODEL_NAME_ENV}, and {MODEL_API_KEY_ENV} must be set together"
        ))),
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Builds a config from a lookup function so tests do not mutate the
    /// process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let non_empty = |key: &str| {
            lookup(key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };

        let data_dir = non_empty(DATA_DIR_ENV).unwrap_or_else(|| DEFAULT_DATA_DIR.to_string());
        let repo_prefix =
            non_empty(FORGEJO_PREFIX_ENV).unwrap_or_else(|| DEFAULT_REPO_PREFIX.to_string());
        let model = model_config(&non_empty)?;

        let Some(host) = non_empty(FORGEJO_HOST_ENV) else {
            return Ok(Self {
                data_dir: PathBuf::from(data_dir),
                forgejo: None,
                model,
            });
        };
        let owner = non_empty(FORGEJO_OWNER_ENV).ok_or_else(|| {
            Error::Config(format!(
                "{FORGEJO_OWNER_ENV} must be set when {FORGEJO_HOST_ENV} is set"
            ))
        })?;
        let token = non_empty(FORGEJO_TOKEN_ENV).ok_or_else(|| {
            Error::Config(format!(
                "{FORGEJO_TOKEN_ENV} must be set when {FORGEJO_HOST_ENV} is set"
            ))
        })?;

        Ok(Self {
            data_dir: PathBuf::from(data_dir),
            forgejo: Some(ForgejoConfig::new(host, owner, repo_prefix, token)),
            model,
        })
    }

    /// Local, credential-free configuration rooted at `data_dir`.
    pub fn local(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            forgejo: None,
            model: None,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn forgejo(&self) -> Option<&ForgejoConfig> {
        self.forgejo.as_ref()
    }

    pub fn model(&self) -> Option<&ModelConfig> {
        self.model.as_ref()
    }

    pub fn paths(&self) -> Paths {
        Paths::new(self.data_dir.clone())
    }

    /// Verifies the `git` binary this process would run.
    pub fn check_git(&self) -> Result<()> {
        let path = std::env::var_os("PATH");
        check_git_available_with_path(path.as_deref())
    }
}

/// Everything the pipeline writes lives in one data directory. Worktrees,
/// builds, and deployments are siblings so a worktree commit can never pick up
/// pipeline output.
#[derive(Debug, Clone)]
pub struct Paths {
    data_dir: PathBuf,
}

impl Paths {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("workbench.db")
    }

    pub fn repos_dir(&self) -> PathBuf {
        self.data_dir.join("repos")
    }

    pub fn worktrees_dir(&self) -> PathBuf {
        self.data_dir.join("worktrees")
    }

    pub fn builds_dir(&self) -> PathBuf {
        self.data_dir.join("builds")
    }

    pub fn deployments_dir(&self) -> PathBuf {
        self.data_dir.join("deployments")
    }

    pub fn askpass_path(&self) -> PathBuf {
        self.data_dir.join("git-askpass.sh")
    }

    pub fn create_all(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        for dir in [
            self.repos_dir(),
            self.worktrees_dir(),
            self.builds_dir(),
            self.deployments_dir(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

pub fn check_git_available() -> Result<()> {
    let path = std::env::var_os("PATH");
    check_git_available_with_path(path.as_deref())
}

/// Probes `git --version` with an explicit `PATH`, so a caller can prove the
/// failure mode without touching the process environment.
pub fn check_git_available_with_path(path: Option<&OsStr>) -> Result<()> {
    let mut command = std::process::Command::new("git");
    command.arg("--version");
    if let Some(path) = path {
        command.env("PATH", path);
    }
    match command.output() {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(Error::Config(format!(
            "git is not usable: `git --version` exited with {}",
            output.status
        ))),
        Err(err) => Err(Error::Config(format!(
            "git binary is required but could not be run: {err}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config_with(pairs: &[(&str, &str)]) -> Result<Config> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        Config::from_lookup(|key| map.get(key).cloned())
    }

    #[test]
    fn defaults_to_local_mode_in_dot_workbench() {
        let config = config_with(&[]).unwrap();
        assert_eq!(config.data_dir(), Path::new(DEFAULT_DATA_DIR));
        assert!(config.forgejo().is_none());
    }

    #[test]
    fn local_mode_ignores_unset_forgejo_variables() {
        let config = config_with(&[(DATA_DIR_ENV, "/srv/workbench")]).unwrap();
        assert_eq!(config.data_dir(), Path::new("/srv/workbench"));
        assert!(config.forgejo().is_none());
    }

    #[test]
    fn forgejo_mode_applies_the_repo_prefix_default() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test/"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ])
        .unwrap();
        let forgejo = config.forgejo().unwrap();
        assert_eq!(forgejo.host(), "https://code.example.test");
        assert_eq!(forgejo.owner(), "acme");
        assert_eq!(forgejo.repo_prefix(), DEFAULT_REPO_PREFIX);
    }

    #[test]
    fn forgejo_mode_accepts_an_explicit_prefix() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_PREFIX_ENV, "app-"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ])
        .unwrap();
        assert_eq!(config.forgejo().unwrap().repo_prefix(), "app-");
    }

    #[test]
    fn host_without_owner_is_rejected() {
        let err = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ])
        .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(FORGEJO_OWNER_ENV));
    }

    #[test]
    fn host_without_token_is_rejected() {
        let err = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
        ])
        .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(FORGEJO_TOKEN_ENV));
    }

    #[test]
    fn token_is_redacted_from_debug_output() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "super-secret-token"),
        ])
        .unwrap();
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("super-secret-token"), "{rendered}");
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn model_is_absent_by_default() {
        let config = config_with(&[]).unwrap();
        assert!(config.model().is_none());
        assert!(Config::local("/tmp/workbench").model().is_none());
    }

    #[test]
    fn complete_model_config_is_read() {
        let config = config_with(&[
            (MODEL_BASE_URL_ENV, "https://ai.example.test/v1/"),
            (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
            (MODEL_API_KEY_ENV, "super-secret-key"),
        ])
        .unwrap();
        let model = config.model().unwrap();
        assert_eq!(model.base_url(), "https://ai.example.test/v1");
        assert_eq!(model.model(), "deepseek-v4.1-flash");
        assert_eq!(
            model.timeout(),
            Duration::from_secs(DEFAULT_MODEL_TIMEOUT_SECS)
        );
    }

    #[test]
    fn partial_model_config_is_rejected() {
        let err = config_with(&[
            (MODEL_BASE_URL_ENV, "https://ai.example.test/v1"),
            (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
        ])
        .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(MODEL_API_KEY_ENV));
    }

    #[test]
    fn model_key_is_redacted_from_debug_output() {
        let config = config_with(&[
            (MODEL_BASE_URL_ENV, "https://ai.example.test/v1"),
            (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
            (MODEL_API_KEY_ENV, "super-secret-key"),
        ])
        .unwrap();
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("super-secret-key"), "{rendered}");
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn model_timeout_must_be_positive_number() {
        for value in ["soon", "0"] {
            let err = config_with(&[
                (MODEL_BASE_URL_ENV, "https://ai.example.test/v1"),
                (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
                (MODEL_API_KEY_ENV, "super-secret-key"),
                (MODEL_TIMEOUT_ENV, value),
            ])
            .unwrap_err();
            assert!(matches!(err, Error::Config(_)), "{value}: {err}");
        }
    }

    #[test]
    fn every_path_lives_in_the_data_directory() {
        let paths = Paths::new("/srv/workbench");
        let data_dir = Path::new("/srv/workbench");
        let worktrees = paths.worktrees_dir();

        for path in [
            paths.db_path(),
            paths.repos_dir(),
            paths.worktrees_dir(),
            paths.builds_dir(),
            paths.deployments_dir(),
            paths.askpass_path(),
        ] {
            assert!(path.starts_with(data_dir), "{path:?} escaped the data dir");
        }

        for path in [
            paths.db_path(),
            paths.repos_dir(),
            paths.builds_dir(),
            paths.deployments_dir(),
            paths.askpass_path(),
        ] {
            assert!(
                !path.starts_with(&worktrees),
                "{path:?} must not live inside the worktrees directory"
            );
        }
    }

    #[test]
    fn create_all_creates_the_layout() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("data"));
        paths.create_all().unwrap();
        for path in [
            paths.repos_dir(),
            paths.worktrees_dir(),
            paths.builds_dir(),
            paths.deployments_dir(),
        ] {
            assert!(path.is_dir(), "{path:?} missing");
        }
    }

    #[test]
    fn missing_git_binary_is_a_config_error() {
        let empty = tempfile::tempdir().unwrap();
        let err = check_git_available_with_path(Some(empty.path().as_os_str())).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains("git"), "{err}");
    }

    #[test]
    fn installed_git_is_detected() {
        check_git_available().unwrap();
    }
}
