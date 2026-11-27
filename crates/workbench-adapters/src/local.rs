use async_trait::async_trait;
use std::path::{Component, Path, PathBuf};
use workbench_core::{
    util::copy_dir, Artifact, Builder, Deployer, Deployment, Error, GeneratedProject, JobId, Result,
};

/// Copies the generated project into a clean artifact tree and validates the
/// standard contract. A container builder can replace this without touching
/// the pipeline.
pub struct StaticBuilder;

#[async_trait]
impl Builder for StaticBuilder {
    fn name(&self) -> &'static str {
        "static"
    }

    async fn build(&self, project: &GeneratedProject) -> Result<Artifact> {
        let entry = safe_join(&project.dir, &project.manifest.entry).ok_or_else(|| {
            Error::Build(format!("invalid entry path: {}", project.manifest.entry))
        })?;
        if !entry.is_file() {
            return Err(Error::Build(format!(
                "entry {} not found in generated project",
                project.manifest.entry
            )));
        }

        let build_dir = project
            .dir
            .parent()
            .unwrap_or(project.dir.as_path())
            .join("build");
        if build_dir.exists() {
            tokio::fs::remove_dir_all(&build_dir)
                .await
                .map_err(|err| Error::Build(err.to_string()))?;
        }
        copy_dir(&project.dir, &build_dir)
            .await
            .map_err(|err| Error::Build(err.to_string()))?;

        Ok(Artifact {
            dir: build_dir,
            manifest: project.manifest.clone(),
        })
    }
}

/// Publishes artifacts under a directory the web server exposes at `/apps/`.
/// The Docker/Kubernetes/PaaS adapters implement the same trait and report
/// their own URL.
pub struct LocalDeployer {
    root: PathBuf,
}

impl LocalDeployer {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

#[async_trait]
impl Deployer for LocalDeployer {
    fn name(&self) -> &'static str {
        "local"
    }

    async fn deploy(&self, artifact: &Artifact, job: JobId) -> Result<Deployment> {
        let dest = self.root.join(job.to_string());
        if dest.exists() {
            tokio::fs::remove_dir_all(&dest)
                .await
                .map_err(|err| Error::Deploy(err.to_string()))?;
        }
        copy_dir(&artifact.dir, &dest)
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|err| Error::Deploy(err.to_string()))?;

        Ok(Deployment {
            url: format!("/apps/{job}/"),
            target: dest.display().to_string(),
            adapter: self.name().to_string(),
        })
    }
}

fn safe_join(base: &Path, relative: &str) -> Option<PathBuf> {
    let relative = Path::new(relative);
    if relative.is_absolute() {
        return None;
    }
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(base.join(relative))
}

#[cfg(test)]
mod tests {
    use super::*;
    use workbench_core::AppKind;

    fn project(dir: &Path) -> GeneratedProject {
        GeneratedProject {
            dir: dir.to_path_buf(),
            manifest: workbench_core::Manifest {
                name: "demo".into(),
                kind: AppKind::Static,
                entry: "index.html".into(),
                description: None,
            },
        }
    }

    #[tokio::test]
    async fn build_rejects_traversal_entries() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = project(dir.path());
        project.manifest.entry = "../secret".into();
        tokio::fs::write(dir.path().join("index.html"), "hi")
            .await
            .unwrap();

        let err = StaticBuilder.build(&project).await.unwrap_err();
        assert!(matches!(err, Error::Build(_)));
    }
}
