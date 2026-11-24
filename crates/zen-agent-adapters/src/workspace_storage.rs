//! Platform-owned immutable file bytes. Logical/user paths never select byte paths.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub struct OpenedWorkspaceBlob {
    pub file: tokio::fs::File,
    pub size: u64,
    pub expected_sha256: String,
}

pub struct WorkspaceFileStorage {
    root: PathBuf,
}
impl WorkspaceFileStorage {
    pub fn new(root: &Path) -> Result<Self> {
        match std::fs::create_dir(root) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        let meta = std::fs::symlink_metadata(root)?;
        ensure!(
            meta.is_dir() && !meta.file_type().is_symlink(),
            "workspace.storage_link_denied"
        );
        Ok(Self {
            root: std::fs::canonicalize(root)?,
        })
    }
    fn path(&self, id: &str) -> Result<PathBuf> {
        let uuid = uuid::Uuid::parse_str(id)?;
        ensure!(uuid.to_string() == id, "workspace.invalid_blob_id");
        Ok(self.root.join(id))
    }
    pub async fn write_stream<R: tokio::io::AsyncRead + Unpin>(
        &self,
        id: &str,
        size: u64,
        mut reader: R,
    ) -> Result<String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        ensure!(size <= 100 * 1024 * 1024, "workspace.file_too_large");
        let destination = self.path(id)?;
        let temporary = destination.with_extension("part");
        let result = async {
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .await?;
            let mut buffer = vec![0u8; 65536];
            let mut total = 0u64;
            let mut hash = Sha256::new();
            loop {
                let n = reader.read(&mut buffer).await?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                ensure!(total <= size, "workspace.content_length_mismatch");
                hash.update(&buffer[..n]);
                file.write_all(&buffer[..n]).await?;
            }
            ensure!(total == size, "workspace.content_length_mismatch");
            file.sync_all().await?;
            drop(file);
            // Atomic, no-clobber installation on the same filesystem. The temporary link
            // is removed before metadata can make the immutable blob visible.
            tokio::fs::hard_link(&temporary, &destination).await?;
            tokio::fs::remove_file(&temporary).await?;
            Ok(format!("{:x}", hash.finalize()))
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&temporary).await;
        }
        result
    }
    pub fn read(&self, id: &str, size: u64, hash: &str) -> Result<Vec<u8>> {
        ensure!(size <= 100 * 1024 * 1024, "workspace.file_too_large");
        let file = crate::sandbox::docker::open_regular_file_no_follow(&self.path(id)?)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() == size,
            "workspace.file_corrupt"
        );
        let mut bytes = Vec::new();
        file.take(size + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == size && format!("{:x}", Sha256::digest(&bytes)) == hash,
            "workspace.file_corrupt"
        );
        Ok(bytes)
    }

    /// Opens an immutable blob for bounded-memory async streaming without loading it into RAM.
    /// Callers must verify the accumulated byte count and SHA-256 digest at EOF.
    pub fn open_stream(&self, id: &str, size: u64, hash: &str) -> Result<OpenedWorkspaceBlob> {
        ensure!(size <= 100 * 1024 * 1024, "workspace.file_too_large");
        let file = crate::sandbox::docker::open_regular_file_no_follow(&self.path(id)?)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() == size,
            "workspace.file_corrupt"
        );
        Ok(OpenedWorkspaceBlob {
            file: tokio::fs::File::from_std(file),
            size,
            expected_sha256: hash.to_owned(),
        })
    }
    pub fn discard(&self, id: &str) -> Result<()> {
        std::fs::remove_file(self.path(id)?)?;
        Ok(())
    }

    /// Startup only. No user path is traversed and no directory is recursively removed.
    pub fn recover(&self, visible: &[String]) -> Result<usize> {
        let visible: std::collections::HashSet<_> = visible.iter().map(String::as_str).collect();
        let mut removed = 0;
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let id = name.strip_suffix(".part").unwrap_or(name);
            if uuid::Uuid::parse_str(id).is_err() || visible.contains(name) {
                continue;
            }
            ensure!(
                !entry.file_type()?.is_dir(),
                "workspace.unexpected_storage_directory"
            );
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
        Ok(removed)
    }
}
