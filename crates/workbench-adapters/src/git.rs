use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;
use workbench_core::util::redact;
use workbench_core::{RepoDiff, Result};

/// Git tracing variables are removed from every child process so a debug build
/// of the runtime cannot write commands, including headers, to a trace file.
pub const REMOVED_GIT_ENV: &[&str] = &[
    "GIT_TRACE",
    "GIT_TRACE_PACKET",
    "GIT_TRACE_SETUP",
    "GIT_TRACE_PERFORMANCE",
    "GIT_TRACE_CURL",
    "GIT_TRACE_CURL_NO_DATA",
    "GIT_TRACE_REDACT",
    "GIT_TRACE2",
    "GIT_TRACE2_BRIEF",
    "GIT_TRACE2_CONFIG_PARAMS",
    "GIT_TRACE2_DST_DEBUG",
    "GIT_TRACE2_EVENT",
    "GIT_TRACE2_PERF",
];

/// Askpass helper. It contains no secret: git passes the prompt as `$1`, and
/// the helper reads the username or token from its environment. This keeps the
/// token out of the remote URL, `.git/config`, and argv.
pub const ASKPASS_SCRIPT: &str = r#"#!/bin/sh
case "$1" in
  *Username*|*username*) printf '%s\n' "${WORKBENCH_GIT_USERNAME}" ;;
  *) printf '%s\n' "${WORKBENCH_GIT_TOKEN}" ;;
esac
"#;

pub fn write_askpass_script(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, ASKPASS_SCRIPT)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Shared `git` CLI runner for repository adapters.
#[derive(Clone, Default)]
pub struct GitRunner {
    askpass: Option<PathBuf>,
    username: Option<String>,
    token: Option<String>,
}

impl GitRunner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_credentials(
        askpass: impl Into<PathBuf>,
        username: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            askpass: Some(askpass.into()),
            username: Some(username.into()),
            token: Some(token.into()),
        }
    }

    /// Environment variables applied to every git child. Exposed for tests so
    /// they can inspect the command contract without running `Command`.
    pub fn env_pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = vec![
            ("GIT_TERMINAL_PROMPT", "0".to_string()),
            ("GIT_CONFIG_NOSYSTEM", "1".to_string()),
        ];
        if let Some(askpass) = &self.askpass {
            pairs.push(("GIT_ASKPASS", askpass.display().to_string()));
        }
        if let Some(username) = &self.username {
            pairs.push(("WORKBENCH_GIT_USERNAME", username.clone()));
        }
        if let Some(token) = &self.token {
            pairs.push(("WORKBENCH_GIT_TOKEN", token.clone()));
        }
        pairs
    }

    pub fn command(&self, dir: Option<&Path>) -> Command {
        let mut command = Command::new("git");
        for (key, value) in self.env_pairs() {
            command.env(key, value);
        }
        for key in REMOVED_GIT_ENV {
            command.env_remove(key);
        }
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        command
    }

    pub async fn run(&self, dir: Option<&Path>, args: &[&str], what: &str) -> Result<String> {
        let mut command = self.command(dir);
        command.args(args);
        let output = command.output().await.map_err(|err| {
            tracing::warn!(action = what, error = %err, "git could not start");
            workbench_core::Error::Reported(git_start_failure(what))
        })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::warn!(
                action = what,
                status = %output.status,
                stderr = %self.redact(stderr.trim()),
                "git failed"
            );
            return Err(workbench_core::Error::Reported(git_failure(
                what,
                output.status.code(),
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub async fn succeeds(&self, dir: Option<&Path>, args: &[&str]) -> bool {
        let mut command = self.command(dir);
        command
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        matches!(command.status().await, Ok(status) if status.success())
    }

    /// Removes the credential from captured git or HTTP output.
    pub fn redact(&self, text: &str) -> String {
        match &self.token {
            Some(token) => redact(token, text),
            None => text.to_string(),
        }
    }
}

/// Self-authored text for a failed git child. Git's stderr carries the remote
/// URL and the forge's own prose, so it is logged and never persisted.
fn git_failure(what: &str, code: Option<i32>) -> String {
    let code = match code {
        Some(code) => format!("git exited {code}"),
        None => "git was terminated by a signal".to_string(),
    };
    match what {
        "clone" => format!("the project repository could not be cloned ({code})"),
        "push" => format!("the changes could not be pushed to the project repository ({code})"),
        other => format!("git {other} could not complete ({code})"),
    }
}

/// Self-authored text for a git child that never ran; the OS error is logged.
fn git_start_failure(what: &str) -> String {
    format!("git {what} could not start")
}

/// Self-authored text for a worktree path git cannot be given; the path is logged.
const WORKTREE_PATH_UNUSABLE: &str = "the attempt worktree path is not usable";

/// Clones `url` into a fresh directory. Empty repositories are left on an
/// unborn `HEAD`, so a branch has to be created before the first commit.
pub(crate) async fn clone_into(runner: &GitRunner, url: &str, dir: &Path) -> Result<()> {
    if dir.exists() {
        tokio::fs::remove_dir_all(dir).await?;
    }
    if let Some(parent) = dir.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let dir = dir.to_str().ok_or_else(|| {
        tracing::warn!(path = %dir.display(), "worktree path is not utf-8");
        workbench_core::Error::Reported(WORKTREE_PATH_UNUSABLE.to_string())
    })?;
    runner
        .run(None, &["clone", "--quiet", url, dir], "clone")
        .await?;
    if !runner
        .succeeds(
            Some(Path::new(dir)),
            &["rev-parse", "--verify", "--quiet", "HEAD"],
        )
        .await
    {
        runner
            .run(
                Some(Path::new(dir)),
                &["checkout", "-b", "main"],
                "checkout",
            )
            .await?;
    }
    Ok(())
}

/// Current commit of a checkout; errors on an unborn branch.
pub(crate) async fn head(runner: &GitRunner, dir: &Path) -> Result<String> {
    let value = runner
        .run(Some(dir), &["rev-parse", "HEAD"], "rev-parse")
        .await?;
    Ok(value.trim().to_string())
}

/// Working-tree status plus a unified diff against the checkout's base.
/// Intent-to-add makes new files visible to `git diff` without committing them.
pub(crate) async fn diff(runner: &GitRunner, dir: &Path) -> Result<RepoDiff> {
    runner
        .run(Some(dir), &["add", "--intent-to-add", "--all"], "add")
        .await?;
    let status = runner
        .run(Some(dir), &["status", "--porcelain"], "status")
        .await?;
    let diff = runner
        .run(Some(dir), &["diff", "--no-color"], "diff")
        .await?;
    Ok(RepoDiff {
        status: status
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect(),
        diff,
        truncated: false,
    })
}

/// Commits the working tree and pushes it to a workspace branch. `main` is
/// refused and nothing is forced.
pub(crate) async fn publish_branch(
    runner: &GitRunner,
    dir: &Path,
    branch: &str,
    summary: &str,
) -> Result<()> {
    if branch == "main" || branch == "master" || branch.is_empty() {
        return Err(workbench_core::Error::InvalidRequest(format!(
            "refusing to publish to {branch:?}"
        )));
    }
    let summary = summary.lines().next().unwrap_or_default().trim();
    let message = if summary.is_empty() {
        "workspace change".to_string()
    } else {
        summary.to_string()
    };
    runner.run(Some(dir), &["add", "--all"], "add").await?;
    runner
        .run(
            Some(dir),
            &[
                "-c",
                "user.name=workbench",
                "-c",
                "user.email=workbench@localhost",
                "commit",
                "-m",
                &message,
            ],
            "commit",
        )
        .await?;
    let target = format!("HEAD:refs/heads/{branch}");
    runner
        .run(Some(dir), &["push", "origin", &target], "push")
        .await?;
    Ok(())
}

/// Namespace every attempt push lands in. No other ref is ever a push target
/// of `commit_and_push`, whatever the repository calls its default branch.
const ATTEMPT_REF_PREFIX: &str = "refs/heads/attempt/";

/// The only place a push refspec for an attempt is built. A target outside
/// `refs/heads/attempt/` is refused, so an attempt cannot reach `main`,
/// `trunk`, or any other branch.
fn attempt_refspec(target_ref: &str) -> Result<String> {
    let name = target_ref
        .strip_prefix(ATTEMPT_REF_PREFIX)
        .unwrap_or_default();
    let well_formed = !name.is_empty()
        && !name.contains("..")
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.chars().any(|c| c.is_whitespace() || c == ':');
    if !well_formed {
        return Err(workbench_core::Error::InvalidRequest(format!(
            "refusing to push an attempt to {target_ref:?}; \
             attempts only push under {ATTEMPT_REF_PREFIX}"
        )));
    }
    Ok(format!("HEAD:{target_ref}"))
}

/// Commits the whole working tree once (even when nothing changed) and pushes
/// it to `attempt/<id>`. The repository's default branch is never written and
/// nothing is forced.
pub(crate) async fn commit_and_push(
    runner: &GitRunner,
    dir: &Path,
    attempt: workbench_core::AttemptId,
    summary: &str,
) -> Result<()> {
    let refspec = attempt_refspec(&format!(
        "refs/heads/{}",
        workbench_core::attempt_branch(attempt)
    ))?;
    let summary = summary.lines().next().unwrap_or_default().trim();
    let message = if summary.is_empty() {
        format!("attempt {attempt}")
    } else {
        format!("attempt {attempt}: {summary}")
    };
    runner.run(Some(dir), &["add", "--all"], "add").await?;
    runner
        .run(
            Some(dir),
            &[
                "-c",
                "user.name=workbench",
                "-c",
                "user.email=workbench@localhost",
                "commit",
                "--allow-empty",
                "-m",
                &message,
            ],
            "commit",
        )
        .await?;
    runner
        .run(Some(dir), &["push", "origin", &refspec], "push")
        .await?;
    Ok(())
}

/// Commits an attempt source artifact and force-updates only its factory-owned ref.
pub(crate) async fn commit_and_force_push_attempt(
    runner: &GitRunner,
    dir: &Path,
    attempt: workbench_core::AttemptId,
    summary: &str,
) -> Result<()> {
    let refspec = attempt_refspec(&format!(
        "refs/heads/{}",
        workbench_core::attempt_branch(attempt)
    ))?;
    let summary = summary.lines().next().unwrap_or_default().trim();
    let message = if summary.is_empty() {
        format!("attempt {attempt}")
    } else {
        format!("attempt {attempt}: {summary}")
    };
    runner.run(Some(dir), &["add", "--all"], "add").await?;
    runner
        .run(
            Some(dir),
            &[
                "-c",
                "user.name=workbench",
                "-c",
                "user.email=workbench@localhost",
                "commit",
                "--allow-empty",
                "-m",
                &message,
            ],
            "commit",
        )
        .await?;
    runner
        .run(Some(dir), &["push", "--force", "origin", &refspec], "push")
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_env_sets_safety_variables_and_credentials() {
        let runner = GitRunner::with_credentials("/data/git-askpass.sh", "acme", "tok-123");
        let env = runner.env_pairs();
        assert!(env.contains(&("GIT_TERMINAL_PROMPT", "0".to_string())));
        assert!(env.contains(&("GIT_CONFIG_NOSYSTEM", "1".to_string())));
        assert!(env.contains(&("GIT_ASKPASS", "/data/git-askpass.sh".to_string())));
        assert!(env.contains(&("WORKBENCH_GIT_USERNAME", "acme".to_string())));
        assert!(env.contains(&("WORKBENCH_GIT_TOKEN", "tok-123".to_string())));
    }

    #[test]
    fn plain_git_env_has_no_credentials() {
        let env = GitRunner::new().env_pairs();
        assert!(!env.iter().any(|(key, _)| *key == "GIT_ASKPASS"));
        assert!(!env.iter().any(|(key, _)| *key == "WORKBENCH_GIT_TOKEN"));
    }

    #[test]
    fn every_trace_variable_is_removed() {
        for key in [
            "GIT_TRACE",
            "GIT_TRACE_PACKET",
            "GIT_TRACE_CURL",
            "GIT_TRACE2",
            "GIT_TRACE2_EVENT",
        ] {
            assert!(REMOVED_GIT_ENV.contains(&key), "{key} is not removed");
        }
    }

    #[test]
    fn attempt_refspec_targets_the_attempt_branch() {
        let attempt = workbench_core::AttemptId::new_v4();
        let target = format!("refs/heads/{}", workbench_core::attempt_branch(attempt));
        assert_eq!(
            attempt_refspec(&target).unwrap(),
            format!("HEAD:refs/heads/attempt/{attempt}")
        );
    }

    #[test]
    fn attempt_refspec_refuses_any_target_outside_the_attempt_namespace() {
        for target in [
            "refs/heads/main",
            "refs/heads/master",
            "refs/heads/trunk",
            "refs/heads/attempt",
            "refs/heads/attempt/",
            "refs/heads/attempts/x",
            "refs/heads/feature/attempt/x",
            "refs/tags/attempt/x",
            "attempt/x",
            "+refs/heads/main",
            "refs/heads/attempt/../main",
            "refs/heads/attempt/x:refs/heads/main",
            "",
        ] {
            let err = attempt_refspec(target).unwrap_err();
            assert!(
                matches!(err, workbench_core::Error::InvalidRequest(_)),
                "{target:?}: {err:?}"
            );
        }
    }

    #[test]
    fn redaction_hides_the_token() {
        let runner = GitRunner::with_credentials("/tmp/askpass", "acme", "tok-123");
        let stderr = "fatal: https://tok-123@code.example/acme/x.git rejected";
        let redacted = runner.redact(stderr);
        assert!(!redacted.contains("tok-123"));
        assert!(redacted.contains("<redacted>"));
    }

    #[tokio::test]
    async fn run_keeps_the_token_and_stderr_out_of_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let runner = GitRunner::with_credentials(dir.path().join("askpass"), "acme", "tok-123");
        let url = format!(
            "file://{}/tok-123.git",
            dir.path().join("missing").display()
        );

        let err = runner
            .run(None, &["ls-remote", &url], "ls-remote")
            .await
            .unwrap_err();
        let message = err.to_string();
        assert!(!message.contains("tok-123"), "{message}");
        assert!(
            message.starts_with("git ls-remote could not complete (git exited"),
            "{message}"
        );
    }

    /// Recorded stderr of a failed clone, replayed through git's `ext::`
    /// transport so the runner sees a real non-zero exit with this output.
    async fn failing_clone(stderr: &str) -> workbench_core::Error {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("remote.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ncat >&2 <<'RECORDED'\n{stderr}\nRECORDED\nexit 128\n"),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let target = dir.path().join("checkout");
        let runner = GitRunner::with_credentials(dir.path().join("askpass"), "acme", "sk-ant-tok");
        runner
            .run(
                None,
                &[
                    "-c",
                    "protocol.ext.allow=always",
                    "clone",
                    &format!("ext::{}", script.display()),
                    target.to_str().unwrap(),
                ],
                "clone",
            )
            .await
            .unwrap_err()
    }

    fn assert_self_authored_clone_failure(err: &workbench_core::Error) {
        let message = err.to_string();
        assert_eq!(
            message,
            "the project repository could not be cloned (git exited 128)"
        );
        for forbidden in ["http", "Repository not found", "sk-ant", "{"] {
            assert!(!message.contains(forbidden), "{forbidden}: {message}");
        }
    }

    #[tokio::test]
    async fn a_failed_clone_reports_a_self_authored_message_for_a_missing_repository() {
        let err = failing_clone(
            "remote: Repository not found\n\
             fatal: repository 'https://code.58lab.org/cedricziel/definitely-not-a-repo-xyz.git/' not found",
        )
        .await;
        assert_self_authored_clone_failure(&err);
    }

    #[tokio::test]
    async fn a_failed_clone_reports_a_self_authored_message_for_a_rejected_credential() {
        let err = failing_clone(
            "remote: Die Zugangsdaten sind inkorrekt oder abgelaufen. Versuche es erneut oder siehe https://codeberg.org/forgejo/forgejo/issues/2809 für mehr Informationen\n\
             fatal: Authentication failed for 'https://code.58lab.org/cedricziel/definitely-not-a-repo-xyz.git/'",
        )
        .await;
        assert_self_authored_clone_failure(&err);
    }

    #[test]
    fn git_failure_names_the_exit_code_or_the_signal() {
        assert_eq!(
            git_failure("clone", Some(1)),
            "the project repository could not be cloned (git exited 1)"
        );
        assert_eq!(
            git_failure("clone", None),
            "the project repository could not be cloned (git was terminated by a signal)"
        );
        assert_eq!(
            git_failure("push", None),
            "the changes could not be pushed to the project repository (git was terminated by a signal)"
        );
        assert_eq!(
            git_failure("commit", None),
            "git commit could not complete (git was terminated by a signal)"
        );
    }

    #[tokio::test]
    async fn a_git_that_cannot_start_reports_without_the_os_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-dir");
        let err = GitRunner::new()
            .run(Some(&missing), &["status"], "status")
            .await
            .unwrap_err();
        assert!(
            matches!(&err, workbench_core::Error::Reported(m) if m == "git status could not start"),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn an_unusable_worktree_path_is_reported_without_the_path() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join(std::ffi::OsStr::from_bytes(b"bad-\xff"));
        let err = clone_into(&GitRunner::new(), "file:///nowhere", &bad)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "the attempt worktree path is not usable");
    }

    #[test]
    fn askpass_script_answers_username_and_password_prompts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("git-askpass.sh");
        write_askpass_script(&path).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let output = std::process::Command::new(&path)
            .arg("Username for 'https://code.example': ")
            .env("WORKBENCH_GIT_USERNAME", "acme")
            .env("WORKBENCH_GIT_TOKEN", "tok-123")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "acme\n");

        let output = std::process::Command::new(&path)
            .arg("Password for 'https://acme@code.example': ")
            .env("WORKBENCH_GIT_USERNAME", "acme")
            .env("WORKBENCH_GIT_TOKEN", "tok-123")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "tok-123\n");
    }
}
