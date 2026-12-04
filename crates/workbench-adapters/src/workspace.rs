//! Git-backed run workspace for Forgejo and GitHub events.

use crate::git::{clone_into, GitRunner};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use workbench_core::{
    Checkout, CheckoutRequest, Error, Forge, ForgejoConfig, GithubConfig, Result, Workspace,
};

const MAX_DIFF_BYTES: usize = 256 * 1024;

struct Source {
    clone_url: String,
    git: GitRunner,
}

/// Clones from the configured forge only. Payload URLs are never used, so a
/// signed event cannot redirect a clone to another host.
pub struct GitWorkspace {
    forgejo: Option<Source>,
    github: Option<Source>,
}

impl GitWorkspace {
    pub fn new(
        forgejo: Option<&ForgejoConfig>,
        github: Option<&GithubConfig>,
        askpass: PathBuf,
    ) -> Self {
        let forgejo = forgejo.map(|config| Source {
            clone_url: format!("{}/{}", config.host(), config.owner()),
            git: GitRunner::with_credentials(askpass.clone(), config.owner(), config.token()),
        });
        let github = github.map(|config| Source {
            clone_url: format!("{}/{}", config.clone_url(), config.owner()),
            git: GitRunner::with_credentials(askpass, "x-access-token", config.token()),
        });
        Self { forgejo, github }
    }

    fn source(&self, forge: Forge) -> Result<&Source> {
        match forge {
            Forge::Forgejo => self
                .forgejo
                .as_ref()
                .ok_or_else(|| Error::Workspace("Forgejo is not configured".to_string())),
            Forge::Github => self
                .github
                .as_ref()
                .ok_or_else(|| Error::Workspace("GitHub is not configured".to_string())),
        }
    }
}

#[async_trait]
impl Workspace for GitWorkspace {
    async fn prepare(&self, request: &CheckoutRequest, dir: &Path) -> Result<Checkout> {
        let source = self.source(request.forge)?;
        let url = format!("{}/{}.git", source.clone_url, request.repository.name);
        clone_into(&source.git, &url, dir).await?;

        let diff = match request.kind {
            workbench_core::WebhookEventKind::PullRequest => {
                let number = request.number.ok_or_else(|| {
                    Error::Workspace("pull request event has no number".to_string())
                })?;
                source
                    .git
                    .run(
                        Some(dir),
                        &[
                            "fetch",
                            "--quiet",
                            "origin",
                            &format!("+refs/pull/{number}/head:refs/workbench/head"),
                        ],
                        "fetch pull request",
                    )
                    .await?;
                let base = request
                    .base_ref
                    .as_deref()
                    .unwrap_or(workbench_core::DEFAULT_BRANCH);
                source
                    .git
                    .run(
                        Some(dir),
                        &[
                            "fetch",
                            "--quiet",
                            "origin",
                            &format!("+refs/heads/{base}:refs/workbench/base"),
                        ],
                        "fetch base branch",
                    )
                    .await?;
                source
                    .git
                    .run(
                        Some(dir),
                        &["checkout", "--quiet", "--detach", "refs/workbench/head"],
                        "checkout pull request",
                    )
                    .await?;
                source
                    .git
                    .run(
                        Some(dir),
                        &[
                            "diff",
                            "--no-ext-diff",
                            "--no-color",
                            "refs/workbench/base..refs/workbench/head",
                        ],
                        "diff pull request",
                    )
                    .await?
            }
            workbench_core::WebhookEventKind::Push => {
                let reference = request
                    .reference
                    .as_deref()
                    .ok_or_else(|| Error::Workspace("push event has no ref".to_string()))?;
                source
                    .git
                    .run(
                        Some(dir),
                        &[
                            "fetch",
                            "--quiet",
                            "origin",
                            &format!("+{reference}:refs/workbench/push"),
                        ],
                        "fetch pushed ref",
                    )
                    .await?;
                source
                    .git
                    .run(
                        Some(dir),
                        &["checkout", "--quiet", "--detach", "refs/workbench/push"],
                        "checkout pushed commit",
                    )
                    .await?;
                source
                    .git
                    .run(
                        Some(dir),
                        &[
                            "show",
                            "--format=",
                            "--no-ext-diff",
                            "--no-color",
                            "refs/workbench/push",
                        ],
                        "diff pushed commit",
                    )
                    .await?
            }
            _ => String::new(),
        };

        let head_sha = source
            .git
            .run(Some(dir), &["rev-parse", "HEAD"], "resolve head")
            .await?
            .trim()
            .to_string();
        Ok(Checkout {
            head_sha,
            diff: truncate(diff),
        })
    }
}

fn truncate(mut diff: String) -> String {
    if diff.len() <= MAX_DIFF_BYTES {
        return diff;
    }
    let mut end = MAX_DIFF_BYTES;
    while end > 0 && !diff.is_char_boundary(end) {
        end -= 1;
    }
    diff.truncate(end);
    diff.push_str("\n[diff truncated]");
    diff
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use workbench_core::webhook::{RepoRef, WebhookEventKind};

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn rev(dir: &Path) -> String {
        let output = Command::new("git")
            .current_dir(dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git runs");
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        workspace: GitWorkspace,
        request: CheckoutRequest,
        head: String,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let forge_host = format!("file://{}", root.join("forge").display());
        let bare = root.join("forge/acme/widgets.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        let status = Command::new("git")
            .args(["init", "--bare", "--initial-branch=main"])
            .arg(&bare)
            .status()
            .unwrap();
        assert!(status.success());

        let work = root.join("work");
        let status = Command::new("git")
            .args(["clone", "--quiet"])
            .arg(&bare)
            .arg(&work)
            .status()
            .unwrap();
        assert!(status.success());
        git(&work, &["config", "user.name", "Test"]);
        git(&work, &["config", "user.email", "test@example.test"]);
        std::fs::write(work.join("app.txt"), "base\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-m", "base"]);
        git(&work, &["push", "origin", "HEAD:main"]);

        git(&work, &["checkout", "-b", "feature"]);
        std::fs::write(work.join("search.txt"), "search\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-m", "add search"]);
        let head = rev(&work);
        git(&work, &["push", "origin", "feature"]);
        git(&bare, &["update-ref", "refs/pull/7/head", &head]);

        let askpass = root.join("askpass.sh");
        crate::git::write_askpass_script(&askpass).unwrap();
        let workspace = GitWorkspace::new(
            Some(&ForgejoConfig::new(
                forge_host,
                "acme",
                "workbench-",
                "token",
            )),
            None,
            askpass,
        );
        let request = CheckoutRequest {
            forge: Forge::Forgejo,
            repository: RepoRef {
                owner: "acme".to_string(),
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                html_url: "https://code.example.test/acme/widgets".to_string(),
            },
            number: Some(7),
            head_sha: None,
            base_ref: Some("main".to_string()),
            reference: None,
            kind: WebhookEventKind::PullRequest,
        };
        Fixture {
            _dir: dir,
            workspace,
            request,
            head,
        }
    }

    #[tokio::test]
    async fn pull_request_head_is_checked_out_with_a_diff() {
        let fixture = fixture();
        let out = fixture._dir.path().join("checkout");
        let checkout = fixture
            .workspace
            .prepare(&fixture.request, &out)
            .await
            .unwrap();
        assert_eq!(checkout.head_sha, fixture.head);
        assert!(checkout.diff.contains("search.txt"), "{}", checkout.diff);
        assert!(out.join("search.txt").is_file());
    }

    #[tokio::test]
    async fn unconfigured_forges_fail_clearly() {
        let dir = tempfile::tempdir().unwrap();
        let askpass = dir.path().join("askpass.sh");
        crate::git::write_askpass_script(&askpass).unwrap();
        let workspace = GitWorkspace::new(None, None, askpass);
        let request = CheckoutRequest {
            forge: Forge::Github,
            repository: RepoRef {
                owner: "acme".to_string(),
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                html_url: String::new(),
            },
            number: None,
            head_sha: None,
            base_ref: None,
            reference: None,
            kind: WebhookEventKind::Issue,
        };
        let err = workspace
            .prepare(&request, &dir.path().join("out"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Workspace(_)));
    }
}
