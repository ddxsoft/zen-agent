//! Private complete input views. Only bounded config/index byte parsers run on
//! the host; Git object queries and helper execution never run here.
use crate::filesystem_access::handles::{
    file_identity, is_link_or_reparse, open_directory, read_directory, PinnedWorkspace,
};
use crate::sandbox::docker::{control, snapshot, DockerServiceRootPolicy};
use anyhow::{anyhow, bail, ensure, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zen_agent_domain::{is_sensitive_workspace_path, validate_readonly_git_path, SecurityDigest};

const MAX_CONFIG_BYTES: u64 = 65_536;
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeConfigEntry {
    pub key: String,
    pub value: String,
}
#[derive(Debug, Clone, Copy)]
pub struct ReadonlyGitSnapshotLimits {
    pub max_bytes: u64,
    pub max_entries: u64,
}
impl Default for ReadonlyGitSnapshotLimits {
    fn default() -> Self {
        Self {
            max_bytes: 268_435_456,
            max_entries: 10_000,
        }
    }
}
pub struct PreparedReadonlyGitSnapshot {
    pub root: PathBuf,
    pub digest: SecurityDigest,
    pub entry_count: u64,
    pub bytes: u64,
    pub source_repository_identity: SecurityDigest,
    pub source_version: SecurityDigest,
    pub filtered_path_count: u32,
    authorization: PinnedWorkspace,
    repository: PathBuf,
    repository_guard: File,
    staging_guard: Option<File>,
    policy: DockerServiceRootPolicy,
    staging_authority: SecurityDigest,
    authority_manifest: BTreeMap<PathBuf, SecurityDigest>,
    limits: ReadonlyGitSnapshotLimits,
}
impl PreparedReadonlyGitSnapshot {
    /// Private resource record. Never project these host paths into a tool
    /// reply or an approval presentation.
    pub fn source_binding_record(&self) -> serde_json::Value {
        serde_json::json!({
            "schema_revision":"v0.22.0-git-source-binding-v1",
            "authorization_root":self.authorization.root(),
            "repository":self.repository,
            "source_repository_identity":self.source_repository_identity,
            "source_version":self.source_version,
            "snapshot_digest":self.digest,
        })
    }
    pub fn revalidate(&self) -> Result<()> {
        self.authorization.verify_root()?;
        ensure!(
            file_identity(&self.repository_guard)?
                == file_identity(&open_directory(&self.repository)?)?,
            "git.snapshot.resource_changed"
        );
        ensure!(
            control::verify_service_path_chain(&self.root, &self.policy)? == self.staging_authority,
            "git.snapshot.resource_changed"
        );
        let current = scan_source(&self.authorization, &self.repository, self.limits, None)?;
        ensure!(
            current.version == self.source_version,
            "git.snapshot.resource_changed"
        );
        ensure!(
            snapshot::capture_authority_manifest(
                &self.root,
                &self.policy,
                self.limits.max_entries
            )? == self.authority_manifest,
            "git.snapshot.resource_changed"
        );
        let (digest, bytes, entries) = snapshot::digest_tree_bounded(
            &self.root,
            self.limits.max_entries,
            self.limits.max_bytes,
        )?;
        ensure!(
            digest == self.digest && bytes == self.bytes && entries == self.entry_count,
            "git.snapshot.resource_changed"
        );
        Ok(())
    }
    pub fn discard(mut self) -> Result<()> {
        ensure!(
            control::verify_service_path_chain(&self.root, &self.policy)? == self.staging_authority,
            "git.snapshot.cleanup_failed"
        );
        self.staging_guard.take();
        snapshot::discard_directory(&self.root, &self.policy.root);
        ensure!(!self.root.exists(), "git.snapshot.cleanup_failed");
        Ok(())
    }
}
impl Drop for PreparedReadonlyGitSnapshot {
    fn drop(&mut self) {
        let owned = control::verify_service_path_chain(&self.root, &self.policy)
            .is_ok_and(|value| value == self.staging_authority);
        self.staging_guard.take();
        if owned {
            snapshot::discard_directory(&self.root, &self.policy.root);
        }
    }
}

/// No includes, filesystem discovery, interpolation or inherited environment.
pub fn parse_safe_repository_config(bytes: &[u8]) -> Result<Vec<SafeConfigEntry>> {
    ensure!(
        bytes.len() as u64 <= MAX_CONFIG_BYTES,
        "git.config.budget_exceeded"
    );
    let config = gix_config::File::from_bytes_no_includes(
        bytes,
        gix_config::file::Metadata::default(),
        Default::default(),
    )
    .map_err(|_| anyhow!("git.config.invalid"))?;
    let mut safe = BTreeMap::new();
    for section in config.sections() {
        let header = section.header();
        let name = std::str::from_utf8(header.name())
            .map_err(|_| anyhow!("git.config.invalid"))?
            .to_ascii_lowercase();
        ensure!(
            !matches!(
                name.as_str(),
                "include" | "includeif" | "filter" | "diff" | "credential"
            ),
            "git.config.unsupported"
        );
        if matches!(name.as_str(), "core" | "extensions") {
            ensure!(header.subsection_name().is_none(), "git.config.unsupported");
        }
        for key in section.value_names().collect::<BTreeSet<_>>() {
            let lower = key.to_ascii_lowercase();
            if name == "remote" && lower == "promisor" {
                bail!("git.config.unsupported");
            }
            let full = format!("{name}.{lower}");
            let allowed = matches!(
                full.as_str(),
                "core.repositoryformatversion"
                    | "core.filemode"
                    | "core.ignorecase"
                    | "core.symlinks"
                    | "core.autocrlf"
                    | "core.eol"
                    | "extensions.objectformat"
            );
            // Ordinary Git writes this inert reflog preference at init. It has
            // no role in a query view and must not be copied.
            if full == "core.logallrefupdates" {
                continue;
            }
            if name == "core" && !allowed && lower != "bare" {
                bail!("git.config.unsupported");
            }
            if name == "extensions" && !allowed {
                bail!("git.config.unsupported");
            }
            if !allowed && full != "core.bare" {
                continue;
            }
            let values = section.values(&key);
            ensure!(!values.is_empty(), "git.config.unsupported");
            for value in values {
                let value = std::str::from_utf8(&value)
                    .map_err(|_| anyhow!("git.config.invalid"))?
                    .to_ascii_lowercase();
                let valid = match full.as_str() {
                    "core.repositoryformatversion" => value == "0" || value == "1",
                    "extensions.objectformat" => value == "sha1",
                    "core.bare" => matches!(value.as_str(), "false" | "no" | "off" | "0"),
                    "core.autocrlf" => matches!(
                        value.as_str(),
                        "true" | "false" | "input" | "yes" | "no" | "on" | "off" | "0" | "1"
                    ),
                    "core.eol" => matches!(value.as_str(), "lf" | "crlf" | "native"),
                    _ => matches!(
                        value.as_str(),
                        "true" | "false" | "yes" | "no" | "on" | "off" | "0" | "1"
                    ),
                };
                ensure!(valid, "git.config.unsupported");
                if allowed {
                    safe.insert(full.clone(), value);
                }
            }
        }
    }
    safe.entry("core.repositoryformatversion".into())
        .or_insert("0".into());
    Ok(safe
        .into_iter()
        .map(|(key, value)| SafeConfigEntry { key, value })
        .collect())
}
fn safe_config_bytes(entries: &[SafeConfigEntry]) -> Vec<u8> {
    let mut result = String::new();
    for entry in entries {
        let (section, key) = entry.key.split_once('.').expect("closed keys");
        result.push_str(&format!("[{section}]\n{key} = {}\n", entry.value));
    }
    result.into_bytes()
}

pub fn prepare_readonly_git_snapshot(
    authorization_root: &Path,
    working_directory: &Path,
    staging_root: &Path,
    limits: ReadonlyGitSnapshotLimits,
) -> Result<PreparedReadonlyGitSnapshot> {
    prepare_snapshot(
        authorization_root,
        working_directory,
        staging_root,
        limits,
        || {},
    )
}
fn prepare_snapshot(
    authorization_root: &Path,
    working_directory: &Path,
    staging_root: &Path,
    limits: ReadonlyGitSnapshotLimits,
    after_copy: impl FnOnce(),
) -> Result<PreparedReadonlyGitSnapshot> {
    let maximum = ReadonlyGitSnapshotLimits::default();
    ensure!(
        limits.max_bytes > 0
            && limits.max_bytes <= maximum.max_bytes
            && limits.max_entries > 0
            && limits.max_entries <= maximum.max_entries,
        "git.snapshot.budget_invalid"
    );
    let authorization = PinnedWorkspace::open(authorization_root)?;
    let cwd = authorization.resolve(working_directory, Path::new("."))?;
    let mut repository = cwd;
    loop {
        let relative = repository.strip_prefix(authorization.root())?;
        let held = authorization.open_directory_relative(relative)?;
        let directory = &held
            .last()
            .ok_or_else(|| anyhow!("git.snapshot.invalid"))?
            .0;
        let mut git_entry = None;
        for (count, entry) in read_directory(directory, &repository)?.enumerate() {
            ensure!(
                (count as u64) < limits.max_entries,
                "git.snapshot.budget_exceeded"
            );
            let entry = entry?;
            if entry.file_name() == ".git" {
                git_entry = Some(entry.path());
                break;
            }
        }
        if let Some(path) = git_entry {
            let metadata = std::fs::symlink_metadata(path)?;
            ensure!(
                metadata.is_dir() && !is_link_or_reparse(&metadata),
                "git.repository.unsupported"
            );
            break;
        }
        ensure!(
            repository != authorization.root() && repository.pop(),
            "git.repository.not_found"
        );
    }
    let repository_guard = open_directory(&repository)?;
    let stage_pin = PinnedWorkspace::open(staging_root)?;
    ensure!(
        !stage_pin.root().starts_with(authorization.root())
            && !authorization.root().starts_with(stage_pin.root()),
        "git.snapshot.staging_boundary"
    );
    let policy = snapshot::inspect_docker_service_root_policy(stage_pin.root())?;
    ensure!(
        policy.allowed_write_principals.len() == 1
            && policy
                .allowed_write_principals
                .contains(&policy.service_identity),
        "git.snapshot.staging_not_private"
    );
    #[cfg(unix)]
    ensure!(
        policy.service_identity == unsafe { libc::geteuid() }.to_string(),
        "git.snapshot.staging_not_private"
    );
    control::verify_service_path_chain(&policy.root, &policy)?;
    // The store uses canonical paths, including the Windows extended prefix,
    // for exact-parent cleanup and authority checks.
    let root = policy
        .root
        .join(format!("git-input-{}", uuid::Uuid::new_v4()));
    snapshot::create_new_private_directory(&root)?;
    let root_identity = file_identity(&open_directory(&root)?)?;
    let result = (|| {
        let first = scan_source(&authorization, &repository, limits, Some(&root))?;
        after_copy();
        let second = scan_source(&authorization, &repository, limits, None)?;
        ensure!(
            first.version == second.version,
            "git.snapshot.resource_changed"
        );
        let staging_authority = control::verify_service_path_chain(&root, &policy)?;
        let (digest, bytes, entry_count) =
            snapshot::digest_tree_bounded(&root, limits.max_entries, limits.max_bytes)?;
        ensure!(bytes <= limits.max_bytes, "git.snapshot.budget_exceeded");
        let mut identity = Sha256::new();
        identity.update(b"zen-agent-git-source-root-v1\0");
        identity.update(authorization.root().to_string_lossy().as_bytes());
        identity.update(
            format!(
                "{:?}",
                file_identity(&open_directory(authorization.root())?)?
            )
            .as_bytes(),
        );
        identity.update(repository.to_string_lossy().as_bytes());
        identity.update(format!("{:?}", file_identity(&repository_guard)?).as_bytes());
        Ok(PreparedReadonlyGitSnapshot {
            root: root.clone(),
            digest,
            bytes,
            entry_count,
            source_repository_identity: digest_sha(identity),
            source_version: first.version,
            filtered_path_count: first.filtered,
            authorization,
            repository,
            repository_guard,
            staging_guard: Some(open_directory(&root)?),
            authority_manifest: snapshot::capture_authority_manifest(
                &root,
                &policy,
                limits.max_entries,
            )?,
            policy: policy.clone(),
            staging_authority,
            limits,
        })
    })();
    if result.is_err() {
        if open_directory(&root)
            .is_ok_and(|file| file_identity(&file).is_ok_and(|id| id == root_identity))
        {
            snapshot::discard_directory(&root, &policy.root);
        }
        ensure!(!root.exists(), "git.snapshot.cleanup_failed");
    }
    result
}

struct SourceScan {
    version: SecurityDigest,
    filtered: u32,
}
struct ScanState {
    records: BTreeMap<String, Vec<u8>>,
    bytes: u64,
    entries: u64,
    filtered: u32,
    work_file_modes: BTreeMap<String, bool>,
}
impl ScanState {
    fn visit(&mut self, limits: ReadonlyGitSnapshotLimits) -> Result<()> {
        self.entries = self
            .entries
            .checked_add(1)
            .ok_or_else(|| anyhow!("git.snapshot.budget_exceeded"))?;
        ensure!(
            self.entries <= limits.max_entries,
            "git.snapshot.budget_exceeded"
        );
        Ok(())
    }
}
fn scan_source(
    workspace: &PinnedWorkspace,
    repository: &Path,
    limits: ReadonlyGitSnapshotLimits,
    destination: Option<&Path>,
) -> Result<SourceScan> {
    let mut state = ScanState {
        records: BTreeMap::new(),
        bytes: 0,
        entries: 0,
        filtered: 0,
        work_file_modes: BTreeMap::new(),
    };
    let git = repository.join(".git");
    let held = workspace.open_directory_relative(git.strip_prefix(workspace.root())?)?;
    let mut top = BTreeSet::new();
    for entry in read_directory(&held.last().unwrap().0, &git)? {
        state.visit(limits)?;
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow!("git.repository.unsupported"))?;
        ensure!(
            !matches!(
                name.to_ascii_lowercase().as_str(),
                "commondir" | "gitdir" | "worktrees" | "shallow.lock" | "index.lock" | "head.lock"
            ),
            "git.repository.unsupported"
        );
        top.insert(name);
    }
    ensure!(
        top.contains("HEAD")
            && top.contains("config")
            && top.contains("objects")
            && top.contains("refs"),
        "git.repository.incomplete"
    );
    if let Some(destination) = destination {
        snapshot::create_private_directory(&destination.join(".git"))?;
    }
    let config = read_file(
        workspace,
        repository,
        Path::new(".git/config"),
        limits,
        MAX_CONFIG_BYTES,
        &mut state,
        None,
    )?;
    let safe = safe_config_bytes(&parse_safe_repository_config(&config)?);
    #[cfg(windows)]
    ensure!(
        !parse_safe_repository_config(&config)?
            .iter()
            .any(|entry| entry.key == "core.filemode"
                && matches!(entry.value.as_str(), "true" | "yes" | "on" | "1")),
        "git.repository.unsupported"
    );
    if let Some(destination) = destination {
        write_new(&destination.join(".git/config"), &safe)?;
    }
    let head = read_file(
        workspace,
        repository,
        Path::new(".git/HEAD"),
        limits,
        4096,
        &mut state,
        destination,
    )?;
    let head = std::str::from_utf8(&head)
        .map_err(|_| anyhow!("git.repository.invalid_head"))?
        .trim();
    if let Some(name) = head.strip_prefix("ref: ") {
        zen_agent_domain::validate_readonly_git_ref(name)?;
        ensure!(
            name.starts_with("refs/heads/"),
            "git.repository.unsupported"
        );
    } else {
        ensure!(
            head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()),
            "git.repository.invalid_head"
        );
    }
    if top.contains("index") {
        let index = read_file(
            workspace,
            repository,
            Path::new(".git/index"),
            limits,
            MAX_INDEX_BYTES,
            &mut state,
            destination,
        )?;
        validate_index(&index, limits)?;
    }
    for file in ["packed-refs", "shallow"] {
        if top.contains(file) {
            read_file(
                workspace,
                repository,
                &Path::new(".git").join(file),
                limits,
                MAX_INDEX_BYTES,
                &mut state,
                destination,
            )?;
        }
    }
    if top.contains("info") {
        let info = repository.join(".git/info");
        let held = workspace.open_directory_relative(info.strip_prefix(workspace.root())?)?;
        let directory = &held.last().unwrap().0;
        state.records.insert(
            "d:.git/info".into(),
            format!("{:?}", file_identity(directory)?).into_bytes(),
        );
        for entry in read_directory(directory, &info)? {
            state.visit(limits)?;
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow!("git.repository.unsupported"))?;
            // These are repository-local data, never inherited excludes or
            // attributes. Nonempty attributes require unsupported semantics.
            if name.eq_ignore_ascii_case("attributes") {
                let bytes = read_file(
                    workspace,
                    repository,
                    &Path::new(".git/info").join(&name),
                    limits,
                    MAX_CONFIG_BYTES,
                    &mut state,
                    None,
                )?;
                ensure!(bytes.is_empty(), "git.repository.unsupported");
            } else if name == "exclude" {
                if let Some(destination) = destination {
                    snapshot::create_private_directory(&destination.join(".git/info"))?;
                }
                read_file(
                    workspace,
                    repository,
                    Path::new(".git/info/exclude"),
                    limits,
                    MAX_CONFIG_BYTES,
                    &mut state,
                    destination,
                )?;
            }
        }
        ensure!(
            file_identity(directory)? == file_identity(&open_directory(&info)?)?,
            "git.snapshot.resource_changed"
        );
    }
    for directory in [".git/refs", ".git/objects"] {
        scan_tree(
            workspace,
            repository,
            Path::new(directory),
            limits,
            &mut state,
            destination,
            true,
        )?;
    }
    scan_tree(
        workspace,
        repository,
        Path::new(""),
        limits,
        &mut state,
        destination,
        false,
    )?;
    if let Some(destination) = destination {
        let modes = serde_json::to_vec(
            &serde_json::json!({"schema_revision":"v0.22.0-git-filemodes-v1", "files":state.work_file_modes}),
        )?;
        ensure!(modes.len() <= 1024 * 1024, "git.snapshot.budget_exceeded");
        write_new(&destination.join(".git/zen-agent-filemodes.json"), &modes)?;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent-git-source-version-v1\0");
    for (name, value) in state.records {
        hasher.update(name.as_bytes());
        hasher.update(b"\0");
        hasher.update(value);
        hasher.update(b"\0");
    }
    Ok(SourceScan {
        version: digest_sha(hasher),
        filtered: state.filtered,
    })
}
fn scan_tree(
    workspace: &PinnedWorkspace,
    repository: &Path,
    start: &Path,
    limits: ReadonlyGitSnapshotLimits,
    state: &mut ScanState,
    destination: Option<&Path>,
    git_metadata: bool,
) -> Result<()> {
    let mut pending = vec![start.to_path_buf()];
    let mut collisions = BTreeSet::new();
    while let Some(relative) = pending.pop() {
        ensure!(
            relative.components().count() <= 128,
            "git.snapshot.budget_exceeded"
        );
        let path = repository.join(&relative);
        let held = workspace.open_directory_relative(path.strip_prefix(workspace.root())?)?;
        let directory = &held.last().unwrap().0;
        let key = relative.to_string_lossy().replace('\\', "/");
        state.records.insert(
            format!("d:{key}"),
            format!("{:?}", file_identity(directory)?).into_bytes(),
        );
        if let Some(destination) = destination {
            if !relative.as_os_str().is_empty() {
                snapshot::create_private_directory(&destination.join(&relative))?;
            }
        }
        let mut children = Vec::new();
        for entry in read_directory(directory, &path)? {
            state.visit(limits)?;
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow!("git.repository.unsupported"))?;
            children.push(name);
        }
        children.sort();
        for name in children {
            if !git_metadata && relative.as_os_str().is_empty() && name.eq_ignore_ascii_case(".git")
            {
                continue;
            }
            let child = relative.join(&name);
            let text = child.to_string_lossy().replace('\\', "/");
            ensure!(
                collisions.insert(text.to_lowercase()),
                "git.repository.path_collision"
            );
            if git_metadata {
                let folded = text.to_ascii_lowercase();
                ensure!(
                    !matches!(
                        folded.as_str(),
                        ".git/objects/info/alternates" | ".git/objects/info/http-alternates"
                    ) && !folded.ends_with(".promisor")
                        && !folded.ends_with(".lock")
                        && !folded.starts_with(".git/refs/replace"),
                    "git.repository.unsupported"
                );
            } else if is_sensitive_workspace_path(&text) {
                state.filtered = state
                    .filtered
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("git.snapshot.budget_exceeded"))?;
                state.records.insert(format!("filtered:{text}"), Vec::new());
                continue;
            } else {
                validate_readonly_git_path(&text)?;
            }
            let child_path = repository.join(&child);
            let metadata = std::fs::symlink_metadata(&child_path)?;
            ensure!(
                !is_link_or_reparse(&metadata),
                "git.repository.link_unsupported"
            );
            if metadata.is_dir() {
                pending.push(child);
            } else {
                ensure!(metadata.is_file(), "git.repository.non_regular");
                read_file(
                    workspace,
                    repository,
                    &child,
                    limits,
                    limits.max_bytes,
                    state,
                    destination,
                )?;
            }
        }
        ensure!(
            file_identity(directory)? == file_identity(&open_directory(&path)?)?,
            "git.snapshot.resource_changed"
        );
    }
    Ok(())
}
fn read_file(
    workspace: &PinnedWorkspace,
    repository: &Path,
    relative: &Path,
    limits: ReadonlyGitSnapshotLimits,
    file_limit: u64,
    state: &mut ScanState,
    destination: Option<&Path>,
) -> Result<Vec<u8>> {
    let mut opened = workspace.open_regular(repository, relative)?;
    let size = opened.observation().size;
    let remaining = limits
        .max_bytes
        .checked_sub(state.bytes)
        .ok_or_else(|| anyhow!("git.snapshot.budget_exceeded"))?;
    ensure!(
        size <= remaining && size <= file_limit,
        "git.snapshot.budget_exceeded"
    );
    let mut data = Vec::new();
    opened.file_mut().take(size + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 == size, "git.snapshot.resource_changed");
    opened.verify_unchanged()?;
    state.bytes = state
        .bytes
        .checked_add(size)
        .ok_or_else(|| anyhow!("git.snapshot.budget_exceeded"))?;
    let key = relative.to_string_lossy().replace('\\', "/");
    let mut record = opened.observation().version_token().into_bytes();
    if !relative.starts_with(".git") {
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            opened.file_mut().metadata()?.permissions().mode() & 0o111 != 0
        };
        #[cfg(windows)]
        let executable = false;
        record.push(u8::from(executable));
        state.work_file_modes.insert(key.clone(), executable);
    }
    record.extend_from_slice(&Sha256::digest(&data));
    state.records.insert(format!("f:{key}"), record);
    if let Some(destination) = destination {
        write_new(&destination.join(relative), &data)?;
    }
    Ok(data)
}
fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = snapshot::create_private_file(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}
fn digest_sha(hasher: Sha256) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).expect("sha256")
}

/// Version 2 and inert TREE caches only. Unknown optional extensions are rejected
/// before invoking the general parser, which would otherwise ignore them.
fn validate_index(data: &[u8], limits: ReadonlyGitSnapshotLimits) -> Result<()> {
    ensure!(
        data.len() >= 32 && &data[..4] == b"DIRC",
        "git.index.invalid"
    );
    ensure!(
        u32::from_be_bytes(data[4..8].try_into()?) == 2,
        "git.index.unsupported"
    );
    let count = u32::from_be_bytes(data[8..12].try_into()?);
    ensure!(
        u64::from(count) <= limits.max_entries,
        "git.snapshot.budget_exceeded"
    );
    let end = data.len() - 20;
    let mut hasher = gix_hash::hasher(gix_hash::Kind::Sha1);
    hasher.update(&data[..end]);
    let checksum = hasher
        .try_finalize()
        .map_err(|_| anyhow!("git.index.invalid"))?;
    ensure!(checksum.as_bytes() == &data[end..], "git.index.invalid");
    let mut offset = 12usize;
    for _ in 0..count {
        let start = offset;
        ensure!(
            offset.checked_add(62).is_some_and(|next| next < end),
            "git.index.invalid"
        );
        let flags = u16::from_be_bytes(data[offset + 60..offset + 62].try_into()?);
        ensure!(flags & 0xf000 == 0, "git.index.unsupported");
        offset += 62;
        let length = data[offset..end]
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| anyhow!("git.index.invalid"))?;
        ensure!(length <= 4096, "git.index.unsupported");
        offset += length + 1;
        offset = start + (offset - start).div_ceil(8) * 8;
        ensure!(offset <= end, "git.index.invalid");
    }
    while offset < end {
        ensure!(
            offset + 8 <= end && &data[offset..offset + 4] == b"TREE",
            "git.index.unsupported"
        );
        let size = u32::from_be_bytes(data[offset + 4..offset + 8].try_into()?) as usize;
        offset = offset
            .checked_add(8)
            .and_then(|v| v.checked_add(size))
            .ok_or_else(|| anyhow!("git.index.invalid"))?;
        ensure!(offset <= end, "git.index.invalid");
    }
    let (index, _) = gix_index::State::from_bytes(
        data,
        filetime::FileTime::from_unix_time(0, 0),
        gix_hash::Kind::Sha1,
        gix_index::decode::Options {
            thread_limit: Some(1),
            alloc_limit_bytes: Some(MAX_INDEX_BYTES as usize),
            ..Default::default()
        },
    )
    .map_err(|_| anyhow!("git.index.invalid"))?;
    index
        .verify_entries()
        .map_err(|_| anyhow!("git.index.invalid"))?;
    for entry in index.entries() {
        ensure!(
            matches!(
                entry.mode,
                gix_index::entry::Mode::FILE | gix_index::entry::Mode::FILE_EXECUTABLE
            ),
            "git.repository.link_unsupported"
        );
        let path = std::str::from_utf8(entry.path(&index))
            .map_err(|_| anyhow!("git.index.unsupported"))?;
        ensure!(
            !path.is_empty()
                && !path.starts_with('/')
                && !path.contains('\\')
                && path.split('/').all(|s| !s.is_empty()
                    && s != "."
                    && s != ".."
                    && !s.eq_ignore_ascii_case(".git")),
            "git.index.unsupported"
        );
        if !is_sensitive_workspace_path(path) {
            validate_readonly_git_path(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn private_root(root: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Foundation::LocalFree;
            use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
            use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};
            let owner = snapshot::inspect_docker_service_root_policy(root)
                .unwrap()
                .service_identity;
            let sddl = format!("D:P(A;OICI;FA;;;{owner})")
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<_>>();
            let mut descriptor = std::ptr::null_mut();
            assert_ne!(
                unsafe {
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        sddl.as_ptr(),
                        1,
                        &mut descriptor,
                        std::ptr::null_mut(),
                    )
                },
                0
            );
            let path = root
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>();
            assert_ne!(
                unsafe { SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
                0
            );
            unsafe { LocalFree(descriptor.cast()) };
        }
    }
    fn unborn_repository() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for path in [".git/refs/heads", ".git/objects"] {
            std::fs::create_dir_all(root.path().join(path)).unwrap();
        }
        std::fs::write(root.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            root.path().join(".git/config"),
            "[core]\nrepositoryformatversion=0\nbare=false\n",
        )
        .unwrap();
        std::fs::write(root.path().join("notes.txt"), "before\n").unwrap();
        root
    }
    #[test]
    fn readonly_git_snapshot_config_has_no_include_or_helper_path() {
        assert!(parse_safe_repository_config(b"[core]\nrepositoryformatversion=0\n[include]\npath=../secret\n[filter \"evil\"]\nclean=touch marker\n").is_err());
    }
    #[test]
    fn readonly_git_snapshot_rejects_changes_between_copy_and_publication() {
        let source = unborn_repository();
        let staging = tempfile::tempdir().unwrap();
        private_root(staging.path());
        let result = prepare_snapshot(
            source.path(),
            source.path(),
            staging.path(),
            ReadonlyGitSnapshotLimits::default(),
            || {
                std::fs::write(
                    source.path().join("notes.txt"),
                    "changed during preparation\n",
                )
                .unwrap();
            },
        );
        let error = match result {
            Ok(_) => panic!("changed source accepted"),
            Err(error) => error,
        };
        assert_eq!(error.to_string(), "git.snapshot.resource_changed");
        assert_eq!(std::fs::read_dir(staging.path()).unwrap().count(), 0);
    }
    #[test]
    fn readonly_git_snapshot_rejects_unknown_optional_index_extensions() {
        let mut bytes = b"DIRC\0\0\0\x02\0\0\0\0XXXX\0\0\0\0".to_vec();
        let mut hash = gix_hash::hasher(gix_hash::Kind::Sha1);
        hash.update(&bytes);
        bytes.extend_from_slice(hash.try_finalize().unwrap().as_bytes());
        assert_eq!(
            validate_index(&bytes, ReadonlyGitSnapshotLimits::default())
                .unwrap_err()
                .to_string(),
            "git.index.unsupported"
        );
    }
    #[test]
    fn readonly_git_snapshot_private_view_hash_enforces_read_budget() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("large"), vec![b'a'; 1024]).unwrap();
        assert!(snapshot::digest_tree_bounded(root.path(), 10, 1023).is_err());
        assert_eq!(
            snapshot::digest_tree_bounded(root.path(), 10, 1024)
                .unwrap()
                .1,
            1024
        );
    }
}
