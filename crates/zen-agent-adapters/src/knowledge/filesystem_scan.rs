use std::path::{Path, PathBuf};

use time::OffsetDateTime;

pub(super) const MAX_FILESYSTEM_SCAN_ENTRIES: usize = 1_024;
pub(super) const MAX_FILESYSTEM_DIRECTORY_ENTRIES: usize = 512;
pub(super) const MAX_FILESYSTEM_SCAN_DEPTH: usize = 16;
pub(super) const MAX_FILESYSTEM_SCAN_FILES: usize = 256;
pub(super) const MAX_FILESYSTEM_FILE_BYTES: usize = 65_536;
pub(super) const MAX_FILESYSTEM_TOTAL_BYTES: usize = 1_048_576;
pub(super) const MAX_FILESYSTEM_CHUNKS_PER_FILE: usize = 64;
pub(super) const MAX_FILESYSTEM_TOTAL_CHUNKS: usize = 1_024;
pub(super) const MAX_FILESYSTEM_EXCERPT_BYTES: usize = 4_096;

#[derive(Debug)]
pub(super) struct FilesystemDiscoveredFile {
    pub canonical_path: PathBuf,
    pub relative_path: String,
    pub byte_len: usize,
    pub modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Default)]
pub(super) struct FilesystemDiscoveryReport {
    pub files: Vec<FilesystemDiscoveredFile>,
    pub omission_count: usize,
    pub truncated: bool,
    pub timed_out: bool,
}

impl FilesystemDiscoveryReport {
    fn omit(&mut self) {
        self.omission_count = self.omission_count.saturating_add(1).min(1_024);
        self.truncated = true;
    }
}

struct PendingDirectory {
    canonical_path: PathBuf,
    relative_path: String,
    depth: usize,
}

pub(super) async fn discover_files(
    authorization_root: &Path,
    backend_root: &Path,
    deadline: OffsetDateTime,
) -> FilesystemDiscoveryReport {
    let mut report = FilesystemDiscoveryReport::default();
    let mut pending = vec![PendingDirectory {
        canonical_path: backend_root.to_path_buf(),
        relative_path: String::new(),
        depth: 0,
    }];
    let mut global_entries = 0usize;
    let mut total_bytes = 0usize;

    while !pending.is_empty() {
        pending.sort_by(|left, right| right.relative_path.cmp(&left.relative_path));
        let directory = pending.pop().expect("pending is non-empty");
        if expired(deadline) {
            report.timed_out = true;
            return report;
        }
        if !directory.canonical_path.starts_with(authorization_root)
            || !directory.canonical_path.starts_with(backend_root)
        {
            report.omit();
            continue;
        }

        let entries = match std::fs::read_dir(&directory.canonical_path) {
            Ok(entries) => entries,
            Err(_) => {
                report.omit();
                continue;
            }
        };
        let mut batch = Vec::new();
        let mut directory_failed = false;
        for entry in entries.take(MAX_FILESYSTEM_DIRECTORY_ENTRIES + 1) {
            if expired(deadline) {
                report.timed_out = true;
                return report;
            }
            match entry {
                Ok(entry) => batch.push(entry),
                Err(_) => {
                    directory_failed = true;
                    break;
                }
            }
        }
        if directory_failed || batch.len() > MAX_FILESYSTEM_DIRECTORY_ENTRIES {
            report.omit();
            continue;
        }

        batch.sort_by_key(|entry| normalize_relative(backend_root, &entry.path()));
        for entry in batch {
            if expired(deadline) {
                report.timed_out = true;
                return report;
            }
            global_entries += 1;
            if global_entries > MAX_FILESYSTEM_SCAN_ENTRIES {
                report.omit();
                return report;
            }
            let relative = match normalize_relative(backend_root, &entry.path()) {
                Some(relative) => relative,
                None => {
                    report.omit();
                    continue;
                }
            };
            if excluded_relative_path(&relative) {
                continue;
            }
            let metadata = match std::fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(_) => {
                    report.omit();
                    continue;
                }
            };
            if metadata.file_type().is_symlink() || metadata_is_reparse_point(&metadata) {
                report.omit();
                continue;
            }
            let canonical = match std::fs::canonicalize(entry.path()) {
                Ok(canonical) => canonical,
                Err(_) => {
                    report.omit();
                    continue;
                }
            };
            if !canonical.starts_with(authorization_root) || !canonical.starts_with(backend_root) {
                report.omit();
                continue;
            }

            if metadata.is_dir() {
                if directory.depth >= MAX_FILESYSTEM_SCAN_DEPTH {
                    report.omit();
                } else {
                    pending.push(PendingDirectory {
                        canonical_path: canonical,
                        relative_path: relative,
                        depth: directory.depth + 1,
                    });
                }
                continue;
            }
            if !metadata.is_file() || !allowed_extension(&relative) {
                continue;
            }

            let byte_len = match usize::try_from(metadata.len()) {
                Ok(byte_len) => byte_len,
                Err(_) => {
                    report.omit();
                    continue;
                }
            };
            if byte_len > MAX_FILESYSTEM_FILE_BYTES
                || report.files.len() >= MAX_FILESYSTEM_SCAN_FILES
                || total_bytes.saturating_add(byte_len) > MAX_FILESYSTEM_TOTAL_BYTES
            {
                report.omit();
                continue;
            }
            total_bytes += byte_len;
            report.files.push(FilesystemDiscoveredFile {
                canonical_path: canonical,
                relative_path: relative,
                byte_len,
                modified: metadata.modified().ok(),
            });
        }
    }

    report
        .files
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    report
}

fn expired(deadline: OffsetDateTime) -> bool {
    deadline <= OffsetDateTime::now_utc()
}

fn normalize_relative(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let parts = relative
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

fn allowed_extension(relative: &str) -> bool {
    Path::new(relative)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "txt"
            )
        })
}

fn excluded_relative_path(relative: &str) -> bool {
    relative
        .split('/')
        .any(|component| component.starts_with('.') || secret_name(component))
}

fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "credentials"
            | "credentials.json"
            | "credentials.toml"
            | "secrets"
            | "secrets.json"
            | "secrets.toml"
            | "id_rsa"
            | "id_ed25519"
    ) || name.starts_with("credentials.")
        || name.starts_with("secrets.")
}

#[cfg(windows)]
fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    is_reparse_attribute(metadata.file_attributes())
}

#[cfg(not(windows))]
fn metadata_is_reparse_point(_metadata: &std::fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn is_reparse_attribute(attributes: u32) -> bool {
    attributes & 0x400 != 0
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn filesystem_scan_rejects_windows_reparse_attribute() {
        assert!(super::is_reparse_attribute(0x400));
        assert!(!super::is_reparse_attribute(0x20));
    }
}

#[allow(dead_code)]
fn _frozen_chunk_bounds() -> (usize, usize, usize) {
    (
        MAX_FILESYSTEM_CHUNKS_PER_FILE,
        MAX_FILESYSTEM_TOTAL_CHUNKS,
        MAX_FILESYSTEM_EXCERPT_BYTES,
    )
}
