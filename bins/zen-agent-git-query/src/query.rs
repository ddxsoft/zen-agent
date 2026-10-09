use anyhow::{anyhow, bail, ensure, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zen_agent_domain::{
    is_sensitive_workspace_path, validate_readonly_git_path, CoderMutationReasonCode as Reason,
    ReadonlyGitDiffScope, ReadonlyGitOutputState as State, ReadonlyGitOutputSummary,
    ReadonlyGitQueryKind as Kind, ReadonlyGitQueryOutput, ReadonlyGitQueryWire,
};

const OBJECT_LIMIT: u64 = 1024 * 1024;
const READ_LIMIT: u64 = 64 * 1024 * 1024;
const ENTRY_LIMIT: usize = 10_000;
const ALLOCATION_LIMIT: &str = "gitoxide.objects.allocLimit=16777216";

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    id: gix::ObjectId,
    executable: bool,
}
type Files = BTreeMap<String, Entry>;
struct WorkEntry {
    path: PathBuf,
    executable: Option<bool>,
}
type WorkingFiles = BTreeMap<String, WorkEntry>;
struct QueryBudget {
    bytes: u64,
    operations: usize,
    deadline: Instant,
    filtered: BTreeSet<String>,
}
impl QueryBudget {
    fn new() -> Self {
        Self {
            bytes: 0,
            operations: 0,
            deadline: Instant::now() + Duration::from_secs(9),
            filtered: BTreeSet::new(),
        }
    }
    fn visit(&mut self) -> Result<()> {
        self.operations += 1;
        ensure!(
            self.operations <= 100_000 && Instant::now() < self.deadline,
            "git.query.budget_exceeded"
        );
        Ok(())
    }
    fn read(&mut self, size: u64) -> Result<()> {
        self.visit()?;
        ensure!(size <= OBJECT_LIMIT, "git.query.budget_exceeded");
        self.bytes = self
            .bytes
            .checked_add(size)
            .ok_or_else(|| anyhow!("git.query.budget_exceeded"))?;
        ensure!(self.bytes <= READ_LIMIT, "git.query.budget_exceeded");
        Ok(())
    }
    fn allowed(&mut self, path: &str) -> Result<bool> {
        self.visit()?;
        if is_sensitive_workspace_path(path) {
            self.filtered.insert(path.into());
            return Ok(false);
        }
        validate_readonly_git_path(path).map_err(|_| anyhow!("git.repository.unsupported"))?;
        Ok(true)
    }
}
struct TextOutput {
    text: String,
    original: u64,
    exact: bool,
    truncated: bool,
}
impl TextOutput {
    fn new() -> Self {
        Self {
            text: String::new(),
            original: 0,
            exact: true,
            truncated: false,
        }
    }
    fn emit(&mut self, record: &str) {
        self.original = self.original.saturating_add(record.len() as u64);
        let available = 131_072usize.saturating_sub(self.text.len());
        if record.len() <= available && !self.truncated {
            self.text.push_str(record);
        } else {
            if !self.truncated {
                let mut end = available.min(record.len());
                while !record.is_char_boundary(end) {
                    end -= 1;
                }
                self.text.push_str(&record[..end]);
            }
            self.truncated = true;
        }
    }
}

pub fn query_at(root: &Path, query: ReadonlyGitQueryWire) -> Result<ReadonlyGitQueryOutput> {
    query.validate()?;
    let mut budget = QueryBudget::new();
    let mut output = TextOutput::new();
    let outcome = run(root, &query, &mut budget, &mut output);
    let (state, reason) = match outcome {
        Ok(()) if output.truncated => (State::Truncated, Reason::GitOutputTruncated),
        Ok(()) => (State::Ready, Reason::GitReadonly),
        Err(error) => {
            output = TextOutput::new();
            output.exact = false;
            match error.to_string().as_str() {
                "git.repository.unsupported" => (State::Unsupported, Reason::GitUnsupported),
                "git.query.budget_exceeded" => (State::BudgetExceeded, Reason::GitBudgetExceeded),
                "git.repository.missing" => (State::RepoMissing, Reason::GitRepoMissing),
                "git.ref.invalid" => (State::InvalidRef, Reason::GitRefInvalid),
                "git.head.unborn" => (State::InvalidRef, Reason::GitUnbornHead),
                "git.resource_changed" => (State::ResourceChanged, Reason::GitResourceChanged),
                _ => (State::Failed, Reason::GitCommandFailed),
            }
        }
    };
    let result = ReadonlyGitQueryOutput {
        summary: ReadonlyGitOutputSummary {
            query_kind: query.query_kind,
            workspace_root: "/workspace".into(),
            state,
            repo_root: Some("/workspace".into()),
            ref_name: query.ref_name,
            pathspecs: query.pathspecs,
            truncated: output.truncated,
            original_bytes: output.original,
            output_bytes: output.text.len() as u64,
            reason_code: Some(reason),
        },
        output_text: output.text,
        original_bytes_exact: output.exact,
        filtered_path_count: budget.filtered.len() as u32,
    };
    // Tests and the binary use the same complete-envelope budget.
    let bytes = crate::encode_reply(&result, query.max_output_bytes as usize)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn run(
    root: &Path,
    query: &ReadonlyGitQueryWire,
    budget: &mut QueryBudget,
    output: &mut TextOutput,
) -> Result<()> {
    preflight(root)?;
    let repository = gix::open::Options::isolated()
        .strict_config(true)
        .config_overrides([
            ALLOCATION_LIMIT,
            "index.threads=1",
            "gitoxide.objects.cacheLimit=0",
        ])
        .open(root.join(".git"))
        .map_err(|_| anyhow!("git.repository.invalid"))?
        .to_thread_local();
    match query.query_kind {
        Kind::Log => {
            let start = resolve(
                &repository,
                root,
                query.ref_name.as_deref().unwrap_or("HEAD"),
                budget,
            )?;
            // Explicit depth-first traversal gives deterministic parent ordering,
            // independent of clocks, commit graph caches and background helpers.
            let mut pending = vec![start];
            let mut seen = BTreeSet::new();
            let mut count = 0;
            while let Some(id) = pending.pop() {
                if !seen.insert(id) {
                    continue;
                }
                let commit = object(&repository, id, budget)?
                    .try_into_commit()
                    .map_err(|_| anyhow!("git.ref.invalid"))?;
                let decoded = commit.decode().map_err(|_| anyhow!("git.object.invalid"))?;
                output.emit(&commit_text(id, decoded.message)?);
                count += 1;
                if count >= query.max_count {
                    break;
                }
                for parent in decoded.parents.iter().rev() {
                    pending.push(
                        gix::ObjectId::from_hex(parent)
                            .map_err(|_| anyhow!("git.object.invalid"))?,
                    );
                }
            }
        }
        Kind::Show => {
            let id = resolve(
                &repository,
                root,
                query.ref_name.as_deref().unwrap_or("HEAD"),
                budget,
            )?;
            let commit = object(&repository, id, budget)?
                .try_into_commit()
                .map_err(|_| anyhow!("git.ref.invalid"))?;
            let tree = tree_files(
                &repository,
                commit
                    .tree_id()
                    .map_err(|_| anyhow!("git.object.invalid"))?
                    .detach(),
                budget,
            )?;
            if let Some(path) = query.pathspecs.first() {
                let entry = tree.get(path).ok_or_else(|| anyhow!("git.path.missing"))?;
                let data = blob(&repository, entry.id, budget)?;
                ensure!(is_text(&data), "git.repository.unsupported");
                output.emit(std::str::from_utf8(&data)?);
            } else {
                let decoded = commit.decode().map_err(|_| anyhow!("git.object.invalid"))?;
                output.emit(&commit_text(id, decoded.message)?);
                let before = if let Some(parent) = decoded.parents.first() {
                    commit_files(
                        &repository,
                        gix::ObjectId::from_hex(parent)
                            .map_err(|_| anyhow!("git.object.invalid"))?,
                        budget,
                    )?
                } else {
                    Files::new()
                };
                diff(&repository, &before, &tree, None, query, budget, output)?;
            }
        }
        Kind::Status | Kind::Diff => {
            let head = if unborn(root, &repository)? {
                Files::new()
            } else {
                commit_files(&repository, repository.head_id()?.detach(), budget)?
            };
            let index = index_files(&repository, root, budget)?;
            if query.query_kind == Kind::Diff && query.scope == ReadonlyGitDiffScope::Staged {
                diff(&repository, &head, &index, None, query, budget, output)?;
            } else {
                let work = working_files(root, budget)?;
                if query.query_kind == Kind::Status {
                    status(root, &head, &index, &work, query, budget, output)?;
                } else {
                    diff(
                        &repository,
                        &index,
                        &Files::new(),
                        Some((root, &work)),
                        query,
                        budget,
                        output,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn object<'a>(
    repository: &'a gix::Repository,
    id: gix::ObjectId,
    budget: &mut QueryBudget,
) -> Result<gix::Object<'a>> {
    let size = repository.find_header(id)?.size();
    budget.read(size)?;
    let object = repository.find_object(id)?;
    ensure!(object.data.len() as u64 == size, "git.object.invalid");
    let actual = gix::objs::compute_hash(gix::hash::Kind::Sha1, object.kind, &object.data)
        .map_err(|_| anyhow!("git.object.invalid"))?;
    ensure!(actual == id, "git.object.invalid");
    Ok(object)
}
fn blob(
    repository: &gix::Repository,
    id: gix::ObjectId,
    budget: &mut QueryBudget,
) -> Result<Vec<u8>> {
    let object = object(repository, id, budget)?;
    ensure!(object.kind == gix::objs::Kind::Blob, "git.object.invalid");
    Ok(object.data.clone())
}
fn resolve(
    repository: &gix::Repository,
    root: &Path,
    name: &str,
    budget: &mut QueryBudget,
) -> Result<gix::ObjectId> {
    if name == "HEAD" {
        ensure!(!unborn(root, repository)?, "git.head.unborn");
        return Ok(repository.head_id()?.detach());
    }
    let mut ids = Vec::new();
    if name.len() == 40 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        let id =
            gix::ObjectId::from_hex(name.as_bytes()).map_err(|_| anyhow!("git.ref.invalid"))?;
        if repository.find_header(id).is_ok() {
            ids.push(id);
        }
    }
    let refs = if name.starts_with("refs/") {
        vec![name.to_owned()]
    } else {
        vec![format!("refs/heads/{name}"), format!("refs/tags/{name}")]
    };
    for reference in refs {
        if let Some(reference) = repository.try_find_reference(reference.as_str())? {
            ids.push(
                reference
                    .try_id()
                    .ok_or_else(|| anyhow!("git.repository.unsupported"))?
                    .detach(),
            );
        }
    }
    ensure!(ids.len() == 1, "git.ref.invalid");
    let mut id = ids[0];
    for _ in 0..16 {
        let object = object(repository, id, budget)?;
        match object.kind {
            gix::objs::Kind::Commit => return Ok(id),
            gix::objs::Kind::Tag => {
                id = object
                    .into_tag()
                    .target_id()
                    .map_err(|_| anyhow!("git.ref.invalid"))?
                    .detach()
            }
            _ => bail!("git.ref.invalid"),
        }
    }
    bail!("git.query.budget_exceeded")
}
fn unborn(root: &Path, repository: &gix::Repository) -> Result<bool> {
    if repository.head_id().is_ok() {
        return Ok(false);
    }
    let head = bounded_file(&root.join(".git/HEAD"), 4096)?;
    let name = std::str::from_utf8(&head)?
        .trim()
        .strip_prefix("ref: ")
        .ok_or_else(|| anyhow!("git.ref.invalid"))?;
    zen_agent_domain::validate_readonly_git_ref(name)?;
    ensure!(
        name.starts_with("refs/heads/"),
        "git.repository.unsupported"
    );
    ensure!(
        repository.try_find_reference(name)?.is_none(),
        "git.ref.invalid"
    );
    Ok(true)
}
fn commit_text(id: gix::ObjectId, message: &gix::bstr::BStr) -> Result<String> {
    let message =
        std::str::from_utf8(message).map_err(|_| anyhow!("git.repository.unsupported"))?;
    Ok(format!("commit {id}\n{message}\n"))
}
fn commit_files(
    repository: &gix::Repository,
    id: gix::ObjectId,
    budget: &mut QueryBudget,
) -> Result<Files> {
    let commit = object(repository, id, budget)?
        .try_into_commit()
        .map_err(|_| anyhow!("git.object.invalid"))?;
    tree_files(
        repository,
        commit
            .tree_id()
            .map_err(|_| anyhow!("git.object.invalid"))?
            .detach(),
        budget,
    )
}
fn tree_files(
    repository: &gix::Repository,
    id: gix::ObjectId,
    budget: &mut QueryBudget,
) -> Result<Files> {
    let mut files = Files::new();
    let mut pending = vec![(String::new(), id)];
    let mut entries = 0;
    while let Some((prefix, id)) = pending.pop() {
        ensure!(
            prefix.split('/').count() <= 128,
            "git.query.budget_exceeded"
        );
        let object = object(repository, id, budget)?;
        ensure!(object.kind == gix::objs::Kind::Tree, "git.object.invalid");
        let tree = object.into_tree();
        let decoded = tree.decode().map_err(|_| anyhow!("git.object.invalid"))?;
        let mut names = BTreeSet::new();
        for entry in decoded.entries {
            budget.visit()?;
            entries += 1;
            ensure!(entries <= ENTRY_LIMIT, "git.query.budget_exceeded");
            let name = std::str::from_utf8(entry.filename)
                .map_err(|_| anyhow!("git.repository.unsupported"))?;
            ensure!(
                !name.contains('/')
                    && !name.contains('\\')
                    && names.insert(name.to_ascii_lowercase()),
                "git.repository.unsupported"
            );
            let path = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            ensure!(
                matches!(
                    entry.mode.kind(),
                    gix::objs::tree::EntryKind::Tree
                        | gix::objs::tree::EntryKind::Blob
                        | gix::objs::tree::EntryKind::BlobExecutable
                ),
                "git.repository.unsupported"
            );
            if !budget.allowed(&path)? {
                continue;
            }
            if entry.mode.is_tree() {
                pending.push((path, entry.oid.to_owned()));
            } else {
                ensure!(
                    files
                        .insert(
                            path,
                            Entry {
                                id: entry.oid.to_owned(),
                                executable: entry.mode.kind()
                                    == gix::objs::tree::EntryKind::BlobExecutable
                            }
                        )
                        .is_none(),
                    "git.object.invalid"
                );
            }
        }
    }
    Ok(files)
}
fn index_files(
    repository: &gix::Repository,
    root: &Path,
    budget: &mut QueryBudget,
) -> Result<Files> {
    let mut files = Files::new();
    if !root.join(".git/index").exists() {
        return Ok(files);
    }
    let index = repository.open_index()?;
    index
        .verify_integrity()
        .map_err(|_| anyhow!("git.index.invalid"))?;
    ensure!(
        index.version() == gix::index::Version::V2 && index.entries().len() <= ENTRY_LIMIT,
        "git.repository.unsupported"
    );
    ensure!(
        index.link().is_none()
            && index.untracked().is_none()
            && index.fs_monitor().is_none()
            && index.resolve_undo().is_none(),
        "git.repository.unsupported"
    );
    for entry in index.entries() {
        ensure!(
            matches!(
                entry.mode,
                gix::index::entry::Mode::FILE | gix::index::entry::Mode::FILE_EXECUTABLE
            ) && entry.stage() == gix::index::entry::Stage::Unconflicted
                && entry.flags.bits() & 0xf000 == 0,
            "git.repository.unsupported"
        );
        let path = std::str::from_utf8(entry.path(&index))
            .map_err(|_| anyhow!("git.repository.unsupported"))?;
        if !budget.allowed(path)? {
            continue;
        }
        ensure!(
            files
                .insert(
                    path.into(),
                    Entry {
                        id: entry.id,
                        executable: entry.mode == gix::index::entry::Mode::FILE_EXECUTABLE
                    }
                )
                .is_none(),
            "git.index.invalid"
        );
    }
    Ok(files)
}
fn working_files(root: &Path, budget: &mut QueryBudget) -> Result<WorkingFiles> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Modes {
        schema_revision: String,
        files: BTreeMap<String, bool>,
    }
    let config = bounded_file(&root.join(".git/config"), 65_536)?;
    let config = gix::config::File::from_bytes_no_includes(
        &config,
        gix::config::file::Metadata::default(),
        Default::default(),
    )
    .map_err(|_| anyhow!("git.repository.unsupported"))?;
    let filemode = config
        .boolean("core.filemode")
        .map_err(|_| anyhow!("git.repository.unsupported"))?
        .unwrap_or(true);
    let modes_path = root.join(".git/zen-agent-filemodes.json");
    let modes = if filemode && modes_path.exists() {
        let bytes = bounded_file(&modes_path, OBJECT_LIMIT)?;
        budget.read(bytes.len() as u64)?;
        let modes: Modes =
            serde_json::from_slice(&bytes).map_err(|_| anyhow!("git.repository.unsupported"))?;
        ensure!(
            modes.schema_revision == "v0.22.0-git-filemodes-v1" && modes.files.len() <= ENTRY_LIMIT,
            "git.repository.unsupported"
        );
        for path in modes.files.keys() {
            validate_readonly_git_path(path).map_err(|_| anyhow!("git.repository.unsupported"))?;
            ensure!(
                !is_sensitive_workspace_path(path),
                "git.repository.unsupported"
            );
        }
        Some(modes.files)
    } else {
        None
    };
    let mut files = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    let mut entries = 0;
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&relative))? {
            budget.visit()?;
            entries += 1;
            ensure!(entries <= ENTRY_LIMIT, "git.query.budget_exceeded");
            let entry = entry?;
            let name = entry.file_name();
            if relative.as_os_str().is_empty() && name == ".git" {
                continue;
            }
            let path = relative.join(name);
            let text = path
                .to_str()
                .ok_or_else(|| anyhow!("git.repository.unsupported"))?
                .replace('\\', "/");
            if !budget.allowed(&text)? {
                continue;
            }
            let metadata = std::fs::symlink_metadata(entry.path())?;
            ensure!(!is_link(&metadata), "git.repository.unsupported");
            if metadata.is_dir() {
                pending.push(path);
            } else {
                ensure!(metadata.is_file(), "git.repository.unsupported");
                let executable = if !filemode {
                    None
                } else if let Some(modes) = &modes {
                    Some(
                        *modes
                            .get(&text)
                            .ok_or_else(|| anyhow!("git.repository.unsupported"))?,
                    )
                } else {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        Some(metadata.permissions().mode() & 0o111 != 0)
                    }
                    #[cfg(windows)]
                    {
                        bail!("git.repository.unsupported")
                    }
                };
                files.insert(
                    text,
                    WorkEntry {
                        path: entry.path(),
                        executable,
                    },
                );
            }
        }
    }
    Ok(files)
}
fn work_blob(root: &Path, path: &Path, budget: &mut QueryBudget) -> Result<Vec<u8>> {
    let mut bytes = bounded_file(path, OBJECT_LIMIT)?;
    budget.read(bytes.len() as u64)?;
    let config = bounded_file(&root.join(".git/config"), 65_536)?;
    let config = gix::config::File::from_bytes_no_includes(
        &config,
        gix::config::file::Metadata::default(),
        Default::default(),
    )
    .map_err(|_| anyhow!("git.repository.unsupported"))?;
    if config
        .string("core.autocrlf")
        .is_some_and(|v| v.as_slice() == b"true" || v.as_slice() == b"input")
        && is_text(&bytes)
    {
        bytes = String::from_utf8(bytes)?.replace("\r\n", "\n").into_bytes();
    }
    Ok(bytes)
}
fn status(
    root: &Path,
    head: &Files,
    index: &Files,
    work: &WorkingFiles,
    query: &ReadonlyGitQueryWire,
    budget: &mut QueryBudget,
    output: &mut TextOutput,
) -> Result<()> {
    if query.include_branch {
        let head = bounded_file(&root.join(".git/HEAD"), 4096)?;
        let head = std::str::from_utf8(&head)?.trim();
        let branch = head.strip_prefix("ref: refs/heads/").unwrap_or("detached");
        zen_agent_domain::validate_readonly_git_ref(branch)?;
        output.emit(&format!("## {branch}\n"));
    }
    let paths: BTreeSet<_> = head.keys().chain(index.keys()).chain(work.keys()).collect();
    for path in paths {
        budget.visit()?;
        let a = head.get(path);
        let b = index.get(path);
        let c = work.get(path);
        if a.is_none() && b.is_none() {
            if !ignored(root, path, budget)? {
                output.emit(&format!("?? {path}\n"));
            }
            continue;
        }
        let staged = if a == b {
            ' '
        } else if a.is_none() {
            'A'
        } else if b.is_none() {
            'D'
        } else {
            'M'
        };
        let working = if let Some(entry) = b {
            if let Some(path) = c {
                let bytes = work_blob(root, &path.path, budget)?;
                let id =
                    gix::objs::compute_hash(gix::hash::Kind::Sha1, gix::objs::Kind::Blob, &bytes)
                        .map_err(|_| anyhow!("git.object.invalid"))?;
                if id == entry.id && path.executable.unwrap_or(entry.executable) == entry.executable
                {
                    ' '
                } else {
                    'M'
                }
            } else {
                'D'
            }
        } else {
            ' '
        };
        if staged != ' ' || working != ' ' {
            output.emit(&format!("{staged}{working} {path}\n"));
        }
    }
    Ok(())
}
fn diff(
    repository: &gix::Repository,
    before: &Files,
    after: &Files,
    work: Option<(&Path, &WorkingFiles)>,
    query: &ReadonlyGitQueryWire,
    budget: &mut QueryBudget,
    output: &mut TextOutput,
) -> Result<()> {
    let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    for path in paths {
        if !query.pathspecs.is_empty()
            && !query
                .pathspecs
                .iter()
                .any(|p| path == p || path.starts_with(&format!("{p}/")))
        {
            continue;
        }
        if work.is_none() && before.get(path) == after.get(path) {
            continue;
        }
        let a = before
            .get(path)
            .map(|e| blob(repository, e.id, budget))
            .transpose()?
            .unwrap_or_default();
        let b = if let Some((root, work)) = work {
            work.get(path)
                .map(|p| work_blob(root, &p.path, budget))
                .transpose()?
                .unwrap_or_default()
        } else {
            after
                .get(path)
                .map(|e| blob(repository, e.id, budget))
                .transpose()?
                .unwrap_or_default()
        };
        let old_mode = before.get(path).map(|e| e.executable);
        let new_mode = after.get(path).map(|e| e.executable).or_else(|| {
            work.and_then(|(_, w)| w.get(path))
                .map(|entry| entry.executable.unwrap_or(before[path].executable))
        });
        if a == b && old_mode == new_mode {
            continue;
        }
        output.emit(&format!("diff --git a/{path} b/{path}\n"));
        if let (Some(old), Some(new)) = (old_mode, new_mode) {
            if old != new {
                output.emit(&format!(
                    "old mode {}\nnew mode {}\n",
                    if old { "100755" } else { "100644" },
                    if new { "100755" } else { "100644" }
                ));
            }
        } else if let Some(new) = new_mode {
            output.emit(&format!(
                "new file mode {}\n",
                if new { "100755" } else { "100644" }
            ));
        } else if let Some(old) = old_mode {
            output.emit(&format!(
                "deleted file mode {}\n",
                if old { "100755" } else { "100644" }
            ));
        }
        if !is_text(&a) || !is_text(&b) {
            output.emit("Binary or non-UTF-8 content differs\n");
            continue;
        }
        let input =
            gix::diff::blob::InternedInput::new(std::str::from_utf8(&a)?, std::str::from_utf8(&b)?);
        let delta = gix::diff::blob::diff_with_slider_heuristics(
            gix::diff::blob::Algorithm::Histogram,
            &input,
        );
        let patch = gix::diff::blob::UnifiedDiff::new(
            &delta,
            &input,
            gix::diff::blob::unified_diff::ConsumeBinaryHunk::new(String::new(), "\n"),
            Default::default(),
        )
        .consume()?;
        output.emit(&format!("--- a/{path}\n+++ b/{path}\n{patch}"));
    }
    Ok(())
}
fn is_text(data: &[u8]) -> bool {
    !data.contains(&0) && std::str::from_utf8(data).is_ok()
}
fn ignored(root: &Path, path: &str, budget: &mut QueryBudget) -> Result<bool> {
    use gix::ignore::{glob::pattern::Case, Search};
    let mut search = Search::default();
    let exclude = root.join(".git/info/exclude");
    if exclude.exists() {
        let bytes = bounded_file(&exclude, 65_536)?;
        budget.read(bytes.len() as u64)?;
        search.add_patterns_buffer(&bytes, exclude, None, Default::default());
    }
    let config = bounded_file(&root.join(".git/config"), 65_536)?;
    let config = gix::config::File::from_bytes_no_includes(
        &config,
        gix::config::file::Metadata::default(),
        Default::default(),
    )
    .map_err(|_| anyhow!("git.repository.unsupported"))?;
    let case = if config
        .boolean("core.ignorecase")
        .map_err(|_| anyhow!("git.repository.unsupported"))?
        .unwrap_or(false)
    {
        Case::Fold
    } else {
        Case::Sensitive
    };
    let mut prefix = PathBuf::new();
    let parts: Vec<_> = path.split('/').collect();
    for (i, component) in parts.iter().enumerate() {
        let ignore = root.join(&prefix).join(".gitignore");
        if ignore.exists() {
            let bytes = bounded_file(&ignore, 65_536)?;
            budget.read(bytes.len() as u64)?;
            search.add_patterns_buffer(&bytes, ignore, Some(root), Default::default());
        }
        prefix.push(component);
        let current = prefix.to_string_lossy().replace('\\', "/");
        if search
            .pattern_matching_relative_path(
                current.as_str().into(),
                Some(i + 1 < parts.len()),
                case,
            )
            .is_some_and(|m| !m.pattern.is_negative())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn is_link(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        return metadata.file_attributes() & 0x400 != 0;
    }
    #[cfg(not(windows))]
    false
}
fn bounded_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !is_link(&metadata),
        "git.repository.unsupported"
    );
    ensure!(metadata.len() <= limit, "git.query.budget_exceeded");
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == metadata.len(), "git.resource_changed");
    Ok(bytes)
}
fn preflight(root: &Path) -> Result<()> {
    ensure!(root.join(".git").is_dir(), "git.repository.missing");
    let mut pending = vec![root.to_path_buf()];
    let mut entries = 0;
    let mut bytes = 0u64;
    while let Some(path) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&path)?;
        ensure!(!is_link(&metadata), "git.repository.unsupported");
        if metadata.is_dir() {
            for child in std::fs::read_dir(&path)? {
                entries += 1;
                ensure!(entries <= ENTRY_LIMIT, "git.query.budget_exceeded");
                let path = child?.path();
                let relative = path
                    .strip_prefix(root)?
                    .to_str()
                    .ok_or_else(|| anyhow!("git.repository.unsupported"))?
                    .replace('\\', "/")
                    .to_ascii_lowercase();
                ensure!(
                    !matches!(
                        relative.as_str(),
                        ".git/commondir"
                            | ".git/gitdir"
                            | ".git/worktrees"
                            | ".git/objects/info/alternates"
                            | ".git/objects/info/http-alternates"
                    ) && !relative.ends_with(".promisor")
                        && !relative.starts_with(".git/refs/replace"),
                    "git.repository.unsupported"
                );
                pending.push(path);
            }
        } else {
            ensure!(metadata.is_file(), "git.repository.unsupported");
            open_regular(&path)?;
            bytes = bytes
                .checked_add(metadata.len())
                .ok_or_else(|| anyhow!("git.query.budget_exceeded"))?;
            ensure!(bytes <= 268_435_456, "git.query.budget_exceeded");
            if path.file_name().is_some_and(|n| n == ".gitattributes")
                || path == root.join(".git/info/attributes")
            {
                ensure!(metadata.len() == 0, "git.repository.unsupported");
            }
        }
    }
    if root.join(".git/index").exists() {
        verify_index_envelope(&bounded_file(&root.join(".git/index"), 16 * 1024 * 1024)?)?;
    }
    let config = bounded_file(&root.join(".git/config"), 65_536)?;
    let config = gix::config::File::from_bytes_no_includes(
        &config,
        gix::config::file::Metadata::default(),
        Default::default(),
    )
    .map_err(|_| anyhow!("git.repository.unsupported"))?;
    for section in config.sections() {
        let header = section.header();
        let name = header.name().to_string().to_ascii_lowercase();
        ensure!(
            matches!(name.as_str(), "core" | "extensions" | "user" | "remote"),
            "git.repository.unsupported"
        );
        for key in section.value_names() {
            let key = key.to_ascii_lowercase();
            if name == "core" {
                ensure!(
                    matches!(
                        key.as_str(),
                        "repositoryformatversion"
                            | "filemode"
                            | "ignorecase"
                            | "symlinks"
                            | "autocrlf"
                            | "eol"
                            | "bare"
                            | "logallrefupdates"
                    ),
                    "git.repository.unsupported"
                );
            }
            if name == "extensions" {
                ensure!(
                    key == "objectformat"
                        && section.value(&key).is_some_and(|v| v.as_slice() == b"sha1"),
                    "git.repository.unsupported"
                );
            }
            if name == "remote" {
                ensure!(key != "promisor", "git.repository.unsupported");
            }
        }
    }
    Ok(())
}

fn open_regular(path: &Path) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let file = options.open(path)?;
        ensure!(
            file.metadata()?.is_file() && file.metadata()?.nlink() == 1,
            "git.repository.unsupported"
        );
        return Ok(file);
    }
    #[cfg(windows)]
    {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let file = options.open(path)?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        ensure!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
                && info.nNumberOfLinks == 1
                && info.dwFileAttributes & 0x400 == 0
                && file.metadata()?.is_file(),
            "git.repository.unsupported"
        );
        Ok(file)
    }
}
fn verify_index_envelope(data: &[u8]) -> Result<()> {
    ensure!(
        data.len() >= 32 && &data[..8] == b"DIRC\0\0\0\x02",
        "git.repository.unsupported"
    );
    let count = u32::from_be_bytes(data[8..12].try_into()?);
    ensure!(count as usize <= ENTRY_LIMIT, "git.query.budget_exceeded");
    let end = data.len() - 20;
    let mut offset = 12usize;
    for _ in 0..count {
        let start = offset;
        ensure!(offset + 62 < end, "git.index.invalid");
        let flags = u16::from_be_bytes(data[offset + 60..offset + 62].try_into()?);
        ensure!(flags & 0xf000 == 0, "git.repository.unsupported");
        offset += 62;
        let length = data[offset..end]
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| anyhow!("git.index.invalid"))?;
        ensure!(length <= 4096, "git.repository.unsupported");
        offset += length + 1;
        offset = start + (offset - start).div_ceil(8) * 8;
        ensure!(offset <= end, "git.index.invalid");
    }
    while offset < end {
        ensure!(
            offset + 8 <= end && &data[offset..offset + 4] == b"TREE",
            "git.repository.unsupported"
        );
        let size = u32::from_be_bytes(data[offset + 4..offset + 8].try_into()?) as usize;
        offset = offset
            .checked_add(8)
            .and_then(|n| n.checked_add(size))
            .ok_or_else(|| anyhow!("git.index.invalid"))?;
        ensure!(offset <= end, "git.index.invalid");
    }
    Ok(())
}
