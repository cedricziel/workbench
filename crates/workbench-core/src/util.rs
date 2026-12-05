use std::path::Path;

/// Recursively copy a directory tree. Symlinks and special files are skipped.
pub async fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    copy_dir_excluding(from, to, None).await
}

/// Like [`copy_dir`], but never reads or writes the top-level entry named
/// `excluded`. Skipping beats copying and deleting: on slow volumes every
/// file written costs, and a git checkout carries dozens of them.
pub async fn copy_dir_excluding(
    from: &Path,
    to: &Path,
    excluded: Option<&str>,
) -> std::io::Result<()> {
    tokio::fs::create_dir_all(to).await?;
    let mut entries = tokio::fs::read_dir(from).await?;
    while let Some(entry) = entries.next_entry().await? {
        if excluded.is_some_and(|name| entry.file_name() == name) {
            continue;
        }
        let file_type = entry.file_type().await?;
        let target = to.join(entry.file_name());
        if file_type.is_dir() {
            Box::pin(copy_dir_excluding(&entry.path(), &target, None)).await?;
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

/// Self-authored text for a rejected remote call: the status and its reason,
/// never the response body.
pub fn remote_failure(service: &str, action: &str, status: &str) -> String {
    format!("{service} {action} rejected with {status}")
}

/// Self-authored text for a remote call that never reached the server. The
/// transport error itself carries the URL, so it is logged, never persisted.
pub fn transport_failure(service: &str, action: &str) -> String {
    format!("{service} {action} could not be reached")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_failure_names_the_call_and_status() {
        assert_eq!(
            remote_failure("forgejo", "create repository", "422 Unprocessable Entity"),
            "forgejo create repository rejected with 422 Unprocessable Entity"
        );
    }

    #[test]
    fn transport_failure_names_the_call_and_nothing_else() {
        assert_eq!(
            transport_failure("forgejo", "create repository"),
            "forgejo create repository could not be reached"
        );
    }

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

    #[tokio::test]
    async fn copy_dir_excluding_skips_the_named_top_level_entry_only() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        tokio::fs::create_dir_all(src.path().join(".git/objects"))
            .await
            .unwrap();
        tokio::fs::write(src.path().join(".git/HEAD"), "ref")
            .await
            .unwrap();
        tokio::fs::create_dir_all(src.path().join("docs/.git"))
            .await
            .unwrap();
        tokio::fs::write(src.path().join("docs/.git/keep"), "nested")
            .await
            .unwrap();
        tokio::fs::write(src.path().join("index.html"), "hi")
            .await
            .unwrap();

        let copy = dst.path().join("copy");
        copy_dir_excluding(src.path(), &copy, Some(".git"))
            .await
            .unwrap();
        assert!(copy.join("index.html").is_file());
        assert!(!copy.join(".git").exists());
        assert!(copy.join("docs/.git/keep").is_file());
    }
}
