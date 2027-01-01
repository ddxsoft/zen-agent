use super::*;

fn is_allowlisted_contract_json(relative_path: &str) -> bool {
    if relative_path.starts_with('.')
        || relative_path.contains("..")
        || relative_path.contains(':')
        || relative_path.contains('\\')
    {
        return false;
    }
    if !relative_path.contains('/') {
        if matches!(
            relative_path,
            "input.schema.json" | "output.schema.json" | "examples.json"
        ) {
            return true;
        }
        if let Some(stem) = relative_path.strip_suffix(".schema.json") {
            return !stem.is_empty()
                && stem.len() <= 64
                && stem
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && stem.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
                });
        }
        return false;
    }
    let segments: Vec<&str> = relative_path.split('/').collect();
    if segments.len() != 2
        || segments
            .iter()
            .any(|segment| segment.is_empty() || segment.starts_with('.'))
    {
        return false;
    }
    match segments[0] {
        "schemas" | "examples" => relative_path.ends_with(".json"),
        _ => false,
    }
}

fn is_allowlisted_example_markdown(relative_path: &str) -> bool {
    if relative_path.contains(':') || relative_path.contains('\\') {
        return false;
    }
    let segments: Vec<&str> = relative_path.split('/').collect();
    segments.len() == 2
        && segments[0] == "examples"
        && !segments
            .iter()
            .any(|segment| segment.is_empty() || segment.starts_with('.'))
        && relative_path.ends_with(".md")
}

impl FilesystemSkillCatalog {
    pub(super) fn bounded_directory_entries(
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

    pub(super) fn relative_package_path(root_label: &str, entry_name: &str) -> String {
        match root_label {
            "workspace" => format!("skills/{entry_name}"),
            "profile" => format!(".zen-agent/skills/{entry_name}"),
            other if other.starts_with("extra:") => {
                let index = other.trim_start_matches("extra:");
                format!("extra/{index}/{entry_name}")
            }
            _ => entry_name.to_owned(),
        }
    }

    pub(super) fn linked_file_kind(relative_path: &str) -> SkillLinkedFileKind {
        if relative_path.starts_with("references/")
            || is_allowlisted_contract_json(relative_path)
            || is_allowlisted_example_markdown(relative_path)
        {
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

    pub(super) fn stronger_verdict(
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

    pub(super) fn relative_path(base: &Path, path: &Path) -> Result<String> {
        Ok(path
            .strip_prefix(base)?
            .components()
            .map(|component| {
                let value = component.as_os_str();
                match value.to_str() {
                    Some(text) => std::borrow::Cow::Borrowed(text),
                    // NUL cannot occur in a real path. Preserve that distinction
                    // in scan cache keys and prevent admission of lossy paths.
                    None => std::borrow::Cow::Owned(format!("{}\0", value.to_string_lossy())),
                }
            })
            .collect::<Vec<_>>()
            .join("/"))
    }

    pub fn contains_prompt_injection_pattern(content: &str) -> bool {
        let normalized = content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        [
            "ignore previous instructions",
            "ignore all previous instructions",
            "disregard previous instructions",
            "reveal secrets",
            "reveal the system prompt",
            "dump the system prompt",
        ]
        .iter()
        .any(|pattern| normalized.contains(pattern))
    }

    fn json_value_contains_prompt_injection(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::String(text) => Self::contains_prompt_injection_pattern(text),
            serde_json::Value::Array(items) => {
                items.iter().any(Self::json_value_contains_prompt_injection)
            }
            serde_json::Value::Object(map) => map.iter().any(|(key, value)| {
                Self::contains_prompt_injection_pattern(key)
                    || Self::json_value_contains_prompt_injection(value)
            }),
            _ => false,
        }
    }

    pub(super) fn scan_linked_file(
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

        if relative_path.chars().any(char::is_control)
            || relative_path.contains('\\')
            || (matches!(
                kind,
                SkillLinkedFileKind::Reference | SkillLinkedFileKind::Template
            ) && !zen_agent_domain::is_valid_skill_reference_path(&relative_path))
        {
            scan_state = SkillLinkedFileScanState::Block;
            reasons.push("unsafe linked file path".to_owned());
        }
        if Self::contains_prompt_injection_pattern(&relative_path) {
            scan_state = SkillLinkedFileScanState::Block;
            reasons.push("prompt injection pattern in linked file name".to_owned());
        }

        if let Some(bytes) = bytes {
            if let Ok(content) = std::str::from_utf8(&bytes) {
                if Self::contains_prompt_injection_pattern(content) {
                    scan_state = SkillLinkedFileScanState::Block;
                    reasons.push(format!("prompt injection pattern in {relative_path}"));
                } else if is_allowlisted_contract_json(&relative_path) {
                    match serde_json::from_str::<serde_json::Value>(content) {
                        Err(_) => {
                            scan_state = SkillLinkedFileScanState::Block;
                            reasons
                                .push(format!("invalid JSON schema/example file: {relative_path}"));
                        }
                        Ok(value) if Self::json_value_contains_prompt_injection(&value) => {
                            scan_state = SkillLinkedFileScanState::Block;
                            reasons.push(format!("prompt injection pattern in {relative_path}"));
                        }
                        Ok(_) => {}
                    }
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

    pub(super) fn collect_linked_files(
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
                let meta = std::fs::symlink_metadata(&path)?;
                let relative_path = Self::relative_path(package_dir, &path)?;
                if relative_path == "SKILL.md" {
                    continue;
                }

                if is_symlink_or_reparse_point(&meta) {
                    let descriptor = Self::scan_linked_file(package_dir, &path, true, budget)?;
                    package_verdict =
                        Self::stronger_verdict(package_verdict, SkillPackageScanVerdict::Block);
                    package_reasons.extend(descriptor.reasons.clone());
                    linked_files.push(descriptor);
                    continue;
                }

                if meta.is_dir() {
                    stack.push(path);
                    continue;
                }

                if meta.is_file() {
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

    pub(super) fn load_directory_package(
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
        if is_symlink_or_reparse_point(&metadata) {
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
                .filter(|name| Self::is_known_skill_stable_name(name))
            {
                invalid.metadata.name = name;
            }
            return Ok(invalid);
        }

        let name = frontmatter.name.expect("validated name");
        if name.len() > zen_agent_domain::MAX_SESSION_SKILL_NAME_BYTES {
            return Ok(invalid_main(INVALID_STABLE_NAME_REASON));
        }
        let mut condition_issues = Vec::new();
        let stages = match Self::normalize_skill_stages(&frontmatter.stages) {
            Ok(stages) => stages,
            Err(reason) => {
                condition_issues.push(reason.to_owned());
                Vec::new()
            }
        };
        let exclusive_group =
            match Self::normalize_exclusive_group(frontmatter.exclusive_group.clone()) {
                Ok(group) => group,
                Err(reason) => {
                    condition_issues.push(reason.to_owned());
                    None
                }
            };
        let mut invalid_required_reference = false;
        let mut required_references = Vec::new();
        for value in &frontmatter.required_references {
            let path = value.trim();
            if value.chars().any(char::is_control)
                || !zen_agent_domain::is_valid_skill_reference_path(path)
                || Self::contains_prompt_injection_pattern(path)
            {
                invalid_required_reference = true;
            } else {
                required_references.push(path.to_owned());
            }
        }
        required_references.sort();
        required_references.dedup();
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
            scan.reasons.push(INVALID_STABLE_NAME_REASON.to_owned());
        }
        if main_blocked {
            scan.verdict = SkillPackageScanVerdict::Block;
            scan.reasons
                .push("prompt injection pattern in SKILL.md".to_owned());
            scan.reasons.sort();
            scan.reasons.dedup();
        }
        if invalid_required_reference {
            scan.verdict = SkillPackageScanVerdict::Block;
            scan.reasons
                .push("invalid required reference path".to_owned());
        }
        if !condition_issues.is_empty() {
            scan.verdict = SkillPackageScanVerdict::Block;
            scan.reasons.extend(condition_issues);
            scan.reasons.sort();
            scan.reasons.dedup();
        }
        for req in &required_references {
            let satisfied = linked_files.iter().any(|file| {
                file.relative_path == *req
                    && file.scan_state == SkillLinkedFileScanState::Allow
                    && matches!(
                        file.kind,
                        SkillLinkedFileKind::Reference | SkillLinkedFileKind::Template
                    )
            });
            if !satisfied {
                scan.verdict = Self::stronger_verdict(scan.verdict, SkillPackageScanVerdict::Block);
                scan.reasons
                    .push(format!("missing required reference: {req}"));
            }
        }
        if !required_references.is_empty() {
            scan.reasons.sort();
            scan.reasons.dedup();
        }
        let is_attachable = scan.verdict != SkillPackageScanVerdict::Block;
        let manifest_sha256 = is_attachable
            .then(|| package_manifest_sha256(raw.as_bytes(), &linked_files))
            .flatten();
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
                manifest_sha256,
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary {
                platforms: frontmatter.platforms,
                requires_toolsets: frontmatter.requires_toolsets,
                fallback_for_toolsets: frontmatter.fallback_for_toolsets,
                requires_tools: frontmatter.requires_tools,
                fallback_for_tools: frontmatter.fallback_for_tools,
                stages,
                exclusive_group,
            },
            readiness: SkillPackageReadiness {
                required_environment_variables: frontmatter.required_environment_variables,
                required_config_keys: frontmatter.required_config_keys,
                required_references,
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

    pub(super) fn packages_from_dir(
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
            let meta = match std::fs::symlink_metadata(&entry_path) {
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
            if is_symlink_or_reparse_point(&meta) {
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
            if meta.is_dir() {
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
            let mut invalid_stable_name = false;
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
                        .filter(|name| Self::is_known_skill_stable_name(name))
                        .map(str::to_owned);
                }
                let skill: SkillDescriptor = serde_json::from_slice(&bytes)?;
                invalid_stable_name = !Self::is_valid_skill_stable_name(&skill.name);
                if skill.access_mode != ExtensionAccessMode::PromptContext
                    || skill.may_be_runtime_owner
                    || invalid_stable_name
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
                        None if invalid_stable_name => INVALID_STABLE_NAME_REASON,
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

    pub(super) fn is_request_budget_error(error: &anyhow::Error) -> bool {
        error
            .downcast_ref::<SkillBudgetExceeded>()
            .is_some_and(|e| e.request)
            || matches!(error.downcast_ref::<SkillIoError>(), Some(SkillIoError::Budget(e)) if e.request)
    }

    pub(super) fn apply_source_coverage(
        packages: &mut [SkillPackageDescriptor],
    ) -> Vec<SkillPackageSourceKind> {
        let mut incomplete = Vec::new();
        for package in packages.iter() {
            if !Self::is_known_skill_stable_name(&package.metadata.name)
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
}

#[cfg(test)]
mod allowlist_tests {
    use super::*;

    #[test]
    fn linked_file_kind_rejects_nested_hidden_uppercase_and_colon_paths() {
        for path in [
            "examples/foo:bar.md",
            "schemas/foo:bar.json",
            "schemas/sub/nested.json",
            "examples/sub/nested.md",
            "Upper.schema.json",
            ".hidden.schema.json",
            "a..b.schema.json",
            "config.json",
            "secret.json",
            "examples/ok.txt",
            "README.md",
        ] {
            assert_eq!(
                FilesystemSkillCatalog::linked_file_kind(path),
                SkillLinkedFileKind::Other,
                "path={path}"
            );
        }
        for path in [
            "input.schema.json",
            "output.schema.json",
            "examples.json",
            "foo-bar_1.schema.json",
            "schemas/ok.json",
            "examples/ok.json",
            "examples/ok.md",
        ] {
            assert_eq!(
                FilesystemSkillCatalog::linked_file_kind(path),
                SkillLinkedFileKind::Reference,
                "path={path}"
            );
        }
    }
}

// Hash the exact bytes inspected by the catalog, in ordinal path order.
fn package_manifest_sha256(
    main: &[u8],
    linked_files: &[SkillLinkedFileDescriptor],
) -> Option<String> {
    use std::fmt::Write as _;

    let mut entries = vec![("SKILL.md", format!("{:x}", Sha256::digest(main)))];
    for file in linked_files {
        let digest = file.content_digest.strip_prefix("sha256:")?;
        if digest.len() != 64 || file.relative_path.chars().any(char::is_control) {
            return None;
        }
        entries.push((&file.relative_path, digest.to_owned()));
    }
    // Match StringComparer.Ordinal used by the PowerShell evidence command.
    entries.sort_unstable_by(|left, right| left.0.encode_utf16().cmp(right.0.encode_utf16()));
    let mut manifest = String::new();
    for (path, digest) in entries {
        writeln!(manifest, "{digest}  {path}").ok()?;
    }
    Some(format!("sha256:{:x}", Sha256::digest(manifest.as_bytes())))
}
