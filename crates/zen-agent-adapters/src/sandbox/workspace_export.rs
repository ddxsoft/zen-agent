//! Session-image export. Source files are opened inside the container, never by the host.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceExportInfo {
    pub size: u64,
    pub fingerprint: String,
}

pub fn validate_export_path(path: &str) -> Result<()> {
    ensure!(
        path.len() <= 1024
            && !path.contains(['\\', ':'])
            && !path.chars().any(char::is_control)
            && path
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != "..")
            && (path.starts_with("files/") || path.starts_with("outputs/")),
        "workspace.invalid_export_path"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn open_source(path: &str) -> Result<std::fs::File> {
    use std::os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::OpenOptionsExt,
    };
    validate_export_path(path)?;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/workspace")?;
    let parts: Vec<_> = path.split('/').collect();
    for (index, part) in parts.iter().enumerate() {
        let name = std::ffi::CString::new(*part)?;
        let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        if index + 1 < parts.len() {
            flags |= libc::O_DIRECTORY;
        }
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        ensure!(fd >= 0, "workspace.export_source_denied");
        file = unsafe { std::fs::File::from_raw_fd(fd) };
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn info(file: &std::fs::File) -> Result<WorkspaceExportInfo> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    ensure!(
        m.is_file() && m.nlink() == 1,
        "workspace.export_source_denied"
    );
    ensure!(m.len() <= 100 * 1024 * 1024, "workspace.file_too_large");
    Ok(WorkspaceExportInfo {
        size: m.len(),
        fingerprint: format!(
            "{}:{}:{}:{}:{}:{}:{}",
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec()
        ),
    })
}

/// Partial stdout on any failure is discarded by the controller.
#[cfg(target_os = "linux")]
pub fn run_export(path: &str, expected: Option<&str>) -> Result<()> {
    use std::io::{Read, Write};
    ensure!(
        std::path::Path::new("/.dockerenv").is_file(),
        "session.container_required"
    );
    let mut file = open_source(path)?;
    let before = info(&file)?;
    if let Some(expected) = expected {
        ensure!(
            before.fingerprint == expected,
            "workspace.export_source_changed"
        );
        let count = std::io::copy(
            &mut (&mut file).take(before.size + 1),
            &mut std::io::stdout(),
        )?;
        ensure!(
            count == before.size
                && info(&file)?.fingerprint == expected
                && info(&open_source(path)?)?.fingerprint == expected,
            "workspace.export_source_changed"
        );
    } else {
        serde_json::to_writer(std::io::stdout(), &before)?;
    }
    std::io::stdout().flush()?;
    Ok(())
}
