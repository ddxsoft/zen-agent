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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchWorkspaceFilesInput {
    pub session_id: String,
    pub query: String,
    pub path: String,
    pub case_sensitive: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileSearchMatch {
    pub path: String,
    pub line_number: u64,
    pub line_preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileSearchResult {
    pub query: String,
    pub matches: Vec<WorkspaceFileSearchMatch>,
    pub truncated: bool,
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

fn is_noise_dir(name: &str) -> bool {
    NOISE_DIRS
        .iter()
        .any(|noise| noise.eq_ignore_ascii_case(name))
}

fn is_valid_entry_name(name: &str) -> bool {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(char::is_control)
        || name.ends_with(['.', ' '])
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !(matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()))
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
            if metadata.is_dir() && is_noise_dir(part) {
                return Err(WorkspaceBrowserError::InvalidInput);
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
    let (target, target_relative) =
        resolve_workspace_path(&canonical_root, relative_path)?;
    let metadata = std::fs::symlink_metadata(&target).map_err(|_| WorkspaceBrowserError::NotFound)?;
    if !metadata.is_dir() {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let root_path = if target_relative.is_empty() {
        ".".to_owned()
    } else {
        target_relative.clone()
    };
    let mut entries: Vec<WorkspaceFileEntry> = Vec::new();
    let mut truncated = false;
    let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::new();
    queue.push_back((target, target_relative, 1usize));
    'outer: while let Some((dir, rel_prefix, level)) = queue.pop_front() {
        if level > depth {
            continue;
        }
        for (name, meta) in scan_directory_children(&dir, &rel_prefix) {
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
    let mut file = open_workspace_file(&target)?;
    let total_bytes = file
        .metadata()
        .map_err(|_| WorkspaceBrowserError::Unavailable)?
        .len();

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
            break;
        }
        buf.extend_from_slice(&extra[..extra_filled]);
        if offset_bytes + buf.len() as u64 >= total_bytes {
            eof_after_read = true;
        }
    }

    let slice = &buf[start..];
    if slice.contains(&0) {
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
    let utf8 = std::str::from_utf8(slice);
    let invalid_sequence = matches!(&utf8, Err(error) if error.error_len().is_some());
    let valid_len = match &utf8 {
        Ok(text) => text.len(),
        Err(error) => error.valid_up_to(),
    };
    let final_len = if valid_len <= limit_bytes {
        valid_len
    } else {
        let mut end = limit_bytes;
        while end > 0 && std::str::from_utf8(&slice[..end]).is_err() {
            end -= 1;
        }
        if end > 0 {
            end
        } else {
            std::str::from_utf8(&slice[..valid_len])
                .ok()
                .and_then(|text| text.chars().next().map(char::len_utf8))
                .unwrap_or(0)
        }
    };
    let aligned_offset = offset_bytes + start as u64;
    let next_offset_bytes = aligned_offset + final_len as u64;
    if invalid_sequence || (final_len == 0 && next_offset_bytes <= offset_bytes) {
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
    let content = String::from_utf8(slice[..final_len].to_vec())
        .map_err(|_| WorkspaceBrowserError::Unavailable)?;
    let eof = next_offset_bytes >= total_bytes;
    Ok(WorkspaceFileSlice {
        path: relative,
        binary: false,
        total_bytes,
        offset_bytes: aligned_offset,
        next_offset_bytes,
        eof,
        content: Some(content),
    })
}

const MAX_SEARCH_QUERY_BYTES: usize = 256;
const MAX_SEARCH_LIMIT: usize = 100;
const MAX_SEARCH_FILES: usize = 2000;
const MAX_SEARCH_FILE_BYTES: u64 = 1024 * 1024;
const MAX_SEARCH_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LINE_PREVIEW_BYTES: usize = 256;

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn open_workspace_file(path: &Path) -> Result<File, WorkspaceBrowserError> {
    let link_metadata = std::fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            WorkspaceBrowserError::NotFound
        } else {
            WorkspaceBrowserError::Unavailable
        }
    })?;
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&link_metadata) {
        return Err(WorkspaceBrowserError::PathForbidden);
    }
    if !link_metadata.is_file() {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let file = zen_agent_adapters::open_readonly_file_nofollow(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            WorkspaceBrowserError::NotFound
        } else if error.raw_os_error() == Some(40) || error.kind() == std::io::ErrorKind::PermissionDenied {
            WorkspaceBrowserError::PathForbidden
        } else {
            WorkspaceBrowserError::Unavailable
        }
    })?;
    let opened = file.metadata().map_err(|_| WorkspaceBrowserError::Unavailable)?;
    if !opened.is_file() {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let after_metadata =
        std::fs::symlink_metadata(path).map_err(|_| WorkspaceBrowserError::NotFound)?;
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&after_metadata) {
        return Err(WorkspaceBrowserError::PathForbidden);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.dev() != link_metadata.dev()
            || opened.ino() != link_metadata.ino()
            || opened.dev() != after_metadata.dev()
            || opened.ino() != after_metadata.ino()
        {
            return Err(WorkspaceBrowserError::PathForbidden);
        }
    }
    Ok(file)
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn scan_directory_children(
    dir: &Path,
    rel_prefix: &str,
) -> Vec<(String, std::fs::Metadata)> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut children: Vec<(String, std::fs::Metadata)> = Vec::new();
    for item in read_dir {
        let Ok(item) = item else {
            continue;
        };
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_valid_entry_name(&name) {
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
        if meta.is_dir() && is_noise_dir(&name) {
            continue;
        }
        children.push((name, meta));
    }
    children.sort_by(|left, right| left.0.cmp(&right.0));
    children
}

pub(crate) fn search_workspace_files(
    root: &Path,
    query: &str,
    relative_path: &str,
    case_sensitive: bool,
    limit: usize,
) -> Result<WorkspaceFileSearchResult, WorkspaceBrowserError> {
    if query.is_empty()
        || query.len() > MAX_SEARCH_QUERY_BYTES
        || query.chars().any(char::is_control)
    {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    if !(1..=MAX_SEARCH_LIMIT).contains(&limit) {
        return Err(WorkspaceBrowserError::InvalidInput);
    }
    let canonical_root = canonical_root(root)?;
    let (target, target_relative) =
        resolve_workspace_path(&canonical_root, relative_path)?;
    let metadata = std::fs::symlink_metadata(&target).map_err(|_| WorkspaceBrowserError::NotFound)?;
    if !metadata.is_dir() {
        return Err(WorkspaceBrowserError::InvalidInput);
    }

    let query_lower = query.to_lowercase();
    let mut matches: Vec<WorkspaceFileSearchMatch> = Vec::new();
    let mut truncated = false;
    let mut files_scanned = 0usize;
    let mut total_bytes_read = 0u64;
    let mut queue: VecDeque<(PathBuf, String)> = VecDeque::new();
    queue.push_back((target, target_relative));

    'search: while let Some((dir, rel_prefix)) = queue.pop_front() {
        for (name, meta) in scan_directory_children(&dir, &rel_prefix) {
            let rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };
            if meta.is_dir() {
                queue.push_back((dir.join(&name), rel));
                continue;
            }
            if files_scanned >= MAX_SEARCH_FILES {
                truncated = true;
                break 'search;
            }
            files_scanned += 1;
            let file_size = meta.len();
            if file_size == 0 {
                continue;
            }
            let remaining_budget = MAX_SEARCH_TOTAL_BYTES.saturating_sub(total_bytes_read);
            if remaining_budget == 0 {
                truncated = true;
                break 'search;
            }
            let read_limit = file_size.min(MAX_SEARCH_FILE_BYTES).min(remaining_budget);
            if read_limit == 0 {
                continue;
            }
            let Ok(mut file) = open_workspace_file(&dir.join(&name)) else {
                continue;
            };
            let probe_limit = BINARY_PROBE_BYTES.min(read_limit);
            let mut bytes = Vec::with_capacity(probe_limit as usize);
            if (&mut file)
                .take(probe_limit)
                .read_to_end(&mut bytes)
                .is_err()
            {
                continue;
            }
            let probe_len = bytes.len() as u64;
            let probe_is_text = match std::str::from_utf8(&bytes) {
                Ok(_) => true,
                Err(error) => error.error_len().is_none() && probe_len < file_size,
            };
            if bytes.contains(&0) || !probe_is_text {
                total_bytes_read += probe_len;
                continue;
            }
            if read_limit > probe_len {
                let extra_limit = read_limit - probe_len;
                bytes.reserve(extra_limit as usize);
                if (&mut file)
                    .take(extra_limit)
                    .read_to_end(&mut bytes)
                    .is_err()
                {
                    continue;
                }
            }
            let read_len = bytes.len() as u64;
            total_bytes_read += read_len;
            if bytes.contains(&0) {
                continue;
            }
            if file_size > read_len {
                truncated = true;
            }
            let text = match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(error) => {
                    let utf8 = error.utf8_error();
                    if utf8.error_len().is_none() && read_len < file_size {
                        let valid_up_to = utf8.valid_up_to();
                        let mut prefix = error.into_bytes();
                        prefix.truncate(valid_up_to);
                        match String::from_utf8(prefix) {
                            Ok(text) => text,
                            Err(_) => continue,
                        }
                    } else {
                        continue;
                    }
                }
            };
            let query_is_ascii = query.is_ascii();
            let query_bytes = query.as_bytes();
            for (index, raw_line) in text.split('\n').enumerate() {
                let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
                let matched = if case_sensitive {
                    line.contains(query)
                } else if query_is_ascii && line.is_ascii() {
                    contains_ascii_case_insensitive(line.as_bytes(), query_bytes)
                } else {
                    line.to_lowercase().contains(&query_lower)
                };
                if !matched {
                    continue;
                }
                if matches.len() >= limit {
                    truncated = true;
                    break 'search;
                }
                matches.push(WorkspaceFileSearchMatch {
                    path: rel.clone(),
                    line_number: (index + 1) as u64,
                    line_preview: truncate_utf8_bytes(line, MAX_LINE_PREVIEW_BYTES),
                });
            }
        }
    }
    Ok(WorkspaceFileSearchResult {
        query: query.to_owned(),
        matches,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        list_workspace_files, read_workspace_file_slice, search_workspace_files,
        validate_browser_relative_path, WorkspaceBrowserError,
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
        assert_eq!(mid.offset_bytes, 3);
        assert_eq!(mid.next_offset_bytes, 6);
        assert_eq!(
            mid.next_offset_bytes - mid.offset_bytes,
            mid.content.as_deref().unwrap().len() as u64
        );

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

    #[test]
    fn search_matches_literal_and_unicode_case_insensitive_safely() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(root.join("src")).expect("root");
        std::fs::write(
            root.join("src/literal.txt"),
            "foo(bar).* literal\nFOO(BAR).* upper\nfoooooo should not match\n",
        )
        .expect("write literal");
        let long_line = format!("Straße mit langem Text {}", "中".repeat(300));
        std::fs::write(
            root.join("src/unicode.txt"),
            format!("{long_line}\nİstanbul\n中文内容\n"),
        )
        .expect("write unicode");

        let insensitive = search_workspace_files(&root, "foo(bar).*", ".", false, 50)
            .expect("insensitive search");
        assert!(!insensitive.truncated);
        assert_eq!(insensitive.matches.len(), 2, "{:?}", insensitive.matches);
        assert_eq!(insensitive.matches[0].path, "src/literal.txt");
        assert_eq!(insensitive.matches[0].line_number, 1);
        assert_eq!(insensitive.matches[1].line_number, 2);
        assert!(insensitive.matches.iter().all(|m| m.path != "src/literal.txt" || m.line_number <= 2));

        let sensitive = search_workspace_files(&root, "foo(bar).*", ".", true, 50)
            .expect("sensitive search");
        assert_eq!(sensitive.matches.len(), 1);
        assert_eq!(sensitive.matches[0].line_number, 1);

        let unicode = search_workspace_files(&root, "straße", ".", false, 50)
            .expect("unicode search");
        assert_eq!(unicode.matches.len(), 1, "{:?}", unicode.matches);
        assert_eq!(unicode.matches[0].path, "src/unicode.txt");
        assert_eq!(unicode.matches[0].line_number, 1);
        assert!(unicode.matches[0].line_preview.len() <= 256);
        assert_eq!(
            unicode.matches[0].line_preview.as_bytes().len(),
            unicode.matches[0].line_preview.len()
        );
        assert!(long_line.starts_with(&unicode.matches[0].line_preview));

        let chinese =
            search_workspace_files(&root, "中文", ".", false, 50).expect("chinese search");
        assert_eq!(chinese.matches.len(), 1);
        assert_eq!(chinese.matches[0].line_number, 3);
        assert_eq!(chinese.matches[0].line_preview, "中文内容");

        let dotted = search_workspace_files(&root, "i\u{307}stanbul", ".", false, 50)
            .expect("unicode case-folding search");
        assert_eq!(dotted.matches.len(), 1, "{:?}", dotted.matches);
        assert_eq!(dotted.matches[0].line_number, 2);
    }

    #[test]
    fn search_never_reads_sensitive_files_or_symlinks_or_binaries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(root.join(".zen-agent/runtime")).expect("root");
        std::fs::write(root.join("visible.txt"), "needle NEEDLE_SECRET_999 here\n").expect("visible");
        std::fs::write(root.join(".env"), "NEEDLE_SECRET_999\n").expect("env");
        std::fs::write(
            root.join(".zen-agent/runtime/workbench.json"),
            "NEEDLE_SECRET_999",
        )
        .expect("workbench");
        let mut binary = vec![0u8; 4096];
        binary.extend_from_slice(b"NEEDLE_SECRET_999\n");
        std::fs::write(root.join("blob.bin"), &binary).expect("binary");

        let result = search_workspace_files(&root, "NEEDLE_SECRET_999", ".", false, 50)
            .expect("search");
        assert_eq!(result.matches.len(), 1, "{:?}", result.matches);
        assert_eq!(result.matches[0].path, "visible.txt");
        assert_eq!(result.matches[0].line_number, 1);

        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret.txt"), "NEEDLE_SECRET_999\n")
            .expect("outside file");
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
            let result = search_workspace_files(&root, "NEEDLE_SECRET_999", ".", false, 50)
                .expect("symlink search");
            assert_eq!(result.matches.len(), 1, "{:?}", result.matches);
            assert_eq!(result.matches[0].path, "visible.txt");
        }
    }

    #[test]
    fn search_enforces_query_bounds_and_scan_budgets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("two.txt"), "needle\nneedle\n").expect("two");

        for bad_query in ["", &"x".repeat(257), "a\tb", "a\nb", "a\u{0000}b"] {
            let result = search_workspace_files(&root, bad_query, ".", false, 50);
            assert!(
                matches!(result, Err(WorkspaceBrowserError::InvalidInput)),
                "{bad_query:?}: {result:?}"
            );
        }
        assert!(matches!(
            search_workspace_files(&root, "needle", ".", false, 0),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        assert!(matches!(
            search_workspace_files(&root, "needle", ".", false, 101),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        assert!(matches!(
            search_workspace_files(&root, "needle", "..", false, 50),
            Err(WorkspaceBrowserError::InvalidInput)
        ));

        let limited =
            search_workspace_files(&root, "needle", ".", false, 1).expect("limit search");
        assert_eq!(limited.matches.len(), 1);
        assert!(limited.truncated);
        let exact = search_workspace_files(&root, "needle", ".", true, 1).expect("exact limit");
        assert_eq!(exact.matches.len(), 1);
        assert!(exact.truncated);
        let none = search_workspace_files(&root, "absent", ".", false, 1).expect("no match");
        assert!(none.matches.is_empty());
        assert!(!none.truncated);

        let capped_dir = dir.path().join("capped");
        std::fs::create_dir_all(&capped_dir).expect("capped");
        let chunk = vec![b'a'; 1024 * 1024];
        for index in 0..17 {
            std::fs::write(capped_dir.join(format!("big_{index:02}.txt")), &chunk)
                .expect("write big file");
        }
        let capped = search_workspace_files(&capped_dir, "needle-not-present", ".", false, 50)
            .expect("budget search");
        assert!(capped.matches.is_empty());
        assert!(capped.truncated, "16 MiB total read budget must set truncated");

        let oversized_dir = dir.path().join("oversized");
        std::fs::create_dir_all(&oversized_dir).expect("oversized");
        let mut oversized = vec![b'a'; 1024 * 1024];
        oversized.extend_from_slice(b"\nneedle-after-cap\n");
        std::fs::write(oversized_dir.join("huge.txt"), &oversized).expect("write oversize");
        let oversized_result =
            search_workspace_files(&oversized_dir, "needle-after-cap", ".", false, 50)
                .expect("oversize search");
        assert!(oversized_result.matches.is_empty());
        assert!(oversized_result.truncated);

        let many_dir = dir.path().join("many");
        std::fs::create_dir_all(&many_dir).expect("many");
        for index in 0..2001 {
            std::fs::write(many_dir.join(format!("f_{index:04}.txt")), "nothing\n")
                .expect("write many");
        }
        let many = search_workspace_files(&many_dir, "needle-not-present", ".", false, 50)
            .expect("file budget search");
        assert!(many.matches.is_empty());
        assert!(many.truncated, "2000 file budget must set truncated");
    }

    #[test]
    fn explicit_noise_directory_paths_rejected_for_list_search_and_read() {
        let (_dir, root) = fixture_root();
        std::fs::write(root.join("src/target"), "regular file named target\n")
            .expect("write regular file named target");
        assert!(matches!(
            list_workspace_files(&root, ".git", 1, 10),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        assert!(matches!(
            search_workspace_files(&root, "HEAD", ".git", false, 10),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        assert!(matches!(
            read_workspace_file_slice(&root, ".git/HEAD", 0, 1024),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        assert!(matches!(
            read_workspace_file_slice(&root, "target/x", 0, 1024),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        assert!(matches!(
            list_workspace_files(&root, "node_modules", 1, 10),
            Err(WorkspaceBrowserError::InvalidInput)
        ));
        let listed = list_workspace_files(&root, "src", 2, 50).expect("list src");
        assert!(
            listed.entries.iter().any(|entry| entry.path == "src/target"),
            "regular file src/target should be listed: {:?}",
            listed.entries
        );
        let target_file =
            read_workspace_file_slice(&root, "src/target", 0, 1024).expect("read src/target");
        assert!(!target_file.binary);
        assert_eq!(
            target_file.content.as_deref(),
            Some("regular file named target\n")
        );
    }

    #[test]
    fn read_file_enforces_tiny_limit_for_ascii_and_detects_nul_after_probe_window() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("ascii.txt"), "abcdefgh").expect("write ascii");

        let one = read_workspace_file_slice(&root, "ascii.txt", 0, 1).expect("limit 1");
        assert!(!one.binary);
        assert_eq!(one.offset_bytes, 0);
        assert_eq!(one.content.as_deref(), Some("a"));
        assert_eq!(one.next_offset_bytes, 1);
        assert!(!one.eof);

        let two = read_workspace_file_slice(&root, "ascii.txt", 1, 2).expect("limit 2");
        assert!(!two.binary);
        assert_eq!(two.offset_bytes, 1);
        assert_eq!(two.content.as_deref(), Some("bc"));
        assert_eq!(two.next_offset_bytes, 3);
        assert!(!two.eof);

        let mut late_nul = vec![b'a'; 9000];
        late_nul.push(0);
        late_nul.extend_from_slice(b"after-nul");
        std::fs::write(root.join("late_nul.bin"), &late_nul).expect("write late nul");
        let slice = read_workspace_file_slice(&root, "late_nul.bin", 9000, 16).expect("slice");
        assert!(slice.binary, "NUL byte after probe window must be binary: {slice:?}");
        assert_eq!(slice.content, None);
        assert!(slice.eof);
    }

    #[test]
    fn search_skips_oversized_binary_without_setting_truncated_or_exhausting_budget() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(&root).expect("root");
        let mut blob = vec![0u8; 1536 * 1024];
        blob[100..117].copy_from_slice(b"ASCII_CASE_NEEDLE");
        for index in 0..17 {
            std::fs::write(root.join(format!("a_blob_{index:02}.bin")), &blob)
                .expect("write binary blob");
        }
        std::fs::write(root.join("z_needle.txt"), "found ASCII_CASE_NEEDLE here\n")
            .expect("write text");

        let result = search_workspace_files(&root, "ascii_case_needle", ".", false, 50)
            .expect("search with large binaries");
        assert!(!result.truncated, "binary files must not mark search truncated");
        assert_eq!(result.matches.len(), 1, "{:?}", result.matches);
        assert_eq!(result.matches[0].path, "z_needle.txt");
        assert_eq!(result.matches[0].line_number, 1);
    }

    #[test]
    fn root_relative_filtering_blocks_sensitive_descendants_under_zen_agent_path() {
        let (_dir, root) = fixture_root();
        std::fs::write(
            root.join(".zen-agent/programs.toml"),
            "NEEDLE_UNDER_ZEN = 1",
        )
        .expect("write programs");
        std::fs::write(
            root.join(".zen-agent/runtime-outputs/a.stdout"),
            "NEEDLE_UNDER_ZEN",
        )
        .expect("write output");
        std::fs::create_dir_all(root.join(".zen-agent/skills")).expect("skills");
        std::fs::write(root.join(".zen-agent/skills/skill.md"), "safe skill").expect("skill");

        let list = list_workspace_files(&root, ".zen-agent", 4, 100).expect("list subdir");
        let paths: Vec<&str> = list.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(list.root_path, ".zen-agent");
        assert!(paths.contains(&".zen-agent/skills/skill.md"), "{paths:?}");
        for excluded in [
            ".zen-agent/programs.toml",
            ".zen-agent/runtime",
            ".zen-agent/runtime-outputs",
            ".zen-agent/runtime-outputs/a.stdout",
        ] {
            assert!(!paths.contains(&excluded), "{excluded} leaked: {paths:?}");
        }
        assert!(paths.iter().all(|p| p.starts_with(".zen-agent/")));

        let search = search_workspace_files(&root, "NEEDLE_UNDER_ZEN", ".zen-agent", false, 50)
            .expect("search subdir");
        assert!(search.matches.is_empty(), "{:?}", search.matches);

        let from_src = search_workspace_files(&root, "alpha", "src", false, 50)
            .expect("search src subdir");
        assert_eq!(from_src.matches.len(), 1);
        assert_eq!(from_src.matches[0].path, "src/a.txt");
    }

    #[test]
    fn read_file_is_binary_when_invalid_utf8_follows_probe_window_and_search_ignores_empty_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(&root).expect("root");
        let mut invalid_at_probe_end = vec![b'a'; 8191];
        invalid_at_probe_end.extend_from_slice(&[0xC2, 0x20]);
        std::fs::write(root.join("invalid_probe_end.txt"), &invalid_at_probe_end)
            .expect("write");
        let slice =
            read_workspace_file_slice(&root, "invalid_probe_end.txt", 8191, 16).expect("slice");
        assert!(slice.binary, "{slice:?}");
        assert_eq!(slice.content, None);
        assert!(slice.eof);

        let mut invalid_late = vec![b'a'; 9000];
        invalid_late.push(0xFF);
        std::fs::write(root.join("invalid_late.txt"), &invalid_late).expect("write");
        let slice = read_workspace_file_slice(&root, "invalid_late.txt", 9000, 16).expect("slice");
        assert!(slice.binary, "{slice:?}");
        assert_eq!(slice.content, None);

        let mut truncated_tail = vec![b'a'; 9000];
        truncated_tail.extend_from_slice(&[0xE4, 0xB8]);
        std::fs::write(root.join("truncated_tail.txt"), &truncated_tail).expect("write");
        let slice = read_workspace_file_slice(&root, "truncated_tail.txt", 9000, 16).expect("slice");
        assert!(slice.binary, "{slice:?}");
        assert_eq!(slice.content, None);
        let slice = read_workspace_file_slice(&root, "truncated_tail.txt", 9001, 1).expect("slice");
        assert!(
            slice.binary || slice.next_offset_bytes > 9001 || slice.eof,
            "{slice:?}"
        );

        std::fs::write(root.join("empty.txt"), "").expect("empty");
        std::fs::write(root.join("normal.txt"), "no match here\n").expect("normal");
        let search =
            search_workspace_files(&root, "needle-absent", ".", false, 50).expect("search");
        assert!(search.matches.is_empty());
        assert!(!search.truncated, "empty files must not set truncated");

        let exact_dir = dir.path().join("exact_budget");
        std::fs::create_dir_all(&exact_dir).expect("exact");
        let chunk = vec![b'a'; 1024 * 1024];
        for index in 0..16 {
            std::fs::write(exact_dir.join(format!("exact_{index:02}.txt")), &chunk)
                .expect("write exact");
        }
        let exact = search_workspace_files(&exact_dir, "needle-absent", ".", false, 50)
            .expect("search exact");
        assert!(exact.matches.is_empty());
        assert!(!exact.truncated, "exact 16 MiB scan must not set truncated");
    }
}
