use std::{
    io::Read,
    path::{Path, PathBuf},
};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeChunkId, KnowledgeContentDigest, KnowledgeDocumentId, KnowledgeExcerpt,
    KnowledgeSourceId, KnowledgeTitle, KnowledgeUri,
};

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

#[derive(Debug)]
pub(super) struct FilesystemChunk {
    pub relative_path: String,
    pub source_id: KnowledgeSourceId,
    pub document_id: KnowledgeDocumentId,
    pub chunk_id: KnowledgeChunkId,
    pub chunk_ordinal: usize,
    pub title: KnowledgeTitle,
    pub excerpt: KnowledgeExcerpt,
    pub uri: KnowledgeUri,
    pub digest: KnowledgeContentDigest,
    pub updated_at: Option<OffsetDateTime>,
}

#[derive(Debug, Default)]
pub(super) struct FilesystemExtractionReport {
    pub chunks: Vec<FilesystemChunk>,
    pub omission_count: usize,
    pub truncated: bool,
    pub timed_out: bool,
}

impl FilesystemExtractionReport {
    fn omit(&mut self) {
        self.omission_count = self.omission_count.saturating_add(1).min(1_024);
        self.truncated = true;
    }
}

#[async_trait]
pub(super) trait FilesystemContentReader: Send + Sync {
    async fn read_bounded(&self, path: &Path, maximum_bytes: usize) -> std::io::Result<Vec<u8>>;
}

pub(super) struct TokioFilesystemContentReader;

#[async_trait]
impl FilesystemContentReader for TokioFilesystemContentReader {
    async fn read_bounded(&self, path: &Path, maximum_bytes: usize) -> std::io::Result<Vec<u8>> {
        let file = std::fs::File::open(path)?;
        let mut bytes = Vec::with_capacity(maximum_bytes.min(8_192));
        file.take((maximum_bytes + 1) as u64)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }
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

pub(super) async fn extract_chunks(
    backend_id: &str,
    discovery: &FilesystemDiscoveryReport,
    deadline: OffsetDateTime,
    reader: &dyn FilesystemContentReader,
) -> FilesystemExtractionReport {
    let mut report = FilesystemExtractionReport::default();
    for file in &discovery.files {
        if expired(deadline) {
            report.timed_out = true;
            return report;
        }
        let bytes = match reader
            .read_bounded(&file.canonical_path, MAX_FILESYSTEM_FILE_BYTES)
            .await
        {
            Ok(bytes) => bytes,
            Err(_) => {
                report.omit();
                continue;
            }
        };
        if bytes.len() > MAX_FILESYSTEM_FILE_BYTES || bytes.len() != file.byte_len {
            report.omit();
            continue;
        }
        let content = match normalize_content(bytes) {
            Some(content) => content,
            None => {
                report.omit();
                continue;
            }
        };
        let title = match document_title(&file.relative_path, &content) {
            Some(title) => title,
            None => {
                report.omit();
                continue;
            }
        };
        let digest = match KnowledgeContentDigest::new(sha256_hex(content.as_bytes())) {
            Ok(digest) => digest,
            Err(_) => {
                report.omit();
                continue;
            }
        };
        let identity_hash = sha256_hex(file.relative_path.as_bytes());
        let source_id = KnowledgeSourceId::new(format!("fs-{}", &identity_hash[..32]))
            .expect("SHA-256 source id is valid");
        let document_id = KnowledgeDocumentId::new(format!("doc-{}", &identity_hash[..32]))
            .expect("SHA-256 document id is valid");
        let paragraphs = split_document_chunks(&file.relative_path, &content);
        if paragraphs.is_empty() {
            report.omit();
            continue;
        }
        let updated_at = file.modified.map(OffsetDateTime::from);
        for (index, paragraph) in paragraphs.into_iter().enumerate() {
            if index >= MAX_FILESYSTEM_CHUNKS_PER_FILE
                || report.chunks.len() >= MAX_FILESYSTEM_TOTAL_CHUNKS
            {
                report.omit();
                break;
            }
            let ordinal = index + 1;
            let chunk_id = KnowledgeChunkId::new(format!("chunk-{ordinal:04}"))
                .expect("bounded chunk id is valid");
            let uri = match KnowledgeUri::new(format!(
                "knowledge://{backend_id}/{}#chunk-{ordinal:04}",
                percent_encode_relative_path(&file.relative_path)
            )) {
                Ok(uri) => uri,
                Err(_) => {
                    report.omit();
                    continue;
                }
            };
            let excerpt = match KnowledgeExcerpt::new(paragraph) {
                Ok(excerpt) => excerpt,
                Err(_) => {
                    report.omit();
                    continue;
                }
            };
            report.chunks.push(FilesystemChunk {
                relative_path: file.relative_path.clone(),
                source_id: source_id.clone(),
                document_id: document_id.clone(),
                chunk_id,
                chunk_ordinal: ordinal,
                title: title.clone(),
                excerpt,
                uri,
                digest: digest.clone(),
                updated_at,
            });
        }
    }
    report
}

pub(super) fn normalize_content(bytes: Vec<u8>) -> Option<String> {
    let content = String::from_utf8(bytes).ok()?;
    let content = content.replace("\r\n", "\n").replace('\r', "\n");
    if content
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
        || content.trim().is_empty()
    {
        return None;
    }
    Some(content)
}

pub(super) fn document_title(relative_path: &str, content: &str) -> Option<KnowledgeTitle> {
    let markdown = Path::new(relative_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(extension.to_ascii_lowercase().as_str(), "md" | "markdown")
        });
    let title = if markdown {
        content.lines().find_map(atx_heading).unwrap_or_else(|| {
            Path::new(relative_path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("document")
        })
    } else {
        Path::new(relative_path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("document")
    };
    KnowledgeTitle::new(truncate_utf8(title.trim(), 512)).ok()
}

fn atx_heading(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let marker_count = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if !(1..=6).contains(&marker_count) {
        return None;
    }
    trimmed
        .get(marker_count..)?
        .strip_prefix(' ')
        .map(str::trim)
        .filter(|title| !title.is_empty())
}

pub(super) fn split_document_chunks(relative_path: &str, content: &str) -> Vec<String> {
    let markdown = Path::new(relative_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(extension.to_ascii_lowercase().as_str(), "md" | "markdown")
        });
    let body = if markdown {
        let mut lines = content.lines();
        match lines.next() {
            Some(first) if atx_heading(first).is_some() => lines.collect::<Vec<_>>().join("\n"),
            _ => content.to_owned(),
        }
    } else {
        content.to_owned()
    };
    let mut chunks = Vec::new();
    for paragraph in body
        .split("\n\n")
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let mut remaining = paragraph;
        while !remaining.is_empty() {
            let split = utf8_prefix_len(remaining, MAX_FILESYSTEM_EXCERPT_BYTES);
            let (part, rest) = remaining.split_at(split);
            chunks.push(part.to_owned());
            remaining = rest.trim_start();
        }
    }
    chunks
}

fn utf8_prefix_len(value: &str, maximum: usize) -> usize {
    if value.len() <= maximum {
        return value.len();
    }
    let mut split = maximum;
    while !value.is_char_boundary(split) {
        split -= 1;
    }
    split
}

fn truncate_utf8(value: &str, maximum: usize) -> String {
    value[..utf8_prefix_len(value, maximum)].to_owned()
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        write!(&mut output, "{byte:02x}").expect("write to string");
    }
    output
}

pub(super) fn percent_encode_relative_path(relative_path: &str) -> String {
    let mut output = String::with_capacity(relative_path.len());
    for byte in relative_path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            output.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(&mut output, "%{byte:02X}").expect("write to string");
        }
    }
    output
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

pub(super) fn allowed_extension(relative: &str) -> bool {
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

pub(super) fn excluded_relative_path(relative: &str) -> bool {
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
pub(super) fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    is_reparse_attribute(metadata.file_attributes())
}

#[cfg(not(windows))]
pub(super) fn metadata_is_reparse_point(_metadata: &std::fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn is_reparse_attribute(attributes: u32) -> bool {
    attributes & 0x400 != 0
}

#[allow(dead_code)]
fn _frozen_chunk_bounds() -> (usize, usize, usize) {
    (
        MAX_FILESYSTEM_CHUNKS_PER_FILE,
        MAX_FILESYSTEM_TOTAL_CHUNKS,
        MAX_FILESYSTEM_EXCERPT_BYTES,
    )
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn filesystem_scan_rejects_windows_reparse_attribute() {
        assert!(super::is_reparse_attribute(0x400));
        assert!(!super::is_reparse_attribute(0x20));
    }
}

#[cfg(test)]
mod reader_tests {
    use std::path::Path;

    use async_trait::async_trait;
    use time::{Duration, OffsetDateTime};

    use super::{
        extract_chunks, FilesystemContentReader, FilesystemDiscoveredFile,
        FilesystemDiscoveryReport,
    };

    struct PermissionDeniedReader;

    #[async_trait]
    impl FilesystemContentReader for PermissionDeniedReader {
        async fn read_bounded(
            &self,
            _path: &Path,
            _maximum_bytes: usize,
        ) -> std::io::Result<Vec<u8>> {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "private raw denial",
            ))
        }
    }

    #[tokio::test]
    async fn filesystem_scan_redacts_reader_permission_denial() {
        let discovery = FilesystemDiscoveryReport {
            files: vec![FilesystemDiscoveredFile {
                canonical_path: std::path::PathBuf::from("private.md"),
                relative_path: "private.md".to_owned(),
                byte_len: 7,
                modified: None,
            }],
            ..FilesystemDiscoveryReport::default()
        };
        let report = extract_chunks(
            "docs",
            &discovery,
            OffsetDateTime::now_utc() + Duration::minutes(1),
            &PermissionDeniedReader,
        )
        .await;
        assert!(report.chunks.is_empty());
        assert_eq!(report.omission_count, 1);
        assert!(report.truncated);
        assert!(!format!("{report:?}").contains("private raw denial"));
    }
}
