//! v0.30.2 redacted large-output artifact store.
//!
//! Offloaded program output never lands in the user's workspace and never makes
//! `.zen-agent/` readable: every artifact lives under
//! `<profile_dir>/runtime-outputs/<workspace_id>/<session_id>/<run_id>.{stdout,stderr}`
//! with owner-only permissions, and can only be read back through the
//! session-scoped [`ProgramOutputArtifactPort`] slice reader.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ProgramOutputArtifacts, ProgramOutputStream, ProgramOutputSlice,
    MAX_PROGRAM_OUTPUT_GREP_PATTERN_BYTES,
};
use zen_agent_ports::{
    ProgramOutputArtifactPort, ReadProgramOutputSliceQuery, StoreProgramOutputCommand,
};

/// Directory under the profile that holds every offloaded artifact.
pub const RUNTIME_OUTPUTS_DIR: &str = "runtime-outputs";
/// Logical (non-host) display directory used in tool results.
pub const PROGRAM_OUTPUT_DISPLAY_DIR: &str = "program-outputs";
/// Hard ceiling for one stream, regardless of what the caller requests.
pub const MAX_PROGRAM_OUTPUT_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;
/// Hard ceiling for one `native.program.output_read` slice.
pub const MAX_PROGRAM_OUTPUT_READ_BYTES: u64 = 32 * 1024;
/// Default retention window before background sweep removes stale artifacts (24h).
pub const DEFAULT_PROGRAM_OUTPUT_ARTIFACT_TTL_SECS: u64 = 24 * 60 * 60;

const MAX_ID_BYTES: usize = 128;

#[cfg(unix)]
const DIR_MODE: u32 = 0o700;
#[cfg(unix)]
const FILE_MODE: u32 = 0o600;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Isolated, redacted large-output artifact store rooted at a profile directory.
#[derive(Debug, Clone)]
pub struct LocalProgramOutputArtifactStore {
    profile_dir: PathBuf,
}

impl LocalProgramOutputArtifactStore {
    /// Creates a store rooted at `<profile_dir>`; the artifact root is created
    /// lazily with owner-only permissions.
    pub fn new(profile_dir: impl Into<PathBuf>) -> Result<Self> {
        let profile_dir = profile_dir.into();
        if !profile_dir.is_absolute() {
            bail!("program output artifact profile directory must be absolute");
        }
        fs::create_dir_all(&profile_dir)
            .with_context(|| format!("program output profile {} is not creatable", profile_dir.display()))?;
        Ok(Self { profile_dir })
    }

    fn artifact_root(&self) -> PathBuf {
        self.profile_dir.join(RUNTIME_OUTPUTS_DIR)
    }

    fn ensure_artifact_root(&self) -> Result<PathBuf> {
        let root = self.artifact_root();
        create_private_dir(&root)?;
        Ok(root)
    }

    fn session_dir(
        &self,
        workspace_id: &str,
        session_id: &str,
        create: bool,
    ) -> Result<PathBuf> {
        validate_artifact_id("workspace_id", workspace_id)?;
        validate_artifact_id("session_id", session_id)?;
        if create {
            let root = self.ensure_artifact_root()?;
            create_private_dir(&root.join(workspace_id))?;
            let dir = root.join(workspace_id).join(session_id);
            create_private_dir(&dir)?;
            return Ok(dir);
        }
        // Read and cleanup paths must not follow a symlinked/junctioned
        // intermediate component: verify every level is a real directory and
        // that the resolved path still lives under the artifact root.
        let root = self.artifact_root();
        let dir = verify_directory_chain(&root, &[workspace_id, session_id])?;
        let canonical_root = fs::canonicalize(&root)
            .map_err(|err| anyhow!("program.output_unavailable: {err}"))?;
        let canonical_dir =
            fs::canonicalize(&dir).map_err(|err| anyhow!("program.output_unavailable: {err}"))?;
        if !canonical_dir.starts_with(&canonical_root) {
            bail!("program.output_unavailable: artifact path escapes the artifact root");
        }
        Ok(dir)
    }
}

fn verify_directory_chain(root: &Path, components: &[&str]) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    for component in components {
        current.push(component);
        let meta = fs::symlink_metadata(&current).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                anyhow!("program.output_not_found: artifact directory is missing")
            } else {
                anyhow!("program.output_unavailable: {err}")
            }
        })?;
        if is_symlink_or_reparse(&meta) || !meta.is_dir() {
            bail!("program.output_unavailable: artifact path component must be a regular directory");
        }
    }
    Ok(current)
}

fn validate_artifact_id(kind: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_ID_BYTES {
        bail!("program.output_invalid_id: {kind} must contain 1..={MAX_ID_BYTES} bytes");
    }
    if value == "." || value == ".." || value.contains("..") {
        bail!("program.output_invalid_id: {kind} must not traverse directories");
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        bail!("program.output_invalid_id: {kind} must match [A-Za-z0-9._-]");
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_symlink_or_reparse(&meta) || !meta.is_dir() {
                bail!("program.output_unavailable: {} must be a regular directory", path.display());
            }
            // Pre-existing directories may have been created with a wider mode
            // (older build, manual creation), so tighten them on every use.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(DIR_MODE))?;
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path)
                .with_context(|| format!("create artifact directory {}", path.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(DIR_MODE))?;
            }
        }
        Err(err) => return Err(err).with_context(|| format!("stat artifact directory {}", path.display())),
    }
    Ok(())
}

pub(crate) fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Truncates to `cap` bytes without splitting a UTF-8 code point.
fn truncate_utf8(text: &str, cap: u64) -> (&str, bool) {
    let cap = cap.min(MAX_PROGRAM_OUTPUT_ARTIFACT_BYTES) as usize;
    if text.len() <= cap {
        return (text, false);
    }
    let mut end = cap;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

fn write_artifact(dir: &Path, file_name: &str, bytes: &[u8]) -> Result<()> {
    let target = dir.join(file_name);
    let temp = dir.join(format!(".{file_name}.tmp"));
    // A stale temp file from a crashed process must not block the write.
    match fs::remove_file(&temp) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).with_context(|| format!("clear temp artifact {}", temp.display())),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .with_context(|| format!("create temp artifact {}", temp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(FILE_MODE))?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    // On Windows `fs::rename` fails with `AlreadyExists` when `target` is an
    // existing file; verify `target` is a non-symlink regular file before
    // replacing so idempotent rewrites work cross-platform without following links.
    if let Ok(existing) = fs::symlink_metadata(&target) {
        if is_symlink_or_reparse(&existing) || !existing.is_file() {
            let _ = fs::remove_file(&temp);
            bail!(
                "program.output_unavailable: refusing to replace non-regular artifact {}",
                target.display()
            );
        }
        #[cfg(windows)]
        fs::remove_file(&target)
            .with_context(|| format!("replace existing artifact {}", target.display()))?;
    }
    // `rename` replaces the directory entry itself on Unix, so a symlink planted
    // at the target cannot be followed.
    fs::rename(&temp, &target)
        .with_context(|| format!("publish artifact {}", target.display()))?;
    Ok(())
}

fn artifact_file_name(run_id: &str, stream: ProgramOutputStream) -> String {
    format!("{run_id}.{}", stream.as_str())
}

fn display_path(run_id: &str, stream: ProgramOutputStream) -> String {
    format!(
        "{PROGRAM_OUTPUT_DISPLAY_DIR}/{run_id}.{}",
        stream.as_str()
    )
}

fn read_artifact(dir: &Path, run_id: &str, stream: ProgramOutputStream) -> Result<Vec<u8>> {
    let path = dir.join(artifact_file_name(run_id, stream));
    let meta = fs::symlink_metadata(&path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            anyhow!(
                "program.output_not_found: no {} artifact for requested run",
                stream.as_str()
            )
        } else {
            anyhow!("program.output_unavailable: {err}")
        }
    })?;
    if is_symlink_or_reparse(&meta) || !meta.is_file() {
        bail!("program.output_unavailable: artifact must be a regular file");
    }
    if meta.len() > MAX_PROGRAM_OUTPUT_ARTIFACT_BYTES {
        bail!("program.output_unavailable: artifact exceeds the 16 MiB ceiling");
    }
    fs::read(&path).map_err(|err| anyhow!("program.output_unavailable: {err}"))
}

fn validate_grep_pattern(pattern: &str) -> Result<()> {
    if pattern.is_empty() {
        bail!("program.output_invalid_grep: pattern must not be empty");
    }
    if pattern.len() > MAX_PROGRAM_OUTPUT_GREP_PATTERN_BYTES {
        bail!("program.output_invalid_grep: pattern exceeds 256 bytes");
    }
    if pattern.chars().any(char::is_control) {
        bail!("program.output_invalid_grep: pattern must not contain control characters");
    }
    Ok(())
}

// A page smaller than the first scalar still needs to advance one character.
fn page_prefix(text: &str, limit: usize) -> &str {
    let first = text.chars().next().map_or(0, char::len_utf8);
    truncate_utf8(text, limit.max(first) as u64).0
}

fn grep_content(text: &str, start_offset: usize, pattern: &str, limit: usize) -> (String, usize, bool) {
    let mut start = start_offset.min(text.len());
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    let mut matched = String::new();
    // Recheck the entire first line when resuming mid-match. Its pattern
    // may be before the cursor, but only the remaining suffix is returned.
    let mut cursor = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let mut truncated = false;
    for line in text[cursor..].split_inclusive('\n') {
        let line_end = cursor + line.len();
        if !line.contains(pattern) {
            cursor = line_end;
            continue;
        }
        cursor = cursor.max(start);
        let line = &text[cursor..line_end];
        if matched.is_empty() && line.len() > limit {
            let slice = page_prefix(line, limit);
            matched.push_str(slice);
            cursor += slice.len();
            truncated = cursor < text.len();
            break;
        }
        if matched.len() + line.len() > limit {
            truncated = true;
            break;
        }
        matched.push_str(line);
        cursor = line_end;
    }
    (matched, cursor, truncated)
}

impl LocalProgramOutputArtifactStore {
    fn store_run_output_sync(&self, command: StoreProgramOutputCommand) -> Result<ProgramOutputArtifacts> {
        validate_artifact_id("run_id", &command.run_id)?;
        let dir = self.session_dir(&command.workspace_id, &command.session_id, true)?;

        let (stdout, stdout_truncated) =
            truncate_utf8(&command.stdout, command.max_bytes);
        let (stderr, stderr_truncated) =
            truncate_utf8(&command.stderr, command.max_bytes);
        write_artifact(
            &dir,
            &artifact_file_name(&command.run_id, ProgramOutputStream::Stdout),
            stdout.as_bytes(),
        )?;
        write_artifact(
            &dir,
            &artifact_file_name(&command.run_id, ProgramOutputStream::Stderr),
            stderr.as_bytes(),
        )?;

        Ok(ProgramOutputArtifacts {
            artifact_id: command.run_id.clone(),
            stdout_path: display_path(&command.run_id, ProgramOutputStream::Stdout),
            stderr_path: display_path(&command.run_id, ProgramOutputStream::Stderr),
            stdout_bytes: stdout.len() as u64,
            stderr_bytes: stderr.len() as u64,
            redacted_secret_count: command.redacted_secret_count,
            artifact_truncated: stdout_truncated
                || stderr_truncated
                || command.executor_truncated,
        })
    }

    fn read_slice_sync(&self, query: ReadProgramOutputSliceQuery) -> Result<ProgramOutputSlice> {
        validate_artifact_id("run_id", &query.run_id)?;
        let dir = self.session_dir(&query.workspace_id, &query.session_id, false)?;
        let bytes = read_artifact(&dir, &query.run_id, query.stream)?;
        let owned = String::from_utf8_lossy(&bytes).into_owned();
        let total_bytes = owned.len() as u64;
        let limit = query
            .limit_bytes
            .clamp(1, MAX_PROGRAM_OUTPUT_READ_BYTES) as usize;

        let mut start = usize::try_from(query.offset_bytes)
            .unwrap_or(usize::MAX)
            .min(owned.len());
        while start < owned.len() && !owned.is_char_boundary(start) {
            start += 1;
        }

        if let Some(pattern) = query.grep_pattern.as_deref() {
            validate_grep_pattern(pattern)?;
            let (content, next_offset, truncated) = grep_content(&owned, start, pattern, limit);
            return Ok(ProgramOutputSlice {
                artifact_id: query.run_id,
                stream: query.stream,
                offset_bytes: start as u64,
                next_offset_bytes: next_offset as u64,
                total_bytes,
                truncated,
                content,
            });
        }

        let content = page_prefix(&owned[start..], limit).to_owned();
        let next_offset_bytes = (start + content.len()) as u64;
        Ok(ProgramOutputSlice {
            artifact_id: query.run_id,
            stream: query.stream,
            offset_bytes: start as u64,
            next_offset_bytes,
            total_bytes,
            truncated: next_offset_bytes < total_bytes,
            content,
        })
    }

    fn cleanup_session_sync(&self, workspace_id: &str, session_id: &str) -> Result<u64> {
        validate_artifact_id("workspace_id", workspace_id)?;
        validate_artifact_id("session_id", session_id)?;
        let lexical = self
            .artifact_root()
            .join(workspace_id)
            .join(session_id);
        match fs::symlink_metadata(&lexical) {
            Ok(_) => {}
            // Cleanup is idempotent: an already-removed session is not an error.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(err) => {
                return Err(err).with_context(|| format!("stat {}", lexical.display()))
            }
        }
        let dir = self.session_dir(workspace_id, session_id, false)?;
        let meta = fs::symlink_metadata(&dir)
            .with_context(|| format!("stat {}", dir.display()))?;
        if is_symlink_or_reparse(&meta) || !meta.is_dir() {
            bail!("program.output_unavailable: session artifact path must be a regular directory");
        }
        let removed = count_files(&dir)?;
        fs::remove_dir_all(&dir).with_context(|| format!("remove {}", dir.display()))?;
        Ok(removed)
    }

    fn cleanup_expired_sync(&self, max_age: std::time::Duration) -> Result<u64> {
        let root = self.artifact_root();
        let root_meta = match fs::symlink_metadata(&root) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err).with_context(|| format!("stat {}", root.display())),
        };
        if is_symlink_or_reparse(&root_meta) || !root_meta.is_dir() {
            bail!("program.output_unavailable: artifact root must be a regular directory");
        }
        let now = std::time::SystemTime::now();
        let mut removed = 0u64;
        for ws_entry in fs::read_dir(&root)? {
            let ws_entry = ws_entry?;
            let ws_path = ws_entry.path();
            let ws_meta = fs::symlink_metadata(&ws_path)?;
            if is_symlink_or_reparse(&ws_meta) || !ws_meta.is_dir() {
                continue;
            }
            for sess_entry in fs::read_dir(&ws_path)? {
                let sess_entry = sess_entry?;
                let sess_path = sess_entry.path();
                let sess_meta = fs::symlink_metadata(&sess_path)?;
                if is_symlink_or_reparse(&sess_meta) || !sess_meta.is_dir() {
                    continue;
                }
                for file_entry in fs::read_dir(&sess_path)? {
                    let file_entry = file_entry?;
                    let file_path = file_entry.path();
                    let file_meta = fs::symlink_metadata(&file_path)?;
                    if is_symlink_or_reparse(&file_meta) || !file_meta.is_file() {
                        continue;
                    }
                    let modified = file_meta.modified().unwrap_or(now);
                    let elapsed = now.duration_since(modified).unwrap_or_default();
                    if elapsed >= max_age && fs::remove_file(&file_path).is_ok() {
                        removed += 1;
                    }
                }
                if fs::read_dir(&sess_path).is_ok_and(|mut it| it.next().is_none()) {
                    let _ = fs::remove_dir(&sess_path);
                }
            }
            if fs::read_dir(&ws_path).is_ok_and(|mut it| it.next().is_none()) {
                let _ = fs::remove_dir(&ws_path);
            }
        }
        Ok(removed)
    }

    /// Removes regular artifact files under `<profile_dir>/runtime-outputs`
    /// older than `max_age` and prunes empty workspace/session directories.
    pub async fn cleanup_expired(&self, max_age: std::time::Duration) -> Result<u64> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.cleanup_expired_sync(max_age))
            .await
            .map_err(|err| anyhow!("program.output_unavailable: artifact cleanup join error: {err}"))?
    }
}

#[async_trait]
impl ProgramOutputArtifactPort for LocalProgramOutputArtifactStore {
    async fn store_run_output(
        &self,
        command: StoreProgramOutputCommand,
    ) -> Result<ProgramOutputArtifacts> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.store_run_output_sync(command))
            .await
            .map_err(|err| anyhow!("program.output_unavailable: artifact store join error: {err}"))?
    }

    async fn read_slice(&self, query: ReadProgramOutputSliceQuery) -> Result<ProgramOutputSlice> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.read_slice_sync(query))
            .await
            .map_err(|err| anyhow!("program.output_unavailable: artifact read join error: {err}"))?
    }

    async fn cleanup_session(&self, workspace_id: &str, session_id: &str) -> Result<u64> {
        let this = self.clone();
        let workspace_id = workspace_id.to_owned();
        let session_id = session_id.to_owned();
        tokio::task::spawn_blocking(move || this.cleanup_session_sync(&workspace_id, &session_id))
            .await
            .map_err(|err| anyhow!("program.output_unavailable: artifact cleanup join error: {err}"))?
    }
}

fn count_files(dir: &Path) -> Result<u64> {
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        // `file_type` never follows a link, so a planted symlink cannot make the
        // cleanup walk outside its own session directory.
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            count += count_files(&entry.path())?;
        } else if file_type.is_file() {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_validation_rejects_traversal_and_separators() {
        for value in ["ws-1", "session_2", "run.01", "A1"] {
            assert!(validate_artifact_id("id", value).is_ok(), "{value}");
        }
        for value in ["", ".", "..", "../x", "a/b", "a\\b", "a b", "a\u{7}", &"a".repeat(129)] {
            assert!(validate_artifact_id("id", value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn utf8_truncation_never_splits_a_code_point() {
        let text = "ééé";
        let (cut, truncated) = truncate_utf8(text, 3);
        assert!(truncated);
        assert_eq!(cut, "é");
        let (whole, truncated) = truncate_utf8(text, 6);
        assert!(!truncated);
        assert_eq!(whole, text);
    }

    #[test]
    fn grep_resumes_inside_a_match_even_when_pattern_precedes_cursor() {
        let text = "skip\nhit😀tail\nskip\n";
        let (head, cursor, more) = grep_content(text, 0, "hit", 3);
        assert_eq!(head, "hit");
        assert!(more);
        assert_eq!(cursor, "skip\nhit".len());
        let (middle, cursor, more) = grep_content(text, cursor, "hit", 1);
        assert_eq!(middle, "😀");
        assert!(more);
        let (tail, cursor, more) = grep_content(text, cursor, "hit", 16);
        assert_eq!(tail, "tail\n");
        assert_eq!(cursor, text.len());
        assert!(!more);
    }

    #[test]
    fn grep_helper_stops_at_the_byte_ceiling() {
        let text = "keep-1\nskip\nkeep-2\nkeep-3\n";
        let (content, next_offset, truncated) = grep_content(text, 0, "keep", 12);
        assert_eq!(content, "keep-1\n");
        assert!(truncated);
        assert_eq!(next_offset, "keep-1\nskip\n".len());
        let (rest, next_offset2, truncated2) = grep_content(text, next_offset, "keep", 64);
        assert_eq!(rest, "keep-2\nkeep-3\n");
        assert_eq!(next_offset2, text.len());
        assert!(!truncated2);
    }
}
