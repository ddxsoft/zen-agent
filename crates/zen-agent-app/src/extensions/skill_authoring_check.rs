use std::sync::Arc;

use sha2::{Digest, Sha256};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAuthoringDiagnosticReasonCode, SkillAuthoringDiagnosticSeverity,
    SkillAuthoringDiagnostics, SkillAuthoringIssueCode, SkillAuthoringSeverity,
    SkillAuthoringSourceKind, SkillLinkedFileKind, SkillLinkedFileScanState,
    SkillPackageDescriptor, SkillPackageScanVerdict,
};
use zen_agent_ports::{ExtensionCatalogPort, SkillPackageCatalogSourceRevision};

use super::skill_authoring::{
    build_skill_authoring_check_snapshot, SkillAuthoringCheckSnapshot, SkillAuthoringIssueInput,
    SkillAuthoringSnapshotSafetyError, SkillAuthoringValidationError,
    ValidatedCheckSkillPackageRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillAuthoringCheckError {
    Validation(SkillAuthoringValidationError),
    NotFound {
        workspace_id: String,
        stable_name: String,
        next_action: SkillActionReasonCode,
    },
    CatalogReadFailed(String),
    SnapshotRejected(SkillAuthoringSnapshotSafetyError),
}

impl std::fmt::Display for SkillAuthoringCheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Validation(error) => write!(f, "skill authoring request is invalid: {error}"),
            Self::NotFound { stable_name, .. } => {
                write!(f, "skill package not found: {stable_name}")
            }
            Self::CatalogReadFailed(error) => {
                write!(f, "skill authoring catalog read failed: {error}")
            }
            Self::SnapshotRejected(error) => {
                write!(f, "skill authoring check snapshot rejected: {error}")
            }
        }
    }
}

impl std::error::Error for SkillAuthoringCheckError {}

pub(crate) struct FreshSkillAuthoringTruth {
    pub check: SkillAuthoringCheckSnapshot,
    pub package: SkillPackageDescriptor,
    #[allow(dead_code)] // loaded for call sites that also project diagnostics
    pub diagnostics: Option<SkillAuthoringDiagnostics>,
}

pub(crate) async fn load_skill_authoring_fresh_truth(
    catalog: Arc<dyn ExtensionCatalogPort>,
    request: ValidatedCheckSkillPackageRequest,
) -> Result<FreshSkillAuthoringTruth, SkillAuthoringCheckError> {
    let revisions = catalog
        .skill_package_catalog_source_revisions()
        .await
        .map_err(|error| SkillAuthoringCheckError::CatalogReadFailed(error.to_string()))?;
    let package = catalog
        .get_skill_package(request.name())
        .await
        .map_err(|error| SkillAuthoringCheckError::CatalogReadFailed(error.to_string()))?;
    let diagnostics = catalog
        .get_skill_authoring_diagnostics(request.name())
        .await
        .map_err(|error| SkillAuthoringCheckError::CatalogReadFailed(error.to_string()))?;

    let Some(package) = package else {
        return Err(SkillAuthoringCheckError::NotFound {
            workspace_id: request.workspace_id().to_owned(),
            stable_name: request.name().to_owned(),
            next_action: SkillActionReasonCode::CreateSkillPackage,
        });
    };

    let mut issues = issues_from_package(&package, request.name());
    if let Some(diagnostics) = &diagnostics {
        for issue in &diagnostics.issues {
            issues.push(SkillAuthoringIssueInput {
                severity: map_diagnostic_severity(issue.severity),
                code: map_diagnostic_reason(issue.reason_code),
                source_kind: source_kind_for_diagnostic(issue.reason_code),
                relative_source_path: safe_relative_source(issue.source.as_deref()),
                line: None,
                column: None,
                message: safe_message_or_redacted(&issue.message),
                next_action: SkillActionReasonCode::FixAuthoringIssues,
            });
        }
    }

    let check = build_skill_authoring_check_snapshot(
        request.workspace_id().to_owned(),
        request.name().to_owned(),
        catalog_fingerprint(&revisions),
        issues,
        SkillActionReasonCode::CheckSkillPackage,
    )
    .map_err(SkillAuthoringCheckError::SnapshotRejected)?;
    Ok(FreshSkillAuthoringTruth {
        check,
        package,
        diagnostics,
    })
}

pub async fn check_skill_package_fresh(
    catalog: Arc<dyn ExtensionCatalogPort>,
    request: ValidatedCheckSkillPackageRequest,
) -> Result<SkillAuthoringCheckSnapshot, SkillAuthoringCheckError> {
    load_skill_authoring_fresh_truth(catalog, request)
        .await
        .map(|truth| truth.check)
}

fn issues_from_package(
    package: &SkillPackageDescriptor,
    request_name: &str,
) -> Vec<SkillAuthoringIssueInput> {
    let mut issues = Vec::new();
    if package.metadata.name != request_name || !valid_stable_name(&package.metadata.name) {
        issues.push(issue(
            SkillAuthoringSeverity::Error,
            SkillAuthoringIssueCode::MetadataNameMismatch,
            SkillAuthoringSourceKind::SkillManifest,
            Some("SKILL.md".to_owned()),
            "Skill metadata name does not match the requested package.",
        ));
    }

    match package.scan.verdict {
        SkillPackageScanVerdict::Block => issues.push(issue(
            SkillAuthoringSeverity::Error,
            SkillAuthoringIssueCode::PathRejected,
            SkillAuthoringSourceKind::PackageState,
            None,
            "Catalog scan blocked this skill package.",
        )),
        SkillPackageScanVerdict::Warn => {
            if package
                .scan
                .reasons
                .iter()
                .any(|reason| reason.contains("script"))
            {
                issues.push(issue(
                    SkillAuthoringSeverity::Warning,
                    SkillAuthoringIssueCode::ScriptPresent,
                    SkillAuthoringSourceKind::LinkedFile,
                    None,
                    "A script-like file is present in the package.",
                ));
            } else {
                issues.push(issue(
                    SkillAuthoringSeverity::Warning,
                    SkillAuthoringIssueCode::Unknown(
                        "skill.authoring.attachability_warning".to_owned(),
                    ),
                    SkillAuthoringSourceKind::PackageState,
                    None,
                    "Catalog scan reported a warning for this package.",
                ));
            }
        }
        SkillPackageScanVerdict::Allow => {}
    }

    for linked_file in &package.linked_files {
        if linked_file.kind == SkillLinkedFileKind::Script
            || linked_file
                .reasons
                .iter()
                .any(|reason| reason.contains("script"))
        {
            issues.push(issue(
                SkillAuthoringSeverity::Warning,
                SkillAuthoringIssueCode::ScriptPresent,
                SkillAuthoringSourceKind::LinkedFile,
                Some(linked_file.relative_path.clone()),
                "A script-like file is present in the package.",
            ));
        }
        if linked_file.scan_state == SkillLinkedFileScanState::Block
            || linked_file.scan_state == SkillLinkedFileScanState::Warn
        {
            issues.push(issue(
                if linked_file.scan_state == SkillLinkedFileScanState::Block {
                    SkillAuthoringSeverity::Error
                } else {
                    SkillAuthoringSeverity::Warning
                },
                SkillAuthoringIssueCode::LinkedFileUnsafe,
                SkillAuthoringSourceKind::LinkedFile,
                Some(linked_file.relative_path.clone()),
                "A linked skill file failed catalog safety checks.",
            ));
        }
    }

    for name in &package.readiness.required_environment_variables {
        if std::env::var_os(name).is_none() {
            issues.push(readiness_issue(format!(
                "Required environment variable is missing: {name}."
            )));
        }
    }
    for name in &package.readiness.required_config_keys {
        issues.push(readiness_issue(format!(
            "Required config key is missing: {name}."
        )));
    }

    let has_stronger_error = issues
        .iter()
        .any(|issue| matches!(issue.severity, SkillAuthoringSeverity::Error));
    if !package.is_attachable && !has_stronger_error {
        issues.push(issue(
            SkillAuthoringSeverity::Warning,
            SkillAuthoringIssueCode::Unknown("skill.authoring.attachability_warning".to_owned()),
            SkillAuthoringSourceKind::PackageState,
            None,
            "Catalog reports this package is not attachable.",
        ));
    }

    let mut seen = std::collections::BTreeSet::new();
    issues.retain(|item| {
        seen.insert((
            item.severity.as_str().to_owned(),
            item.code.as_str().to_owned(),
            item.source_kind.as_str().to_owned(),
            item.relative_source_path.clone(),
            item.message.clone(),
        ))
    });
    issues
}

fn issue(
    severity: SkillAuthoringSeverity,
    code: SkillAuthoringIssueCode,
    source_kind: SkillAuthoringSourceKind,
    relative_source_path: Option<String>,
    message: impl Into<String>,
) -> SkillAuthoringIssueInput {
    SkillAuthoringIssueInput {
        severity,
        code,
        source_kind,
        relative_source_path,
        line: None,
        column: None,
        message: message.into(),
        next_action: SkillActionReasonCode::FixAuthoringIssues,
    }
}

fn readiness_issue(message: String) -> SkillAuthoringIssueInput {
    issue(
        SkillAuthoringSeverity::Warning,
        SkillAuthoringIssueCode::RequiredRuntimeMissing,
        SkillAuthoringSourceKind::Readiness,
        None,
        message,
    )
}

fn map_diagnostic_severity(value: SkillAuthoringDiagnosticSeverity) -> SkillAuthoringSeverity {
    match value {
        SkillAuthoringDiagnosticSeverity::Error => SkillAuthoringSeverity::Error,
        SkillAuthoringDiagnosticSeverity::Warning => SkillAuthoringSeverity::Warning,
        SkillAuthoringDiagnosticSeverity::Info => SkillAuthoringSeverity::Info,
    }
}

fn map_diagnostic_reason(value: SkillAuthoringDiagnosticReasonCode) -> SkillAuthoringIssueCode {
    match value {
        SkillAuthoringDiagnosticReasonCode::FileTooLarge
        | SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded
        | SkillAuthoringDiagnosticReasonCode::CatalogBudgetExceeded
        | SkillAuthoringDiagnosticReasonCode::PackageUnreadable
        | SkillAuthoringDiagnosticReasonCode::InvalidDescriptor
        | SkillAuthoringDiagnosticReasonCode::SourceCoverageUnknown
        | SkillAuthoringDiagnosticReasonCode::NonRegularFile => {
            SkillAuthoringIssueCode::Unknown(value.as_str().to_owned())
        }
        SkillAuthoringDiagnosticReasonCode::SkillMdMissing
        | SkillAuthoringDiagnosticReasonCode::SkillMdFrontmatterInvalid
        | SkillAuthoringDiagnosticReasonCode::SkillMetadataMissing
        | SkillAuthoringDiagnosticReasonCode::SkillDescriptionMissing
        | SkillAuthoringDiagnosticReasonCode::RequiredReferenceMissing => {
            SkillAuthoringIssueCode::MetadataMissing
        }
        SkillAuthoringDiagnosticReasonCode::SkillStableNameInvalid => {
            SkillAuthoringIssueCode::MetadataNameMismatch
        }
        SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe
        | SkillAuthoringDiagnosticReasonCode::LinkedFileOversized => {
            SkillAuthoringIssueCode::LinkedFileUnsafe
        }
        SkillAuthoringDiagnosticReasonCode::ScriptFilePresent => {
            SkillAuthoringIssueCode::ScriptPresent
        }
        SkillAuthoringDiagnosticReasonCode::ExecutableSecretValuePresent
        | SkillAuthoringDiagnosticReasonCode::ExecutableEnvValuePresent => {
            SkillAuthoringIssueCode::SecretLikeContent
        }
        SkillAuthoringDiagnosticReasonCode::ExecutableManifestInvalid
        | SkillAuthoringDiagnosticReasonCode::ExecutableManifestMissingToolMetadata
        | SkillAuthoringDiagnosticReasonCode::ExecutableEntrypointInvalid => {
            SkillAuthoringIssueCode::Unknown("skill.authoring.executable_manifest".to_owned())
        }
        SkillAuthoringDiagnosticReasonCode::ExecutableSandboxMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableApprovalHintMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableMaxResultBytesMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableCompactionRuleMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableTrustPolicyMissing => {
            SkillAuthoringIssueCode::RequiredRuntimeMissing
        }
        SkillAuthoringDiagnosticReasonCode::SkillLifecycleStateInvalid => {
            SkillAuthoringIssueCode::PathRejected
        }
        SkillAuthoringDiagnosticReasonCode::SkillAttachabilityUnclear => {
            SkillAuthoringIssueCode::Unknown("skill.authoring.attachability_warning".to_owned())
        }
    }
}

fn source_kind_for_diagnostic(
    value: SkillAuthoringDiagnosticReasonCode,
) -> SkillAuthoringSourceKind {
    match value {
        SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe
        | SkillAuthoringDiagnosticReasonCode::LinkedFileOversized
        | SkillAuthoringDiagnosticReasonCode::ScriptFilePresent => {
            SkillAuthoringSourceKind::LinkedFile
        }
        SkillAuthoringDiagnosticReasonCode::ExecutableSandboxMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableApprovalHintMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableMaxResultBytesMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableCompactionRuleMissing
        | SkillAuthoringDiagnosticReasonCode::ExecutableTrustPolicyMissing => {
            SkillAuthoringSourceKind::Readiness
        }
        SkillAuthoringDiagnosticReasonCode::SkillLifecycleStateInvalid
        | SkillAuthoringDiagnosticReasonCode::SkillAttachabilityUnclear => {
            SkillAuthoringSourceKind::PackageState
        }
        _ => SkillAuthoringSourceKind::SkillManifest,
    }
}

fn catalog_fingerprint(revisions: &[SkillPackageCatalogSourceRevision]) -> String {
    let mut hasher = Sha256::new();
    let mut parts = revisions
        .iter()
        .map(|revision| {
            format!(
                "{:?}|{}|{}",
                revision.source_kind, revision.root_label, revision.source_fingerprint
            )
        })
        .collect::<Vec<_>>();
    parts.sort();
    for part in parts {
        hasher.update(part.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn valid_stable_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && value.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '_' | '.')
        })
}

fn safe_relative_source(value: Option<&str>) -> Option<String> {
    let value = value?;
    if value.is_empty()
        || value.starts_with('/')
        || value.starts_with(r"\\")
        || value.contains('\\')
        || value.contains(':')
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        None
    } else {
        Some(value.to_owned())
    }
}

fn safe_message_or_redacted(value: &str) -> String {
    if value.is_empty()
        || value.len() > 256
        || contains_secret_like(value)
        || contains_absolute_path_like(value)
    {
        "Catalog diagnostic redacted for safety.".to_owned()
    } else {
        value.to_owned()
    }
}

fn contains_secret_like(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    [
        "api_key=",
        "access_token=",
        "refresh_token=",
        "secret=",
        "bearer ",
        "sk-",
    ]
    .iter()
    .any(|needle| value.contains(needle))
}

fn contains_absolute_path_like(value: &str) -> bool {
    value.split_whitespace().any(|token| {
        let token = token
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ')' | ']' | '}' | '"' | '\''));
        let bytes = token.as_bytes();
        token.starts_with('/')
            || token.starts_with(r"\\")
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/'))
    })
}
