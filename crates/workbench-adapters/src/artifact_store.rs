use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use workbench_core::{Artifact, ArtifactStore, AttemptId, Error, Result};

pub struct FilesystemArtifactStore {
    root: PathBuf,
}

impl FilesystemArtifactStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn archive_path(&self, attempt_id: AttemptId, digest: &str) -> Result<PathBuf> {
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::Build("invalid artifact digest".into()));
        }
        Ok(self
            .root
            .join(attempt_id.to_string())
            .join(format!("{digest}.tar.gz")))
    }
}

#[async_trait]
impl ArtifactStore for FilesystemArtifactStore {
    async fn validate_archive(&self, archive: &[u8], max_bytes: usize) -> Result<()> {
        let archive = archive.to_vec();
        tokio::task::spawn_blocking(move || {
            crate::validate_artifact_archive(&archive, max_bytes, max_bytes)
                .map(|_| ())
                .map_err(|error| Error::InvalidRequest(error.to_string()))
        })
        .await
        .map_err(|error| {
            Error::InvalidRequest(format!("artifact validation task failed: {error}"))
        })?
    }

    async fn put_archive(
        &self,
        attempt_id: AttemptId,
        digest: &str,
        archive: &[u8],
        max_bytes: usize,
    ) -> Result<()> {
        self.validate_archive(archive, max_bytes).await?;
        let expected = hex::encode(Sha256::digest(archive));
        if expected != digest {
            return Err(Error::InvalidRequest(
                "artifact SHA-256 digest does not match".into(),
            ));
        }
        let path = self.archive_path(attempt_id, digest)?;
        let parent = path
            .parent()
            .ok_or_else(|| Error::Build("artifact path has no parent".into()))?;
        tokio::fs::create_dir_all(parent).await?;
        let temporary = parent.join(format!(".{digest}-{}.tmp", uuid::Uuid::new_v4()));
        if let Err(error) = tokio::fs::write(&temporary, archive).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error.into());
        }
        if let Err(error) = tokio::fs::rename(&temporary, path).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error.into());
        }
        Ok(())
    }

    async fn get_archive(&self, attempt_id: AttemptId, digest: &str) -> Result<Vec<u8>> {
        Ok(tokio::fs::read(self.archive_path(attempt_id, digest)?).await?)
    }

    async fn restore_build(
        &self,
        attempt_id: AttemptId,
        digest: &str,
        max_bytes: usize,
    ) -> Result<(Artifact, tempfile::TempDir)> {
        let archive = self.get_archive(attempt_id, digest).await?;
        let directory = tempfile::Builder::new()
            .prefix("workbench-worker-build-")
            .tempdir()?;
        let destination = directory.path().to_path_buf();
        let digest = digest.to_owned();
        let artifact = tokio::task::spawn_blocking(move || {
            crate::restore_build_artifact(&archive, &destination, &digest, max_bytes)
        })
        .await
        .map_err(|error| Error::Build(format!("artifact restore task failed: {error}")))??;
        Ok((artifact, directory))
    }

    async fn remove_archive(&self, attempt_id: AttemptId, digest: &str) -> Result<()> {
        match tokio::fs::remove_file(self.archive_path(attempt_id, digest)?).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use tar::{Builder, Header};

    fn archive() -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        let contents = b"artifact";
        let mut header = Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, "index.html", &contents[..])
            .unwrap();
        let encoder = archive.into_inner().unwrap();
        encoder.finish().unwrap()
    }

    #[tokio::test]
    async fn filesystem_artifact_store_round_trips_and_removes_archives() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilesystemArtifactStore::new(dir.path());
        let attempt_id = AttemptId::new_v4();
        let archive = archive();
        let digest = hex::encode(Sha256::digest(&archive));

        store
            .put_archive(attempt_id, &digest, &archive, 64 * 1024)
            .await
            .unwrap();
        assert_eq!(
            store.get_archive(attempt_id, &digest).await.unwrap(),
            archive
        );
        store
            .put_archive(attempt_id, &digest, &archive, 64 * 1024)
            .await
            .unwrap();
        store.remove_archive(attempt_id, &digest).await.unwrap();
        assert!(store.get_archive(attempt_id, &digest).await.is_err());
    }

    #[tokio::test]
    async fn filesystem_artifact_store_rejects_bad_digest_and_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilesystemArtifactStore::new(dir.path());
        let attempt_id = AttemptId::new_v4();
        let archive = archive();
        let digest = hex::encode(Sha256::digest(&archive));
        assert!(store
            .put_archive(attempt_id, &digest, &archive, 1)
            .await
            .is_err());
        assert!(store
            .put_archive(attempt_id, &"0".repeat(64), &archive, 64 * 1024)
            .await
            .is_err());
        assert!(!dir.path().join(attempt_id.to_string()).exists());
    }
}
