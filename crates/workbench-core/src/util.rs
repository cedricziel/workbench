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
