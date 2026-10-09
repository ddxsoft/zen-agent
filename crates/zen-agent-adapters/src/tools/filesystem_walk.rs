use super::filesystem_contract::{decode_native_input, FsGlobInput, FsGrepInput, FsListInput};
use crate::filesystem_access::{
    handles::{is_link_or_reparse, read_directory, PinnedWorkspace},
    path_policy::is_sensitive_path,
    FileAccessError,
};
use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};
use zen_agent_ports::ToolExecutionRequest;

#[derive(Clone)]
pub(crate) struct FsScanLimits {
    max_entries: u64,
    max_directory_entries: usize,
    max_depth: usize,
    max_read_bytes: u64,
    deadline: Instant,
}
impl Default for FsScanLimits {
    fn default() -> Self {
        Self {
            max_entries: 16_384,
            max_directory_entries: 4_096,
            max_depth: 16,
            max_read_bytes: 64 * 1024 * 1024,
            deadline: Instant::now() + Duration::from_secs(10),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FsPartialReason {
    EntryBudget,
    DirectoryBudget,
    DepthBudget,
    ReadBudget,
    Deadline,
    ResultLimit,
    ResultBytes,
    SkippedLargeFile,
    IoError,
}
#[derive(Debug, Default, Serialize)]
pub(crate) struct FsScanStats {
    pub scanned_entries: u64,
    pub bytes_read: u64,
    pub skipped_sensitive_count: u64,
    pub skipped_link_count: u64,
    pub skipped_binary_count: u64,
    pub skipped_large_file_count: u64,
    pub skipped_io_count: u64,
    pub searched_file_count: u64,
}
pub(crate) struct FsScanBudget {
    limits: FsScanLimits,
    stats: FsScanStats,
    reasons: Vec<FsPartialReason>,
}
impl FsScanBudget {
    fn new(limits: FsScanLimits) -> Self {
        Self {
            limits,
            stats: FsScanStats::default(),
            reasons: Vec::new(),
        }
    }
    fn mark(&mut self, reason: FsPartialReason) {
        if !self.reasons.contains(&reason) {
            self.reasons.push(reason);
        }
    }
    fn can_visit(&self, depth: usize) -> std::result::Result<(), FsPartialReason> {
        if Instant::now() >= self.limits.deadline {
            return Err(FsPartialReason::Deadline);
        }
        if depth > self.limits.max_depth {
            return Err(FsPartialReason::DepthBudget);
        }
        if self.stats.scanned_entries >= self.limits.max_entries {
            return Err(FsPartialReason::EntryBudget);
        }
        Ok(())
    }
    pub(crate) fn before_visit(
        &mut self,
        depth: usize,
    ) -> std::result::Result<(), FsPartialReason> {
        self.can_visit(depth)?;
        self.stats.scanned_entries += 1;
        Ok(())
    }
    pub(crate) fn before_read(
        &self,
        requested: usize,
    ) -> std::result::Result<usize, FsPartialReason> {
        if Instant::now() >= self.limits.deadline {
            return Err(FsPartialReason::Deadline);
        }
        let remaining = self
            .limits
            .max_read_bytes
            .checked_sub(self.stats.bytes_read)
            .ok_or(FsPartialReason::ReadBudget)?;
        if remaining == 0 {
            return Err(FsPartialReason::ReadBudget);
        }
        Ok(requested.min(remaining as usize))
    }
    pub(crate) fn charge_read(
        &mut self,
        actual: usize,
    ) -> std::result::Result<(), FsPartialReason> {
        let next = self
            .stats
            .bytes_read
            .checked_add(actual as u64)
            .ok_or(FsPartialReason::ReadBudget)?;
        if next > self.limits.max_read_bytes {
            return Err(FsPartialReason::ReadBudget);
        }
        self.stats.bytes_read = next;
        Ok(())
    }
}
struct BudgetReader<'a, R> {
    reader: R,
    budget: &'a mut FsScanBudget,
}
impl<R: Read> Read for BudgetReader<'_, R> {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        let grant = self.budget.before_read(output.len()).map_err(|reason| {
            self.budget.mark(reason);
            std::io::Error::other("scan read budget exhausted")
        })?;
        let actual = self.reader.read(&mut output[..grant])?;
        self.budget
            .charge_read(actual)
            .map_err(|_| std::io::Error::other("scan read budget exhausted"))?;
        Ok(actual)
    }
}
enum Mode {
    List,
    Glob(String),
    Grep(FsGrepInput),
}
struct Scan {
    mode: Mode,
    depth: usize,
    limit: usize,
    max_file_bytes: usize,
    context_lines: usize,
    items: Vec<Value>,
    item_bytes: usize,
    known_count: usize,
    ignored: BTreeSet<String>,
    ignored_count: u64,
    budget: FsScanBudget,
    stopped: bool,
}
const IGNORED: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".venv",
    "dist",
    "build",
    ".cache",
    ".zen-opaque-shell",
    "opaque-shell-run",
];

pub(crate) fn run_scan(request: &ToolExecutionRequest) -> Result<String> {
    let (path, mode, depth, limit, max_file_bytes, context_lines) = match request.tool_name.as_str()
    {
        "native.fs.list" => {
            let input: FsListInput = decode_native_input(&request.input_json)?;
            (
                input.path,
                Mode::List,
                input.max_depth.unwrap_or(1).min(16),
                input.limit.unwrap_or(200).clamp(1, 1000),
                0,
                0,
            )
        }
        "native.fs.glob" => {
            let input: FsGlobInput = decode_native_input(&request.input_json)?;
            validate_pattern(&input.pattern)?;
            (
                input.path,
                Mode::Glob(input.pattern),
                16,
                input.limit.unwrap_or(200).clamp(1, 1000),
                0,
                0,
            )
        }
        "native.fs.grep" => {
            let input: FsGrepInput = decode_native_input(&request.input_json)?;
            if input.query.trim().is_empty() {
                return Err(anyhow!("query is required"));
            }
            validate_pattern(&input.include)?;
            (
                input.path.clone(),
                Mode::Grep(input.clone()),
                16,
                input.limit.unwrap_or(200).clamp(1, 1000),
                input.max_file_bytes.unwrap_or(65536).clamp(1024, 262144),
                input.context_lines.unwrap_or(0).min(3),
            )
        }
        _ => return Err(anyhow!("unknown filesystem scan")),
    };
    if path.trim().is_empty() {
        return Err(anyhow!("path is required"));
    }
    let workspace = PinnedWorkspace::open(&request.context.authorization_root)?;
    let start = workspace.resolve(&request.context.working_directory, Path::new(path.trim()))?;
    let metadata = std::fs::symlink_metadata(&start)?;
    if is_link_or_reparse(&metadata) {
        return Err(FileAccessError::LinkOrReparse.into());
    }
    let normalized = relative_path(workspace.root(), &start)?;
    let mut scan = Scan {
        mode,
        depth,
        limit,
        max_file_bytes,
        context_lines,
        items: Vec::new(),
        item_bytes: 0,
        known_count: 0,
        ignored: BTreeSet::new(),
        ignored_count: 0,
        budget: FsScanBudget::new(FsScanLimits::default()),
        stopped: false,
    };
    if metadata.is_dir() {
        if depth > 0 {
            scan.directory(&workspace, &start, 0)?;
        } else {
            scan.budget.mark(FsPartialReason::DepthBudget);
        }
    } else if metadata.is_file() {
        scan.budget
            .before_visit(0)
            .map_err(|_| anyhow!("scan entry budget exhausted"))?;
        scan.candidate(&workspace, &start, &metadata)?;
    } else {
        return Err(FileAccessError::NonRegular.into());
    }
    let field = if matches!(scan.mode, Mode::List) {
        "entries"
    } else {
        "matches"
    };
    let summary = match scan.mode {
        Mode::List => "filesystem_listing_summary",
        Mode::Glob(_) => "filesystem_glob_summary",
        Mode::Grep(_) => "filesystem_grep_summary",
    };
    let mut value = json!({"path":path,"normalized_path":normalized,"limit":limit,"ignored_directories":scan.ignored,"ignored_directory_count":scan.ignored_count,
        "original_count":scan.known_count,"returned_count":scan.items.len(),"truncated":scan.stopped,"scan_complete":scan.budget.reasons.is_empty(),
        "count_is_exact":scan.budget.reasons.is_empty(),"partial_reason":scan.budget.reasons.first(),"partial_reasons":scan.budget.reasons,
        "summary_rule":summary,"max_result_bytes":65536});
    value[field] = json!(scan.items);
    match &scan.mode {
        Mode::List => value["max_depth"] = json!(depth),
        Mode::Glob(pattern) => value["pattern"] = json!(pattern),
        Mode::Grep(input) => {
            value["query"] = json!(input.query);
            value["include"] = json!(input.include);
            value["case_sensitive"] = json!(input.case_sensitive);
            value["context_lines"] = json!(context_lines);
            value["max_file_bytes"] = json!(max_file_bytes);
        }
    }
    let stats = serde_json::to_value(&scan.budget.stats)?;
    value
        .as_object_mut()
        .unwrap()
        .extend(stats.as_object().unwrap().clone());
    super::filesystem_result::finish_scan_result(value, 65536)
}
impl Scan {
    fn directory(&mut self, workspace: &PinnedWorkspace, path: &Path, depth: usize) -> Result<()> {
        if depth >= self.depth {
            self.budget.mark(FsPartialReason::DepthBudget);
            return Ok(());
        }
        if let Err(reason) = self.budget.can_visit(depth + 1) {
            self.budget.mark(reason);
            return Ok(());
        }
        let held = workspace.open_directory_relative(path.strip_prefix(workspace.root())?)?;
        let (file, pinned_path) = held.last().ok_or_else(|| anyhow!("fs.resource_changed"))?;
        let mut iterator = read_directory(file, pinned_path)?;
        let mut entries = Vec::new();
        loop {
            if entries.len() >= self.budget.limits.max_directory_entries {
                self.budget.mark(FsPartialReason::DirectoryBudget);
                break;
            }
            if let Err(reason) = self.budget.can_visit(depth + 1) {
                self.budget.mark(reason);
                break;
            }
            match iterator.next() {
                None => break,
                Some(Ok(entry)) => {
                    self.budget
                        .before_visit(depth + 1)
                        .map_err(|_| anyhow!("scan entry budget exhausted"))?;
                    entries.push(entry.file_name());
                }
                Some(Err(_)) => {
                    self.budget.stats.skipped_io_count += 1;
                    self.budget.mark(FsPartialReason::IoError);
                    break;
                }
            }
        }
        entries.sort();
        for name in entries {
            if self.stopped {
                break;
            }
            if Instant::now() >= self.budget.limits.deadline {
                self.stop(FsPartialReason::Deadline);
                break;
            }
            let child = path.join(&name);
            let relative = child.strip_prefix(workspace.root())?;
            if is_sensitive_path(relative) {
                self.budget.stats.skipped_sensitive_count += 1;
                continue;
            }
            let metadata = match std::fs::symlink_metadata(&child) {
                Ok(value) => value,
                Err(_) => {
                    self.budget.stats.skipped_io_count += 1;
                    self.budget.mark(FsPartialReason::IoError);
                    continue;
                }
            };
            if is_link_or_reparse(&metadata) {
                self.budget.stats.skipped_link_count += 1;
                continue;
            }
            if metadata.is_dir() && IGNORED.contains(&name.to_string_lossy().as_ref()) {
                self.ignored_count += 1;
                if self.ignored.len() < 64 {
                    self.ignored
                        .insert(relative_path(workspace.root(), &child)?);
                }
                continue;
            }
            self.candidate(workspace, &child, &metadata)?;
            if metadata.is_dir() && !self.stopped {
                if let Err(_) = self.directory(workspace, &child, depth + 1) {
                    self.budget.stats.skipped_io_count += 1;
                    self.budget.mark(FsPartialReason::IoError);
                }
            }
        }
        Ok(())
    }
    fn stop(&mut self, reason: FsPartialReason) {
        self.budget.mark(reason);
        self.stopped = true;
    }
    fn push(&mut self, item: Value) -> Result<()> {
        self.known_count += 1;
        let bytes = serde_json::to_vec(&item)?.len();
        if self
            .item_bytes
            .checked_add(bytes)
            .is_none_or(|value| value > 56 * 1024)
        {
            self.stop(FsPartialReason::ResultBytes);
            return Ok(());
        }
        self.item_bytes += bytes;
        self.items.push(item);
        if self.items.len() >= self.limit {
            self.stop(FsPartialReason::ResultLimit);
        }
        Ok(())
    }
    fn candidate(
        &mut self,
        workspace: &PinnedWorkspace,
        path: &Path,
        metadata: &std::fs::Metadata,
    ) -> Result<()> {
        let relative = relative_path(workspace.root(), path)?;
        let grep = match &self.mode {
            Mode::Grep(input) => Some(input.clone()),
            _ => None,
        };
        if let Some(input) = grep {
            if !metadata.is_file() || !glob_matches(&input.include, &relative) {
                return Ok(());
            }
            if metadata.len() > self.max_file_bytes as u64 {
                self.budget.stats.skipped_large_file_count += 1;
                self.budget.mark(FsPartialReason::SkippedLargeFile);
                return Ok(());
            }
            let remaining = self.budget.limits.max_read_bytes - self.budget.stats.bytes_read;
            if metadata.len() > remaining {
                self.stop(FsPartialReason::ReadBudget);
                return Ok(());
            }
            let mut opened = match workspace
                .open_regular(workspace.root(), path.strip_prefix(workspace.root())?)
            {
                Ok(file) => file,
                Err(FileAccessError::LinkOrReparse) => {
                    self.budget.stats.skipped_link_count += 1;
                    return Ok(());
                }
                Err(_) => {
                    self.budget.stats.skipped_io_count += 1;
                    self.budget.mark(FsPartialReason::IoError);
                    return Ok(());
                }
            };
            let observed_size = opened.observation().size;
            if observed_size > self.max_file_bytes as u64 {
                self.budget.stats.skipped_large_file_count += 1;
                self.budget.mark(FsPartialReason::SkippedLargeFile);
                return Ok(());
            }
            if observed_size > remaining {
                self.stop(FsPartialReason::ReadBudget);
                return Ok(());
            }
            let probe = (self.max_file_bytes as u64 + 1).min(remaining);
            let mut bytes = Vec::new();
            let reader = BudgetReader {
                reader: opened.file_mut(),
                budget: &mut self.budget,
            };
            if reader.take(probe).read_to_end(&mut bytes).is_err() {
                self.budget.stats.skipped_io_count += 1;
                self.budget.mark(FsPartialReason::IoError);
                return Ok(());
            }
            if opened.verify_unchanged().is_err() {
                self.budget.stats.skipped_io_count += 1;
                self.budget.mark(FsPartialReason::IoError);
                return Ok(());
            }
            if bytes.len() as u64 != observed_size {
                self.budget.stats.skipped_io_count += 1;
                self.budget.mark(FsPartialReason::IoError);
                return Ok(());
            }
            if bytes.len() > self.max_file_bytes {
                self.budget.stats.skipped_large_file_count += 1;
                self.budget.mark(FsPartialReason::SkippedLargeFile);
                return Ok(());
            }
            let content = match String::from_utf8(bytes) {
                Ok(text) if !text.contains('\0') => text,
                _ => {
                    self.budget.stats.skipped_binary_count += 1;
                    return Ok(());
                }
            };
            self.budget.stats.searched_file_count += 1;
            let mut previous = VecDeque::new();
            let mut pending = Vec::<(usize, usize)>::new();
            let folded = if input.case_sensitive {
                None
            } else {
                Some(input.query.to_lowercase())
            };
            for (index, line) in content.lines().enumerate() {
                let display = super::filesystem_result::prefix_at_boundary(line, 2048);
                for (item, end) in &pending {
                    if index <= *end {
                        let added = serde_json::to_vec(&display)?.len() + 1;
                        if self
                            .item_bytes
                            .checked_add(added)
                            .is_none_or(|bytes| bytes > 56 * 1024)
                        {
                            self.items[*item]["context_truncated"] = json!(true);
                            self.budget.mark(FsPartialReason::ResultBytes);
                            self.stopped = true;
                        } else {
                            self.item_bytes += added;
                            self.items[*item]["after"]
                                .as_array_mut()
                                .unwrap()
                                .push(json!(display));
                            if display.len() < line.len() {
                                self.items[*item]["context_truncated"] = json!(true);
                            }
                        }
                    }
                }
                pending.retain(|(_, end)| index < *end);
                if !self.stopped
                    && (if let Some(query) = &folded {
                        line.to_lowercase().contains(query)
                    } else {
                        line.contains(&input.query)
                    })
                {
                    let count = self.items.len();
                    let before: Vec<_> = previous.iter().map(|(text, _)| text).collect();
                    let context_truncated = previous.iter().any(|(_, truncated)| *truncated);
                    self.push(json!({"path":relative,"line_number":index+1,"line":display,"before":before,"after":[],"line_truncated":display.len()<line.len(),"context_truncated":context_truncated}))?;
                    if self.items.len() > count && self.context_lines > 0 {
                        pending.push((count, index + self.context_lines));
                    }
                }
                if self.context_lines > 0 {
                    previous.push_back((display.to_owned(), display.len() < line.len()));
                    if previous.len() > self.context_lines {
                        previous.pop_front();
                    }
                }
                if self.stopped && pending.is_empty() {
                    break;
                }
            }
        } else {
            if !metadata.is_file() && !metadata.is_dir() {
                return Ok(());
            }
            if metadata.is_file()
                && workspace
                    .open_regular(workspace.root(), path.strip_prefix(workspace.root())?)
                    .is_err()
            {
                self.budget.stats.skipped_link_count += 1;
                return Ok(());
            }
            if matches!(&self.mode,Mode::Glob(pattern) if !glob_matches(pattern,&relative)) {
                return Ok(());
            }
            self.push(json!({"path":relative,"kind":if metadata.is_dir() {"dir"} else {"file"}}))?;
        }
        Ok(())
    }
}
fn relative_path(root: &Path, path: &Path) -> Result<String> {
    let path = path.strip_prefix(root)?;
    Ok(if path.as_os_str().is_empty() {
        ".".into()
    } else {
        path.to_string_lossy().replace('\\', "/")
    })
}
fn validate_pattern(pattern: &str) -> Result<()> {
    if pattern.trim().is_empty()
        || pattern.len() > 1024
        || pattern.split('/').count() > 64
        || pattern.contains('\\')
        || Path::new(pattern).is_absolute()
        || Path::new(pattern).components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(anyhow!("invalid glob pattern"));
    }
    Ok(())
}
fn glob_matches(pattern: &str, path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    let mut previous = vec![false; parts.len() + 1];
    previous[0] = true;
    for pattern in pattern.split('/') {
        let mut next = vec![false; parts.len() + 1];
        if pattern == "**" {
            next[0] = previous[0];
            for index in 1..=parts.len() {
                next[index] = previous[index] || next[index - 1];
            }
        } else {
            for index in 1..=parts.len() {
                next[index] = previous[index - 1] && match_segment(pattern, parts[index - 1]);
            }
        }
        previous = next;
    }
    previous[parts.len()]
}
fn match_segment(pattern: &str, text: &str) -> bool {
    let (pattern, text): (Vec<_>, Vec<_>) = (pattern.chars().collect(), text.chars().collect());
    let (mut p, mut t, mut star, mut restart) = (0, 0, None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            restart = t;
        } else if let Some(index) = star {
            restart += 1;
            t = restart;
            p = index + 1;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filesystem_walk_rechecks_opened_size_before_content_io() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("growing.txt");
        std::fs::write(&path, "abcd")?;
        let stale = std::fs::symlink_metadata(&path)?;
        std::fs::write(&path, "abcdefgh")?;
        let workspace = PinnedWorkspace::open(root.path())?;
        let mut limits = FsScanLimits::default();
        limits.max_read_bytes = 4;
        let mut scan = Scan {
            mode: Mode::Grep(decode_native_input::<FsGrepInput>(r#"{"query":"absent"}"#)?),
            depth: 16,
            limit: 200,
            max_file_bytes: 1024,
            context_lines: 0,
            items: Vec::new(),
            item_bytes: 0,
            known_count: 0,
            ignored: BTreeSet::new(),
            ignored_count: 0,
            budget: FsScanBudget::new(limits),
            stopped: false,
        };
        scan.candidate(&workspace, &path, &stale)?;
        assert_eq!(scan.budget.stats.searched_file_count, 0);
        assert_eq!(scan.budget.stats.bytes_read, 0);
        assert_eq!(scan.budget.reasons, vec![FsPartialReason::ReadBudget]);
        Ok(())
    }
    #[test]
    fn filesystem_walk_counts_real_io_and_stops_before_another_read() {
        let mut limits = FsScanLimits::default();
        limits.max_entries = 2;
        limits.max_read_bytes = 8;
        let mut budget = FsScanBudget::new(limits);
        assert!(budget.before_visit(1).is_ok());
        assert!(budget.before_visit(1).is_ok());
        assert_eq!(budget.before_visit(1), Err(FsPartialReason::EntryBudget));
        let mut bytes = Vec::new();
        BudgetReader {
            reader: &b"1234567890123456"[..],
            budget: &mut budget,
        }
        .take(8)
        .read_to_end(&mut bytes)
        .unwrap();
        assert_eq!(bytes, b"12345678");
        assert_eq!(budget.stats.bytes_read, 8);
        assert_eq!(budget.before_read(1), Err(FsPartialReason::ReadBudget));
    }
    #[test]
    fn filesystem_walk_deadline_depth_and_glob_are_bounded() {
        let mut limits = FsScanLimits::default();
        limits.max_depth = 1;
        let budget = FsScanBudget::new(limits.clone());
        assert_eq!(budget.can_visit(2), Err(FsPartialReason::DepthBudget));
        limits.deadline = Instant::now();
        assert_eq!(
            FsScanBudget::new(limits).can_visit(1),
            Err(FsPartialReason::Deadline)
        );
        assert!(glob_matches("**/*.rs", "src/main.rs"));
        assert!(glob_matches("**/*", "note.txt"));
        assert!(glob_matches("src/?.rs", "src/中.rs"));
        assert!(!glob_matches("*.rs", "src/main.rs"));
    }
    #[test]
    fn filesystem_walk_real_candidates_stop_before_excess_discovery_and_content_io(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(root.path().join(name), "abcd")?;
        }
        let workspace = PinnedWorkspace::open(root.path())?;
        let make_scan = |limits| Scan {
            mode: Mode::Grep(decode_native_input::<FsGrepInput>(r#"{"query":"absent"}"#).unwrap()),
            depth: 16,
            limit: 200,
            max_file_bytes: 1024,
            context_lines: 0,
            items: Vec::new(),
            item_bytes: 0,
            known_count: 0,
            ignored: BTreeSet::new(),
            ignored_count: 0,
            budget: FsScanBudget::new(limits),
            stopped: false,
        };
        let mut limits = FsScanLimits::default();
        limits.max_directory_entries = 2;
        let mut directory = make_scan(limits);
        directory.directory(&workspace, workspace.root(), 0)?;
        assert_eq!(directory.budget.stats.scanned_entries, 2);
        assert_eq!(directory.budget.stats.searched_file_count, 2);
        assert_eq!(directory.budget.stats.bytes_read, 8);
        assert_eq!(
            directory.budget.reasons,
            vec![FsPartialReason::DirectoryBudget]
        );
        let mut limits = FsScanLimits::default();
        limits.max_read_bytes = 4;
        let mut io = make_scan(limits);
        io.directory(&workspace, workspace.root(), 0)?;
        assert_eq!(io.budget.stats.searched_file_count, 1);
        assert_eq!(io.budget.stats.bytes_read, 4);
        assert!(io.budget.reasons.contains(&FsPartialReason::ReadBudget));
        let mut limits = FsScanLimits::default();
        limits.max_entries = 2;
        let mut entries = make_scan(limits);
        entries.directory(&workspace, workspace.root(), 0)?;
        assert_eq!(entries.budget.stats.scanned_entries, 2);
        assert_eq!(entries.budget.stats.searched_file_count, 2);
        assert!(entries
            .budget
            .reasons
            .contains(&FsPartialReason::EntryBudget));
        let mut limits = FsScanLimits::default();
        limits.deadline = Instant::now();
        let mut expired = make_scan(limits);
        expired.directory(&workspace, workspace.root(), 0)?;
        assert_eq!(expired.budget.stats.scanned_entries, 0);
        assert_eq!(expired.budget.stats.bytes_read, 0);
        assert_eq!(expired.budget.reasons, vec![FsPartialReason::Deadline]);
        std::fs::create_dir(root.path().join("sub"))?;
        std::fs::write(root.path().join("sub/deeper.txt"), "abcd")?;
        let mut depth = make_scan(FsScanLimits::default());
        depth.depth = 1;
        depth.directory(&workspace, workspace.root(), 0)?;
        assert_eq!(depth.budget.stats.searched_file_count, 3);
        assert_eq!(depth.budget.stats.bytes_read, 12);
        assert!(depth.budget.reasons.contains(&FsPartialReason::DepthBudget));
        Ok(())
    }
}
