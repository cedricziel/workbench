use flate2::write::GzEncoder;
use flate2::Compression;
use serde::Serialize;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use tar::{Builder, EntryType, Header};
use workbench_core::{Attempt, Project, Repository};

#[derive(Debug, thiserror::Error)]
pub enum WorkerArtifactError {
    #[error("invalid source snapshot: {0}")]
    InvalidSnapshot(String),
    #[error("source snapshot I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

pub async fn create_repository_source_snapshot(
    repository: &dyn Repository,
    project: &Project,
    attempt: &Attempt,
) -> workbench_core::Result<Vec<u8>> {
    let checkout = std::env::temp_dir().join(format!(
        "workbench-source-{}-{}",
        attempt.id,
        uuid::Uuid::new_v4()
    ));
    let result = async {
        repository.checkout(project, &checkout).await?;
        let input = serde_json::json!({
            "attempt_id": attempt.id,
            "project_id": attempt.project_id,
            "name": attempt.name,
            "prompt": attempt.prompt,
            "stage": attempt.stage,
        });
        create_source_snapshot(&checkout, &input)
            .map_err(|error| workbench_core::Error::Repository(error.to_string()))
    }
    .await;
    let cleanup = tokio::fs::remove_dir_all(&checkout).await;
    if let Err(error) = cleanup {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(error = %error, "failed to remove worker source snapshot checkout");
        }
    }
    result
}

/// Creates a gzip-compressed tar snapshot without repository metadata.
pub fn create_source_snapshot<T: Serialize>(
    root: &Path,
    attempt_input: &T,
) -> Result<Vec<u8>, WorkerArtifactError> {
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut archive = Builder::new(encoder);
    append_snapshot_dir(&mut archive, root, root)?;

    let attempt_json = serde_json::to_vec(attempt_input)
        .map_err(|error| WorkerArtifactError::InvalidSnapshot(error.to_string()))?;
    append_file(&mut archive, "workbench-attempt.json", &attempt_json)?;

    let encoder = archive.into_inner().map_err(WorkerArtifactError::Io)?;
    encoder.finish().map_err(WorkerArtifactError::Io)
}

fn append_snapshot_dir(
    archive: &mut Builder<GzEncoder<Vec<u8>>>,
    root: &Path,
    dir: &Path,
) -> Result<(), WorkerArtifactError> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            return Err(WorkerArtifactError::InvalidSnapshot(format!(
                "source tree contains a symlink: {}",
                path.display()
            )));
        }
        if metadata.is_dir() {
            append_snapshot_dir(archive, root, &path)?;
        } else if metadata.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| WorkerArtifactError::InvalidSnapshot(error.to_string()))?;
            append_file(archive, relative, &fs::read(&path)?)?;
        } else {
            return Err(WorkerArtifactError::InvalidSnapshot(format!(
                "source tree contains an unsupported file: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn append_file(
    archive: &mut Builder<GzEncoder<Vec<u8>>>,
    path: impl AsRef<Path>,
    contents: &[u8],
) -> Result<(), WorkerArtifactError> {
    let mut header = Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_size(contents.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, path, Cursor::new(contents))
        .map_err(WorkerArtifactError::Io)
}

#[cfg(test)]
mod tests {
    use super::create_source_snapshot;
    use flate2::read::GzDecoder;
    use std::fs;
    use std::io::Read;
    use tar::Archive;

    #[test]
    fn source_snapshot_excludes_git_and_includes_attempt_input() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("index.html"), "source").unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/config"), "credential=secret").unwrap();

        let snapshot = create_source_snapshot(
            dir.path(),
            &serde_json::json!({"id":"attempt-1","prompt":"build a page"}),
        )
        .unwrap();
        let mut archive = Archive::new(GzDecoder::new(snapshot.as_slice()));
        let mut files = Vec::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().to_string();
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();
            files.push((path, content));
        }
        assert!(files
            .iter()
            .any(|(path, content)| { path == "index.html" && content == "source" }));
        assert!(files.iter().any(|(path, content)| {
            path == "workbench-attempt.json" && content.contains("build a page")
        }));
        assert!(files.iter().all(|(path, content)| {
            !path.starts_with(".git/") && !content.contains("credential=secret")
        }));
    }
}
