use std::io;
use std::path::Path;
use tokio::fs;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

/// Replace `path` in one step, so readers see either the old or the new content,
/// never a half-written file. Creates missing parent directories.
///
/// For regenerable data (caches); use [`write_atomic_durable`] for user data.
pub async fn write_atomic(path: &Path, data: impl AsRef<[u8]>) -> io::Result<()> {
    write(path, data.as_ref(), false).await
}

/// Like [`write_atomic`], but flushes to disk before the swap so that a power
/// loss cannot leave an empty file behind.
pub async fn write_atomic_durable(path: &Path, data: impl AsRef<[u8]>) -> io::Result<()> {
    write(path, data.as_ref(), true).await
}

async fn write(path: &Path, data: &[u8], durable: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }
    // Same directory as the target: rename is only atomic within one filesystem.
    let temp = path.with_file_name(format!(".{}.tmp", Uuid::new_v4()));
    let result = async {
        let mut file = fs::File::create(&temp).await?;
        file.write_all(data).await?;
        file.flush().await?;
        if durable {
            file.sync_all().await?;
        }
        drop(file);
        fs::rename(&temp, path).await
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(&temp).await;
    }
    result
}

/// Reduce a client-supplied name to a single safe path component.
pub fn safe_file_name(name: &str) -> Option<&str> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    (!name.is_empty() && name != "." && name != ".." && !name.contains('\0')).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn write_atomic_replaces_content_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("reader-rust-atomic-{}", Uuid::new_v4()));
        let path = dir.join("nested").join("data.json");

        write_atomic(&path, "old").await.unwrap();
        write_atomic_durable(&path, "new").await.unwrap();

        assert_eq!(fs::read_to_string(&path).await.unwrap(), "new");
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        let _ = fs::remove_dir_all(&dir).await;
    }

    #[test]
    fn safe_file_name_strips_traversal() {
        assert_eq!(safe_file_name("封面.png"), Some("封面.png"));
        assert_eq!(safe_file_name("../../etc/passwd"), Some("passwd"));
        assert_eq!(safe_file_name("C:\\tmp\\a.png"), Some("a.png"));
        assert_eq!(safe_file_name("a/.."), None);
        assert_eq!(safe_file_name(""), None);
    }
}
