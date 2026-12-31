use super::*;

impl FilesystemSkillCatalog {
    pub(super) fn package_dir_for_view(
        &self,
        package: &SkillPackageDescriptor,
    ) -> Result<Option<PathBuf>> {
        Ok(self
            .package_root_and_subpath_for_view(package)?
            .map(|(root, subpath)| root.join(subpath)))
    }

    pub(super) fn package_root_and_subpath_for_view(
        &self,
        package: &SkillPackageDescriptor,
    ) -> Result<Option<(PathBuf, PathBuf)>> {
        if package.format != SkillPackageFormat::DirectorySkillPackage {
            return Ok(None);
        }
        let Some(relative_package_path) = package.source.relative_package_path.as_deref() else {
            return Ok(None);
        };
        let (root_dir, entry) = match package.source.kind {
            SkillPackageSourceKind::Workspace => {
                let entry = relative_package_path
                    .strip_prefix("skills/")
                    .ok_or_else(|| anyhow!("invalid workspace skill package path"))?;
                (self.workspace_skills_dir.clone(), entry)
            }
            SkillPackageSourceKind::Profile => {
                if let Some(index_str) = package.source.root_label.strip_prefix("extra:") {
                    let index: usize = index_str
                        .parse()
                        .map_err(|_| anyhow!("invalid extra skill root index"))?;
                    let extra_dir = self
                        .extra_dirs()
                        .get(index)
                        .cloned()
                        .ok_or_else(|| anyhow!("invalid extra skill root index"))?;
                    let prefix = format!("extra/{index}/");
                    let entry = relative_package_path
                        .strip_prefix(&prefix)
                        .ok_or_else(|| anyhow!("invalid extra skill package path"))?;
                    (extra_dir, entry)
                } else {
                    let entry = relative_package_path
                        .strip_prefix(".zen-agent/skills/")
                        .or_else(|| relative_package_path.strip_prefix("skills/"))
                        .ok_or_else(|| anyhow!("invalid profile skill package path"))?;
                    (self.profile_skills_dir.clone(), entry)
                }
            }
            SkillPackageSourceKind::Static => return Ok(None),
        };
        let safe_subpath = Self::validate_view_relative_path(entry)?;
        Ok(Some((root_dir, safe_subpath)))
    }

    pub(super) fn validate_view_relative_path(relative_path: &str) -> Result<PathBuf> {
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

    pub(super) fn validate_export_package_dir(package_dir: &str) -> Result<PathBuf> {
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

    pub(super) fn ensure_existing_ancestors_stay_under_root(
        root: &Path,
        relative: &Path,
    ) -> Result<()> {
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

    pub(super) fn slash_path(path: &Path) -> String {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }

    pub(super) fn read_bounded_file(
        skill_name: &str,
        relative_path: &str,
        file_path: &Path,
        max_bytes: u64,
    ) -> Result<SkillPackageFileViewDescriptor> {
        let mut file = open_regular_nofollow(file_path).map_err(|err| match err {
            SkillIoError::NonRegular => {
                anyhow!("skill.view.blocked: symlink or non-regular file")
            }
            SkillIoError::Io(io_err) => io_err.into(),
            other => anyhow!("skill.view.blocked: {other:?}"),
        })?;
        let opened = file.metadata()?;
        if !opened.is_file() {
            return Err(anyhow!("skill.view.blocked: target is not a regular file"));
        }
        let size_bytes = opened.len();
        let mut bytes = Vec::new();
        file.by_ref()
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        let after = file.metadata()?;
        let path_after = std::fs::symlink_metadata(file_path)?;
        if is_symlink_or_reparse_point(&path_after)
            || !path_after.is_file()
            || after.len() != size_bytes
            || path_after.len() != size_bytes
        {
            return Err(anyhow!("skill.view.blocked: file changed during read"));
        }
        let truncated = bytes.len() as u64 > max_bytes;
        if truncated {
            let mut limit = max_bytes as usize;
            while limit > 0 && (bytes[limit] & 0xC0) == 0x80 {
                limit -= 1;
            }
            bytes.truncate(limit);
        }
        let content = String::from_utf8(bytes)
            .map_err(|_| anyhow!("skill.view.blocked: invalid utf-8 content"))?;
        Ok(SkillPackageFileViewDescriptor {
            skill_name: skill_name.to_owned(),
            relative_path: relative_path.to_owned(),
            content,
            size_bytes,
            truncated,
        })
    }
}
