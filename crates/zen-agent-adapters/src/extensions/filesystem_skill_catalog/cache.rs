use super::*;

pub(super) fn fingerprint_skill_root(root: &Path, budget: &mut SkillScanBudget) -> Result<String> {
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

pub(super) fn collect_skill_root_entries(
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

pub(super) fn metadata_fingerprint_skill_root(root: &Path) -> Result<String> {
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

pub(super) fn collect_metadata_entries(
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
pub(super) struct CachedEvaluationSnapshot {
    pub(super) metadata_key: (String, String, Vec<(PathBuf, String)>),
    pub(super) snapshot: zen_agent_ports::SkillPackageEvaluationSnapshot,
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    pub(super) fn scan_budget_fingerprint_stops_before_hashing_after_entry_limit() -> Result<()> {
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
    pub(super) fn scan_budget_fingerprint_uses_shared_source_read_quota() -> Result<()> {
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
    pub(super) fn scan_budget_preserves_healthy_fingerprint_encoding() -> Result<()> {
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
