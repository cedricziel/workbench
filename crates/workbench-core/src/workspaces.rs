//! File operations on a workspace checkout. Every path is resolved against
//! the checkout root and rejected when it escapes it, names `.git`, or exceeds
//! the size limits a conversation can afford.

use crate::domain::{
    CodeWorkspaceDeletion, CodeWorkspaceEntry, CodeWorkspaceEntryKind, CodeWorkspaceFile,
    CodeWorkspaceListing, CodeWorkspaceWriteResult, RepoDiff,
};
use crate::{Error, Result};
use std::path::{Component, Path, PathBuf};

/// Most entries one listing returns.
pub const MAX_LIST_ENTRIES: usize = 1_000;
/// Deepest directory level a listing descends.
pub const MAX_LIST_DEPTH: usize = 8;
/// Largest file a read returns.
pub const MAX_READ_BYTES: u64 = 256 * 1024;
/// Largest content a write accepts.
pub const MAX_WRITE_BYTES: usize = 1024 * 1024;
/// Largest diff a workspace returns.
pub const MAX_DIFF_BYTES: usize = 64 * 1024;

pub(crate) fn relative(path: &str) -> Result<PathBuf> {
    let path = Path::new(path);
    if path.is_absolute() {
        return Err(Error::InvalidRequest(
            "workspace paths must be relative".into(),
        ));
    }
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                if part == ".git" {
                    return Err(Error::InvalidRequest(
                        "workspace paths may not touch .git".into(),
                    ));
                }
            }
            Component::CurDir => {}
            _ => {
                return Err(Error::InvalidRequest(
                    "workspace paths may not traverse outside the checkout".into(),
                ))
            }
        }
    }
    Ok(path.to_path_buf())
}

async fn canonical_root(root: &Path) -> Result<PathBuf> {
    tokio::fs::canonicalize(root).await.map_err(|err| {
        Error::InvalidRequest(format!(
            "workspace checkout {} is unreadable: {err}",
            root.display()
        ))
    })
}

async fn contained(root: &Path, target: &Path) -> Result<PathBuf> {
    let root = canonical_root(root).await?;
    let target = tokio::fs::canonicalize(target)
        .await
        .map_err(|err| Error::InvalidRequest(format!("workspace path is unreadable: {err}")))?;
    if !target.starts_with(&root) {
        return Err(Error::InvalidRequest(
            "workspace path escapes the checkout".into(),
        ));
    }
    Ok(target)
}

fn display_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Lists files and directories under `path`, skipping symlinks and `.git`.
pub async fn list(root: &Path, path: &str) -> Result<CodeWorkspaceListing> {
    let relative = relative(path)?;
    let root = canonical_root(root).await?;
    let start = contained(&root, &root.join(relative)).await?;
    if !start.is_dir() {
        return Err(Error::InvalidRequest(format!("not a directory: {path}")));
    }

    let mut entries = Vec::new();
    let mut truncated = false;
    let mut stack = vec![(start, 0usize)];
    'walk: while let Some((dir, depth)) = stack.pop() {
        let mut reader = tokio::fs::read_dir(&dir).await?;
        while let Some(entry) = reader.next_entry().await? {
            if entry.file_name() == ".git" {
                continue;
            }
            let file_type = entry.file_type().await?;
            if file_type.is_symlink() {
                continue;
            }
            if entries.len() >= MAX_LIST_ENTRIES {
                truncated = true;
                break 'walk;
            }
            let metadata = entry.metadata().await?;
            let kind = if file_type.is_dir() {
                CodeWorkspaceEntryKind::Directory
            } else {
                CodeWorkspaceEntryKind::File
            };
            entries.push(CodeWorkspaceEntry {
                path: display_path(&root, &entry.path()),
                kind,
                size: metadata.len(),
            });
            if file_type.is_dir() && depth < MAX_LIST_DEPTH {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(CodeWorkspaceListing {
        path: path.to_string(),
        entries,
        truncated,
    })
}

/// Reads a UTF-8 text file from the checkout.
pub async fn read(root: &Path, path: &str) -> Result<CodeWorkspaceFile> {
    let relative = relative(path)?;
    if relative.as_os_str().is_empty() {
        return Err(Error::InvalidRequest("a file path is required".into()));
    }
    let root = canonical_root(root).await?;
    let target = contained(&root, &root.join(&relative)).await?;
    let metadata = tokio::fs::metadata(&target).await?;
    if !metadata.is_file() {
        return Err(Error::InvalidRequest(format!("not a file: {path}")));
    }
    if metadata.len() > MAX_READ_BYTES {
        return Err(Error::InvalidRequest(format!(
            "file is larger than the {MAX_READ_BYTES} byte read limit: {path}"
        )));
    }
    let bytes = tokio::fs::read(&target).await?;
    if bytes.contains(&0) {
        return Err(Error::InvalidRequest(format!("file is binary: {path}")));
    }
    let content = String::from_utf8(bytes)
        .map_err(|_| Error::InvalidRequest(format!("file is not UTF-8 text: {path}")))?;
    Ok(CodeWorkspaceFile {
        path: path.to_string(),
        content,
    })
}

/// Writes one text file, creating parent directories.
pub async fn write(root: &Path, path: &str, content: &str) -> Result<CodeWorkspaceWriteResult> {
    if content.len() > MAX_WRITE_BYTES {
        return Err(Error::InvalidRequest(format!(
            "content is larger than the {MAX_WRITE_BYTES} byte write limit"
        )));
    }
    let relative = relative(path)?;
    if relative.as_os_str().is_empty() {
        return Err(Error::InvalidRequest("a file path is required".into()));
    }
    let root = canonical_root(root).await?;
    let target = root.join(&relative);

    if let Ok(metadata) = tokio::fs::symlink_metadata(&target).await {
        if metadata.file_type().is_symlink() {
            return Err(Error::InvalidRequest(format!(
                "refusing to write through a symlink: {path}"
            )));
        }
        if metadata.is_dir() {
            return Err(Error::InvalidRequest(format!("not a file: {path}")));
        }
    }

    let parent = target
        .parent()
        .ok_or_else(|| Error::InvalidRequest("a file path is required".into()))?;
    tokio::fs::create_dir_all(parent).await?;
    let parent = contained(&root, parent).await?;
    let target = parent.join(
        target
            .file_name()
            .ok_or_else(|| Error::InvalidRequest("a file path is required".into()))?,
    );
    tokio::fs::write(&target, content).await?;

    Ok(CodeWorkspaceWriteResult {
        path: path.to_string(),
        bytes: content.len() as u64,
    })
}

/// Deletes one file or empty directory from the checkout.
pub async fn delete(root: &Path, path: &str) -> Result<CodeWorkspaceDeletion> {
    let relative = relative(path)?;
    if relative.as_os_str().is_empty() {
        return Err(Error::InvalidRequest("a path is required".into()));
    }
    let root = canonical_root(root).await?;
    let target = contained(&root, &root.join(&relative)).await?;
    let metadata = tokio::fs::symlink_metadata(&target).await?;
    if metadata.is_dir() {
        let mut reader = tokio::fs::read_dir(&target).await?;
        if reader.next_entry().await?.is_some() {
            return Err(Error::InvalidRequest(format!(
                "directory is not empty: {path}"
            )));
        }
        tokio::fs::remove_dir(&target).await?;
    } else {
        tokio::fs::remove_file(&target).await?;
    }
    Ok(CodeWorkspaceDeletion { deleted: true })
}

/// Truncates an oversized diff at a character boundary.
pub fn cap_diff(mut diff: RepoDiff) -> RepoDiff {
    if diff.diff.len() > MAX_DIFF_BYTES {
        let mut end = MAX_DIFF_BYTES;
        while !diff.diff.is_char_boundary(end) {
            end -= 1;
        }
        diff.diff.truncate(end);
        diff.truncated = true;
    }
    if diff.status.len() > MAX_LIST_ENTRIES {
        diff.status.truncate(MAX_LIST_ENTRIES);
        diff.truncated = true;
    }
    diff
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        dir
    }

    #[tokio::test]
    async fn listing_is_relative_and_sorted() {
        let dir = checkout();
        let listing = list(dir.path(), "").await.unwrap();
        let paths: Vec<_> = listing
            .entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(paths, vec!["src", "src/main.rs"]);
        assert!(!listing.truncated);
    }

    #[tokio::test]
    async fn reads_and_writes_stay_inside_the_checkout() {
        let dir = checkout();
        let file = read(dir.path(), "src/main.rs").await.unwrap();
        assert!(file.content.contains("fn main"));

        write(dir.path(), "src/lib.rs", "pub fn value() -> u8 { 1 }\n")
            .await
            .unwrap();
        assert_eq!(
            read(dir.path(), "src/lib.rs").await.unwrap().content,
            "pub fn value() -> u8 { 1 }\n"
        );

        assert!(read(dir.path(), "../outside").await.is_err());
        assert!(write(dir.path(), "/absolute", "x").await.is_err());
        assert!(write(dir.path(), ".git/config", "x").await.is_err());
    }

    #[tokio::test]
    async fn symlinks_that_escape_are_rejected() {
        let dir = checkout();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "nope").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("secret"), dir.path().join("link")).unwrap();

        assert!(read(dir.path(), "link").await.is_err());
        assert!(write(dir.path(), "link", "overwritten").await.is_err());
    }

    #[tokio::test]
    async fn oversized_and_binary_files_are_refused() {
        let dir = checkout();
        std::fs::write(dir.path().join("big"), vec![b'a'; MAX_WRITE_BYTES + 1]).unwrap();
        std::fs::write(dir.path().join("binary"), [0u8, 1, 2]).unwrap();

        assert!(read(dir.path(), "big").await.is_err());
        assert!(read(dir.path(), "binary").await.is_err());
        assert!(write(dir.path(), "big", &"x".repeat(MAX_WRITE_BYTES + 1))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn deletes_files_and_refuses_non_empty_directories() {
        let dir = checkout();
        assert!(delete(dir.path(), "src").await.is_err());
        delete(dir.path(), "src/main.rs").await.unwrap();
        delete(dir.path(), "src").await.unwrap();
        assert!(!dir.path().join("src").exists());
        assert!(delete(dir.path(), "src").await.is_err());
    }
}
