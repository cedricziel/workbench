//! Bounded cargo checks for a code workspace.

use async_trait::async_trait;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;
use workbench_core::{CheckKind, CheckResult, CheckRunner, Error, Result};

/// Default bound for one check.
pub const DEFAULT_CHECK_TIMEOUT: Duration = Duration::from_secs(600);
/// Output tail returned to a caller.
const MAX_OUTPUT_BYTES: usize = 32 * 1024;

/// Runs `cargo fmt`, `cargo clippy`, or `cargo test` with a fixed argv, a
/// scrubbed environment, and build output outside the checkout.
pub struct CargoChecker {
    timeout: Duration,
    locks: Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>,
}

impl CargoChecker {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            locks: Mutex::new(HashMap::new()),
        }
    }

    fn lock_for(&self, dir: &Path) -> Arc<AsyncMutex<()>> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Arc::clone(
            locks
                .entry(dir.to_path_buf())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }
}

fn args(check: CheckKind) -> &'static [&'static str] {
    match check {
        CheckKind::Fmt => &["fmt", "--all", "--", "--check"],
        CheckKind::Clippy => &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        CheckKind::Test => &["test", "--workspace"],
    }
}

/// Builds the child command. Only toolchain variables survive; secrets from the
/// server environment (database URL, forge token, model key, auth material) are
/// absent because the environment starts empty.
fn command_for(check: CheckKind, dir: &Path, target_dir: &Path) -> Command {
    let mut command = Command::new("cargo");
    command
        .current_dir(dir)
        .args(args(check))
        .env_clear()
        .env("TERM", "dumb")
        .env("CARGO_TARGET_DIR", target_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    const PASSED: &[&str] = &["PATH", "HOME", "CARGO_HOME", "RUSTUP_HOME"];
    for key in PASSED {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
}

fn tail(text: &str) -> (String, bool) {
    if text.len() <= MAX_OUTPUT_BYTES {
        return (text.to_string(), false);
    }
    let mut start = text.len() - MAX_OUTPUT_BYTES;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    (text[start..].to_string(), true)
}

async fn execute(command: Command, timeout: Duration, check: CheckKind) -> Result<CheckResult> {
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let started = Instant::now();
    let child = command
        .spawn()
        .map_err(|err| Error::Build(format!("could not start {}: {err}", check.as_str())))?;

    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
            combined.push_str(&String::from_utf8_lossy(&output.stderr));
            let (tail, truncated) = tail(&combined);
            Ok(CheckResult {
                check,
                exit_code: output.status.code().unwrap_or(-1),
                output: tail,
                truncated,
                timed_out: false,
                duration_ms: started.elapsed().as_millis() as u64,
            })
        }
        Ok(Err(err)) => Err(Error::Build(format!(
            "{} check failed to run: {err}",
            check.as_str()
        ))),
        Err(_) => Ok(CheckResult {
            check,
            exit_code: 124,
            output: format!(
                "{} check timed out after {} seconds",
                check.as_str(),
                timeout.as_secs()
            ),
            truncated: false,
            timed_out: true,
            duration_ms: started.elapsed().as_millis() as u64,
        }),
    }
}

#[async_trait]
impl CheckRunner for CargoChecker {
    async fn run(&self, dir: &Path, check: CheckKind, target_dir: &Path) -> Result<CheckResult> {
        let lock = self.lock_for(dir);
        let _guard = lock.lock().await;
        if let Some(parent) = target_dir.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        execute(command_for(check, dir, target_dir), self.timeout, check).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        dir
    }

    #[test]
    fn the_child_environment_has_no_secrets() {
        std::env::set_var("WORKBENCH_DATABASE_URL", "postgres://secret");
        std::env::set_var("WORKBENCH_FORGEJO_TOKEN", "secret-token");
        let command = command_for(
            CheckKind::Test,
            Path::new("/tmp/checkout"),
            Path::new("/tmp/target"),
        );
        let names: Vec<String> = command
            .get_envs()
            .filter_map(|(key, _)| key.to_str().map(str::to_string))
            .collect();
        for key in [
            "WORKBENCH_DATABASE_URL",
            "WORKBENCH_FORGEJO_TOKEN",
            "WORKBENCH_MODEL_API_KEY",
        ] {
            assert!(!names.iter().any(|name| name == key), "{key} leaked");
        }
    }

    #[tokio::test]
    async fn fmt_passes_on_a_formatted_crate() {
        let dir = project();
        let target = tempfile::tempdir().unwrap();
        let checker = CargoChecker::new(Duration::from_secs(120));
        let result = checker
            .run(dir.path(), CheckKind::Fmt, target.path())
            .await
            .unwrap();
        assert_eq!(result.exit_code, 0, "{}", result.output);
        assert!(!result.timed_out);
        assert!(!result.truncated);
    }

    #[tokio::test]
    async fn clippy_reports_a_warning_as_a_failure() {
        let dir = project();
        std::fs::write(
            dir.path().join("src/main.rs"),
            "fn main() {\n    let unused = 1;\n}\n",
        )
        .unwrap();
        let target = tempfile::tempdir().unwrap();
        let checker = CargoChecker::new(Duration::from_secs(300));
        let result = checker
            .run(dir.path(), CheckKind::Clippy, target.path())
            .await
            .unwrap();
        assert_ne!(result.exit_code, 0);
        assert!(result.output.contains("unused"), "{}", result.output);
    }

    #[tokio::test]
    async fn a_slow_check_is_killed_at_the_timeout() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("sleep 30");
        let result = execute(command, Duration::from_millis(100), CheckKind::Test)
            .await
            .unwrap();
        assert!(result.timed_out);
        assert_eq!(result.exit_code, 124);
    }

    #[test]
    fn output_is_cut_at_a_character_boundary() {
        let text = "é".repeat(MAX_OUTPUT_BYTES);
        let (output, truncated) = tail(&text);
        assert!(truncated);
        assert!(output.len() <= MAX_OUTPUT_BYTES);
        assert!(output.is_char_boundary(0));
    }
}
