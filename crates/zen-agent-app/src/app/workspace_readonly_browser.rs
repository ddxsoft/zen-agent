use std::collections::VecDeque;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const WORKSPACE_FILE_CONTENT_TRUST: &str = "untrusted_workspace_content";

const MAX_RELATIVE_PATH_BYTES: usize = 512;
const BINARY_PROBE_BYTES: u64 = 8192;
const NOISE_DIRS: &[&str] = &[".git", "target", "node_modules", ".dsh-target", ".dsh-tmp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceBrowserError {
    InvalidInput,
    NotFound,
    Forbidden,
    PathForbidden,
    SensitivePathDenied,
    Unavailable,
}

impl WorkspaceBrowserError {
    pub fn reason_code(self) -> &'static str {
        match self {
            Self::InvalidInput => "workspace.invalid_input",
            Self::NotFound => "workspace.not_found",
            Self::Forbidden => "workspace.forbidden",
            Self::PathForbidden => "workspace.path_forbidden",
            Self::SensitivePathDenied => "workspace.sensitive_path_denied",
            Self::Unavailable => "workspace.unavailable",
        }
    }
}

impl fmt::Display for WorkspaceBrowserError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.reason_code())
    }
}

impl std::error::Error for WorkspaceBrowserError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileEntry {
    pub path: String,
    pub kind: String,
    pub size_bytes: Option<u64>,
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileList {
    pub root_path: String,
    pub entries: Vec<WorkspaceFileEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileSlice {
    pub path: String,
    pub binary: bool,
    pub total_bytes: u64,
    pub offset_bytes: u64,
    pub next_offset_bytes: u64,
    pub eof: bool,
    pub content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListWorkspaceFilesInput {
    pub session_id: String,
    pub path: String,
    pub depth: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadWorkspaceFileInput {
    pub session_id: String,
    pub path: String,
    pub offset_bytes: u64,
    pub limit_bytes: usize,
}

pub(crate) fn validate_browser_relative_path(raw: &str) -> Result<(), WorkspaceBrowserError> {
    if raw.is_empty() || raw.len() > MAX_RELATIVE_PATH_BYTES || raw.chars().any(char::is_control)
    {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    if raw == "." {
        return Ok(());
    }
    if raw.starts_with('/') || raw.contains('\\') || raw.contains(':') {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let mut components = 0usize;
    for part in raw.split('/') {
        components += 1;
        if part.is_empty() || part == "." || part == ".." {
            return Err(WorkspaceBrowserError::InvalidInput);
        }
        if part.ends_with(['.', ' ']) {
            return Err(WorkspaceBrowserError::InvalidInput);
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err(WorkspaceBrowserError::InvalidInput);
        }
    }
    if components > 128 {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    Ok(())
}

fn resolve_workspace_path(
    canonical_root: &Path,
    raw: &str,
) -> Result<(PathBuf, String), WorkspaceBrowserError> {
    validate_browser_relative_path(raw)?;
    let normalized = if raw == "." { "" } else { raw };
    if !normalized.is_empty() && zen_agent_domain::is_sensitive_workspace_path(normalized) {
        return Err(WorkspaceBrowserError::SensitivePathDenied);
    }
    let mut candidate = canonical_root.to_path_buf();
    if !normalized.is_empty() {
        for part in normalized.split('/') {
            candidate.push(part);
            let metadata = match std::fs::symlink_metadata(&candidate) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(WorkspaceBrowserError::NotFound);
                }
                Err(_) => return Err(WorkspaceBrowserError::PathForbidden),
            };
            if zen_agent_adapters::is_symlink_or_reparse_metadata(&metadata) {
                return Err(WorkspaceBrowserError::PathForbidden);
            }
        }
    }
    let canonical = std::fs::canonicalize(&candidate).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            WorkspaceBrowserError::NotFound
        } else {
            WorkspaceBrowserError::PathForbidden
        }
    })?;
    if !canonical.starts_with(canonical_root) {
        return Err(WorkspaceBrowserError::PathForbidden);
    }
    let relative = canonical
        .strip_prefix(canonical_root)
        .map_err(|_| WorkspaceBrowserError::PathForbidden)?;
    let relative_posix = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if !relative_posix.is_empty()
        && zen_agent_domain::is_sensitive_workspace_path(&relative_posix)
    {
        return Err(WorkspaceBrowserError::SensitivePathDenied);
    }
    Ok((canonical, relative_posix))
}

fn canonical_root(root: &Path) -> Result<PathBuf, WorkspaceBrowserError> {
    std::fs::canonicalize(root).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            WorkspaceBrowserError::NotFound
        } else {
            WorkspaceBrowserError::Unavailable
        }
    })
}

pub(crate) fn list_workspace_files(
    root: &Path,
    relative_path: &str,
    depth: usize,
    limit: usize,
) -> Result<WorkspaceFileList, WorkspaceBrowserError> {
    if !(1..=4).contains(&depth) || !(1..=500).contains(&limit) {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let canonical_root = canonical_root(root)?;
    let (target, _) = resolve_workspace_path(&canonical_root, relative_path)?;
    let metadata = std::fs::symlink_metadata(&target).map_err(|_| WorkspaceBrowserError::NotFound)?;
    if !metadata.is_dir() {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let root_path = if relative_path == "." {
        ".".to_owned()
    } else {
        relative_path.to_owned()
    };
    let mut entries: Vec<WorkspaceFileEntry> = Vec::new();
    let mut truncated = false;
    let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::new();
    queue.push_back((target, String::new(), 1usize));
    'outer: while let Some((dir, rel_prefix, level)) = queue.pop_front() {
        if level > depth {
            continue;
        }
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<(String, std::fs::Metadata)> = Vec::new();
        for item in read_dir {
            let Ok(item) = item else {
                continue;
            };
            let name = item.file_name().to_string_lossy().into_owned();
            if name.is_empty()
                || name.contains('/')
                || name.contains('\\')
                || name.contains(':')
                || name.chars().any(char::is_control)
            {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(item.path()) else {
                continue;
            };
            if zen_agent_adapters::is_symlink_or_reparse_metadata(&meta) {
                continue;
            }
            if !meta.is_dir() && !meta.is_file() {
                continue;
            }
            let rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };
            if zen_agent_domain::is_sensitive_workspace_path(&rel) {
                continue;
            }
            if meta.is_dir() && NOISE_DIRS.contains(&name.as_str()) {
                continue;
            }
            children.push((name, meta));
        }
        children.sort_by(|left, right| left.0.cmp(&right.0));
        for (name, meta) in children {
            let rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };
            if entries.len() >= limit {
                truncated = true;
                break 'outer;
            }
            let is_dir = meta.is_dir();
            let (size_bytes, modified_at) = if is_dir {
                (None, None)
            } else {
                (
                    Some(meta.len()),
                    meta.modified()
                        .ok()
                        .and_then(|modified| {
                            time::OffsetDateTime::from(modified)
                                .format(&time::format_description::well_known::Rfc3339)
                                .ok()
                        }),
                )
            };
            entries.push(WorkspaceFileEntry {
                path: rel.clone(),
                kind: if is_dir { "dir" } else { "file" }.to_owned(),
                size_bytes,
                modified_at,
            });
            if is_dir && level < depth {
                queue.push_back((dir.join(&name), rel, level + 1));
            }
        }
    }
    Ok(WorkspaceFileList {
        root_path,
        entries,
        truncated,
    })
}

fn utf8_char_width(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

fn read_into(file: &mut File, buffer: &mut [u8]) -> Result<usize, WorkspaceBrowserError> {
    let mut filled = 0usize;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(WorkspaceBrowserError::Unavailable),
        }
    }
    Ok(filled)
}

pub(crate) fn read_workspace_file_slice(
    root: &Path,
    relative_path: &str,
    offset_bytes: u64,
    limit_bytes: usize,
) -> Result<WorkspaceFileSlice, WorkspaceBrowserError> {
    if relative_path == "." || !(1..=65536).contains(&limit_bytes) {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let canonical_root = canonical_root(root)?;
    let (target, relative) = resolve_workspace_path(&canonical_root, relative_path)?;
    let metadata = std::fs::symlink_metadata(&target).map_err(|_| WorkspaceBrowserError::NotFound)?;
    if !metadata.is_file() {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let total_bytes = metadata.len();
    let mut file = File::open(&target).map_err(|_| WorkspaceBrowserError::NotFound)?;
    if !file
        .metadata()
        .map_err(|_| WorkspaceBrowserError::Unavailable)?
        .is_file()
    {
        return Err(WorkspaceBrowserError::InvalidInput);
    }

    let probe_len = BINARY_PROBE_BYTES.min(total_bytes) as usize;
    let mut probe = Vec::with_capacity(probe_len);
    (&mut file)
        .take(probe_len as u64)
        .read_to_end(&mut probe)
        .map_err(|_| WorkspaceBrowserError::Unavailable)?;
    let probe_is_text = match std::str::from_utf8(&probe) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none() && (probe.len() as u64) < total_bytes,
    };
    if probe.contains(&0) || !probe_is_text {
        return Ok(WorkspaceFileSlice {
            path: relative,
            binary: true,
            total_bytes,
            offset_bytes,
            next_offset_bytes: total_bytes,
            eof: true,
            content: None,
        });
    }
    if offset_bytes >= total_bytes {
        return Ok(WorkspaceFileSlice {
            path: relative,
            binary: false,
            total_bytes,
            offset_bytes,
            next_offset_bytes: offset_bytes,
            eof: true,
            content: Some(String::new()),
        });
    }

    let remaining = total_bytes - offset_bytes;
    let initial_read = (limit_bytes.max(4) as u64).min(remaining) as usize;
    file.seek(SeekFrom::Start(offset_bytes))
        .map_err(|_| WorkspaceBrowserError::Unavailable)?;
    let mut buf = vec![0u8; initial_read];
    let filled = read_into(&mut file, &mut buf)?;
    buf.truncate(filled);
    let mut eof_after_read = offset_bytes + buf.len() as u64 >= total_bytes;

    let mut start = 0usize;
    while start < buf.len() && start < 3 && (buf[start] & 0xC0) == 0x80 {
        start += 1;
    }
    loop {
        let slice = &buf[start..];
        let Err(error) = std::str::from_utf8(slice) else {
            break;
        };
        if error.valid_up_to() > 0 || eof_after_read {
            break;
        }
        let Some(&first) = slice.first() else {
            break;
        };
        let width = utf8_char_width(first);
        if width == 0 || width <= slice.len() {
            break;
        }
        let need = width - slice.len();
        let next_position = offset_bytes + buf.len() as u64;
        file.seek(SeekFrom::Start(next_position))
            .map_err(|_| WorkspaceBrowserError::Unavailable)?;
        let mut extra = vec![0u8; need];
        let extra_filled = read_into(&mut file, &mut extra)?;
        if extra_filled == 0 {
            eof_after_read = true;
            break;
        }
        buf.extend_from_slice(&extra[..extra_filled]);
        if offset_bytes + buf.len() as u64 >= total_bytes {
            eof_after_read = true;
        }
    }

    let slice = &buf[start..];
    let valid_len = match std::str::from_utf8(slice) {
        Ok(text) => text.len(),
        Err(error) => error.valid_up_to(),
    };
    let content = String::from_utf8(slice[..valid_len].to_vec())
        .map_err(|_| WorkspaceBrowserError::Unavailable)?;
    let next_offset_bytes = offset_bytes + (start + valid_len) as u64;
    let eof = next_offset_bytes >= total_bytes;
    Ok(WorkspaceFileSlice {
        path: relative,
        binary: false,
        total_bytes,
        offset_bytes,
        next_offset_bytes,
        eof,
        content: Some(content),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        list_workspace_files, read_workspace_file_slice, validate_browser_relative_path,
        WorkspaceBrowserError,
    };

    fn fixture_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        for (path, content) in [
            (".env", "SECRET=1"),
            (".env.local", "SECRET=2"),
            (".ssh/id_rsa", "private"),
            (".zen-agent/programs.toml", "programs = []"),
            (
                ".zen-agent/runtime/workbench.json",
                r#"{"bootstrap_token":"secret"}"#,
            ),
            (".zen-agent/runtime-outputs/a.stdout", "output"),
            (".git/HEAD", "ref: refs/heads/master"),
            ("target/x", "binary"),
            ("node_modules/pkg.js", "module.exports = 1;"),
            ("docs/readme.md", "# readme"),
            ("src/a.txt", "alpha"),
            ("src/b.txt", "beta"),
            ("z.txt", "zeta"),
        ] {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().expect("parent")).expect("create dir");
            std::fs::write(&full, content).expect("write fixture");
        }
        (dir, root)
    }

    #[test]
    fn list_files_presorts_deterministically_hides_sensitive_and_skips_noise_dirs() {
        let (_dir, root) = fixture_root();
        let list = list_workspace_files(&root, ".", 4, 100).expect("list files");
        let paths: Vec<&str> = list.entries.iter().map(|e| e.path.as_str()).collect();
        for excluded in [
            ".env",
            ".env.local",
            ".ssh",
            ".ssh/id_rsa",
            ".zen-agent/programs.toml",
            ".zen-agent/runtime",
            ".zen-agent/runtime/workbench.json",
            ".zen-agent/runtime-outputs",
            ".zen-agent/runtime-outputs/a.stdout",
            ".git",
            ".git/HEAD",
            "target",
            "target/x",
            "node_modules",
            "node_modules/pkg.js",
        ] {
            assert!(
                !paths.iter().any(|p| *p == excluded || p.starts_with(&format!("{excluded}/"))),
                "{excluded} must be hidden: {paths:?}"
            );
        }
        for expected in [
            ".zen-agent",
            "docs",
            "docs/readme.md",
            "src",
            "src/a.txt",
            "src/b.txt",
            "z.txt",
        ] {
            assert!(paths.contains(&expected), "missing {expected}: {paths:?}");
        }
        assert!(!list.truncated);
        for entry in &list.entries {
            assert!(!entry.path.starts_with('/'));
            assert!(!entry.path.contains('\\'));
            assert!(!PathBuf::from(&entry.path).is_absolute());
            if entry.kind == "file" {
                assert!(entry.size_bytes.is_some(), "{entry:?}");
            }
        }
        assert_eq!(
            list.entries
                .iter()
                .find(|e| e.path == "docs/readme.md")
                .expect("readme")
                .kind,
            "file"
        );
        assert_eq!(
            list.entries
                .iter()
                .find(|e| e.path == "src")
                .expect("src")
                .kind,
            "dir"
        );

        let truncated = list_workspace_files(&root, ".", 4, 2).expect("truncated list");
        assert!(truncated.truncated);
        let truncated_paths: Vec<&str> = truncated.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(truncated_paths, vec![".zen-agent", "docs"]);
        let again = list_workspace_files(&root, ".", 4, 2).expect("repeat list");
        assert_eq!(truncated.entries, again.entries);
    }

    #[test]
    fn read_file_handles_nonzero_mid_utf8_offset_tiny_limit_and_binary_probe_from_zero() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(&root).expect("root");
        let text = "中文内容测试";
        std::fs::write(root.join("cn.txt"), text).expect("write cn");

        let first = read_workspace_file_slice(&root, "cn.txt", 0, 1).expect("tiny limit");
        assert!(!first.binary);
        assert_eq!(first.content.as_deref(), Some("中"));
        assert_eq!(first.next_offset_bytes, 3);
        assert!(!first.eof);
        assert_eq!(first.total_bytes, text.len() as u64);

        let mut collected = String::new();
        let mut offset = 0u64;
        loop {
            let slice = read_workspace_file_slice(&root, "cn.txt", offset, 1).expect("page");
            assert!(!slice.binary);
            assert!(
                slice.next_offset_bytes > offset || slice.eof,
                "must progress: offset={offset} slice={slice:?}"
            );
            collected.push_str(slice.content.as_deref().unwrap_or_default());
            offset = slice.next_offset_bytes;
            if slice.eof {
                break;
            }
        }
        assert_eq!(collected, text);

        let mid = read_workspace_file_slice(&root, "cn.txt", 1, 1).expect("mid offset");
        assert!(!mid.binary);
        assert_eq!(mid.content.as_deref(), Some("文"));
        assert_eq!(mid.next_offset_bytes, 6);
        assert_eq!(mid.offset_bytes, 1);

        let mut binary = vec![0u8; 128];
        for (index, byte) in binary.iter_mut().enumerate().skip(100) {
            *byte = b'a' + (index as u8 % 26);
        }
        std::fs::write(root.join("blob.bin"), &binary).expect("write binary");
        let binary_slice =
            read_workspace_file_slice(&root, "blob.bin", 100, 16).expect("binary slice");
        assert!(binary_slice.binary, "{binary_slice:?}");
        assert_eq!(binary_slice.content, None);
        assert!(binary_slice.eof);
        assert_eq!(binary_slice.total_bytes, binary.len() as u64);
    }

    #[test]
    fn path_policy_ads_device_names_symlink_and_sensitive_direct_read_fail_closed() {
        let (_dir, root) = fixture_root();
        for invalid in [
            "",
            "../outside.txt",
            "src/../../outside.txt",
            "/etc/passwd",
            "\\\\.\\NUL",
            "\\\\?\\C:\\secret",
            "C:\\secret.txt",
            "src\\a.txt",
            "file.txt::$DATA",
            "a.txt.",
            "dir /a.txt",
            "a.txt ",
            "CON",
            "nul",
            "COM1",
            "lpt9.txt",
            "a//b.txt",
            "./a.txt",
        ] {
            assert!(
                matches!(
                    validate_browser_relative_path(invalid),
                    Err(WorkspaceBrowserError::InvalidInput)
                ),
                "{invalid:?} must be invalid"
            );
        }
        assert!(validate_browser_relative_path(".").is_ok());
        assert!(validate_browser_relative_path("src/a.txt").is_ok());

        for sensitive in [
            ".env",
            ".env.local",
            ".zen-agent/runtime/workbench.json",
            ".zen-agent/programs.toml",
        ] {
            let result = read_workspace_file_slice(&root, sensitive, 0, 1024);
            assert!(
                matches!(result, Err(WorkspaceBrowserError::SensitivePathDenied)),
                "{sensitive}: {result:?}"
            );
        }

        let missing = read_workspace_file_slice(&root, "does/not/exist.txt", 0, 1024);
        assert!(
            matches!(missing, Err(WorkspaceBrowserError::NotFound)),
            "{missing:?}"
        );

        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret.txt"), "outside").expect("outside file");
        let link_path = root.join("link.txt");
        let created = {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(outside.path().join("secret.txt"), &link_path).is_ok()
            }
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_file(outside.path().join("secret.txt"), &link_path)
                    .is_ok()
            }
        };
        if created {
            let result = read_workspace_file_slice(&root, "link.txt", 0, 1024);
            assert!(
                matches!(result, Err(WorkspaceBrowserError::PathForbidden)),
                "{result:?}"
            );
        }

        let dir_link = root.join("linkdir");
        let created_dir = {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(outside.path(), &dir_link).is_ok()
            }
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_dir(outside.path(), &dir_link).is_ok()
            }
        };
        if created_dir {
            let result = read_workspace_file_slice(&root, "linkdir/secret.txt", 0, 1024);
            assert!(
                matches!(result, Err(WorkspaceBrowserError::PathForbidden)),
                "{result:?}"
            );
        }
    }
}
