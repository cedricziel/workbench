use crate::git::{clone_into, commit_and_push, GitRunner};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use workbench_core::{AttemptId, Error, Project, Repository, Result, DEFAULT_BRANCH};

/// Object id of git's empty tree, which every repository knows without storing.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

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

    /// Points the default branch at a commit over the empty tree, so the
    /// branch exists and clones check out no files.
    async fn create_default_branch(&self, repo: &Path) -> Result<()> {
        let commit = self
            .git
            .run(
                Some(repo),
                &[
                    "-c",
                    "user.name=workbench",
                    "-c",
                    "user.email=workbench@localhost",
                    "commit-tree",
                    EMPTY_TREE,
                    "-m",
                    "initial commit",
                ],
                "commit-tree",
            )
            .await?;
        let reference = format!("refs/heads/{DEFAULT_BRANCH}");
        self.git
            .run(
                Some(repo),
                &["update-ref", &reference, commit.trim()],
                "update-ref",
            )
            .await?;
        Ok(())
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
        let initial_branch = format!("--initial-branch={DEFAULT_BRANCH}");
        self.git
            .run(None, &["init", "--bare", &initial_branch, path_str], "init")
            .await?;
        self.create_default_branch(&path).await?;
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

    async fn source_snapshot(
        &self,
        project: &Project,
        attempt: &workbench_core::Attempt,
    ) -> Result<Vec<u8>> {
        crate::worker_artifact::create_repository_source_snapshot(self, project, attempt).await
    }

    async fn commit_generated_source(
        &self,
        project: &Project,
        attempt: &workbench_core::Attempt,
        archive: &[u8],
        max_bytes: usize,
    ) -> Result<()> {
        crate::worker_artifact::commit_generated_source(self, project, attempt, archive, max_bytes)
            .await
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

    async fn replace_attempt_branch(
        &self,
        _project: &Project,
        attempt: AttemptId,
        dir: &Path,
        summary: &str,
    ) -> Result<()> {
        crate::git::commit_and_force_push_attempt(&self.git, dir, attempt, summary).await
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
    use workbench_core::{Agent, Attempt, Builder, Deployer, GenerationRequest};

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
    async fn provisioning_leaves_an_empty_default_branch_that_clones() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;

        assert_eq!(
            git(&bare, &["for-each-ref", "--format=%(refname)"]),
            "refs/heads/main"
        );
        assert_eq!(git(&bare, &["rev-list", "--count", "main"]), "1");
        assert_eq!(git(&bare, &["ls-tree", "-r", "--name-only", "main"]), "");

        let worktree = worktrees.join("fresh");
        repository.checkout(&project, &worktree).await.unwrap();
        assert_eq!(git(&worktree, &["symbolic-ref", "--short", "HEAD"]), "main");
        let files: Vec<_> = std::fs::read_dir(&worktree)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files, vec![std::ffi::OsString::from(".git")]);
    }

    #[tokio::test]
    async fn provision_creates_a_bare_repository_with_a_file_url() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, _, _, _) = layout(dir.path());
        let url = repository.provision("acme-notes").await.unwrap();

        assert!(url.starts_with("file://"), "{url}");
        assert!(url.contains("acme-notes"), "{url}");
        let bare = repository.repo_path("acme-notes");
        assert_eq!(git(&bare, &["rev-parse", "--is-bare-repository"]), "true");

        let err = repository.provision("acme-notes").await.unwrap_err();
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
    async fn first_commit_lands_on_the_attempt_branch_and_never_moves_main() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;
        let main_head = git(&bare, &["rev-parse", "main"]);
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

        let branch = format!("attempt/{attempt}");
        assert_eq!(
            git(&bare, &["for-each-ref", "--format=%(refname)"]),
            format!("refs/heads/attempt/{attempt}\nrefs/heads/main")
        );
        assert_eq!(git(&bare, &["rev-parse", "main"]), main_head);
        assert_eq!(git(&bare, &["rev-parse", &format!("{branch}^")]), main_head);
        assert_eq!(git(&bare, &["rev-list", "--count", &branch]), "2");
        let message = git(&bare, &["log", &branch, "--format=%s"]);
        assert!(message.contains(&attempt.to_string()), "{message}");
        assert!(message.contains("add a page"), "{message}");
    }

    #[tokio::test]
    async fn repeated_worker_source_replaces_only_its_attempt_branch() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, _, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "worker-source-retry").await;
        let attempt = Attempt::new(&project, "worker source retry");
        let source_one = tempfile::tempdir().unwrap();
        std::fs::write(source_one.path().join("index.html"), "first").unwrap();
        let archive_one = crate::worker_artifact::create_source_snapshot(
            source_one.path(),
            &serde_json::json!({"attempt_id": attempt.id}),
        )
        .unwrap();
        repository
            .commit_generated_source(&project, &attempt, &archive_one, 20_000)
            .await
            .unwrap();
        let main_head = git(&bare, &["rev-parse", "main"]);

        let source_two = tempfile::tempdir().unwrap();
        std::fs::write(source_two.path().join("index.html"), "second").unwrap();
        let archive_two = crate::worker_artifact::create_source_snapshot(
            source_two.path(),
            &serde_json::json!({"attempt_id": attempt.id}),
        )
        .unwrap();
        repository
            .commit_generated_source(&project, &attempt, &archive_two, 20_000)
            .await
            .unwrap();

        assert_eq!(git(&bare, &["rev-parse", "main"]), main_head);
        assert_eq!(
            git(
                &bare,
                &[
                    "show",
                    &format!("{}:index.html", workbench_core::attempt_branch(attempt.id))
                ]
            ),
            "second"
        );
    }

    #[tokio::test]
    async fn worker_source_commit_enforces_the_supplied_archive_limit() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, _, _, _) = layout(dir.path());
        let (project, _) = project(&repository, "worker-source-limit").await;
        let attempt = Attempt::new(&project, "worker source limit");
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("index.html"), "source").unwrap();
        let archive = crate::worker_artifact::create_source_snapshot(
            source.path(),
            &serde_json::json!({"attempt_id": attempt.id}),
        )
        .unwrap();

        let error = repository
            .commit_generated_source(&project, &attempt, &archive, 1024)
            .await
            .unwrap_err();

        assert!(
            matches!(error, Error::Repository(message) if message.contains("expanded size limit"))
        );
    }

    #[tokio::test]
    async fn an_attempt_never_writes_the_default_branch_whatever_it_is_called() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let bare = dir.path().join("attached.git");
        git(
            dir.path(),
            &[
                "init",
                "--bare",
                "--initial-branch=trunk",
                bare.to_str().unwrap(),
            ],
        );
        let seed = dir.path().join("seed");
        git(
            dir.path(),
            &[
                "clone",
                "--quiet",
                bare.to_str().unwrap(),
                seed.to_str().unwrap(),
            ],
        );
        std::fs::write(seed.join("README.md"), "# kept").unwrap();
        git(&seed, &["add", "--all"]);
        git(
            &seed,
            &[
                "-c",
                "user.name=seed",
                "-c",
                "user.email=seed@localhost",
                "commit",
                "-m",
                "seed",
            ],
        );
        git(&seed, &["push", "origin", "HEAD:refs/heads/trunk"]);
        let trunk_head = git(&bare, &["rev-parse", "trunk"]);

        let url = repository
            .validate_attached(bare.to_str().unwrap())
            .unwrap();
        let project = Project::new("attached", "attached", url);
        let attempt = AttemptId::new_v4();
        let worktree = worktrees.join(attempt.to_string());
        repository.checkout(&project, &worktree).await.unwrap();
        tokio::fs::write(worktree.join("README.md"), "# clobbered")
            .await
            .unwrap();
        repository
            .commit_and_push(&project, attempt, &worktree, "replace the readme")
            .await
            .unwrap();

        assert_eq!(git(&bare, &["rev-parse", "trunk"]), trunk_head);
        assert_eq!(git(&bare, &["show", "trunk:README.md"]), "# kept");
        let branch = format!("attempt/{attempt}");
        assert_eq!(
            git(&bare, &["show", &format!("{branch}:README.md")]),
            "# clobbered"
        );
        assert_eq!(
            git(&bare, &["rev-parse", &format!("{branch}^")]),
            trunk_head
        );
    }

    #[tokio::test]
    async fn repeat_attempt_with_identical_files_adds_a_commit_on_its_own_branch() {
        let dir = tempfile::tempdir().unwrap();
        let (repository, worktrees, _, _) = layout(dir.path());
        let (project, bare) = project(&repository, "notes").await;
        let main_head = git(&bare, &["rev-parse", "main"]);

        for _ in 0..2 {
            let attempt = AttemptId::new_v4();
            let worktree = worktrees.join(attempt.to_string());
            repository.checkout(&project, &worktree).await.unwrap();
            tokio::fs::write(worktree.join("index.html"), "<h1>same</h1>")
                .await
                .unwrap();
            repository
                .commit_and_push(&project, attempt, &worktree, "same prompt")
                .await
                .unwrap();

            let branch = format!("attempt/{attempt}");
            assert_eq!(git(&bare, &["rev-list", "--count", &branch]), "2");
            let message = git(&bare, &["log", &branch, "-1", "--format=%s"]);
            assert!(message.contains(&attempt.to_string()), "{message}");
        }

        assert_eq!(git(&bare, &["rev-parse", "main"]), main_head);
        let refs = git(&bare, &["for-each-ref", "--format=%(refname)"]);
        assert_eq!(refs.lines().count(), 3, "{refs}");
        assert!(refs.lines().any(|r| r == "refs/heads/main"), "{refs}");
        assert_eq!(
            refs.lines()
                .filter(|r| r.starts_with("refs/heads/attempt/"))
                .count(),
            2,
            "{refs}"
        );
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
                    result_contract: String::new(),
                },
                &worktree,
                workbench_core::AttemptScope {
                    attempt_id: uuid::Uuid::nil(),
                    project_id: uuid::Uuid::nil(),
                    org_id: uuid::Uuid::nil(),
                },
            )
            .await
            .unwrap();
        let artifact = StaticBuilder::new(&builds)
            .build(&generated, &workbench_core::AppSpec::default())
            .await
            .unwrap();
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

        let branch = format!("attempt/{attempt}");
        let tracked: Vec<String> = git(&bare, &["ls-tree", "-r", "--name-only", &branch])
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            tracked,
            vec![
                "README.md".to_string(),
                "index.html".to_string(),
                "workbench.app.toml".to_string()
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
    async fn pushing_to_a_deleted_repository_is_a_reported_error() {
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
        assert!(matches!(err, Error::Reported(_)), "{err:?}");
    }

    #[tokio::test]
    async fn cloning_a_missing_repository_is_a_reported_error() {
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
        assert!(matches!(err, Error::Reported(_)), "{err:?}");
    }
}
