use super::*;

impl FilesystemSkillCatalog {
    pub(super) fn build_skill_authoring_diagnostics(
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

        if (!Self::is_valid_skill_stable_name(&package.metadata.name)
            && !package.metadata.name.starts_with("invalid:"))
            || package
                .scan
                .reasons
                .iter()
                .any(|reason| reason == INVALID_STABLE_NAME_REASON)
        {
            let source = match package.format {
                SkillPackageFormat::DirectorySkillPackage => "SKILL.md".to_owned(),
                _ => package_path.clone(),
            };
            issues.push(Self::skill_authoring_issue(
                SkillAuthoringDiagnosticSeverity::Error,
                SkillAuthoringDiagnosticReasonCode::SkillStableNameInvalid,
                Some(source),
                "Skill package name is not a valid stable local skill name.",
                "Use up to 128 lowercase ASCII letters, digits, hyphens, underscores, or dots. Start with a letter or digit and avoid consecutive dots. The name cannot end with a dot.",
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
            } else if reason == "invalid required reference path" {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::RequiredReferenceMissing,
                    None,
                    "Skill package declares an invalid required reference path.",
                    "Specify a non-empty, safely readable relative path within the package.",
                ));
            } else if let Some(required_path) = reason.strip_prefix("missing required reference: ")
            {
                issues.push(Self::skill_authoring_issue(
                    SkillAuthoringDiagnosticSeverity::Error,
                    SkillAuthoringDiagnosticReasonCode::RequiredReferenceMissing,
                    Some(required_path.to_owned()),
                    "Skill package declares a required reference that is missing or not safely readable.",
                    "Restore the required reference under references/, templates/, or an allowlisted contract path.",
                ));
            } else if (reason.contains("symlink")
                || reason.contains("prompt injection pattern")
                || reason.contains("invalid JSON"))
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
                    || reason.contains("invalid JSON")
                    || reason == "unsafe linked file path"
                    || reason.contains("invalid UTF-8")
                    || reason.contains("unreadable linked file")
                {
                    issues.push(Self::skill_authoring_issue(
                        SkillAuthoringDiagnosticSeverity::Error,
                        SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe,
                        zen_agent_domain::is_valid_skill_reference_path(&linked_file.relative_path)
                            .then(|| linked_file.relative_path.clone()),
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
