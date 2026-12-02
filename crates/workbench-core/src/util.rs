use std::path::Path;

/// Recursively copy a directory tree. Symlinks and special files are skipped.
pub async fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(to).await?;
    let mut entries = tokio::fs::read_dir(from).await?;
    while let Some(entry) = entries.next_entry().await? {
        let file_type = entry.file_type().await?;
        let target = to.join(entry.file_name());
        if file_type.is_dir() {
            Box::pin(copy_dir(&entry.path(), &target)).await?;
        } else if file_type.is_file() {
            tokio::fs::copy(entry.path(), &target).await?;
        }
    }
    Ok(())
}

/// Replaces every occurrence of `secret` so captured command output can be
/// stored or logged.
pub fn redact(secret: &str, text: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    text.replace(secret, "<redacted>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_removes_every_occurrence() {
        let text = "https://token-123@host token-123 failed";
        assert_eq!(
            redact("token-123", text),
            "https://<redacted>@host <redacted> failed"
        );
    }

    #[test]
    fn redact_without_a_secret_is_a_no_op() {
        assert_eq!(redact("", "unchanged"), "unchanged");
    }

    #[tokio::test]
    async fn copy_dir_skips_symlinks() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        tokio::fs::write(src.path().join("file.txt"), "hello")
            .await
            .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hostname", src.path().join("link")).unwrap();

        copy_dir(src.path(), &dst.path().join("copy"))
            .await
            .unwrap();
        assert!(dst.path().join("copy/file.txt").is_file());
        assert!(!dst.path().join("copy/link").exists());
    }
}
