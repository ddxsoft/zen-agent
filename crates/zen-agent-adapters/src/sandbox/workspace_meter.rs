//! Fixed, bounded logical-byte measurement for the Linux Session bind mount.
//! The worker and stopped-container controller share the same implementation.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceStorageMeasurement {
    pub bytes: u64,
}

#[cfg(target_os = "linux")]
pub fn measure_workspace(root: &Path) -> Result<u64> {
    use anyhow::ensure;
    use std::{
        fs::{File, OpenOptions},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{
                ffi::OsStrExt,
                fs::{MetadataExt, OpenOptionsExt},
            },
        },
        time::{Duration, Instant},
    };
    struct Budget {
        entries: usize,
        bytes: u64,
        started: Instant,
    }
    fn identity(m: &std::fs::Metadata) -> (u64, u64, i64, i64, i64, i64) {
        (
            m.dev(),
            m.ino(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        )
    }
    fn walk(dir: File, depth: usize, budget: &mut Budget) -> Result<()> {
        ensure!(depth <= 64, "workspace.meter_limit");
        let before = dir.metadata()?;
        // This is our held kernel descriptor, not a user-controlled symlink.
        // Entry opens below are relative to it with O_NOFOLLOW, including races.
        for entry in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            budget.entries += 1;
            ensure!(
                budget.entries <= 100_000 && budget.started.elapsed() <= Duration::from_secs(2),
                "workspace.meter_limit"
            );
            let name = entry?.file_name();
            let name = std::ffi::CString::new(name.as_bytes())?;
            let fd = unsafe {
                libc::openat(
                    dir.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            ensure!(fd >= 0, "workspace.meter_changed");
            let held = unsafe { File::from_raw_fd(fd) };
            let meta = held.metadata()?;
            ensure!(meta.dev() == before.dev(), "workspace.meter_mount_denied");
            if meta.is_dir() {
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                ensure!(fd >= 0, "workspace.meter_changed");
                let child = unsafe { File::from_raw_fd(fd) };
                ensure!(
                    identity(&child.metadata()?) == identity(&meta),
                    "workspace.meter_changed"
                );
                walk(child, depth + 1, budget)?;
            } else {
                // Count a link's own bytes, never its target. Hard links are
                // conservatively charged per entry. Special files are unknown.
                ensure!(
                    meta.is_file() || meta.file_type().is_symlink(),
                    "workspace.meter_special_file"
                );
                budget.bytes = budget
                    .bytes
                    .checked_add(meta.len())
                    .ok_or_else(|| anyhow::anyhow!("workspace.meter_limit"))?;
            }
        }
        ensure!(
            identity(&before) == identity(&dir.metadata()?),
            "workspace.meter_changed"
        );
        Ok(())
    }
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)?;
    let mut budget = Budget {
        entries: 0,
        bytes: 0,
        started: Instant::now(),
    };
    walk(directory, 0, &mut budget)?;
    Ok(budget.bytes)
}

#[cfg(not(target_os = "linux"))]
pub fn measure_workspace(_root: &Path) -> Result<u64> {
    anyhow::bail!("workspace.meter_linux_required")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn measurement_does_not_follow_links() -> Result<()> {
        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        std::fs::write(outside.path().join("private"), vec![0; 4096])?;
        std::fs::create_dir(root.path().join("outputs"))?;
        std::fs::write(root.path().join("outputs/result"), b"abc")?;
        let link = root.path().join("outside");
        std::os::unix::fs::symlink(outside.path(), &link)?;
        assert_eq!(
            measure_workspace(root.path())?,
            3 + std::fs::symlink_metadata(link)?.len()
        );
        Ok(())
    }
}
