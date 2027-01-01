//! Personal-edition workbench Skills directory allowlist, persistence, and hot-reload bridge.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_adapters::{
    is_symlink_or_reparse_metadata, FilesystemSkillCatalog, ProviderProfileMutationError,
    SqliteRuntimeStateStore, StoredWorkbenchSkillsConfig,
};
use zen_agent_app::{ListSkillCatalogRequest, ZenAgentApp};
use zen_agent_http::workbench::skills_config::{
    WorkbenchSkillsConfigSnapshot, WorkbenchSkillsConfigUpdateRequest, WorkbenchSkillsConfigView,
    WorkbenchSkillsControlError, WorkbenchSkillsControlPort,
};

const CONTROLLED_HOME_SKILL_ROOTS: &[&str] =
    &[".zen-agent", ".agents", ".dsh", ".codex", ".claude"];

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{stripped}"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn normalize_root_for_allowlist(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    if let Ok(canon) = path.canonicalize() {
        return Some(canon);
    }
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    None
}

fn detect_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

fn is_forbidden_system_root(path: &Path) -> bool {
    let clean = strip_verbatim_prefix(path);
    if clean.parent().is_none() {
        return true;
    }
    let normalized = clean
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "" | "/"
            | "/etc"
            | "/usr"
            | "/bin"
            | "/sbin"
            | "/proc"
            | "/sys"
            | "/dev"
            | "/windows"
            | "/program files"
            | "/program files (x86)"
    ) || matches!(
        normalized.as_str(),
        s if s.ends_with(":/windows")
            || s.ends_with(":/windows/system32")
            || s.ends_with(":/program files")
            || s.ends_with(":/program files (x86)")
    )
}

pub fn allowed_skill_roots(
    profile_dir: &Path,
    workspace_root: &Path,
    home_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for candidate in [workspace_root, profile_dir] {
        if let Some(norm) = normalize_root_for_allowlist(candidate) {
            if !is_forbidden_system_root(&norm) && !roots.contains(&norm) {
                roots.push(norm);
            }
        }
    }
    if let Some(home) = home_dir {
        for sub in CONTROLLED_HOME_SKILL_ROOTS {
            let candidate = home.join(sub);
            if let Some(norm) = normalize_root_for_allowlist(&candidate) {
                if !is_forbidden_system_root(&norm) && !roots.contains(&norm) {
                    roots.push(norm);
                }
            }
        }
    }
    roots
}

fn expand_home_prefix(
    raw: &str,
    home_dir: Option<&Path>,
) -> Result<PathBuf, WorkbenchSkillsControlError> {
    if raw == "~" || raw == "~/" || raw == r"~\" {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "bare home directory is not allowed".to_owned(),
        ));
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix(r"~\")) {
        let home = home_dir.ok_or_else(|| {
            WorkbenchSkillsControlError::InvalidInput("home directory unavailable".to_owned())
        })?;
        return Ok(home.join(rest));
    }
    Ok(PathBuf::from(raw))
}

fn reject_parent_or_control(path: &Path) -> Result<(), WorkbenchSkillsControlError> {
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(WorkbenchSkillsControlError::InvalidInput(
                "parent directory traversal is not allowed".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Validates and resolves a single user-supplied skill `extra_dir` against the
/// allowed root list, rejecting symlinks/reparse points, bare home, system
/// roots, and traversal escapes.
pub fn validate_and_resolve_extra_dir(
    raw: &str,
    workspace_root: &Path,
    home_dir: Option<&Path>,
    allowed_roots: &[PathBuf],
) -> Result<PathBuf, WorkbenchSkillsControlError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "skill directory path is invalid".to_owned(),
        ));
    }
    let expanded = expand_home_prefix(trimmed, home_dir)?;
    reject_parent_or_control(&expanded)?;
    let candidate = if expanded.is_absolute() {
        expanded
    } else {
        workspace_root.join(expanded)
    };
    if is_forbidden_system_root(&candidate) {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "system directory is not allowed".to_owned(),
        ));
    }
    if let Some(home) = home_dir {
        let cand_clean = strip_verbatim_prefix(&candidate);
        let home_clean = strip_verbatim_prefix(home);
        if cand_clean == home_clean {
            return Err(WorkbenchSkillsControlError::InvalidInput(
                "bare home directory is not allowed".to_owned(),
            ));
        }
    }

    // Check symlink/reparse on the target itself or nearest existing ancestor chain.
    let mut existing = candidate.clone();
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match std::fs::symlink_metadata(&existing) {
            Ok(meta) if is_symlink_or_reparse_metadata(&meta) => {
                return Err(WorkbenchSkillsControlError::InvalidInput(
                    "symlink or reparse point is not allowed".to_owned(),
                ));
            }
            Ok(_) => break,
            Err(_) => {
                let Some(name) = existing.file_name() else {
                    return Err(WorkbenchSkillsControlError::InvalidInput(
                        "skill directory root does not exist".to_owned(),
                    ));
                };
                missing_tail.push(name.to_os_string());
                if !existing.pop() {
                    return Err(WorkbenchSkillsControlError::InvalidInput(
                        "skill directory root does not exist".to_owned(),
                    ));
                }
            }
        }
    }
    let existing_meta = std::fs::symlink_metadata(&existing).map_err(|_| {
        WorkbenchSkillsControlError::InvalidInput("skill directory is inaccessible".to_owned())
    })?;
    if is_symlink_or_reparse_metadata(&existing_meta) {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "symlink or reparse point is not allowed".to_owned(),
        ));
    }
    if !existing_meta.is_dir() {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "skill directory path must be a directory".to_owned(),
        ));
    }

    let canon_existing = existing.canonicalize().map_err(|_| {
        WorkbenchSkillsControlError::InvalidInput(
            "skill directory cannot be canonicalized".to_owned(),
        )
    })?;
    let mut resolved = canon_existing.clone();
    for seg in missing_tail.into_iter().rev() {
        resolved.push(seg);
    }

    // Verify resolved path stays within one of the allowed roots and no component
    // between the allowed root and `canon_existing` is a symlink or reparse point.
    let resolved_clean = strip_verbatim_prefix(&resolved);
    let matched_root = allowed_roots.iter().find(|root| {
        let root_cmp = if root.exists() {
            root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
        } else {
            root.to_path_buf()
        };
        let root_clean = strip_verbatim_prefix(&root_cmp);
        resolved_clean.starts_with(&root_clean)
    });
    let Some(matched_root) = matched_root else {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "skill directory is outside allowed roots".to_owned(),
        ));
    };

    let matched_canon = if matched_root.exists() {
        matched_root
            .canonicalize()
            .unwrap_or_else(|_| matched_root.to_path_buf())
    } else {
        matched_root.to_path_buf()
    };

    // Walk original relative components under matched root when `candidate` is inside it.
    if let Ok(rel) = candidate.strip_prefix(matched_root) {
        let mut probe = matched_root.to_path_buf();
        for comp in rel.components() {
            if let Component::Normal(seg) = comp {
                probe.push(seg);
                match std::fs::symlink_metadata(&probe) {
                    Ok(meta) if is_symlink_or_reparse_metadata(&meta) => {
                        return Err(WorkbenchSkillsControlError::InvalidInput(
                            "symlink or reparse point in skill directory path is not allowed"
                                .to_owned(),
                        ));
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
    } else if let Ok(rel) =
        strip_verbatim_prefix(&candidate).strip_prefix(strip_verbatim_prefix(&matched_canon))
    {
        let mut probe = matched_canon.clone();
        for comp in rel.components() {
            if let Component::Normal(seg) = comp {
                probe.push(seg);
                match std::fs::symlink_metadata(&probe) {
                    Ok(meta) if is_symlink_or_reparse_metadata(&meta) => {
                        return Err(WorkbenchSkillsControlError::InvalidInput(
                            "symlink or reparse point in skill directory path is not allowed"
                                .to_owned(),
                        ));
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
    }

    if is_forbidden_system_root(&resolved) {
        return Err(WorkbenchSkillsControlError::InvalidInput(
            "system directory is not allowed".to_owned(),
        ));
    }
    Ok(strip_verbatim_prefix(&resolved))
}

pub struct ServiceWorkbenchSkillsControl {
    team_enforced: bool,
    profile_dir: PathBuf,
    workspace_root: PathBuf,
    home_dir: Option<PathBuf>,
    store: SqliteRuntimeStateStore,
    catalog: FilesystemSkillCatalog,
    app: Option<ZenAgentApp>,
    reload_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ServiceWorkbenchSkillsControl {
    pub fn new(
        team_enforced: bool,
        profile_dir: PathBuf,
        workspace_root: PathBuf,
        store: SqliteRuntimeStateStore,
        catalog: FilesystemSkillCatalog,
        app: Option<ZenAgentApp>,
    ) -> Self {
        Self {
            team_enforced,
            profile_dir,
            workspace_root,
            home_dir: detect_home_dir(),
            store,
            catalog,
            app,
            reload_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_home_dir(mut self, home_dir: Option<PathBuf>) -> Self {
        self.home_dir = home_dir;
        self
    }

    fn ensure_personal(&self) -> Result<(), WorkbenchSkillsControlError> {
        if self.team_enforced {
            return Err(WorkbenchSkillsControlError::Forbidden);
        }
        Ok(())
    }

    fn allowed_roots(&self) -> Vec<PathBuf> {
        allowed_skill_roots(
            &self.profile_dir,
            &self.workspace_root,
            self.home_dir.as_deref(),
        )
    }

    fn allowed_root_labels(&self) -> Vec<String> {
        self.allowed_roots()
            .into_iter()
            .map(|p| strip_verbatim_prefix(&p).to_string_lossy().into_owned())
            .collect()
    }

    fn view_from_stored(&self, stored: &StoredWorkbenchSkillsConfig) -> WorkbenchSkillsConfigView {
        WorkbenchSkillsConfigView {
            extra_dirs: stored.extra_dirs.clone(),
            auto_refresh_catalog: stored.auto_refresh_catalog,
            default_workspace_skills: stored.default_workspace_skills.clone(),
            allowed_roots: self.allowed_root_labels(),
        }
    }

    async fn apply_extra_dirs(&self, dirs: Vec<PathBuf>, auto_refresh: bool) -> bool {
        let _guard = self.reload_lock.lock().await;
        self.catalog.set_extra_dirs(dirs);
        if auto_refresh {
            if let Some(app) = &self.app {
                let ws = zen_agent_app::build_bootstrap_workspace();
                let _ = app
                    .extensions()
                    .list_skill_catalog_for_workspace(
                        &ws,
                        ListSkillCatalogRequest { refresh: true },
                    )
                    .await;
            }
        }
        true
    }

    pub async fn restore_on_startup(&self) -> Result<bool> {
        let Some(stored) = self.store.get_workbench_skills_config().await? else {
            return Ok(false);
        };
        let allowed = self.allowed_roots();
        let mut resolved = Vec::new();
        for raw in &stored.extra_dirs {
            match validate_and_resolve_extra_dir(
                raw,
                &self.workspace_root,
                self.home_dir.as_deref(),
                &allowed,
            ) {
                Ok(path) => {
                    if !resolved.contains(&path) {
                        resolved.push(path);
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        dir = %raw,
                        reason = ?error,
                        "skipping invalid workbench skill extra_dir on startup"
                    );
                }
            }
        }
        Ok(self
            .apply_extra_dirs(resolved, stored.auto_refresh_catalog)
            .await)
    }
}

#[async_trait]
impl WorkbenchSkillsControlPort for ServiceWorkbenchSkillsControl {
    async fn get_config(
        &self,
    ) -> Result<WorkbenchSkillsConfigSnapshot, WorkbenchSkillsControlError> {
        self.ensure_personal()?;
        let stored = self
            .store
            .get_workbench_skills_config()
            .await
            .map_err(|error| WorkbenchSkillsControlError::Unavailable(error.to_string()))?
            .unwrap_or_default();
        Ok(WorkbenchSkillsConfigSnapshot {
            revision: stored.revision,
            config: self.view_from_stored(&stored),
            hot_reloaded: None,
        })
    }

    async fn update_config(
        &self,
        request: WorkbenchSkillsConfigUpdateRequest,
    ) -> Result<WorkbenchSkillsConfigSnapshot, WorkbenchSkillsControlError> {
        self.ensure_personal()?;
        let allowed = self.allowed_roots();
        let mut resolved_paths = Vec::with_capacity(request.extra_dirs.len());
        let mut normalized_strings = Vec::with_capacity(request.extra_dirs.len());
        for raw in &request.extra_dirs {
            let path = validate_and_resolve_extra_dir(
                raw,
                &self.workspace_root,
                self.home_dir.as_deref(),
                &allowed,
            )?;
            if !resolved_paths.contains(&path) {
                normalized_strings.push(path.to_string_lossy().into_owned());
                resolved_paths.push(path);
            }
        }

        let candidate = StoredWorkbenchSkillsConfig {
            revision: request.expected_revision,
            extra_dirs: normalized_strings,
            auto_refresh_catalog: request.auto_refresh_catalog,
            default_workspace_skills: request.default_workspace_skills,
            updated_at: String::new(),
        };

        let saved = self
            .store
            .upsert_workbench_skills_config_checked(request.expected_revision, candidate)
            .await
            .map_err(|error| match error {
                ProviderProfileMutationError::RevisionConflict { .. } => {
                    WorkbenchSkillsControlError::Conflict(error.to_string())
                }
                ProviderProfileMutationError::InvalidInput(msg) => {
                    WorkbenchSkillsControlError::InvalidInput(msg)
                }
                other => WorkbenchSkillsControlError::Unavailable(other.to_string()),
            })?;

        let hot_reloaded = self
            .apply_extra_dirs(resolved_paths, saved.auto_refresh_catalog)
            .await;
        Ok(WorkbenchSkillsConfigSnapshot {
            revision: saved.revision,
            config: self.view_from_stored(&saved),
            hot_reloaded: Some(hot_reloaded),
        })
    }
}

pub(crate) async fn restore_workbench_skills_on_startup(
    profile_dir: &Path,
    workspace_root: &Path,
    store: &SqliteRuntimeStateStore,
    catalog: FilesystemSkillCatalog,
    app: Option<ZenAgentApp>,
) -> Result<bool> {
    let control = ServiceWorkbenchSkillsControl::new(
        false,
        profile_dir.to_path_buf(),
        workspace_root.to_path_buf(),
        store.clone(),
        catalog,
        app,
    );
    control.restore_on_startup().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::ApprovalTtlPolicy;
    use zen_agent_ports::ExtensionCatalogPort;

    fn write_skill(root: &Path, name: &str) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test skill {name}\n---\n\n# {name}\n"),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn skills_allowlist_conflict_and_hot_reload() -> Result<()> {
        let base = tempfile::tempdir()?;
        let profile_dir = base.path().join("profile");
        let workspace_dir = base.path().join("workspace");
        let fake_home = base.path().join("home");
        let outside_dir = base.path().join("outside-skills");
        let ws_extra = workspace_dir.join("team-skills");
        let home_agents_skills = fake_home.join(".agents").join("skills");
        std::fs::create_dir_all(profile_dir.join("skills"))?;
        std::fs::create_dir_all(workspace_dir.join("skills"))?;
        std::fs::create_dir_all(&ws_extra)?;
        std::fs::create_dir_all(&home_agents_skills)?;
        std::fs::create_dir_all(&outside_dir)?;
        write_skill(&ws_extra, "ws-extra-skill");
        write_skill(&home_agents_skills, "home-agent-skill");

        let db_path = profile_dir.join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let catalog =
            FilesystemSkillCatalog::new(profile_dir.join("skills"), workspace_dir.join("skills"));
        let control = ServiceWorkbenchSkillsControl::new(
            false,
            profile_dir.clone(),
            workspace_dir.clone(),
            store,
            catalog.clone(),
            None,
        )
        .with_home_dir(Some(fake_home.clone()));

        // Reject directory outside allowlist.
        let rejected = control
            .update_config(WorkbenchSkillsConfigUpdateRequest {
                expected_revision: 0,
                extra_dirs: vec![outside_dir.to_string_lossy().into_owned()],
                auto_refresh_catalog: true,
                default_workspace_skills: Vec::new(),
            })
            .await;
        assert!(matches!(
            rejected,
            Err(WorkbenchSkillsControlError::InvalidInput(_))
        ));

        // Reject bare home root and traversal escapes.
        for bad in [
            "~".to_owned(),
            fake_home.to_string_lossy().into_owned(),
            "../outside-skills".to_owned(),
        ] {
            let err = control
                .update_config(WorkbenchSkillsConfigUpdateRequest {
                    expected_revision: 0,
                    extra_dirs: vec![bad.clone()],
                    auto_refresh_catalog: true,
                    default_workspace_skills: Vec::new(),
                })
                .await;
            assert!(
                matches!(err, Err(WorkbenchSkillsControlError::InvalidInput(_))),
                "expected rejection for {bad}"
            );
        }

        // Accept relative workspace dir and ~/ .agents/skills dir and hot-reload catalog.
        let saved = control
            .update_config(WorkbenchSkillsConfigUpdateRequest {
                expected_revision: 0,
                extra_dirs: vec!["team-skills".to_owned(), "~/.agents/skills".to_owned()],
                auto_refresh_catalog: true,
                default_workspace_skills: vec!["ws-extra-skill".to_owned()],
            })
            .await
            .unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.hot_reloaded, Some(true));
        assert_eq!(saved.config.extra_dirs.len(), 2);
        assert!(!saved.config.allowed_roots.is_empty());

        assert!(catalog.get_skill_package("ws-extra-skill").await?.is_some());
        assert!(catalog
            .get_skill_package("home-agent-skill")
            .await?
            .is_some());

        // Stale revision fails with Conflict.
        let conflict = control
            .update_config(WorkbenchSkillsConfigUpdateRequest {
                expected_revision: 0,
                extra_dirs: Vec::new(),
                auto_refresh_catalog: true,
                default_workspace_skills: Vec::new(),
            })
            .await;
        assert!(matches!(
            conflict,
            Err(WorkbenchSkillsControlError::Conflict(_))
        ));

        // Clearing extra_dirs removes discovered skills immediately.
        let cleared = control
            .update_config(WorkbenchSkillsConfigUpdateRequest {
                expected_revision: 1,
                extra_dirs: Vec::new(),
                auto_refresh_catalog: true,
                default_workspace_skills: Vec::new(),
            })
            .await
            .unwrap();
        assert_eq!(cleared.revision, 2);
        assert!(catalog.get_skill_package("ws-extra-skill").await?.is_none());
        assert!(catalog
            .get_skill_package("home-agent-skill")
            .await?
            .is_none());

        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn skills_allowlist_rejects_symlink_escape() -> Result<()> {
        let base = tempfile::tempdir()?;
        let profile_dir = base.path().join("profile");
        let workspace_dir = base.path().join("workspace");
        let outside_dir = base.path().join("outside");
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::create_dir_all(&workspace_dir)?;
        std::fs::create_dir_all(&outside_dir)?;
        let link = workspace_dir.join("escape-link");
        std::os::unix::fs::symlink(&outside_dir, &link)?;

        let allowed = allowed_skill_roots(&profile_dir, &workspace_dir, None);
        let err =
            validate_and_resolve_extra_dir(&link.to_string_lossy(), &workspace_dir, None, &allowed);
        assert!(matches!(
            err,
            Err(WorkbenchSkillsControlError::InvalidInput(_))
        ));
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn skills_allowlist_rejects_junction_escape() -> Result<()> {
        let base = tempfile::tempdir()?;
        let profile_dir = base.path().join("profile");
        let workspace_dir = base.path().join("workspace");
        let outside_dir = base.path().join("outside");
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::create_dir_all(&workspace_dir)?;
        std::fs::create_dir_all(&outside_dir)?;
        let link = workspace_dir.join("escape-junction");
        let status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &outside_dir.to_string_lossy(),
            ])
            .status()?;
        if !status.success() {
            return Ok(());
        }
        let allowed = allowed_skill_roots(&profile_dir, &workspace_dir, None);
        let err =
            validate_and_resolve_extra_dir(&link.to_string_lossy(), &workspace_dir, None, &allowed);
        assert!(matches!(
            err,
            Err(WorkbenchSkillsControlError::InvalidInput(_))
        ));
        Ok(())
    }
}
