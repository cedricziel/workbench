use flate2::write::GzEncoder;
use flate2::Compression;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use tar::{Builder, EntryType, Header};
use workbench_core::{
    AppSpec, Artifact, Attempt, OciDigest, OciImageDescriptor, Project, Repository,
};

pub const MAX_SOURCE_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum WorkerArtifactError {
    #[error("invalid source snapshot: {0}")]
    InvalidSnapshot(String),
    #[error("source snapshot I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("artifact archive exceeds the compressed size limit")]
    CompressedLimit,
    #[error("artifact archive exceeds the expanded size limit")]
    ExpandedLimit,
    #[error("invalid artifact archive: {0}")]
    InvalidArchive(String),
}

/// Validates a gzip tar archive and returns its uncompressed tar stream.
pub fn validate_artifact_archive(
    compressed: &[u8],
    compressed_limit: usize,
    expanded_limit: usize,
) -> Result<Vec<u8>, WorkerArtifactError> {
    if compressed.len() > compressed_limit {
        return Err(WorkerArtifactError::CompressedLimit);
    }
    let decoder = flate2::read::GzDecoder::new(compressed);
    let mut expanded = Vec::new();
    decoder
        .take(expanded_limit.saturating_add(1) as u64)
        .read_to_end(&mut expanded)?;
    if expanded.len() > expanded_limit {
        return Err(WorkerArtifactError::ExpandedLimit);
    }

    let mut archive = tar::Archive::new(Cursor::new(&expanded));
    let entries = archive
        .entries()
        .map_err(|error| WorkerArtifactError::InvalidArchive(error.to_string()))?;
    let mut expanded_files = 0u64;
    let mut paths = HashSet::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| WorkerArtifactError::InvalidArchive(error.to_string()))?;
        let path = entry
            .path()
            .map_err(|error| WorkerArtifactError::InvalidArchive(error.to_string()))?;
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                ) || component.as_os_str() == ".git"
            })
        {
            return Err(WorkerArtifactError::InvalidArchive(
                "absolute paths, parent traversal, and .git entries are not allowed".into(),
            ));
        }
        let normalized_path = path
            .components()
            .filter(|component| *component != Component::CurDir)
            .collect::<PathBuf>();
        if !paths.insert(normalized_path) {
            return Err(WorkerArtifactError::InvalidArchive(
                "duplicate archive paths are not allowed".into(),
            ));
        }
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(WorkerArtifactError::InvalidArchive(
                "links and special entries are not allowed".into(),
            ));
        }
        expanded_files = expanded_files.saturating_add(entry.size());
        if expanded_files > expanded_limit as u64 {
            return Err(WorkerArtifactError::ExpandedLimit);
        }
    }
    Ok(expanded)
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
        let checkout = checkout.clone();
        tokio::task::spawn_blocking(move || create_source_snapshot(&checkout, &input))
            .await
            .map_err(|error| {
                workbench_core::Error::Repository(format!("source snapshot task failed: {error}"))
            })?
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

/// Restores a validated worker source archive into a fresh repository checkout
/// and publishes it through the repository adapter on the control plane.
pub async fn commit_generated_source(
    repository: &dyn Repository,
    project: &Project,
    attempt: &Attempt,
    compressed: &[u8],
    max_bytes: usize,
) -> workbench_core::Result<()> {
    let compressed = compressed.to_vec();
    let expanded = tokio::task::spawn_blocking(move || {
        validate_artifact_archive(&compressed, max_bytes, max_bytes)
    })
    .await
    .map_err(|error| {
        workbench_core::Error::Repository(format!("source validation task failed: {error}"))
    })?
    .map_err(|error| workbench_core::Error::Repository(error.to_string()))?;
    let checkout = std::env::temp_dir().join(format!(
        "workbench-worker-source-{}-{}",
        attempt.id,
        uuid::Uuid::new_v4()
    ));
    let result = async {
        repository.checkout(project, &checkout).await?;
        let extraction_checkout = checkout.clone();
        tokio::task::spawn_blocking(move || extract_worker_source(&extraction_checkout, expanded))
            .await
            .map_err(|error| {
                workbench_core::Error::Repository(format!("source extraction task failed: {error}"))
            })??;
        repository
            .replace_attempt_branch(project, attempt.id, &checkout, "generated source")
            .await
    }
    .await;
    if let Err(error) = tokio::fs::remove_dir_all(&checkout).await {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(error = %error, "failed to remove worker source checkout");
        }
    }
    result
}

/// Restores build output from a validated worker archive into the temporary
/// directory supplied by the control plane.
pub fn restore_build_artifact(
    compressed: &[u8],
    destination: &Path,
    digest: &str,
    max_bytes: usize,
) -> workbench_core::Result<Artifact> {
    let expanded = validate_artifact_archive(compressed, max_bytes, max_bytes)
        .map_err(|error| workbench_core::Error::Build(error.to_string()))?;
    fs::create_dir_all(destination)?;
    let mut archive = tar::Archive::new(Cursor::new(expanded));
    for entry in archive
        .entries()
        .map_err(|error| workbench_core::Error::Build(error.to_string()))?
    {
        let mut entry = entry.map_err(|error| workbench_core::Error::Build(error.to_string()))?;
        let relative = entry
            .path()
            .map_err(|error| workbench_core::Error::Build(error.to_string()))?
            .into_owned();
        if relative == Path::new("workbench-attempt.json") {
            continue;
        }
        let path = destination.join(relative);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(path)?;
        } else {
            let parent = path.parent().ok_or_else(|| {
                workbench_core::Error::Build("archive entry has no parent".into())
            })?;
            fs::create_dir_all(parent)?;
            let mut file = fs::File::create(path)?;
            std::io::copy(&mut entry, &mut file)?;
        }
    }
    let app_spec = AppSpec::read_from(destination)?;
    let digest = OciDigest::parse(format!("sha256:{digest}"))?;
    Ok(Artifact {
        dir: destination.to_path_buf(),
        image: OciImageDescriptor {
            repository: "workbench/worker-artifact".into(),
            digest,
            app_spec,
        },
    })
}

fn extract_worker_source(checkout: &Path, expanded: Vec<u8>) -> workbench_core::Result<()> {
    for entry in std::fs::read_dir(checkout)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let path = entry.path();
        let kind = std::fs::symlink_metadata(&path)?.file_type();
        if kind.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
    }

    let mut archive = tar::Archive::new(Cursor::new(expanded));
    for entry in archive
        .entries()
        .map_err(|error| workbench_core::Error::Repository(error.to_string()))?
    {
        let mut entry =
            entry.map_err(|error| workbench_core::Error::Repository(error.to_string()))?;
        let relative = entry
            .path()
            .map_err(|error| workbench_core::Error::Repository(error.to_string()))?
            .into_owned();
        if relative == Path::new("workbench-attempt.json") {
            continue;
        }
        let destination = checkout.join(&relative);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&destination)?;
        } else {
            let parent = destination.parent().ok_or_else(|| {
                workbench_core::Error::Repository("archive entry has no parent".into())
            })?;
            std::fs::create_dir_all(parent)?;
            let mut file = std::fs::File::create(destination)?;
            std::io::copy(&mut entry, &mut file)?;
        }
    }
    Ok(())
}

/// Creates a gzip-compressed tar snapshot without repository metadata.
pub fn create_source_snapshot<T: Serialize>(
    root: &Path,
    attempt_input: &T,
) -> Result<Vec<u8>, WorkerArtifactError> {
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut archive = Builder::new(encoder);
    let mut expanded_bytes = 0;
    append_snapshot_dir(&mut archive, root, root, &mut expanded_bytes)?;

    let attempt_json = serde_json::to_vec(attempt_input)
        .map_err(|error| WorkerArtifactError::InvalidSnapshot(error.to_string()))?;
    add_snapshot_size(&mut expanded_bytes, attempt_json.len() as u64)?;
    append_file(&mut archive, "workbench-attempt.json", &attempt_json)?;

    let encoder = archive.into_inner().map_err(WorkerArtifactError::Io)?;
    encoder.finish().map_err(WorkerArtifactError::Io)
}

fn append_snapshot_dir(
    archive: &mut Builder<GzEncoder<Vec<u8>>>,
    root: &Path,
    dir: &Path,
    expanded_bytes: &mut u64,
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
            append_snapshot_dir(archive, root, &path, expanded_bytes)?;
        } else if metadata.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| WorkerArtifactError::InvalidSnapshot(error.to_string()))?;
            if relative == Path::new("workbench-attempt.json") {
                return Err(WorkerArtifactError::InvalidSnapshot(
                    "repository contains the reserved workbench-attempt.json path".into(),
                ));
            }
            add_snapshot_size(expanded_bytes, metadata.len())?;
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

fn add_snapshot_size(total: &mut u64, bytes: u64) -> Result<(), WorkerArtifactError> {
    *total = total.saturating_add(bytes);
    if *total > MAX_SOURCE_SNAPSHOT_BYTES {
        return Err(WorkerArtifactError::InvalidSnapshot(format!(
            "source snapshot exceeds the {MAX_SOURCE_SNAPSHOT_BYTES} byte expanded size limit"
        )));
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
    use super::WorkerArtifactError;
    use super::{create_source_snapshot, validate_artifact_archive};
    use flate2::read::GzDecoder;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::fs;
    use std::io::{Cursor, Read};
    use tar::{Archive, Builder, EntryType, Header};

    fn archive(path: &str, kind: EntryType, bytes: &[u8]) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = Builder::new(encoder);
        let mut header = Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        header.set_cksum();
        builder.append(&header, bytes).unwrap();
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn duplicate_archive(path: &str) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = Builder::new(encoder);
        for bytes in [b"first".as_slice(), b"second".as_slice()] {
            let mut header = Header::new_gnu();
            header.set_entry_type(EntryType::Regular);
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            builder
                .append_data(&mut header, path, Cursor::new(bytes))
                .unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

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

    #[test]
    fn archive_validator_checks_size_paths_and_links() {
        let valid = archive("index.html", EntryType::Regular, b"page");
        assert!(validate_artifact_archive(&valid, 20_000, 20_000).is_ok());
        assert!(validate_artifact_archive(&valid, 4, 20_000).is_err());
        assert!(validate_artifact_archive(&valid, 20_000, 128).is_err());

        for path in [
            "../escape",
            "/absolute",
            "nested/../../escape",
            ".git/config",
        ] {
            let bad = archive(path, EntryType::Regular, b"bad");
            assert!(
                validate_artifact_archive(&bad, 20_000, 20_000).is_err(),
                "{path}"
            );
        }
        for kind in [EntryType::Symlink, EntryType::Link] {
            let bad = archive("link", kind, b"target");
            assert!(
                validate_artifact_archive(&bad, 20_000, 20_000).is_err(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn archive_validator_rejects_duplicate_normalized_paths() {
        let duplicate = duplicate_archive("nested/./index.html");
        assert!(validate_artifact_archive(&duplicate, 20_000, 20_000).is_err());
    }

    #[test]
    fn source_snapshot_rejects_reserved_attempt_input_path() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("workbench-attempt.json"), "customer source").unwrap();

        let result = create_source_snapshot(dir.path(), &serde_json::json!({"id":"a"}));

        assert!(
            matches!(result, Err(WorkerArtifactError::InvalidSnapshot(message)) if message.contains("reserved"))
        );
    }

    #[test]
    fn source_snapshot_enforces_uncompressed_size_limit_while_building() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("large.bin"),
            vec![0_u8; super::MAX_SOURCE_SNAPSHOT_BYTES as usize + 1],
        )
        .unwrap();

        let result = create_source_snapshot(dir.path(), &serde_json::json!({"id":"a"}));

        assert!(
            matches!(result, Err(WorkerArtifactError::InvalidSnapshot(message)) if message.contains("exceeds"))
        );
    }
}
