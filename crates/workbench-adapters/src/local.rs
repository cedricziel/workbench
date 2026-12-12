use async_trait::async_trait;
use std::path::{Path, PathBuf};
use workbench_core::util::{copy_dir, copy_dir_excluding};
use workbench_core::{
    AppSpec, Artifact, AttemptId, Builder, Deployer, Deployment, Error, GeneratedProject, Project,
    Result,
};

/// Copies the generated project into a clean artifact tree and validates the
/// standard contract. Its descriptor digest hashes sorted paths and contents,
/// not an OCI manifest.
pub struct StaticBuilder {
    root: PathBuf,
}

impl StaticBuilder {
    /// `root` is the builds directory. The worktree directory name is the
    /// attempt id, so artifacts land in `<root>/<attempt-id>` beside the
    /// worktree rather than inside it.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn artifact_dir(&self, project: &GeneratedProject) -> PathBuf {
        let key = project
            .dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("build");
        self.root.join(key)
    }
}

#[async_trait]
impl Builder for StaticBuilder {
    fn name(&self) -> &'static str {
        "static"
    }

    async fn build(&self, project: &GeneratedProject, app_spec: &AppSpec) -> Result<Artifact> {
        if app_spec.kind == workbench_core::RuntimeKind::Static {
            let index_path = project.dir.join("index.html");
            let index_metadata = match std::fs::symlink_metadata(&index_path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(Error::Build(
                        "static app is missing required index.html".into(),
                    ));
                }
                Err(error) => {
                    return Err(Error::Build(format!(
                        "cannot inspect static app index.html: {error}"
                    )));
                }
            };
            if !index_metadata.file_type().is_file() {
                return Err(Error::Build(
                    "static app index.html must be a regular file; symlinks are not supported"
                        .into(),
                ));
            }
        }

        let build_dir = self.artifact_dir(project);
        if build_dir.exists() {
            tokio::fs::remove_dir_all(&build_dir)
                .await
                .map_err(|err| Error::Build(err.to_string()))?;
        }
        // The agent writes into a git checkout; the top-level `.git` entry is
        // never part of the artifact, so it is not copied in the first place.
        copy_dir_excluding(&project.dir, &build_dir, Some(".git"))
            .await
            .map_err(|err| Error::Build(err.to_string()))?;
        let digest = artifact_tree_digest(&build_dir)?;

        Ok(Artifact {
            dir: build_dir,
            image: workbench_core::OciImageDescriptor {
                repository: "local/static".into(),
                digest: workbench_core::OciDigest::parse(format!("sha256:{digest}"))?,
                app_spec: app_spec.clone(),
            },
        })
    }
}

fn artifact_tree_digest(root: &Path) -> Result<String> {
    let mut pending = vec![root.to_path_buf()];
    let mut entries = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in
            std::fs::read_dir(directory).map_err(|error| Error::Build(error.to_string()))?
        {
            let entry = entry.map_err(|error| Error::Build(error.to_string()))?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .map_err(|error| Error::Build(error.to_string()))?
                .components()
                .map(|component| {
                    component
                        .as_os_str()
                        .to_str()
                        .ok_or_else(|| Error::Build("artifact path is not UTF-8".into()))
                })
                .collect::<Result<Vec<_>>>()?
                .join("/");
            let file_type = entry
                .file_type()
                .map_err(|error| Error::Build(error.to_string()))?;
            let (kind, contents) = if file_type.is_dir() {
                pending.push(path);
                (0, Vec::new())
            } else if file_type.is_file() {
                (
                    1,
                    std::fs::read(&path).map_err(|error| Error::Build(error.to_string()))?,
                )
            } else if file_type.is_symlink() {
                (
                    2,
                    std::fs::read_link(&path)
                        .map_err(|error| Error::Build(error.to_string()))?
                        .to_string_lossy()
                        .into_owned()
                        .into_bytes(),
                )
            } else {
                return Err(Error::Build(format!(
                    "unsupported artifact entry: {relative}"
                )));
            };
            entries.push((relative, kind, contents));
        }
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut tree = Vec::new();
    for (path, kind, contents) in entries {
        tree.extend_from_slice(&(path.len() as u64).to_be_bytes());
        tree.extend_from_slice(path.as_bytes());
        tree.push(kind);
        tree.extend_from_slice(&(contents.len() as u64).to_be_bytes());
        tree.extend_from_slice(&contents);
    }
    Ok(workbench_core::sha256_hex(&tree))
}

/// Publishes artifacts under the deployments root. Each attempt gets an
/// immutable version directory and a project-level `current` pointer selects
/// which version is served.
pub struct LocalDeployer {
    root: PathBuf,
}

impl LocalDeployer {
    /// `root` is the deployments directory.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn project_dir(&self, project: &Project) -> PathBuf {
        self.root.join(project.id.to_string())
    }

    fn version_dir(&self, project: &Project, attempt: AttemptId) -> PathBuf {
        self.project_dir(project).join(attempt.to_string())
    }

    fn pointer_path(&self, project: &Project) -> PathBuf {
        self.project_dir(project).join("current")
    }
}

#[async_trait]
impl Deployer for LocalDeployer {
    fn name(&self) -> &'static str {
        "local"
    }

    async fn stage(
        &self,
        artifact: &Artifact,
        project: &Project,
        attempt: AttemptId,
    ) -> Result<Deployment> {
        let project_dir = self.project_dir(project);
        let version_dir = self.version_dir(project, attempt);
        let staging_dir = project_dir.join(format!("{attempt}.tmp"));

        tokio::fs::create_dir_all(&project_dir)
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;
        if staging_dir.exists() {
            tokio::fs::remove_dir_all(&staging_dir)
                .await
                .map_err(|err| Error::Deploy(err.to_string()))?;
        }
        if version_dir.exists() {
            tokio::fs::remove_dir_all(&version_dir)
                .await
                .map_err(|err| Error::Deploy(err.to_string()))?;
        }
        copy_dir(&artifact.dir, &staging_dir)
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;
        tokio::fs::rename(&staging_dir, &version_dir)
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;

        Ok(Deployment {
            url: project.url.clone(),
            target: version_dir.display().to_string(),
            adapter: self.name().to_string(),
            candidate: None,
        })
    }

    async fn activate(
        &self,
        project: &Project,
        attempt: AttemptId,
        _deployment: &Deployment,
    ) -> Result<()> {
        let project_dir = self.project_dir(project);
        tokio::fs::create_dir_all(&project_dir)
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;
        let temporary = project_dir.join("current.tmp");
        tokio::fs::write(&temporary, attempt.to_string())
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;
        tokio::fs::rename(&temporary, self.pointer_path(project))
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;
        Ok(())
    }

    async fn deactivate(&self, project: &Project) -> Result<()> {
        match tokio::fs::remove_file(self.pointer_path(project)).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(Error::Deploy(err.to_string())),
        }
    }

    async fn rollback(
        &self,
        project: &Project,
        rollback: &workbench_core::domain::DeploymentRollback,
    ) -> Result<()> {
        if rollback.failed_candidate.adapter == self.name() {
            let failed_path = PathBuf::from(&rollback.failed_candidate.target);
            if failed_path == self.version_dir(project, rollback.failed_attempt)
                && failed_path.exists()
            {
                tokio::fs::remove_dir_all(failed_path)
                    .await
                    .map_err(|err| Error::Deploy(err.to_string()))?;
            }
        }
        match &rollback.previous {
            Some(previous) => {
                self.activate(project, previous.attempt_id, &previous.deployment)
                    .await
            }
            None => self.deactivate(project).await,
        }
    }

    async fn reconcile(
        &self,
        _desired: &[workbench_core::domain::DesiredDeployment],
    ) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generated(dir: &Path) -> GeneratedProject {
        GeneratedProject {
            dir: dir.to_path_buf(),
            result: workbench_core::AgentResult::empty(),
        }
    }

    fn artifact(dir: &Path) -> Artifact {
        Artifact {
            dir: dir.to_path_buf(),
            image: workbench_core::OciImageDescriptor {
                repository: "local/static".into(),
                digest: workbench_core::OciDigest::parse(format!("sha256:{}", "b".repeat(64)))
                    .unwrap(),
                app_spec: workbench_core::AppSpec::default(),
            },
        }
    }

    fn project() -> Project {
        Project::new(
            "coffee-shop",
            "Coffee Shop",
            "file:///repos/coffee-shop.git",
        )
    }

    #[tokio::test]
    async fn static_build_requires_index_html() {
        let dir = tempfile::tempdir().unwrap();
        let project = generated(&dir.path().join("attempt"));
        tokio::fs::create_dir_all(&project.dir).await.unwrap();
        let err = StaticBuilder::new(dir.path().join("builds"))
            .build(&project, &workbench_core::AppSpec::default())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Build(_)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn static_build_rejects_symlinked_index_html() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let project = generated(&dir.path().join("attempt"));
        tokio::fs::create_dir_all(&project.dir).await.unwrap();
        tokio::fs::write(dir.path().join("outside.html"), "hi")
            .await
            .unwrap();
        symlink(
            dir.path().join("outside.html"),
            project.dir.join("index.html"),
        )
        .unwrap();

        let err = StaticBuilder::new(dir.path().join("builds"))
            .build(&project, &workbench_core::AppSpec::default())
            .await
            .unwrap_err();

        assert!(matches!(
            err,
            Error::Build(message) if message.contains("index.html") && message.contains("symlinks are not supported")
        ));
    }

    #[tokio::test]
    async fn build_copies_agent_files_without_git_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let attempt_dir = dir.path().join("worktrees").join("attempt-1");
        tokio::fs::create_dir_all(attempt_dir.join(".git"))
            .await
            .unwrap();
        tokio::fs::write(attempt_dir.join("index.html"), "hi")
            .await
            .unwrap();
        tokio::fs::write(attempt_dir.join(".git/HEAD"), "ref")
            .await
            .unwrap();

        let artifact = StaticBuilder::new(dir.path().join("builds"))
            .build(
                &generated(&attempt_dir),
                &workbench_core::AppSpec::default(),
            )
            .await
            .unwrap();
        assert_eq!(artifact.dir, dir.path().join("builds").join("attempt-1"));
        assert!(artifact.dir.join("index.html").is_file());
        assert!(!artifact.dir.join(".git").exists());
    }

    #[tokio::test]
    async fn build_digest_covers_the_sorted_artifact_tree() {
        let dir = tempfile::tempdir().unwrap();
        let attempt_dir = dir.path().join("worktrees").join("attempt-1");
        tokio::fs::create_dir_all(&attempt_dir).await.unwrap();
        tokio::fs::write(attempt_dir.join("index.html"), "page")
            .await
            .unwrap();
        tokio::fs::write(attempt_dir.join("README.md"), "first")
            .await
            .unwrap();
        let builder = StaticBuilder::new(dir.path().join("builds"));
        let spec = workbench_core::AppSpec::default();
        let first = builder
            .build(&generated(&attempt_dir), &spec)
            .await
            .unwrap();
        let same = builder
            .build(&generated(&attempt_dir), &spec)
            .await
            .unwrap();
        assert_eq!(first.image.digest, same.image.digest);

        tokio::fs::write(attempt_dir.join("README.md"), "second")
            .await
            .unwrap();
        let changed = builder
            .build(&generated(&attempt_dir), &spec)
            .await
            .unwrap();
        assert_ne!(first.image.digest, changed.image.digest);
    }

    #[tokio::test]
    async fn stage_creates_an_immutable_version_without_activating_it() {
        let dir = tempfile::tempdir().unwrap();
        let deployer = LocalDeployer::new(dir.path().join("deployments"));
        let project = project();
        let attempt = AttemptId::new_v4();
        let artifact_dir = dir.path().join("artifact");
        tokio::fs::create_dir_all(&artifact_dir).await.unwrap();
        tokio::fs::write(artifact_dir.join("index.html"), "content A")
            .await
            .unwrap();

        let deployment = deployer
            .stage(&artifact(&artifact_dir), &project, attempt)
            .await
            .unwrap();
        assert_eq!(deployment.url, "/apps/projects/coffee-shop/");
        assert_eq!(deployment.adapter, "local");
        assert_eq!(
            Path::new(&deployment.target),
            deployer.version_dir(&project, attempt)
        );
        assert!(Path::new(&deployment.target).join("index.html").is_file());

        let project_dir = deployer.project_dir(&project);
        assert!(!project_dir.join("current").exists());
        assert!(!project_dir.join(format!("{attempt}.tmp")).exists());
    }

    #[tokio::test]
    async fn activate_switches_the_pointer_and_keeps_older_versions() {
        let dir = tempfile::tempdir().unwrap();
        let deployer = LocalDeployer::new(dir.path().join("deployments"));
        let project = project();

        let older = AttemptId::new_v4();
        let newer = AttemptId::new_v4();
        for (attempt, content) in [(older, "content A"), (newer, "content B")] {
            let artifact_dir = dir.path().join(format!("artifact-{attempt}"));
            tokio::fs::create_dir_all(&artifact_dir).await.unwrap();
            tokio::fs::write(artifact_dir.join("index.html"), content)
                .await
                .unwrap();
            let deployment = deployer
                .stage(&artifact(&artifact_dir), &project, attempt)
                .await
                .unwrap();
            deployer
                .activate(&project, attempt, &deployment)
                .await
                .unwrap();
        }

        let current = tokio::fs::read_to_string(deployer.pointer_path(&project))
            .await
            .unwrap();
        assert_eq!(current, newer.to_string());
        assert_eq!(
            tokio::fs::read_to_string(deployer.version_dir(&project, older).join("index.html"))
                .await
                .unwrap(),
            "content A"
        );
    }

    #[tokio::test]
    async fn staging_a_new_version_leaves_the_pointer_alone() {
        let dir = tempfile::tempdir().unwrap();
        let deployer = LocalDeployer::new(dir.path().join("deployments"));
        let project = project();
        let artifact_dir = dir.path().join("artifact");
        tokio::fs::create_dir_all(&artifact_dir).await.unwrap();
        tokio::fs::write(artifact_dir.join("index.html"), "A")
            .await
            .unwrap();

        let first = AttemptId::new_v4();
        let deployment = deployer
            .stage(&artifact(&artifact_dir), &project, first)
            .await
            .unwrap();
        deployer
            .activate(&project, first, &deployment)
            .await
            .unwrap();

        let second = AttemptId::new_v4();
        deployer
            .stage(&artifact(&artifact_dir), &project, second)
            .await
            .unwrap();
        let current = tokio::fs::read_to_string(deployer.pointer_path(&project))
            .await
            .unwrap();
        assert_eq!(current, first.to_string());
    }

    #[tokio::test]
    async fn deactivate_removes_the_pointer_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let deployer = LocalDeployer::new(dir.path().join("deployments"));
        let project = project();
        tokio::fs::create_dir_all(deployer.project_dir(&project))
            .await
            .unwrap();
        tokio::fs::write(deployer.pointer_path(&project), "old")
            .await
            .unwrap();

        deployer.deactivate(&project).await.unwrap();
        assert!(!deployer.pointer_path(&project).exists());
        deployer.deactivate(&project).await.unwrap();
    }

    #[tokio::test]
    async fn rollback_removes_failed_version_and_restores_previous_pointer() {
        let dir = tempfile::tempdir().unwrap();
        let deployer = LocalDeployer::new(dir.path().join("deployments"));
        let project = project();
        let previous_attempt = AttemptId::new_v4();
        let failed_attempt = AttemptId::new_v4();
        let artifact_dir = dir.path().join("artifact");
        tokio::fs::create_dir_all(&artifact_dir).await.unwrap();
        tokio::fs::write(artifact_dir.join("index.html"), "previous")
            .await
            .unwrap();
        let previous = deployer
            .stage(&artifact(&artifact_dir), &project, previous_attempt)
            .await
            .unwrap();
        deployer
            .activate(&project, previous_attempt, &previous)
            .await
            .unwrap();
        tokio::fs::write(artifact_dir.join("index.html"), "failed")
            .await
            .unwrap();
        let failed = deployer
            .stage(&artifact(&artifact_dir), &project, failed_attempt)
            .await
            .unwrap();

        deployer
            .rollback(
                &project,
                &workbench_core::DeploymentRollback {
                    failed_attempt,
                    failed_candidate: failed,
                    previous: Some(workbench_core::DesiredDeployment {
                        project_id: project.id,
                        attempt_id: previous_attempt,
                        deployment: previous,
                        active: true,
                    }),
                },
            )
            .await
            .unwrap();

        assert_eq!(
            tokio::fs::read_to_string(deployer.pointer_path(&project))
                .await
                .unwrap(),
            previous_attempt.to_string()
        );
        assert!(!deployer.version_dir(&project, failed_attempt).exists());
    }

    #[tokio::test]
    async fn build_fails_loudly_when_static_index_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let attempt_dir = dir.path().join("attempt");
        tokio::fs::create_dir_all(&attempt_dir).await.unwrap();
        tokio::fs::write(attempt_dir.join("README.md"), "no entry here")
            .await
            .unwrap();
        let builds = dir.path().join("builds");

        let err = StaticBuilder::new(&builds)
            .build(
                &generated(&attempt_dir),
                &workbench_core::AppSpec::default(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&err, Error::Build(message) if message.contains("missing required index.html")),
            "unexpected error: {err}"
        );
        assert!(!builds.join("attempt").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn build_never_reads_the_git_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let attempt_dir = dir.path().join("attempt");
        let objects = attempt_dir.join(".git/objects");
        tokio::fs::create_dir_all(&objects).await.unwrap();
        tokio::fs::write(attempt_dir.join("index.html"), "hi")
            .await
            .unwrap();
        tokio::fs::write(objects.join("pack"), "data")
            .await
            .unwrap();
        std::fs::set_permissions(&objects, std::fs::Permissions::from_mode(0o000)).unwrap();

        let built = StaticBuilder::new(dir.path().join("builds"))
            .build(
                &generated(&attempt_dir),
                &workbench_core::AppSpec::default(),
            )
            .await;
        std::fs::set_permissions(&objects, std::fs::Permissions::from_mode(0o755)).unwrap();

        let artifact = built.expect("an unreadable .git must not be touched");
        assert!(artifact.dir.join("index.html").is_file());
        assert!(!artifact.dir.join(".git").exists());
    }
}
