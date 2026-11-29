use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, ExtensionAccessMode,
    GatewayDescriptor, LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, ManagedRuntimeKind, PluginDescriptor,
    RemoteCatalogEntryKind, RemoteRegistrySourceConfig, RemoteRegistryTransport,
    RuntimeResolutionState, SkillAuthoringDiagnosticIssue, SkillAuthoringDiagnosticReasonCode,
    SkillAuthoringDiagnosticSeverity, SkillAuthoringDiagnostics, SkillContextBlock,
    SkillDescriptor, SkillLinkedFileDescriptor, SkillLinkedFileKind, SkillLinkedFileScanState,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFileViewDescriptor,
    SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind, ToolPermissionLevel,
    ToolSource,
};
use zen_agent_ports::{
    ExtensionCatalogPort, RuntimeResolveRequest, RuntimeResolverPort,
    SkillPackageCatalogSourceRevision, SkillPackageExportDescriptor, SkillPackageExportRequest,
};

use super::skill_catalog_io::{
    inspect_skill_file, read_budgeted_skill_file, SkillBudgetExceeded, SkillIoError,
    SkillScanBudget,
};
use crate::StaticExtensionCatalog;

const MAX_SKILL_FILE_BYTES: u64 = 65_536;

fn fingerprint_skill_root(root: &Path, budget: &mut SkillScanBudget) -> Result<String> {
    let mut hasher = Sha256::new();
    if !root.exists() {
        hasher.update(b"missing");
        return Ok(format!("sha256:{:x}", hasher.finalize()));
    }
    let mut entries = Vec::new();
    collect_skill_root_entries(root, root, None, budget, &mut entries)?;
    entries.sort();
    for (relative, entry_kind, len, modified_nanos, content_digest) in entries {
        hasher.update(relative.as_bytes());
        hasher.update([entry_kind]);
        hasher.update(len.to_le_bytes());
        hasher.update(modified_nanos.to_le_bytes());
        hasher.update(content_digest.as_bytes());
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn collect_skill_root_entries(
    root: &Path,
    current: &Path,
    package_root: Option<&Path>,
    budget: &mut SkillScanBudget,
    entries: &mut Vec<(String, u8, u64, u128, String)>,
) -> Result<()> {
    let mut children = Vec::new();
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        if current == root
            && entry
                .file_name()
                .to_string_lossy()
                .starts_with(".zen-agent-authoring-")
        {
            continue;
        }
        let path = entry.path();
        let depth = path.strip_prefix(root)?.components().count();
        budget.visit_entry(depth)?;
        if let Some(package) = package_root {
            let package_depth = path.strip_prefix(package)?.components().count();
            // Request entries were already charged above.
            if let Err(error) = budget.check_package_entry(package, package_depth) {
                entries.push((
                    FilesystemSkillCatalog::relative_path(root, current)?,
                    3,
                    0,
                    0,
                    error.to_string(),
                ));
                return Ok(());
            }
        }
        children.push(entry);
    }
    children.sort_by_key(|entry| entry.file_name());
    for entry in children {
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)?;
        let relative = FilesystemSkillCatalog::relative_path(root, &path)?;
        let modified_nanos = metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        if metadata.file_type().is_symlink() {
            entries.push((
                relative,
                3,
                metadata.len(),
                modified_nanos,
                "sha256:unavailable".to_owned(),
            ));
        } else if metadata.is_dir() {
            entries.push((relative, 0, 0, modified_nanos, String::new()));
            if current == root {
                budget.start_package(&path)?;
            }
            collect_skill_root_entries(
                root,
                &path,
                if current == root {
                    Some(&path)
                } else {
                    package_root
                },
                budget,
                entries,
            )?;
        } else if metadata.is_file() {
            let package = package_root.unwrap_or(&path);
            if current == root && path.extension().and_then(|e| e.to_str()) == Some("json") {
                budget.start_package(&path)?;
            }
            let digest =
                match read_budgeted_skill_file(&path, package, MAX_SKILL_FILE_BYTES, budget) {
                    Ok(bytes) => format!("sha256:{:x}", Sha256::digest(bytes)),
                    Err(SkillIoError::Budget(error)) if error.request => return Err(error.into()),
                    Err(SkillIoError::Budget(error)) => error.to_string(),
                    Err(_) => "sha256:unavailable".to_owned(),
                };
            entries.push((relative, 1, metadata.len(), modified_nanos, digest));
        }
    }
    Ok(())
}

fn metadata_fingerprint_skill_root(root: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    match std::fs::symlink_metadata(root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            hasher.update(b"missing");
            return Ok(format!("sha256:{:x}", hasher.finalize()));
        }
        Err(error) => return Err(error.into()),
        Ok(meta) if !meta.is_dir() => {
            hasher.update(b"not_dir");
            return Ok(format!("sha256:{:x}", hasher.finalize()));
        }
        Ok(_) => {}
    }
    let mut entries = Vec::<(String, u8, u64, u128, u64)>::new();
    let mut budget = SkillScanBudget::default();
    collect_metadata_entries(root, root, &mut budget, &mut entries)?;
    entries.sort();
    for (relative, kind, len, modified_nanos, ino) in entries {
        hasher.update(relative.as_bytes());
        hasher.update([kind]);
        hasher.update(len.to_le_bytes());
        hasher.update(modified_nanos.to_le_bytes());
        hasher.update(ino.to_le_bytes());
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn collect_metadata_entries(
    root: &Path,
    current: &Path,
    budget: &mut SkillScanBudget,
    entries: &mut Vec<(String, u8, u64, u128, u64)>,
) -> Result<()> {
    let mut children = Vec::new();
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        if current == root
            && entry
                .file_name()
                .to_string_lossy()
                .starts_with(".zen-agent-authoring-")
        {
            continue;
        }
        let path = entry.path();
        let depth = path.strip_prefix(root)?.components().count();
        budget.visit_entry(depth)?;
        children.push(entry);
    }
    children.sort_by_key(|entry| entry.file_name());
    for entry in children {
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)?;
        let relative = FilesystemSkillCatalog::relative_path(root, &path)?;
        let modified_nanos = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        #[cfg(unix)]
        let ino = std::os::unix::fs::MetadataExt::ino(&metadata);
        #[cfg(not(unix))]
        let ino = 0u64;
        if metadata.file_type().is_symlink() {
            entries.push((relative, 3, metadata.len(), modified_nanos, ino));
        } else if metadata.is_dir() {
            entries.push((relative, 0, 0, modified_nanos, ino));
            collect_metadata_entries(root, &path, budget, entries)?;
        } else {
            entries.push((relative, 1, metadata.len(), modified_nanos, ino));
        }
    }
    Ok(())
}

#[derive(Clone)]
struct CachedEvaluationSnapshot {
    metadata_key: (String, String),
    snapshot: zen_agent_ports::SkillPackageEvaluationSnapshot,
}

#[derive(Clone)]
pub struct FilesystemSkillCatalog {
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    static_catalog: StaticExtensionCatalog,
    runtime_resolver: Option<Arc<dyn RuntimeResolverPort>>,
    runtime_config: Option<zen_agent_domain::ManagedRuntimeConfig>,
    snapshot_cache: Arc<std::sync::RwLock<Option<CachedEvaluationSnapshot>>>,
}

impl std::fmt::Debug for FilesystemSkillCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FilesystemSkillCatalog")
            .field("profile_skills_dir", &self.profile_skills_dir)
            .field("workspace_skills_dir", &self.workspace_skills_dir)
            .field("static_catalog", &self.static_catalog)
            .field("runtime_resolver", &self.runtime_resolver.is_some())
            .field("runtime_config", &self.runtime_config)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct SkillPackageFrontmatter {
    name: Option<String>,
    description: Option<String>,
    version: Option<String>,
    category: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    requires_toolsets: Vec<String>,
    #[serde(default)]
    fallback_for_toolsets: Vec<String>,
    #[serde(default)]
    requires_tools: Vec<String>,
    #[serde(default)]
    fallback_for_tools: Vec<String>,
    #[serde(default)]
    required_environment_variables: Vec<String>,
    #[serde(default, rename = "required_config")]
    required_config_keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SkillExecutableDeclarationFile {
    #[serde(default)]
    tools: Vec<SkillExecutableToolDeclaration>,
}

#[derive(Debug, Deserialize)]
struct SkillExecutableToolDeclaration {
    stable_id: Option<String>,
    display_name: Option<String>,
    normalized_tool_name: Option<String>,
    command: Option<String>,
    runtime_kind: Option<String>,
    script_entrypoint: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    working_dir_ref: Option<String>,
    input_schema_version: Option<String>,
    output_contract_version: Option<String>,
    permission_level: Option<String>,
    toolset: Option<String>,
    #[serde(default)]
    required_sandbox_capabilities: Vec<String>,
    #[serde(default)]
    requires_approval_hint: bool,
    max_result_bytes: Option<usize>,
    timeout_ms: Option<u64>,
    default_compaction_rule: Option<String>,
    #[serde(default = "default_concurrency_safe")]
    concurrency_safe: bool,
    #[serde(default)]
    required_env_names: Vec<String>,
    #[serde(default)]
    required_config_keys: Vec<String>,
    trust_policy_ref: Option<String>,
    redaction_marker: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RemoteRegistrySourceFile {
    registry_id: String,
    display_name: String,
    #[serde(default = "default_true")]
    enabled: bool,
    transport: String,
    index_url: String,
    trust_policy_ref: Option<String>,
    credential_ref: Option<String>,
    #[serde(default)]
    allowed_publishers: Vec<String>,
    #[serde(default)]
    allowed_entry_kinds: Vec<String>,
    #[serde(default)]
    allowed_licenses: Vec<String>,
    #[serde(default = "default_digest_algorithm")]
    required_digest_algorithm: String,
    #[serde(default = "default_max_index_bytes")]
    max_index_bytes: u64,
    #[serde(default = "default_max_entries")]
    #[allow(dead_code)]
    max_entries: u64,
    #[serde(default = "default_request_timeout_secs")]
    request_timeout_secs: u64,
    #[serde(default = "default_cache_ttl_secs")]
    cache_ttl_secs: u64,
    #[serde(default = "default_true")]
    require_https: bool,
    #[serde(default = "default_true")]
    #[allow(dead_code)]
    review_required: bool,
    #[serde(default)]
    network_egress_allowed: Option<bool>,
    #[serde(default)]
    allow_localhost: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RuntimeCacheManifestFile {
    executable_relative_path: String,
}

fn default_concurrency_safe() -> bool {
    true
}

fn default_true() -> bool {
    true
}

fn default_digest_algorithm() -> String {
    "sha256".to_owned()
}

fn default_max_index_bytes() -> u64 {
    512 * 1024
}

fn default_max_entries() -> u64 {
    100
}

fn default_request_timeout_secs() -> u64 {
    10
}

fn default_cache_ttl_secs() -> u64 {
    3600
}

impl FilesystemSkillCatalog {
    fn bounded_directory_entries(
        path: &Path,
        package: Option<&Path>,
        budget: &mut SkillScanBudget,
    ) -> Result<Vec<std::fs::DirEntry>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            if let Some(package) = package {
                budget.visit_package_entry(
                    package,
                    entry.path().strip_prefix(package)?.components().count(),
                )?;
            } else {
                budget.visit_entry(1)?;
            }
            entries.push(entry);
        }
        entries.sort_by_key(|entry| entry.file_name());
        Ok(entries)
    }
    pub fn new(profile_skills_dir: PathBuf, workspace_skills_dir: PathBuf) -> Self {
        Self {
            profile_skills_dir,
            workspace_skills_dir,
            static_catalog: StaticExtensionCatalog::for_p5_m1(),
            runtime_resolver: None,
            runtime_config: None,
            snapshot_cache: Arc::new(std::sync::RwLock::new(None)),
        }
    }

    pub fn with_static_catalog(mut self, static_catalog: StaticExtensionCatalog) -> Self {
        self.static_catalog = static_catalog;
        if let Ok(mut guard) = self.snapshot_cache.write() {
            *guard = None;
        }
        self
    }

    pub fn with_runtime_resolver(
        mut self,
        resolver: Arc<dyn RuntimeResolverPort>,
        config: zen_agent_domain::ManagedRuntimeConfig,
    ) -> Self {
        self.runtime_resolver = Some(resolver);
        self.runtime_config = Some(config);
        self
    }

    fn relative_package_path(root_label: &str, entry_name: &str) -> String {
        match root_label {
            "workspace" => format!("skills/{entry_name}"),
            "profile" => format!(".zen-agent/skills/{entry_name}"),
            _ => entry_name.to_owned(),
        }
    }

    fn remote_registry_sources_dir(&self) -> Option<PathBuf> {
        self.profile_skills_dir
            .parent()
            .map(|profile_dir| profile_dir.join("remote-registries"))
    }

    fn filesystem_remote_registry_sources(&self) -> Result<Vec<RemoteRegistrySourceConfig>> {
        let Some(dir) = self.remote_registry_sources_dir() else {
            return Ok(Vec::new());
        };
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut sources = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let raw = std::fs::read_to_string(&path)?;
            let source: RemoteRegistrySourceFile = serde_json::from_str(&raw)?;
            let allowed_entry_kinds = source
                .allowed_entry_kinds
                .iter()
                .map(|kind| RemoteCatalogEntryKind::parse(kind))
                .collect::<Result<Vec<_>>>()?;
            let transport = RemoteRegistryTransport::parse(&source.transport)?;
            let network_egress_allowed = source
                .network_egress_allowed
                .unwrap_or(matches!(transport, RemoteRegistryTransport::Http));
            let allow_localhost = source.allow_localhost.unwrap_or(!source.require_https);
            sources.push(RemoteRegistrySourceConfig::from_spec(
                zen_agent_domain::RemoteRegistrySourceSpec {
                    registry_id: source.registry_id,
                    display_name: source.display_name,
                    enabled: source.enabled,
                    transport,
                    index_url: source.index_url,
                    trust_policy_ref: source.trust_policy_ref,
                    credential_ref: source.credential_ref,
                    allowed_publishers: source.allowed_publishers,
                    allowed_entry_kinds,
                    allowed_license_ids: source.allowed_licenses,
                    required_digest_algorithm: source.required_digest_algorithm,
                    max_index_bytes: source.max_index_bytes,
                    request_timeout_secs: source.request_timeout_secs,
                    cache_ttl_secs: source.cache_ttl_secs,
                    network_egress_allowed,
                    allow_localhost,
                },
            )?);
        }
        Ok(sources)
    }

    fn invalid_package(
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        relative_package_path: String,
        format: SkillPackageFormat,
        reasons: Vec<String>,
    ) -> SkillPackageDescriptor {
        let mut invalid_name = format!("invalid:{relative_package_path}");
        if invalid_name.len() > zen_agent_domain::MAX_SESSION_SKILL_NAME_BYTES {
            invalid_name = format!("invalid:{:x}", Sha256::digest(invalid_name.as_bytes()));
        }
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: invalid_name,
                description: "Invalid skill package metadata.".to_owned(),
                version: "0.0.0".to_owned(),
                category: "invalid".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: source_kind,
                root_label: root_label.to_owned(),
                relative_package_path: Some(relative_package_path),
            },
            format,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: vec![],
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Block,
                reasons,
            },
            is_attachable: false,
            may_be_runtime_owner: false,
        }
    }

    fn split_frontmatter(raw: &str) -> Result<(String, String)> {
        let normalized = raw.replace("\r\n", "\n");
        let mut lines = normalized.lines();
        if lines.next() != Some("---") {
            return Err(anyhow!("missing frontmatter opening delimiter"));
        }

        let mut frontmatter = Vec::new();
        let mut body = Vec::new();
        let mut found_close = false;
        for line in lines.by_ref() {
            if line == "---" {
                found_close = true;
                break;
            }
            frontmatter.push(line);
        }

        if !found_close {
            return Err(anyhow!("missing frontmatter closing delimiter"));
        }

        for line in lines {
            body.push(line);
        }

        Ok((frontmatter.join("\n"), body.join("\n")))
    }

    fn missing_required_fields(frontmatter: &SkillPackageFrontmatter) -> Vec<String> {
        let mut missing = Vec::new();
        for (field, value) in [
            ("name", frontmatter.name.as_deref()),
            ("description", frontmatter.description.as_deref()),
            ("version", frontmatter.version.as_deref()),
            ("category", frontmatter.category.as_deref()),
        ] {
            if value.map(str::trim).unwrap_or_default().is_empty() {
                missing.push(format!("missing required field: {field}"));
            }
        }
        missing
    }

    fn skill_authoring_issue(
        severity: SkillAuthoringDiagnosticSeverity,
        reason_code: SkillAuthoringDiagnosticReasonCode,
        source: Option<String>,
        message: impl Into<String>,
        next_action: impl Into<String>,
    ) -> SkillAuthoringDiagnosticIssue {
        SkillAuthoringDiagnosticIssue {
            severity,
            reason_code,
            source,
            message: message.into(),
            next_action: next_action.into(),
        }
    }

    fn is_valid_skill_stable_name(name: &str) -> bool {
        if name.len() > zen_agent_domain::MAX_SESSION_SKILL_NAME_BYTES {
            return false;
        }
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return false;
        }
        if name.contains("..") {
            return false;
        }
        name.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '_' | '.')
        })
    }

    fn contains_secret_like_value(value: &str) -> bool {
        let lowered = value.to_ascii_lowercase();
        lowered.contains("sk-")
            || lowered.contains("token=")
            || lowered.contains("secret=")
            || lowered.contains("password=")
            || lowered.contains("apikey=")
            || lowered.contains("api_key=")
            || lowered.contains("bearer ")
            || lowered.contains("-----begin")
    }

    fn add_manifest_value_issues(
        declaration: &SkillExecutableDeclarationFile,
        issues: &mut Vec<SkillAuthoringDiagnosticIssue>,
    ) {
        for tool in &declaration.tools {
            for value in tool
                .required_env_names
                .iter()
                .chain(tool.required_config_keys.iter())
            {
                if Self::contains_secret_like_value(value) {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::ExecutableSecretValuePresent,
                        Some("EXECUTABLES.json".to_owned()),
                        "Manifest includes a secret-like value where only a key name is allowed.",
                        "Store only the environment or config key name in the manifest; keep values outside the package.",
                    ));
                } else if value.contains('=') || value.contains(':') {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::ExecutableEnvValuePresent,
                        Some("EXECUTABLES.json".to_owned()),
                        "Manifest includes a value where only an environment or config key name is allowed.",
                        "Store only the environment or config key name in the manifest; keep values outside the package.",
                    ));
                }
            }
        }
    }

    fn add_manifest_authoring_issues(
        package_dir: &Path,
        issues: &mut Vec<SkillAuthoringDiagnosticIssue>,
        read_body: bool,
        budget: &mut SkillScanBudget,
    ) -> Result<()> {
        let manifest_path = package_dir.join("EXECUTABLES.json");
        let bytes = match inspect_skill_file(&manifest_path, MAX_SKILL_FILE_BYTES).and_then(|_| {
            if read_body {
                read_budgeted_skill_file(&manifest_path, package_dir, MAX_SKILL_FILE_BYTES, budget)
            } else {
                Ok(Vec::new())
            }
        }) {
            Ok(bytes) => bytes,
            Err(SkillIoError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(())
            }
            Err(SkillIoError::Budget(error)) if error.request => return Err(error.into()),
            Err(error) => {
                let code = match error {
                    SkillIoError::TooLarge => SkillAuthoringDiagnosticReasonCode::FileTooLarge,
                    SkillIoError::NonRegular => SkillAuthoringDiagnosticReasonCode::NonRegularFile,
                    SkillIoError::Budget(_) => {
                        SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded
                    }
                    _ => SkillAuthoringDiagnosticReasonCode::ExecutableManifestInvalid,
                };
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    code,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable manifest cannot be safely read.",
                    "Use a regular UTF-8 JSON file no larger than 65,536 bytes.",
                ));
                return Ok(());
            }
        };
        if !read_body {
            return Ok(());
        }
        let declaration: SkillExecutableDeclarationFile = match serde_json::from_slice(&bytes) {
            Ok(declaration) => declaration,
            Err(_) => {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::ExecutableManifestInvalid,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable manifest shape is invalid.",
                    "Fix EXECUTABLES.json shape before enabling skill executable tools.",
                ));
                return Ok(());
            }
        };

        if declaration.tools.is_empty() {
            issues.push(Self::skill_authoring_issue(
                SkillAuthoringDiagnosticSeverity::Error,
                SkillAuthoringDiagnosticReasonCode::ExecutableManifestMissingToolMetadata,
                Some("EXECUTABLES.json".to_owned()),
                "Executable manifest does not declare any tools.",
                "Declare at least one executable tool.",
            ));
        }
        for tool in &declaration.tools {
            if let Some(command) = tool
                .command
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                if Self::validate_executable_command_path(package_dir, command).is_err() {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::ExecutableEntrypointInvalid,
                        Some("EXECUTABLES.json".to_owned()),
                        "Executable entrypoint is invalid or escapes the skill package.",
                        "Move the executable entrypoint inside the skill package and reference it with a relative path.",
                    ));
                }
            }

            if tool.required_sandbox_capabilities.is_empty() {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Warning,
                    SkillAuthoringDiagnosticReasonCode::ExecutableSandboxMissing,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable tool does not declare sandbox capabilities.",
                    "Declare the minimum sandbox capabilities required by the executable tool.",
                ));
            }
            if !tool.requires_approval_hint {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Warning,
                    SkillAuthoringDiagnosticReasonCode::ExecutableApprovalHintMissing,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable tool does not declare an approval hint.",
                    "Declare when the operator should be asked for approval.",
                ));
            }
            if tool.max_result_bytes.is_none() {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Warning,
                    SkillAuthoringDiagnosticReasonCode::ExecutableMaxResultBytesMissing,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable tool does not declare max_result_bytes.",
                    "Declare max_result_bytes to bound tool output.",
                ));
            }
            if tool
                .default_compaction_rule
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .is_empty()
            {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Warning,
                    SkillAuthoringDiagnosticReasonCode::ExecutableCompactionRuleMissing,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable tool does not declare a default compaction rule.",
                    "Declare the default result compaction rule.",
                ));
            }
            if tool
                .trust_policy_ref
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .is_empty()
            {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Warning,
                    SkillAuthoringDiagnosticReasonCode::ExecutableTrustPolicyMissing,
                    Some("EXECUTABLES.json".to_owned()),
                    "Executable tool does not declare a trust policy reference.",
                    "Declare the trust policy state or policy reference for this executable source.",
                ));
            }
        }
        Self::add_manifest_value_issues(&declaration, issues);
        Ok(())
    }

    fn permission_level_from_manifest(raw: &str) -> Option<ToolPermissionLevel> {
        match raw {
            "none" => Some(ToolPermissionLevel::None),
            "read" => Some(ToolPermissionLevel::Read),
            "write" => Some(ToolPermissionLevel::Write),
            "execute" => Some(ToolPermissionLevel::Execute),
            "dangerous" => Some(ToolPermissionLevel::Dangerous),
            _ => None,
        }
    }

    fn parse_runtime_kind(raw: &str) -> Result<ManagedRuntimeKind> {
        match raw {
            "node" => Ok(ManagedRuntimeKind::Node),
            "python" => Ok(ManagedRuntimeKind::Python),
            _ => Err(anyhow!("unsupported managed runtime kind: {raw}")),
        }
    }

    fn validate_executable_command_path(package_dir: &Path, command: &str) -> Result<String> {
        let relative = Self::validate_view_relative_path(command)?;
        let package_root = package_dir.canonicalize()?;
        let command_path = package_dir.join(&relative);
        let command_canonical = command_path.canonicalize()?;
        if !command_canonical.starts_with(&package_root) {
            return Err(anyhow!("skill executable command escapes package root"));
        }
        if !command_canonical.is_file() {
            return Err(anyhow!("skill executable command is not a file"));
        }
        Ok(Self::slash_path(&relative))
    }

    fn validate_script_entrypoint_path(
        package_dir: &Path,
        script_entrypoint: &str,
    ) -> Result<String> {
        Self::validate_executable_command_path(package_dir, script_entrypoint)
    }

    fn executable_source_for_package(
        &self,
        package: &SkillPackageDescriptor,
        budget: &mut SkillScanBudget,
    ) -> Result<Option<LocalExecutableSourceSnapshot>> {
        if package.format != SkillPackageFormat::DirectorySkillPackage || !package.is_attachable {
            return Ok(None);
        }
        let Some(package_dir) = self.package_dir_for_view(package)? else {
            return Ok(None);
        };
        let manifest_path = package_dir.join("EXECUTABLES.json");
        if !manifest_path.is_file() {
            return Ok(None);
        }

        let source_id = package.metadata.name.clone();
        let source_version = package.metadata.version.clone();
        let display_name = package.metadata.description.clone();
        let invalid_source = |reason_code: ExecutableSourceReasonCode,
                              next_action: &str|
         -> LocalExecutableSourceSnapshot {
            LocalExecutableSourceSnapshot {
                source_kind: ExecutableSourceKind::SkillPackageLocal,
                source_id: source_id.clone(),
                source_version: source_version.clone(),
                display_name: display_name.clone(),
                enabled: false,
                state: ExecutableSourceState::InvalidManifest,
                reason_code,
                trust_policy_ref: None,
                required_sandbox_capabilities: Vec::new(),
                requires_approval_count: 0,
                tool_count: 0,
                tools: Vec::new(),
                next_action: Some(next_action.to_owned()),
            }
        };

        let manifest_bytes = match read_budgeted_skill_file(
            &manifest_path,
            &package_dir,
            MAX_SKILL_FILE_BYTES,
            budget,
        ) {
            Err(SkillIoError::Budget(error)) => return Err(error.into()),
            result => result,
        };
        let declaration: SkillExecutableDeclarationFile = match manifest_bytes
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        {
            Some(declaration) => declaration,
            None => {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestInvalidShape,
                    "Fix EXECUTABLES.json shape before enabling skill executable tools.",
                )));
            }
        };
        if declaration.tools.is_empty() {
            return Ok(Some(invalid_source(
                ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                "Declare at least one executable tool.",
            )));
        }

        let mut tools = Vec::new();
        for tool in declaration.tools {
            let Some(stable_id) = tool.stable_id.filter(|value| !value.trim().is_empty()) else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Add stable_id to every executable tool declaration.",
                )));
            };
            let Some(display_name) = tool.display_name.filter(|value| !value.trim().is_empty())
            else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Add display_name to every executable tool declaration.",
                )));
            };
            let Some(normalized_tool_name) = tool
                .normalized_tool_name
                .filter(|value| !value.trim().is_empty())
            else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Add normalized_tool_name to every executable tool declaration.",
                )));
            };
            let runtime_kind = match tool.runtime_kind.as_deref().map(str::trim) {
                Some("") | None => None,
                Some(raw) => match Self::parse_runtime_kind(raw) {
                    Ok(kind) => Some(kind),
                    Err(_) => {
                        return Ok(Some(invalid_source(
                            ExecutableSourceReasonCode::ManifestInvalidShape,
                            "Use a supported runtime_kind: node or python.",
                        )));
                    }
                },
            };
            let (command, script_entrypoint) = if runtime_kind.is_some() {
                let Some(script_entrypoint) = tool
                    .script_entrypoint
                    .filter(|value| !value.trim().is_empty())
                else {
                    return Ok(Some(invalid_source(
                        ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                        "Add script_entrypoint to every runtime-declared executable tool.",
                    )));
                };
                let script_entrypoint =
                    match Self::validate_script_entrypoint_path(&package_dir, &script_entrypoint) {
                        Ok(script_entrypoint) => script_entrypoint,
                        Err(_) => {
                            return Ok(Some(invalid_source(
                                ExecutableSourceReasonCode::ManifestInvalidShape,
                                "Use a relative script_entrypoint path inside the skill package.",
                            )));
                        }
                    };
                (String::new(), Some(script_entrypoint))
            } else {
                let Some(command) = tool.command.filter(|value| !value.trim().is_empty()) else {
                    return Ok(Some(invalid_source(
                        ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                        "Add command to every executable tool declaration.",
                    )));
                };
                let command = match Self::validate_executable_command_path(&package_dir, &command) {
                    Ok(command) => command,
                    Err(_) => {
                        return Ok(Some(invalid_source(
                            ExecutableSourceReasonCode::ManifestInvalidShape,
                            "Use a relative command path inside the skill package.",
                        )));
                    }
                };
                (command, None)
            };
            if tool.args.iter().any(|arg| {
                arg.contains("$(") || arg.contains("${") || arg.contains('%') || arg.contains('`')
            }) {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestInvalidShape,
                    "Use structured literal args without shell interpolation.",
                )));
            }
            if tool
                .required_env_names
                .iter()
                .chain(tool.required_config_keys.iter())
                .any(|value| value.contains('=') || value.contains(':'))
            {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestInvalidShape,
                    "Executable declarations may list env/config names only, not values.",
                )));
            }

            let Some(permission_level) = tool
                .permission_level
                .as_deref()
                .and_then(Self::permission_level_from_manifest)
            else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Use a valid permission_level for every executable tool declaration.",
                )));
            };

            tools.push(LocalExecutableToolManifestSnapshot {
                source_kind: ExecutableSourceKind::SkillPackageLocal,
                source_id: source_id.clone(),
                source_version: source_version.clone(),
                tool_stable_id: stable_id,
                display_name,
                normalized_tool_name,
                source: ToolSource::SkillPackage,
                entrypoint: LocalExecutableEntrypointRef {
                    command,
                    args: tool.args,
                    working_dir_ref: tool.working_dir_ref,
                    runtime_kind,
                    script_entrypoint,
                    resolved_runtime_executable_path: None,
                },
                input_schema_version: tool
                    .input_schema_version
                    .unwrap_or_else(|| "local_executable.input.v1".to_owned()),
                output_contract_version: tool
                    .output_contract_version
                    .unwrap_or_else(|| "local_executable.output.v1".to_owned()),
                permission_level,
                toolset: tool
                    .toolset
                    .unwrap_or_else(|| "skill.local_executable".to_owned()),
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                requires_approval_hint: tool.requires_approval_hint,
                max_result_bytes: tool.max_result_bytes.or(Some(8192)),
                timeout_ms: tool.timeout_ms.unwrap_or(3_000),
                default_compaction_rule: tool
                    .default_compaction_rule
                    .unwrap_or_else(|| "local_executable_summary".to_owned()),
                concurrency_safe: tool.concurrency_safe,
                required_env_names: tool.required_env_names,
                required_config_keys: tool.required_config_keys,
                trust_policy_ref: tool.trust_policy_ref,
                state: ExecutableSourceState::CatalogVisible,
                reason_code: ExecutableSourceReasonCode::CatalogVisible,
                redaction_marker: tool
                    .redaction_marker
                    .unwrap_or_else(|| format!("[REDACTED:{}]", source_id)),
                runtime_resolution: None,
            });
        }

        let required_sandbox_capabilities = tools
            .iter()
            .flat_map(|tool| tool.required_sandbox_capabilities.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let requires_approval_count = tools
            .iter()
            .filter(|tool| tool.requires_approval_hint)
            .count();
        let trust_policy_ref = tools.iter().find_map(|tool| tool.trust_policy_ref.clone());
        Ok(Some(LocalExecutableSourceSnapshot {
            source_kind: ExecutableSourceKind::SkillPackageLocal,
            source_id,
            source_version,
            display_name,
            enabled: true,
            state: ExecutableSourceState::CatalogVisible,
            reason_code: ExecutableSourceReasonCode::CatalogVisible,
            trust_policy_ref,
            required_sandbox_capabilities,
            requires_approval_count,
            tool_count: tools.len(),
            tools,
            next_action: None,
        }))
    }

    async fn resolve_runtime_for_source(
        &self,
        mut source: LocalExecutableSourceSnapshot,
    ) -> Result<LocalExecutableSourceSnapshot> {
        let Some(resolver) = &self.runtime_resolver else {
            return Ok(source);
        };
        let Some(config) = &self.runtime_config else {
            return Ok(source);
        };

        let mut source_setup_needed = false;
        for tool in &mut source.tools {
            let Some(runtime_kind) = tool.entrypoint.runtime_kind else {
                continue;
            };
            let evidence = resolver
                .resolve_runtime(RuntimeResolveRequest {
                    kind: runtime_kind,
                    config: config.clone(),
                })
                .await?;
            let ready = evidence.state == RuntimeResolutionState::Ready;
            let runtime_executable_path = if ready {
                Self::runtime_executable_path(config, &evidence)?
            } else {
                None
            };
            tool.runtime_resolution = Some(evidence);
            tool.entrypoint.resolved_runtime_executable_path = runtime_executable_path;
            if !ready {
                tool.state = ExecutableSourceState::SetupNeeded;
                tool.reason_code = ExecutableSourceReasonCode::RuntimeSetupNeeded;
                source_setup_needed = true;
            }
        }

        if source_setup_needed {
            source.state = ExecutableSourceState::SetupNeeded;
            source.reason_code = ExecutableSourceReasonCode::RuntimeSetupNeeded;
            source.next_action = Some(
                "Resolve the declared managed runtime before enabling this executable source."
                    .to_owned(),
            );
        }

        Ok(source)
    }

    fn runtime_executable_path(
        config: &zen_agent_domain::ManagedRuntimeConfig,
        evidence: &zen_agent_domain::RuntimeResolutionEvidence,
    ) -> Result<Option<String>> {
        match evidence.source {
            zen_agent_domain::RuntimeResolutionSource::ManualPath => {
                Ok(match evidence.runtime_kind {
                    ManagedRuntimeKind::Node => config.node.manual_path.clone(),
                    ManagedRuntimeKind::Python => config.python.manual_path.clone(),
                })
            }
            zen_agent_domain::RuntimeResolutionSource::SystemPath => Ok(evidence
                .path_label
                .as_deref()
                .and_then(|label| label.strip_prefix("system:"))
                .map(str::to_owned)),
            zen_agent_domain::RuntimeResolutionSource::ManagedCache => {
                let Some(cache_dir) = config.cache_dir.as_deref() else {
                    return Ok(None);
                };
                let Some(cache_key) = evidence.cache_key.as_deref() else {
                    return Ok(None);
                };
                let manifest_path = Path::new(cache_dir).join(cache_key).join("manifest.json");
                if !manifest_path.is_file() {
                    return Ok(None);
                }
                let manifest: RuntimeCacheManifestFile =
                    serde_json::from_str(&std::fs::read_to_string(manifest_path)?)?;
                if manifest.executable_relative_path.trim().is_empty()
                    || manifest.executable_relative_path.contains('\\')
                    || manifest.executable_relative_path.contains(':')
                {
                    return Ok(None);
                }
                let relative_path = Path::new(&manifest.executable_relative_path);
                if relative_path.is_absolute()
                    || relative_path
                        .components()
                        .any(|component| !matches!(component, Component::Normal(_)))
                {
                    return Ok(None);
                }
                Ok(Some(
                    Path::new(cache_dir)
                        .join(cache_key)
                        .join(relative_path)
                        .to_string_lossy()
                        .to_string(),
                ))
            }
            _ => Ok(None),
        }
    }

    fn linked_file_kind(relative_path: &str) -> SkillLinkedFileKind {
        if relative_path.starts_with("references/") {
            SkillLinkedFileKind::Reference
        } else if relative_path.starts_with("templates/") {
            SkillLinkedFileKind::Template
        } else if relative_path.starts_with("scripts/") {
            SkillLinkedFileKind::Script
        } else if relative_path.starts_with("assets/") {
            SkillLinkedFileKind::Asset
        } else {
            SkillLinkedFileKind::Other
        }
    }

    fn stronger_verdict(
        current: SkillPackageScanVerdict,
        next: SkillPackageScanVerdict,
    ) -> SkillPackageScanVerdict {
        match (current, next) {
            (SkillPackageScanVerdict::Block, _) | (_, SkillPackageScanVerdict::Block) => {
                SkillPackageScanVerdict::Block
            }
            (SkillPackageScanVerdict::Warn, _) | (_, SkillPackageScanVerdict::Warn) => {
                SkillPackageScanVerdict::Warn
            }
            _ => SkillPackageScanVerdict::Allow,
        }
    }

    fn relative_path(base: &Path, path: &Path) -> Result<String> {
        Ok(path
            .strip_prefix(base)?
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"))
    }

    fn contains_prompt_injection_pattern(content: &str) -> bool {
        content
            .to_ascii_lowercase()
            .contains("ignore previous instructions")
    }

    fn scan_linked_file(
        package_dir: &Path,
        file_path: &Path,
        is_symlink: bool,
        budget: &mut SkillScanBudget,
    ) -> Result<SkillLinkedFileDescriptor> {
        let relative_path = Self::relative_path(package_dir, file_path)?;
        let kind = Self::linked_file_kind(&relative_path);
        let metadata = std::fs::symlink_metadata(file_path)?;
        let size_bytes = metadata.len();
        let mut scan_state = SkillLinkedFileScanState::Allow;
        let mut reasons = Vec::new();
        let bytes = if !is_symlink && metadata.is_file() && size_bytes <= MAX_SKILL_FILE_BYTES {
            match read_budgeted_skill_file(file_path, package_dir, MAX_SKILL_FILE_BYTES, budget) {
                Err(SkillIoError::Budget(error)) => return Err(error.into()),
                Ok(bytes) => Some(bytes),
                Err(_) => {
                    scan_state = SkillLinkedFileScanState::Block;
                    reasons.push(format!("unreadable linked file: {relative_path}"));
                    None
                }
            }
        } else {
            None
        };
        let content_digest = bytes
            .as_ref()
            .map(|bytes| format!("sha256:{:x}", Sha256::digest(bytes)))
            .unwrap_or_else(|| "sha256:unavailable".to_owned());

        if is_symlink {
            scan_state = SkillLinkedFileScanState::Block;
            reasons.push(format!("symlink escape candidate: {relative_path}"));
        }

        if size_bytes > MAX_SKILL_FILE_BYTES {
            scan_state = SkillLinkedFileScanState::Block;
            reasons.push(format!("oversized linked file: {relative_path}"));
        }

        if kind == SkillLinkedFileKind::Script {
            if scan_state != SkillLinkedFileScanState::Block {
                scan_state = SkillLinkedFileScanState::Warn;
            }
            reasons.push(format!("script file present: {relative_path}"));
        }

        if let Some(bytes) = bytes {
            if let Ok(content) = std::str::from_utf8(&bytes) {
                if Self::contains_prompt_injection_pattern(content) {
                    scan_state = SkillLinkedFileScanState::Block;
                    reasons.push(format!("prompt injection pattern in {relative_path}"));
                }
            } else if kind != SkillLinkedFileKind::Asset {
                scan_state = SkillLinkedFileScanState::Block;
                reasons.push(format!("invalid UTF-8 linked file: {relative_path}"));
            }
        }

        Ok(SkillLinkedFileDescriptor {
            relative_path,
            kind,
            size_bytes,
            content_digest,
            scan_state,
            reasons,
        })
    }

    fn collect_linked_files(
        package_dir: &Path,
        budget: &mut SkillScanBudget,
    ) -> Result<(Vec<SkillLinkedFileDescriptor>, SkillPackageScanReport)> {
        let mut linked_files = Vec::new();
        let mut package_verdict = SkillPackageScanVerdict::Allow;
        let mut package_reasons = Vec::new();
        let mut stack = vec![package_dir.to_path_buf()];

        while let Some(dir) = stack.pop() {
            let entries = Self::bounded_directory_entries(&dir, Some(package_dir), budget)?;
            for entry in entries {
                let path = entry.path();
                let file_type = entry.file_type()?;
                let relative_path = Self::relative_path(package_dir, &path)?;
                if relative_path == "SKILL.md" {
                    continue;
                }

                if file_type.is_symlink() {
                    let descriptor = Self::scan_linked_file(package_dir, &path, true, budget)?;
                    package_verdict =
                        Self::stronger_verdict(package_verdict, SkillPackageScanVerdict::Block);
                    package_reasons.extend(descriptor.reasons.clone());
                    linked_files.push(descriptor);
                    continue;
                }

                if file_type.is_dir() {
                    stack.push(path);
                    continue;
                }

                if file_type.is_file() {
                    let descriptor = Self::scan_linked_file(package_dir, &path, false, budget)?;
                    let descriptor_verdict = match descriptor.scan_state {
                        SkillLinkedFileScanState::Allow => SkillPackageScanVerdict::Allow,
                        SkillLinkedFileScanState::Warn => SkillPackageScanVerdict::Warn,
                        SkillLinkedFileScanState::Block => SkillPackageScanVerdict::Block,
                    };
                    package_verdict = Self::stronger_verdict(package_verdict, descriptor_verdict);
                    package_reasons.extend(descriptor.reasons.clone());
                    linked_files.push(descriptor);
                }
            }
        }

        linked_files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
        package_reasons.sort();
        package_reasons.dedup();
        Ok((
            linked_files,
            SkillPackageScanReport {
                verdict: package_verdict,
                reasons: package_reasons,
            },
        ))
    }

    fn load_directory_package(
        entry_path: &Path,
        entry_name: &str,
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        budget: &mut SkillScanBudget,
    ) -> Result<SkillPackageDescriptor> {
        let relative_package_path = Self::relative_package_path(root_label, entry_name);
        let skill_md_path = entry_path.join("SKILL.md");
        let invalid_main = |reason: &str| {
            Self::invalid_package(
                source_kind.clone(),
                root_label,
                relative_package_path.clone(),
                SkillPackageFormat::DirectorySkillPackage,
                vec![reason.to_owned()],
            )
        };
        let metadata = std::fs::symlink_metadata(&skill_md_path)?;
        if metadata.file_type().is_symlink() {
            return Ok(invalid_main("symlink escape candidate: SKILL.md"));
        }
        if !metadata.is_file() {
            return Ok(invalid_main("SKILL.md is not a regular file"));
        }
        if metadata.len() > MAX_SKILL_FILE_BYTES {
            return Ok(invalid_main("oversized skill file: SKILL.md"));
        }
        // Bound the read too: the file can grow after the metadata check.
        let bytes = match read_budgeted_skill_file(
            &skill_md_path,
            entry_path,
            MAX_SKILL_FILE_BYTES,
            budget,
        ) {
            Err(SkillIoError::Budget(error)) => return Err(error.into()),
            Ok(bytes) => bytes,
            Err(SkillIoError::TooLarge) => {
                return Ok(invalid_main("oversized skill file: SKILL.md"))
            }
            Err(_) => return Ok(invalid_main("SKILL.md cannot be safely read")),
        };
        let raw = match String::from_utf8(bytes) {
            Ok(raw) => raw,
            Err(_) => return Ok(invalid_main("SKILL.md is not valid UTF-8")),
        };
        let main_blocked = Self::contains_prompt_injection_pattern(&raw);
        let (frontmatter_raw, body) = match Self::split_frontmatter(&raw) {
            Ok(parts) => parts,
            Err(_) => {
                return Ok(Self::invalid_package(
                    source_kind,
                    root_label,
                    relative_package_path,
                    SkillPackageFormat::DirectorySkillPackage,
                    vec!["malformed frontmatter".to_owned()],
                ));
            }
        };
        let frontmatter: SkillPackageFrontmatter = match serde_yaml::from_str(&frontmatter_raw) {
            Ok(frontmatter) => frontmatter,
            Err(_) => {
                return Ok(Self::invalid_package(
                    source_kind,
                    root_label,
                    relative_package_path,
                    SkillPackageFormat::DirectorySkillPackage,
                    vec!["malformed frontmatter".to_owned()],
                ));
            }
        };
        let missing = Self::missing_required_fields(&frontmatter);
        if !missing.is_empty() {
            let mut invalid = Self::invalid_package(
                source_kind,
                root_label,
                relative_package_path,
                SkillPackageFormat::DirectorySkillPackage,
                missing,
            );
            if let Some(name) = frontmatter
                .name
                .filter(|name| Self::is_valid_skill_stable_name(name))
            {
                invalid.metadata.name = name;
            }
            return Ok(invalid);
        }

        let name = frontmatter.name.expect("validated name");
        if name.len() > zen_agent_domain::MAX_SESSION_SKILL_NAME_BYTES {
            return Ok(invalid_main("skill.authoring.metadata.stable_name_invalid"));
        }
        let (linked_files, mut scan) = match Self::collect_linked_files(entry_path, budget) {
            Ok(value) => value,
            Err(error)
                if error
                    .downcast_ref::<SkillBudgetExceeded>()
                    .is_some_and(|e| !e.request) =>
            {
                (
                    Vec::new(),
                    SkillPackageScanReport {
                        verdict: SkillPackageScanVerdict::Block,
                        reasons: vec![error.to_string()],
                    },
                )
            }
            Err(error) if Self::is_request_budget_error(&error) => return Err(error),
            Err(_) => (
                Vec::new(),
                SkillPackageScanReport {
                    verdict: SkillPackageScanVerdict::Block,
                    reasons: vec!["skill.io.package_unreadable".to_owned()],
                },
            ),
        };
        if !Self::is_valid_skill_stable_name(&name) {
            scan.verdict = SkillPackageScanVerdict::Block;
            scan.reasons
                .push("skill.authoring.metadata.stable_name_invalid".to_owned());
        }
        if main_blocked {
            scan.verdict = SkillPackageScanVerdict::Block;
            scan.reasons
                .push("prompt injection pattern in SKILL.md".to_owned());
            scan.reasons.sort();
            scan.reasons.dedup();
        }
        let is_attachable = scan.verdict != SkillPackageScanVerdict::Block;
        Ok(SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: name.clone(),
                // Folded YAML blocks keep a trailing clip newline; strip ends so
                // preview/session attach projection does not treat it as control text.
                description: frontmatter
                    .description
                    .expect("validated description")
                    .trim()
                    .to_owned(),
                version: frontmatter
                    .version
                    .expect("validated version")
                    .trim()
                    .to_owned(),
                category: frontmatter
                    .category
                    .expect("validated category")
                    .trim()
                    .to_owned(),
                tags: frontmatter
                    .tags
                    .into_iter()
                    .map(|tag| tag.trim().to_owned())
                    .filter(|tag| !tag.is_empty())
                    .collect(),
            },
            source: SkillPackageSource {
                kind: source_kind,
                root_label: root_label.to_owned(),
                relative_package_path: Some(relative_package_path),
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary {
                platforms: frontmatter.platforms,
                requires_toolsets: frontmatter.requires_toolsets,
                fallback_for_toolsets: frontmatter.fallback_for_toolsets,
                requires_tools: frontmatter.requires_tools,
                fallback_for_tools: frontmatter.fallback_for_tools,
            },
            readiness: SkillPackageReadiness {
                required_environment_variables: frontmatter.required_environment_variables,
                required_config_keys: frontmatter.required_config_keys,
            },
            context_blocks: if !is_attachable {
                vec![]
            } else {
                vec![SkillContextBlock::new(name, body)]
            },
            linked_files,
            scan,
            is_attachable,
            may_be_runtime_owner: false,
        })
    }

    fn legacy_json_package(
        skill: SkillDescriptor,
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        relative_package_path: String,
    ) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: skill.name,
                description: skill.description,
                version: "legacy-json".to_owned(),
                category: "legacy".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: source_kind,
                root_label: root_label.to_owned(),
                relative_package_path: Some(relative_package_path),
            },
            format: SkillPackageFormat::LegacyJsonDescriptor,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: skill.context_blocks,
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        }
    }

    fn package_to_skill(package: SkillPackageDescriptor) -> SkillDescriptor {
        SkillDescriptor::static_context(
            package.metadata.name,
            package.metadata.description,
            package.context_blocks,
        )
    }

    fn packages_from_dir(
        path: &Path,
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        budget: &mut SkillScanBudget,
    ) -> Result<Vec<SkillPackageDescriptor>> {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(anyhow!("skill source root is unavailable")),
            Ok(_) => {}
        }
        if !std::fs::metadata(path)?.is_dir() {
            return Err(anyhow!("skill source root is not a directory"));
        }
        let entries = Self::bounded_directory_entries(path, None, budget)?;
        let mut packages = Vec::new();
        for entry in entries {
            let entry_path = entry.path();
            let entry_name = entry.file_name().to_string_lossy().to_string();
            if entry_name.starts_with(".zen-agent-authoring-") {
                continue;
            }
            let relative = Self::relative_package_path(root_label, &entry_name);
            let file_type = match entry.file_type() {
                Ok(value) => value,
                Err(_) => {
                    budget.start_package(&entry_path)?;
                    packages.push(Self::invalid_package(
                        source_kind.clone(),
                        root_label,
                        relative,
                        SkillPackageFormat::DirectorySkillPackage,
                        vec!["skill.io.package_unreadable".to_owned()],
                    ));
                    continue;
                }
            };
            let is_json = entry_path.extension().and_then(|value| value.to_str()) == Some("json");
            if file_type.is_symlink() {
                budget.start_package(&entry_path)?;
                packages.push(Self::invalid_package(
                    source_kind.clone(),
                    root_label,
                    relative,
                    if is_json {
                        SkillPackageFormat::LegacyJsonDescriptor
                    } else {
                        SkillPackageFormat::DirectorySkillPackage
                    },
                    vec![
                        "symlink escape candidate: package".to_owned(),
                        "skill.io.package_unreadable".to_owned(),
                    ],
                ));
                continue;
            }
            if file_type.is_dir() {
                budget.start_package(&entry_path)?;
                let result = Self::load_directory_package(
                    &entry_path,
                    &entry_name,
                    source_kind.clone(),
                    root_label,
                    budget,
                );
                let package = match result {
                    Ok(value) => value,
                    Err(error) if Self::is_request_budget_error(&error) => return Err(error),
                    Err(error) => Self::invalid_package(
                        source_kind.clone(),
                        root_label,
                        relative,
                        SkillPackageFormat::DirectorySkillPackage,
                        vec![if error
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                            && std::fs::symlink_metadata(entry_path.join("SKILL.md")).is_err()
                        {
                            "missing SKILL.md".to_owned()
                        } else {
                            "skill.io.package_unreadable".to_owned()
                        }],
                    ),
                };
                packages.push(package);
                continue;
            }
            if !is_json {
                continue;
            }
            budget.start_package(&entry_path)?;
            let mut known_name = None;
            let result: Result<SkillPackageDescriptor> = (|| {
                let bytes = read_budgeted_skill_file(
                    &entry_path,
                    &entry_path,
                    MAX_SKILL_FILE_BYTES,
                    budget,
                )?;
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    known_name = value
                        .get("name")
                        .and_then(|v| v.as_str())
                        .filter(|name| Self::is_valid_skill_stable_name(name))
                        .map(str::to_owned);
                }
                let skill: SkillDescriptor = serde_json::from_slice(&bytes)?;
                if skill.access_mode != ExtensionAccessMode::PromptContext
                    || skill.may_be_runtime_owner
                    || !Self::is_valid_skill_stable_name(&skill.name)
                {
                    return Err(anyhow!("skill.io.invalid_descriptor"));
                }
                Ok(Self::legacy_json_package(
                    skill,
                    source_kind.clone(),
                    root_label,
                    relative.clone(),
                ))
            })();
            match result {
                Ok(value) => packages.push(value),
                Err(error) if Self::is_request_budget_error(&error) => return Err(error),
                Err(error) => {
                    let reason = match error.downcast_ref::<SkillIoError>() {
                        Some(SkillIoError::TooLarge) => "skill.io.file_too_large",
                        Some(SkillIoError::NonRegular) => "skill.io.non_regular_file",
                        Some(SkillIoError::Budget(_)) => {
                            "skill.io.package_budget_exceeded:read_bytes"
                        }
                        Some(_) => "skill.io.package_unreadable",
                        None => "skill.io.invalid_descriptor",
                    };
                    let mut package = Self::invalid_package(
                        source_kind.clone(),
                        root_label,
                        relative,
                        SkillPackageFormat::LegacyJsonDescriptor,
                        vec![reason.to_owned()],
                    );
                    if let Some(name) = known_name {
                        package.metadata.name = name;
                    }
                    packages.push(package);
                }
            }
        }
        Ok(packages)
    }

    fn is_request_budget_error(error: &anyhow::Error) -> bool {
        error
            .downcast_ref::<SkillBudgetExceeded>()
            .is_some_and(|e| e.request)
            || matches!(error.downcast_ref::<SkillIoError>(), Some(SkillIoError::Budget(e)) if e.request)
    }

    fn apply_source_coverage(
        packages: &mut [SkillPackageDescriptor],
    ) -> Vec<SkillPackageSourceKind> {
        let mut incomplete = Vec::new();
        for package in packages.iter() {
            if !Self::is_valid_skill_stable_name(&package.metadata.name)
                && !incomplete.contains(&package.source.kind)
            {
                incomplete.push(package.source.kind.clone());
            }
        }
        for package in packages {
            let lower = match package.source.kind {
                SkillPackageSourceKind::Static => {
                    incomplete.contains(&SkillPackageSourceKind::Profile)
                        || incomplete.contains(&SkillPackageSourceKind::Workspace)
                }
                SkillPackageSourceKind::Profile => {
                    incomplete.contains(&SkillPackageSourceKind::Workspace)
                }
                SkillPackageSourceKind::Workspace => false,
            };
            if lower {
                package.is_attachable = false;
                package.context_blocks.clear();
                package.scan.verdict = SkillPackageScanVerdict::Block;
                package
                    .scan
                    .reasons
                    .push("skill.io.source_coverage_unknown".to_owned());
                package.scan.reasons.sort();
                package.scan.reasons.dedup();
            }
        }
        incomplete
    }

    fn package_dir_for_view(&self, package: &SkillPackageDescriptor) -> Result<Option<PathBuf>> {
        if package.format != SkillPackageFormat::DirectorySkillPackage {
            return Ok(None);
        }
        let Some(relative_package_path) = package.source.relative_package_path.as_deref() else {
            return Ok(None);
        };
        let package_dir = match package.source.kind {
            SkillPackageSourceKind::Workspace => {
                let entry = relative_package_path
                    .strip_prefix("skills/")
                    .ok_or_else(|| anyhow!("invalid workspace skill package path"))?;
                self.workspace_skills_dir.join(entry)
            }
            SkillPackageSourceKind::Profile => {
                let entry = relative_package_path
                    .strip_prefix(".zen-agent/skills/")
                    .or_else(|| relative_package_path.strip_prefix("skills/"))
                    .ok_or_else(|| anyhow!("invalid profile skill package path"))?;
                self.profile_skills_dir.join(entry)
            }
            SkillPackageSourceKind::Static => return Ok(None),
        };
        Ok(Some(package_dir))
    }

    fn validate_view_relative_path(relative_path: &str) -> Result<PathBuf> {
        if relative_path.trim().is_empty() {
            return Err(anyhow!("skill package file path cannot be empty"));
        }
        if relative_path.contains('\\') || relative_path.contains(':') {
            return Err(anyhow!(
                "skill package file path must be a relative slash path"
            ));
        }
        let path = Path::new(relative_path);
        if path.is_absolute() {
            return Err(anyhow!("skill package file path must be relative"));
        }
        for component in path.components() {
            match component {
                std::path::Component::Normal(_) => {}
                _ => return Err(anyhow!("unsafe skill package file path")),
            }
        }
        Ok(path.to_path_buf())
    }

    fn validate_export_package_dir(package_dir: &str) -> Result<PathBuf> {
        if package_dir.trim().is_empty() {
            return Err(anyhow!("skill package export directory cannot be empty"));
        }
        if package_dir.contains('\\') || package_dir.contains(':') {
            return Err(anyhow!(
                "skill package export directory must be a relative slash path"
            ));
        }
        let path = Path::new(package_dir);
        if path.is_absolute() {
            return Err(anyhow!("skill package export directory must be relative"));
        }
        let mut safe = PathBuf::new();
        for component in path.components() {
            match component {
                Component::Normal(value) => safe.push(value),
                _ => return Err(anyhow!("unsafe skill package export directory")),
            }
        }
        if safe.as_os_str().is_empty() {
            return Err(anyhow!("skill package export directory cannot be empty"));
        }
        Ok(safe)
    }

    fn ensure_existing_ancestors_stay_under_root(root: &Path, relative: &Path) -> Result<()> {
        let root_canonical = root.canonicalize()?;
        let mut current = root.to_path_buf();
        for component in relative.components() {
            let Component::Normal(value) = component else {
                return Err(anyhow!("unsafe skill package export directory"));
            };
            current.push(value);
            if std::fs::symlink_metadata(&current).is_ok() {
                let canonical = current.canonicalize()?;
                if !canonical.starts_with(&root_canonical) {
                    return Err(anyhow!(
                        "skill package export directory escapes skills root"
                    ));
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    fn slash_path(path: &Path) -> String {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }

    fn read_bounded_file(
        skill_name: &str,
        relative_path: &str,
        file_path: &Path,
        max_bytes: u64,
    ) -> Result<SkillPackageFileViewDescriptor> {
        let size_bytes = std::fs::metadata(file_path)?.len();
        let mut file = std::fs::File::open(file_path)?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        let truncated = bytes.len() as u64 > max_bytes;
        if truncated {
            bytes.truncate(max_bytes as usize);
        }
        Ok(SkillPackageFileViewDescriptor {
            skill_name: skill_name.to_owned(),
            relative_path: relative_path.to_owned(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            size_bytes,
            truncated,
        })
    }

    fn build_skill_authoring_diagnostics(
        &self,
        package: &SkillPackageDescriptor,
        budget: &mut SkillScanBudget,
    ) -> Result<SkillAuthoringDiagnostics> {
        let package_path = package
            .source
            .relative_package_path
            .clone()
            .unwrap_or_else(|| package.source.root_label.clone());
        let mut issues = Vec::new();

        if !Self::is_valid_skill_stable_name(&package.metadata.name)
            && !package.metadata.name.starts_with("invalid:")
        {
            issues.push(Self::skill_authoring_issue(
                SkillAuthoringDiagnosticSeverity::Error,
                SkillAuthoringDiagnosticReasonCode::SkillStableNameInvalid,
                Some("SKILL.md".to_owned()),
                "Skill package name is not a valid stable local skill name.",
                "Use lowercase ASCII letters, digits, hyphen, underscore, or dot, starting with a letter or digit.",
            ));
        }

        if package.metadata.description.trim().is_empty() {
            issues.push(Self::skill_authoring_issue(
                SkillAuthoringDiagnosticSeverity::Error,
                SkillAuthoringDiagnosticReasonCode::SkillDescriptionMissing,
                Some("SKILL.md".to_owned()),
                "Skill package description is missing.",
                "Add a non-empty description to SKILL.md frontmatter.",
            ));
        }

        for reason in &package.scan.reasons {
            let io_code = match reason.as_str() {
                "skill.io.package_unreadable" | "SKILL.md cannot be safely read" => {
                    Some(SkillAuthoringDiagnosticReasonCode::PackageUnreadable)
                }
                "skill.io.invalid_descriptor" => {
                    Some(SkillAuthoringDiagnosticReasonCode::InvalidDescriptor)
                }
                "skill.io.source_coverage_unknown" => {
                    Some(SkillAuthoringDiagnosticReasonCode::SourceCoverageUnknown)
                }
                "skill.io.file_too_large" | "oversized skill file: SKILL.md" => {
                    Some(SkillAuthoringDiagnosticReasonCode::FileTooLarge)
                }
                "skill.io.non_regular_file" | "SKILL.md is not a regular file" => {
                    Some(SkillAuthoringDiagnosticReasonCode::NonRegularFile)
                }
                "skill.authoring.metadata.stable_name_invalid" => {
                    Some(SkillAuthoringDiagnosticReasonCode::SkillStableNameInvalid)
                }
                _ => None,
            };
            if let Some(code) = io_code {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    code,
                    None,
                    "Skill package cannot be safely admitted.",
                    "Repair the package and refresh the skill catalog.",
                ));
            } else if reason == "missing SKILL.md" {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::SkillMdMissing,
                    Some("SKILL.md".to_owned()),
                    "Skill package directory is missing SKILL.md.",
                    "Add SKILL.md with valid frontmatter and package instructions.",
                ));
            } else if reason.starts_with("skill.io.package_budget_exceeded") {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded,
                    None,
                    "Skill package scan exceeded a resource budget.",
                    "Reduce package entries, depth or total file content.",
                ));
            } else if reason.contains("malformed frontmatter") {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::SkillMdFrontmatterInvalid,
                    Some("SKILL.md".to_owned()),
                    "SKILL.md frontmatter is malformed.",
                    "Fix SKILL.md frontmatter syntax.",
                ));
            } else if reason.contains("missing required field: description") {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::SkillDescriptionMissing,
                    Some("SKILL.md".to_owned()),
                    "Skill package description is missing.",
                    "Add a non-empty description to SKILL.md frontmatter.",
                ));
            } else if reason.contains("missing required field") {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::SkillMetadataMissing,
                    Some("SKILL.md".to_owned()),
                    "Skill package metadata is incomplete.",
                    "Add all required SKILL.md frontmatter fields.",
                ));
            } else if reason.contains("oversized linked file")
                && !package
                    .linked_files
                    .iter()
                    .any(|linked| linked.reasons.iter().any(|r| r == reason))
            {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::LinkedFileOversized,
                    None,
                    "A linked skill file exceeds the allowed size.",
                    "Reduce the linked file size or remove it from the skill package.",
                ));
            } else if reason.contains("script file present")
                && !package
                    .linked_files
                    .iter()
                    .any(|linked| linked.reasons.iter().any(|r| r == reason))
            {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Warning,
                    SkillAuthoringDiagnosticReasonCode::ScriptFilePresent,
                    None,
                    "A script file is present in the skill package.",
                    "Review the script and executable manifest before enabling tool execution.",
                ));
            } else if (reason.contains("symlink") || reason.contains("prompt injection pattern"))
                && !package
                    .linked_files
                    .iter()
                    .any(|linked| linked.reasons.iter().any(|r| r == reason))
            {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe,
                    if reason.contains("SKILL.md") {
                        Some("SKILL.md".to_owned())
                    } else {
                        None
                    },
                    "A skill file failed safety scanning.",
                    "Remove or rewrite the unsafe skill file.",
                ));
            }
        }

        for linked_file in &package.linked_files {
            for reason in &linked_file.reasons {
                if linked_file.relative_path == "EXECUTABLES.json"
                    && reason.contains("invalid UTF-8")
                {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::ExecutableManifestInvalid,
                        Some(linked_file.relative_path.clone()),
                        "Executable manifest is not valid UTF-8.",
                        "Save EXECUTABLES.json as UTF-8 JSON.",
                    ));
                } else if reason.contains("oversized linked file") {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::LinkedFileOversized,
                        Some(linked_file.relative_path.clone()),
                        "A linked skill file exceeds the allowed size.",
                        "Reduce the linked file size or remove it from the skill package.",
                    ));
                } else if reason.contains("script file present") {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Warning,
                        SkillAuthoringDiagnosticReasonCode::ScriptFilePresent,
                        Some(linked_file.relative_path.clone()),
                        "A script file is present in the skill package.",
                        "Review the script and executable manifest before enabling tool execution.",
                    ));
                } else if reason.contains("symlink")
                    || reason.contains("prompt injection pattern")
                    || reason.contains("invalid UTF-8")
                    || reason.contains("unreadable linked file")
                {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe,
                        Some(linked_file.relative_path.clone()),
                        "A linked skill file failed safety scanning.",
                        "Remove or rewrite the unsafe linked file.",
                    ));
                }
            }
        }

        if let Some(package_dir) = self.package_dir_for_view(package)? {
            if std::fs::symlink_metadata(&package_dir)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return Ok(SkillAuthoringDiagnostics::new(
                    package.metadata.name.clone(),
                    package_path,
                    issues,
                ));
            }
            if let Some(source) = self.executable_source_for_package(package, budget)? {
                if source.reason_code == ExecutableSourceReasonCode::ManifestInvalidShape {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::ExecutableManifestInvalid,
                        Some("EXECUTABLES.json".to_owned()),
                        "Executable manifest shape is invalid.",
                        "Fix EXECUTABLES.json shape before enabling skill executable tools.",
                    ));
                } else if source.reason_code
                    == ExecutableSourceReasonCode::ManifestMissingToolMetadata
                {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::ExecutableManifestMissingToolMetadata,
                        Some("EXECUTABLES.json".to_owned()),
                        "Executable manifest is missing required tool metadata.",
                        "Add required metadata to every executable tool declaration.",
                    ));
                }
            }
            Self::add_manifest_authoring_issues(
                &package_dir,
                &mut issues,
                package.scan.verdict != SkillPackageScanVerdict::Block,
                budget,
            )?;
        }

        issues.sort_by(|left, right| {
            (
                left.reason_code.as_str(),
                left.source.as_deref().unwrap_or_default(),
            )
                .cmp(&(
                    right.reason_code.as_str(),
                    right.source.as_deref().unwrap_or_default(),
                ))
        });
        issues.dedup_by(|left, right| {
            left.reason_code == right.reason_code
                && left.source == right.source
                && left.severity == right.severity
        });

        Ok(SkillAuthoringDiagnostics::new(
            package.metadata.name.clone(),
            package_path,
            issues,
        ))
    }
}

#[async_trait]
impl ExtensionCatalogPort for FilesystemSkillCatalog {
    async fn load_skill_evaluation_snapshot(
        &self,
    ) -> Result<zen_agent_ports::SkillPackageEvaluationSnapshot> {
        let catalog = self.clone();
        let static_fingerprint = self
            .static_catalog
            .skill_package_catalog_source_revisions()
            .await?
            .into_iter()
            .map(|revision| revision.source_fingerprint)
            .collect::<Vec<_>>()
            .join("|");
        tokio::task::spawn_blocking(move || {
            let meta_key = (
                metadata_fingerprint_skill_root(&catalog.workspace_skills_dir)?,
                metadata_fingerprint_skill_root(&catalog.profile_skills_dir)?,
            );
            if let Ok(guard) = catalog.snapshot_cache.read() {
                if let Some(cached) = guard.as_ref() {
                    if cached.metadata_key == meta_key {
                        return Ok(cached.snapshot.clone());
                    }
                }
            }

            let budget = &mut SkillScanBudget::default();
            let mut candidates = catalog.static_catalog.skill_packages();
            candidates.extend(Self::packages_from_dir(
                &catalog.profile_skills_dir,
                SkillPackageSourceKind::Profile,
                "profile",
                budget,
            )?);
            candidates.extend(Self::packages_from_dir(
                &catalog.workspace_skills_dir,
                SkillPackageSourceKind::Workspace,
                "workspace",
                budget,
            )?);
            let incomplete_source_kinds = Self::apply_source_coverage(&mut candidates);
            let mut winners = BTreeMap::new();
            for package in &candidates {
                winners.insert(package.metadata.name.clone(), package.clone());
            }
            let mut packages: Vec<_> = winners.into_values().collect();
            let mut diagnostics = Vec::new();
            for package in &mut packages {
                let diagnostic = match catalog.build_skill_authoring_diagnostics(package, budget) {
                    Ok(value) => value,
                    Err(error)
                        if error
                            .downcast_ref::<SkillBudgetExceeded>()
                            .is_some_and(|e| !e.request) =>
                    {
                        SkillAuthoringDiagnostics::new(
                            package.metadata.name.clone(),
                            package
                                .source
                                .relative_package_path
                                .clone()
                                .unwrap_or_default(),
                            vec![Self::skill_authoring_issue(
                                SkillAuthoringDiagnosticSeverity::Error,
                                SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded,
                                None,
                                "Skill package diagnostic reads exceeded the package budget.",
                                "Reduce the total file content in the package.",
                            )],
                        )
                    }
                    Err(error) => return Err(error),
                };
                if diagnostic.issues.iter().any(|issue| {
                    issue.reason_code == SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded
                }) {
                    package.is_attachable = false;
                    package.context_blocks.clear();
                    package.scan.verdict = SkillPackageScanVerdict::Block;
                    package
                        .scan
                        .reasons
                        .push("skill.io.package_budget_exceeded:read_bytes".to_owned());
                    for candidate in &mut candidates {
                        if candidate.metadata.name == package.metadata.name
                            && candidate.source == package.source
                        {
                            *candidate = package.clone();
                        }
                    }
                }
                diagnostics.push(diagnostic);
            }
            diagnostics.sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
            diagnostics.dedup_by(|left, right| left.skill_name == right.skill_name);
            let fp_budget = &mut SkillScanBudget::default();
            let workspace_fingerprint =
                fingerprint_skill_root(&catalog.workspace_skills_dir, fp_budget)?;
            let profile_fingerprint =
                fingerprint_skill_root(&catalog.profile_skills_dir, fp_budget)?;
            let source_revisions = vec![
                SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Workspace,
                    root_label: "workspace".to_owned(),
                    source_fingerprint: workspace_fingerprint,
                },
                SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Profile,
                    root_label: "profile".to_owned(),
                    source_fingerprint: profile_fingerprint,
                },
                SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Static,
                    root_label: "static".to_owned(),
                    source_fingerprint: static_fingerprint,
                },
            ];
            let mut source_identities = Vec::new();
            for (kind, root) in [
                (SkillPackageSourceKind::Static, None),
                (
                    SkillPackageSourceKind::Profile,
                    Some(&catalog.profile_skills_dir),
                ),
                (
                    SkillPackageSourceKind::Workspace,
                    Some(&catalog.workspace_skills_dir),
                ),
            ] {
                let root_identity = if let Some(root) = root {
                    let path = if root.exists() {
                        root.canonicalize()?
                    } else {
                        std::path::absolute(root)?
                    };
                    let mut hash = Sha256::new();
                    hash.update(b"zen.skill.source-root.v2");
                    hash.update(path.to_string_lossy().as_bytes());
                    format!("sha256:{:x}", hash.finalize())
                } else {
                    format!(
                        "sha256:{:x}",
                        Sha256::digest(b"zen.skill.static-source:Static")
                    )
                };
                source_identities.push((kind, root_identity));
            }
            let snapshot = zen_agent_ports::SkillPackageEvaluationSnapshot {
                packages,
                candidates,
                diagnostics,
                source_revisions,
                source_identities,
                incomplete_source_kinds,
            };
            if let Ok(mut guard) = catalog.snapshot_cache.write() {
                *guard = Some(CachedEvaluationSnapshot {
                    metadata_key: meta_key,
                    snapshot: snapshot.clone(),
                });
            }
            Ok(snapshot)
        })
        .await?
    }
    async fn skill_source_root_identity(&self, source: &SkillPackageSourceKind) -> Result<String> {
        let path = match source {
            SkillPackageSourceKind::Workspace => self.workspace_skills_dir.clone(),
            SkillPackageSourceKind::Profile => self.profile_skills_dir.clone(),
            SkillPackageSourceKind::Static => {
                return self.static_catalog.skill_source_root_identity(source).await
            }
        };
        tokio::task::spawn_blocking(move || {
            let resolved = if path.exists() {
                path.canonicalize()?
            } else {
                std::path::absolute(&path)?
            };
            let mut hash = Sha256::new();
            hash.update(b"zen.skill.source-root.v2");
            hash.update(resolved.to_string_lossy().as_bytes());
            Ok(format!("sha256:{:x}", hash.finalize()))
        })
        .await?
    }
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        self.static_catalog.list_gateways().await
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        self.static_catalog.get_gateway(gateway_name).await
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        self.static_catalog.list_plugins().await
    }

    async fn list_local_executable_sources(&self) -> Result<Vec<LocalExecutableSourceSnapshot>> {
        let mut sources = self.static_catalog.list_local_executable_sources().await?;
        let catalog = self.clone();
        let packages = self.list_skill_packages().await?;
        let discovered = tokio::task::spawn_blocking(move || {
            let budget = &mut SkillScanBudget::default();
            let mut found = Vec::new();
            for package in packages {
                if let Some(source) = catalog.executable_source_for_package(&package, budget)? {
                    found.push(source);
                }
            }
            Ok::<_, anyhow::Error>(found)
        })
        .await??;
        for source in discovered {
            sources.push(self.resolve_runtime_for_source(source).await?);
        }
        Ok(sources)
    }

    async fn list_remote_registry_sources(&self) -> Result<Vec<RemoteRegistrySourceConfig>> {
        let mut sources = self.static_catalog.list_remote_registry_sources().await?;
        let catalog = self.clone();
        let fs_sources =
            tokio::task::spawn_blocking(move || catalog.filesystem_remote_registry_sources())
                .await??;
        sources.extend(fs_sources);
        Ok(sources)
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
            .into_iter()
            .filter(|package| package.is_attachable)
            .map(Self::package_to_skill)
            .collect())
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .list_skills()
            .await?
            .into_iter()
            .find(|skill| skill.name == skill_name))
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(self.load_skill_evaluation_snapshot().await?.packages)
    }

    async fn list_skill_package_projection_candidates(
        &self,
    ) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(self.load_skill_evaluation_snapshot().await?.candidates)
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<SkillPackageCatalogSourceRevision>> {
        let workspace_dir = self.workspace_skills_dir.clone();
        let profile_dir = self.profile_skills_dir.clone();
        let (workspace_fingerprint, profile_fingerprint) = tokio::task::spawn_blocking(move || {
            let budget = &mut SkillScanBudget::default();
            Ok::<_, anyhow::Error>((
                fingerprint_skill_root(&workspace_dir, budget)?,
                fingerprint_skill_root(&profile_dir, budget)?,
            ))
        })
        .await??;
        let static_fingerprint = self
            .static_catalog
            .skill_package_catalog_source_revisions()
            .await?
            .into_iter()
            .map(|revision| revision.source_fingerprint)
            .collect::<Vec<_>>()
            .join("|");

        Ok(vec![
            SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                source_fingerprint: workspace_fingerprint,
            },
            SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Profile,
                root_label: "profile".to_owned(),
                source_fingerprint: profile_fingerprint,
            },
            SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Static,
                root_label: "static".to_owned(),
                source_fingerprint: static_fingerprint,
            },
        ])
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
            .into_iter()
            .find(|package| package.metadata.name == skill_name))
    }

    async fn list_skill_authoring_diagnostics(&self) -> Result<Vec<SkillAuthoringDiagnostics>> {
        Ok(self.load_skill_evaluation_snapshot().await?.diagnostics)
    }

    async fn view_skill_package_file(
        &self,
        skill_name: &str,
        relative_path: &str,
        max_bytes: u64,
    ) -> Result<Option<SkillPackageFileViewDescriptor>> {
        let Some(package) = self.get_skill_package(skill_name).await? else {
            return Ok(None);
        };
        let Some(package_dir) = self.package_dir_for_view(&package)? else {
            return Ok(None);
        };
        let safe_relative_path = Self::validate_view_relative_path(relative_path)?;
        let effective_max_bytes = max_bytes.min(MAX_SKILL_FILE_BYTES);
        let skill_name = skill_name.to_owned();
        let relative_path = relative_path.to_owned();
        tokio::task::spawn_blocking(move || {
            let package_root = package_dir.canonicalize()?;
            let requested_path = package_dir.join(safe_relative_path);
            let meta = std::fs::symlink_metadata(&requested_path)?;
            if meta.file_type().is_symlink() {
                return Err(anyhow!("skill package file path cannot be a symlink"));
            }
            let requested_canonical = requested_path.canonicalize()?;
            if !requested_canonical.starts_with(&package_root) {
                return Err(anyhow!("skill package file path escapes package root"));
            }
            if !requested_canonical.is_file() {
                return Err(anyhow!("skill package file path is not a file"));
            }
            Self::read_bounded_file(
                &skill_name,
                &relative_path,
                &requested_canonical,
                effective_max_bytes,
            )
            .map(Some)
        })
        .await
        .map_err(|_| anyhow!("skill package file view worker failed"))?
    }

    async fn export_skill_package(
        &self,
        request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        let workspace_skills_dir = self.workspace_skills_dir.clone();
        let snapshot_cache = self.snapshot_cache.clone();
        tokio::task::spawn_blocking(move || {
            use std::io::Write;

            let relative_dir = Self::validate_export_package_dir(&request.package_dir)?;
            std::fs::create_dir_all(&workspace_skills_dir)?;
            Self::ensure_existing_ancestors_stay_under_root(&workspace_skills_dir, &relative_dir)?;

            let target_dir = workspace_skills_dir.join(&relative_dir);
            let overwritten = match std::fs::symlink_metadata(&target_dir) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(anyhow!(
                            "skill package export directory cannot be a symlink"
                        ));
                    }
                    if !request.overwrite {
                        return Err(anyhow!("skill package export target already exists"));
                    }
                    if !meta.is_dir() {
                        return Err(anyhow!("skill package export target is not a directory"));
                    }
                    true
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => return Err(error.into()),
            };

            std::fs::create_dir_all(&target_dir)?;
            let root_canonical = workspace_skills_dir.canonicalize()?;
            let target_canonical = target_dir.canonicalize()?;
            if !target_canonical.starts_with(&root_canonical) {
                return Err(anyhow!(
                    "skill package export directory escapes skills root"
                ));
            }
            let skill_md_path = target_canonical.join("SKILL.md");
            match std::fs::symlink_metadata(&skill_md_path) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(anyhow!(
                            "skill package export target SKILL.md cannot be a symlink"
                        ));
                    }
                    if !meta.is_file() {
                        return Err(anyhow!(
                            "skill package export target SKILL.md is not a regular file"
                        ));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }

            let temp_path = target_canonical.join(format!(
                ".zen-agent-export-{}.tmp",
                uuid::Uuid::new_v4()
            ));
            let write_result = (|| -> Result<()> {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp_path)?;
                file.write_all(request.skill_md.as_bytes())?;
                file.sync_all()?;
                drop(file);
                std::fs::rename(&temp_path, &skill_md_path)?;
                Ok(())
            })();
            if let Err(error) = write_result {
                let _ = std::fs::remove_file(&temp_path);
                return Err(error);
            }

            if let Ok(mut guard) = snapshot_cache.write() {
                *guard = None;
            }
            let package_dir = Self::slash_path(&relative_dir);
            Ok(SkillPackageExportDescriptor {
                skill_md_relative_path: format!("{package_dir}/SKILL.md"),
                package_dir,
                overwritten,
            })
        })
        .await
        .map_err(|_| anyhow!("skill package export worker failed"))?
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn scan_budget_fingerprint_stops_before_hashing_after_entry_limit() -> Result<()> {
        let temp = tempfile::tempdir()?;
        std::fs::write(temp.path().join("a"), b"one")?;
        std::fs::write(temp.path().join("b"), b"two")?;
        let mut budget = SkillScanBudget::for_test(1, 32, 100);
        let error = fingerprint_skill_root(temp.path(), &mut budget).unwrap_err();
        assert!(error
            .to_string()
            .starts_with("skill.io.catalog_budget_exceeded:entries"));
        Ok(())
    }

    #[test]
    fn scan_budget_fingerprint_uses_shared_source_read_quota() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        let workspace = temp.path().join("workspace");
        std::fs::create_dir_all(&profile)?;
        std::fs::create_dir_all(&workspace)?;
        std::fs::write(profile.join("a"), b"1234")?;
        std::fs::write(workspace.join("b"), b"5678")?;
        let mut budget = SkillScanBudget::for_test(10, 32, 8);
        assert!(fingerprint_skill_root(&profile, &mut budget).is_ok());
        let error = fingerprint_skill_root(&workspace, &mut budget).unwrap_err();
        assert!(error
            .to_string()
            .starts_with("skill.io.catalog_budget_exceeded:read_bytes"));
        Ok(())
    }

    #[test]
    fn scan_budget_preserves_healthy_fingerprint_encoding() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("file.txt");
        std::fs::write(&path, b"healthy")?;
        let metadata = std::fs::metadata(&path)?;
        let modified = metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let mut previous = Sha256::new();
        previous.update(b"file.txt");
        previous.update([1]);
        previous.update(metadata.len().to_le_bytes());
        previous.update(modified.to_le_bytes());
        previous.update(format!("sha256:{:x}", Sha256::digest(b"healthy")).as_bytes());
        assert_eq!(
            fingerprint_skill_root(temp.path(), &mut SkillScanBudget::default())?,
            format!("sha256:{:x}", previous.finalize())
        );
        Ok(())
    }
}
