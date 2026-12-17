use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct SkillPackageFrontmatter {
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) version: Option<String>,
    pub(super) category: Option<String>,
    #[serde(default)]
    pub(super) tags: Vec<String>,
    #[serde(default)]
    pub(super) platforms: Vec<String>,
    #[serde(default)]
    pub(super) requires_toolsets: Vec<String>,
    #[serde(default)]
    pub(super) fallback_for_toolsets: Vec<String>,
    #[serde(default)]
    pub(super) requires_tools: Vec<String>,
    #[serde(default)]
    pub(super) fallback_for_tools: Vec<String>,
    #[serde(default)]
    pub(super) required_environment_variables: Vec<String>,
    #[serde(default, rename = "required_config")]
    pub(super) required_config_keys: Vec<String>,
    #[serde(default)]
    pub(super) required_references: Vec<String>,
    #[serde(default)]
    pub(super) stages: Vec<String>,
    #[serde(default)]
    pub(super) exclusive_group: Option<String>,
}

const MAX_SKILL_STAGES: usize = 16;
const MAX_SKILL_STAGE_TOKEN_BYTES: usize = 48;

impl FilesystemSkillCatalog {
    pub(super) fn validate_skill_stage_token(value: &str) -> bool {
        let bytes = value.as_bytes();
        (1..=MAX_SKILL_STAGE_TOKEN_BYTES).contains(&bytes.len())
            && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
            && bytes[1..].iter().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'.' | b'_' | b'-')
            })
    }

    pub(super) fn normalize_skill_stages(
        raw: &[String],
    ) -> std::result::Result<Vec<String>, &'static str> {
        if raw.len() > MAX_SKILL_STAGES {
            return Err("skill.authoring.frontmatter.too_many_stages");
        }
        let mut stages = Vec::with_capacity(raw.len());
        for value in raw {
            let normalized = value.to_ascii_lowercase();
            if !Self::validate_skill_stage_token(&normalized) {
                return Err("skill.authoring.frontmatter.invalid_stage");
            }
            stages.push(normalized);
        }
        stages.sort();
        stages.dedup();
        Ok(stages)
    }

    pub(super) fn normalize_exclusive_group(
        raw: Option<String>,
    ) -> std::result::Result<Option<String>, &'static str> {
        let Some(raw) = raw else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }
        if !Self::validate_skill_stage_token(&raw) {
            return Err("skill.authoring.frontmatter.invalid_exclusive_group");
        }
        Ok(Some(raw))
    }
    pub(super) fn invalid_package(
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
                manifest_sha256: None,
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

    pub(super) fn split_frontmatter(raw: &str) -> Result<(String, String)> {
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

    pub(super) fn missing_required_fields(frontmatter: &SkillPackageFrontmatter) -> Vec<String> {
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

    pub(super) fn skill_authoring_issue(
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

    pub(super) fn is_valid_skill_stable_name(name: &str) -> bool {
        name.as_bytes()
            .first()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
            && zen_agent_domain::SkillName::parse(name).is_ok_and(|parsed| parsed.as_str() == name)
    }

    pub(super) fn is_known_skill_stable_name(name: &str) -> bool {
        // Older package scanners admitted a single trailing dot. This remains a
        // known identity for diagnostics and source coverage.
        Self::is_valid_skill_stable_name(name)
            || (name.len() <= zen_agent_domain::MAX_SKILL_NAME_BYTES
                && name
                    .strip_suffix('.')
                    .is_some_and(Self::is_valid_skill_stable_name))
    }

    pub(super) fn contains_secret_like_value(value: &str) -> bool {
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

    pub(super) fn add_manifest_value_issues(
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

    pub(super) fn add_manifest_authoring_issues(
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

    pub(super) fn legacy_json_package(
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
                manifest_sha256: None,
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

    pub(super) fn package_to_skill(package: SkillPackageDescriptor) -> SkillDescriptor {
        SkillDescriptor::static_context(
            package.metadata.name,
            package.metadata.description,
            package.context_blocks,
        )
    }
}
