use crate::git::{clone_into, commit_and_push, GitRunner};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use workbench_core::{AttemptId, Error, Project, Repository, Result};

/// Credential-free repository adapter backed by bare repositories on disk.
/// Every project gets `<root>/<slug>.git`, cloned over `file://` URLs.
pub struct LocalRepository {
    root: PathBuf,
    git: GitRunner,
}

impl LocalRepository {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            git: GitRunner::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn repo_path(&self, slug: &str) -> PathBuf {
        self.root.join(format!("{slug}.git"))
    }
}

#[async_trait]
impl Repository for LocalRepository {
    fn name(&self) -> &'static str {
        "local"
    }

    async fn provision(&self, slug: &str) -> Result<String> {
        tokio::fs::create_dir_all(&self.root).await?;
        let path = self.repo_path(slug);
        if path.exists() {
            return Err(Error::Repository(format!(
                "repository already exists: {}",
                path.display()
            )));
        }
        let path_str = path
            .to_str()
            .ok_or_else(|| Error::Repository(format!("repository path is not utf-8: {path:?}")))?;
        self.git
            .run(
                None,
                &["init", "--bare", "--initial-branch=main", path_str],
                "init",
            )
            .await?;
        let absolute = std::fs::canonicalize(&path).map_err(|err| {
            Error::Repository(format!(
                "repository {} is unreadable: {err}",
                path.display()
            ))
        })?;
        Ok(format!("file://{}", absolute.display()))
    }

    fn validate_attached(&self, url: &str) -> Result<String> {
        let raw = url.strip_prefix("file://").unwrap_or(url);
        let path = Path::new(raw);
        if raw.is_empty() || !path.is_absolute() {
            return Err(Error::InvalidRequest(format!(
                "attached repository must be an absolute path or file URL: {url:?}"
            )));
        }
        if !path.exists() {
            return Err(Error::InvalidRequest(format!(
                "attached repository does not exist: {}",
                path.display()
            )));
        }
        let absolute = std::fs::canonicalize(path).map_err(|err| {
            Error::InvalidRequest(format!(
                "attached repository {} is unreadable: {err}",
                path.display()
            ))
        })?;
        Ok(format!("file://{}", absolute.display()))
    }

    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()> {
        clone_into(&self.git, &project.repository_url, dir).await
    }

    async fn head(&self, dir: &Path) -> Result<String> {
        crate::git::head(&self.git, dir).await
    }

    async fn diff(&self, dir: &Path) -> Result<workbench_core::RepoDiff> {
        crate::git::diff(&self.git, dir).await
    }

    async fn publish_branch(
        &self,
        _project: &Project,
        dir: &Path,
        branch: &str,
        message: &str,
    ) -> Result<()> {
        crate::git::publish_branch(&self.git, dir, branch, message).await
    }

    async fn commit_and_push(
        &self,
        _project: &Project,
        attempt: AttemptId,
        dir: &Path,
        summary: &str,
    ) -> Result<()> {
        commit_and_push(&self.git, dir, attempt, summary).await
    }

    async fn remove(&self, slug: &str) -> Result<()> {
        let path = self.repo_path(slug);
        if !path.exists() {
            return Err(Error::Repository(format!(
                "repository not found: {}",
                path.display()
            )));
        }
        tokio::fs::remove_dir_all(&path)
            .await
            .map_err(|err| Error::Repository(format!("could not delete {}: {err}", path.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::{LocalDeployer, StaticBuilder};
    use crate::template::TemplateAgent;
    use std::path::Path;
    use workbench_core::{Agent, Builder, Deployer, GenerationRequest};

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn layout(dir: &Path) -> (LocalRepository, PathBuf, PathBuf, PathBuf) {
        let worktrees = dir.join("worktrees");
        let builds = dir.join("builds");
        let deployments = dir.join("deployments");
        (
            LocalRepository::new(dir.join("repos")),
            worktrees,
            builds,
            deployments,
        )
    }

    async fn project(repository: &LocalRepository, slug: &str) -> (Project, PathBuf) {
        let url = repository.provision(slug).await.unwrap();
        let path = repository.repo_path(slug);
        (Project::new(slug, slug, url), path)
    }

    #[tokio::test]
    async fn validate_attached_accepts_a_local_repository_and_rejects_bad_paths() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, _, _, _) = layout(dir.path());
        let bare = dir.path().join("attached.git");
        git(dir.path(), &["init", "--bare", bare.to_str().unwrap()]);

        let url = repository
            .validate_attached(bare.to_str().unwrap())
            .unwrap();
        assert!(url.starts_with("file://"), "{url}");
        assert!(url.ends_with("attached.git"), "{url}");

        assert!(repository.validate_attached("relative/repo.git").is_err());
        assert!(repository
            .validate_attached(dir.path().join("missing.git").to_str().unwrap())
            .is_err());
    }

    #[tokio::test]
    async fn provision_creates_a_bare_repository_with_a_file_url() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, _, _, _) = layout(dir.path());
        let url = repository.provision("coffee-shop").await.unwrap();

        assert!(url.starts_with("file://"), "{url}");
        assert!(url.contains("coffee-shop"), "{url}");
        let bare = repository.repo_path("coffee-shop");
        assert_eq!(git(&bare, &["rev-parse", "--is-bare-repository"]), "true");

        let err = repository.provision("coffee-shop").await.unwrap_err();
        assert!(matches!(err, Error::Repository(_)));
    }

    #[tokio::test]
    async fn publish_branch_pushes_a_branch_and_leaves_main_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;
        let attempt = AttemptId::new_v4();
        let worktree = worktrees.join(attempt.to_string());

        repository.checkout(&project, &worktree).await.unwrap();
        tokio::fs::write(worktree.join("index.html"), "<h1>one</h1>")
            .await
            .unwrap();
        repository
            .commit_and_push(&project, attempt, &worktree, "add a page")
            .await
            .unwrap();
        let main_head = git(&bare, &["rev-parse", "main"]);

        tokio::fs::write(worktree.join("index.html"), "<h1>two</h1>")
            .await
            .unwrap();
        repository
            .publish_branch(&project, &worktree, "workbench/ws-test", "change the page")
            .await
            .unwrap();

        assert_eq!(git(&bare, &["rev-parse", "main"]), main_head);
        assert_eq!(
            git(&bare, &["log", "workbench/ws-test", "-1", "--format=%s"]),
            "change the page"
        );
        assert_eq!(
            git(&bare, &["show", "workbench/ws-test:index.html"]),
            "<h1>two</h1>"
        );

        let err = repository
            .publish_branch(&project, &worktree, "main", "nope")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");
    }

    #[tokio::test]
    async fn first_checkout_bootstraps_main_and_first_commit_pushes() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;
        let attempt = AttemptId::new_v4();
        let worktree = worktrees.join(attempt.to_string());

        repository.checkout(&project, &worktree).await.unwrap();
        assert_eq!(git(&worktree, &["symbolic-ref", "--short", "HEAD"]), "main");
        tokio::fs::write(worktree.join("index.html"), "<h1>one</h1>")
            .await
            .unwrap();
        repository
            .commit_and_push(&project, attempt, &worktree, "add a page")
            .await
            .unwrap();

        assert_eq!(git(&bare, &["rev-list", "--count", "main"]), "1");
        let message = git(&bare, &["log", "main", "--format=%s"]);
        assert!(message.contains(&attempt.to_string()), "{message}");
        assert!(message.contains("add a page"), "{message}");

        // A second checkout lands on the existing main branch.
        let second = worktrees.join(AttemptId::new_v4().to_string());
        repository.checkout(&project, &second).await.unwrap();
        assert_eq!(git(&second, &["symbolic-ref", "--short", "HEAD"]), "main");
        assert_eq!(
            tokio::fs::read_to_string(second.join("index.html"))
                .await
                .unwrap(),
            "<h1>one</h1>"
        );
    }

    #[tokio::test]
    async fn repeat_attempt_with_identical_files_adds_a_second_commit() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;

        let mut attempts = Vec::new();
        for round in 0..2 {
            let attempt = AttemptId::new_v4();
            attempts.push(attempt);
            let worktree = worktrees.join(attempt.to_string());
            repository.checkout(&project, &worktree).await.unwrap();
            tokio::fs::write(worktree.join("index.html"), "<h1>same</h1>")
                .await
                .unwrap();
            repository
                .commit_and_push(&project, attempt, &worktree, "same prompt")
                .await
                .unwrap();
            assert_eq!(
                git(&bare, &["rev-list", "--count", "main"]),
                (round + 1).to_string()
            );
        }

        let messages = git(&bare, &["log", "main", "--format=%s"]);
        assert_eq!(messages.lines().count(), 2, "{messages}");
        for attempt in attempts {
            assert!(
                messages.contains(&attempt.to_string()),
                "commit message for {attempt} missing from {messages}"
            );
        }
    }

    #[tokio::test]
    async fn build_and_deploy_output_never_enters_the_commit() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, builds, deployments) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;
        let attempt = AttemptId::new_v4();
        let worktree = worktrees.join(attempt.to_string());

        repository.checkout(&project, &worktree).await.unwrap();
        let generated = TemplateAgent
            .generate(
                &GenerationRequest {
                    prompt: "add a page".into(),
                    name: Some("notes".into()),
                },
                &worktree,
            )
            .await
            .unwrap();
        let artifact = StaticBuilder::new(&builds).build(&generated).await.unwrap();
        let deployment = LocalDeployer::new(&deployments)
            .stage(&artifact, &project, attempt)
            .await
            .unwrap();
        assert!(Path::new(&deployment.target).is_dir());
        assert!(builds.join(attempt.to_string()).is_dir());

        repository
            .commit_and_push(&project, attempt, &worktree, "add a page")
            .await
            .unwrap();

        let tracked: Vec<String> = git(&bare, &["ls-tree", "-r", "--name-only", "main"])
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            tracked,
            vec![
                "README.md".to_string(),
                "app.json".to_string(),
                "index.html".to_string()
            ]
        );
        assert!(!tracked.iter().any(|path| path.starts_with("builds")));
        assert!(!tracked.iter().any(|path| path.starts_with("deployments")));
    }

    #[tokio::test]
    async fn remove_deletes_the_repository_and_missing_removal_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, _, _, _) = layout(dir.path());
        repository.provision("gone").await.unwrap();
        let path = repository.repo_path("gone");
        assert!(path.exists());

        repository.remove("gone").await.unwrap();
        assert!(!path.exists());

        let err = repository.remove("gone").await.unwrap_err();
        assert!(matches!(err, Error::Repository(_)));
    }

    #[tokio::test]
    async fn pushing_to_a_deleted_repository_is_a_repository_error() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;
        let attempt = AttemptId::new_v4();
        let worktree = worktrees.join(attempt.to_string());

        repository.checkout(&project, &worktree).await.unwrap();
        tokio::fs::write(worktree.join("index.html"), "<h1>one</h1>")
            .await
            .unwrap();
        repository
            .commit_and_push(&project, attempt, &worktree, "first")
            .await
            .unwrap();

        std::fs::remove_dir_all(&bare).unwrap();
        tokio::fs::write(worktree.join("index.html"), "<h1>two</h1>")
            .await
            .unwrap();
        let err = repository
            .commit_and_push(&project, attempt, &worktree, "second")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
    }

    #[tokio::test]
    async fn cloning_a_missing_repository_is_a_repository_error() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let project = Project::new(
            "notes",
            "notes",
            format!("file://{}", dir.path().join("missing.git").display()),
        );
        let err = repository
            .checkout(&project, &worktrees.join("attempt"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
    }
}
