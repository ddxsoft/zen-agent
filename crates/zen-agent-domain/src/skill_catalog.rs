use crate::{
    SkillLifecycleReadinessReasonCode, SkillPackageReadinessReasonCode, SkillPackageSourceKind,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{cmp::Ordering, fmt};

macro_rules! string_code {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $name { $($variant,)+ Unknown(String) }
        impl $name {
            pub fn as_str(&self) -> &str { match self { $(Self::$variant => $value,)+ Self::Unknown(value) => value } }
            fn from_string(value: String) -> Self { match value.as_str() { $($value => Self::$variant,)+ _ => Self::Unknown(value) } }
        }
        impl fmt::Display for $name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) } }
        impl Serialize for $name { fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error> where S: Serializer { serializer.serialize_str(self.as_str()) } }
        impl<'de> Deserialize<'de> for $name { fn deserialize<D>(deserializer: D) -> Result<Self, D::Error> where D: Deserializer<'de> { String::deserialize(deserializer).map(Self::from_string) } }
    };
}

string_code!(SkillReasonCode {
    PackageDisabled => "skill.catalog.package_disabled",
    ScanBlocked => "skill.catalog.scan_blocked",
    BudgetBlocked => "skill.catalog.budget_blocked",
    ScanWarning => "skill.catalog.scan_warning",
    SetupRequired => "skill.catalog.setup_required",
    RequiredToolMissing => "skill.catalog.required_tool_missing",
    RequiredRuntimeMissing => "skill.catalog.required_runtime_missing",
    LifecycleReviewNeeded => "skill.catalog.lifecycle_review_needed",
    NoActiveVersion => "skill.catalog.no_active_version",
    ActiveVersionReady => "skill.catalog.active_version_ready",
    RollbackAvailable => "skill.catalog.rollback_available",
    AuthoringDiagnosticsPresent => "skill.catalog.authoring_diagnostics_present",
    EffectivenessInsufficientData => "skill.catalog.effectiveness_insufficient_data",
    EffectivenessHealthy => "skill.effectiveness.healthy",
    EffectivenessNeedsReview => "skill.effectiveness.needs_review",
    EffectivenessConsiderDisable => "skill.effectiveness.consider_disable",
    EffectivenessNegativeRatioHigh => "skill.effectiveness.negative_ratio_high",
    EffectivenessOperatorUnhelpful => "skill.effectiveness.operator_unhelpful",
    EffectivenessOperatorNeedsReview => "skill.effectiveness.operator_needs_review",
    EffectivenessRepeatedSkip => "skill.effectiveness.repeated_skip",
    SourceShadowed => "skill.catalog.source_shadowed",
    RecommendationNameMatched => "skill.recommendation.name_matched",
    RecommendationTagMatched => "skill.recommendation.tag_matched",
    RecommendationCategoryMatched => "skill.recommendation.category_matched",
    RecommendationDescriptionMatched => "skill.recommendation.description_matched",
    RecommendationEffectivenessPositive => "skill.recommendation.effectiveness_positive",
    RecommendationEffectivenessNegative => "skill.recommendation.effectiveness_negative",
    RecommendationAlreadyActive => "skill.recommendation.already_active",
    RecommendationCatalogEmpty => "skill.recommendation.catalog_empty",
    RecommendationNoRelevantSkill => "skill.recommendation.no_relevant_skill",
    RecommendationFallbackSkipped => "skill.recommendation.fallback_skipped",
    RecommendationUnknownActiveSkill => "skill.recommendation.unknown_active_skill",
    RecommendationOmittedByLimit => "skill.recommendation.omitted_by_limit",
    AuthoringPathRejected => "skill.authoring.path_rejected",
    AuthoringValidationFailed => "skill.authoring.validation_failed",
    AuthoringSideEffectsNone => "skill.authoring.side_effects_none",
});
string_code!(SkillActionReasonCode {
    InspectPackage => "skill.catalog.inspect_package",
    EnablePackage => "skill.catalog.enable_package",
    CompleteSetup => "skill.catalog.complete_setup",
    ReviewLifecycle => "skill.catalog.review_lifecycle",
    InspectDiagnostics => "skill.catalog.inspect_diagnostics",
    UseActiveVersion => "skill.catalog.use_active_version",
    UseRecommendedSkill => "skill.recommendation.use_skill",
    KeepActiveSkill => "skill.recommendation.keep_active",
    NoReliableRecommendation => "skill.recommendation.no_reliable_recommendation",
    CreateSkillPackage => "skill.authoring.create_package",
    CheckSkillPackage => "skill.authoring.check_package",
    FixAuthoringIssues => "skill.authoring.fix_issues",
    DryRunSkillPackage => "skill.authoring.dry_run_package",
    GatherEffectivenessEvidence => "skill.effectiveness.gather_evidence",
    ReviewSkillEffectiveness => "skill.effectiveness.review",
    ConsiderDisableSkill => "skill.effectiveness.consider_disable",
    ContinueUsingSkill => "skill.effectiveness.continue_using",
});
string_code!(SkillAuthoringPosture {
    Pass => "skill.authoring.pass",
    Warnings => "skill.authoring.warnings",
    Blocked => "skill.authoring.blocked",
    Created => "skill.authoring.created",
    CreatedButValidationFailed => "skill.authoring.created_but_validation_failed",
});
string_code!(SkillAuthoringSimulationPosture {
    Attachable => "skill.authoring.simulation.attachable",
    SetupNeeded => "skill.authoring.simulation.setup_needed",
    Blocked => "skill.authoring.simulation.blocked",
    OverBudget => "skill.authoring.simulation.over_budget",
});
string_code!(SkillAuthoringBudgetPosture {
    WithinLimit => "skill.authoring.budget.within_limit",
    ExceedsLimit => "skill.authoring.budget.exceeds_limit",
});
string_code!(SkillAuthoringRequirementKind {
    Tool => "skill.authoring.requirement.tool",
    Toolset => "skill.authoring.requirement.toolset",
    Environment => "skill.authoring.requirement.environment",
    Config => "skill.authoring.requirement.config",
    Executable => "skill.authoring.requirement.executable",
    Mcp => "skill.authoring.requirement.mcp",
});
string_code!(SkillAuthoringWouldRequireKind {
    Readiness => "skill.authoring.would_require.readiness",
    Approval => "skill.authoring.would_require.approval",
    Sandbox => "skill.authoring.would_require.sandbox",
    Budget => "skill.authoring.would_require.budget",
});
string_code!(SkillAuthoringSeverity {
    Error => "skill.authoring.severity.error",
    Warning => "skill.authoring.severity.warning",
    Info => "skill.authoring.severity.info",
});
string_code!(SkillAuthoringSourceKind {
    Request => "skill.authoring.source.request",
    WorkspacePath => "skill.authoring.source.workspace_path",
    SkillManifest => "skill.authoring.source.skill_manifest",
    LinkedFile => "skill.authoring.source.linked_file",
    Readiness => "skill.authoring.source.readiness",
    PackageState => "skill.authoring.source.package_state",
    Simulation => "skill.authoring.source.simulation",
});
string_code!(SkillAuthoringIssueCode {
    InvalidName => "skill.authoring.invalid_name",
    InvalidDescription => "skill.authoring.invalid_description",
    InvalidCategory => "skill.authoring.invalid_category",
    InvalidTag => "skill.authoring.invalid_tag",
    TooManyTags => "skill.authoring.too_many_tags",
    EmptyPrompt => "skill.authoring.empty_prompt",
    PromptTooLarge => "skill.authoring.prompt_too_large",
    PathRejected => "skill.authoring.path_rejected",
    MetadataMissing => "skill.authoring.metadata_missing",
    MetadataNameMismatch => "skill.authoring.metadata_name_mismatch",
    LinkedFileUnsafe => "skill.authoring.linked_file_unsafe",
    SecretLikeContent => "skill.authoring.secret_like_content",
    ScriptPresent => "skill.authoring.script_present",
    RequiredToolMissing => "skill.authoring.required_tool_missing",
    RequiredRuntimeMissing => "skill.authoring.required_runtime_missing",
});
string_code!(SkillAvailability {
    Ready => "skill.catalog.ready",
    SetupNeeded => "skill.catalog.setup_needed",
    Blocked => "skill.catalog.blocked",
    Disabled => "skill.catalog.disabled",
    ReviewNeeded => "skill.catalog.review_needed",
});
string_code!(SkillRecommendationPosture {
    Recommended => "skill.recommendation.recommended",
    AlreadyActive => "skill.recommendation.already_active",
    SetupNeeded => "skill.recommendation.setup_needed",
    Blocked => "skill.recommendation.blocked",
});
string_code!(SkillDailyPlanMode {
    Focus => "skill.daily_plan.focus",
    Recommendation => "skill.daily_plan.recommendation",
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEntryIdentity {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
    pub stable_name: String,
}
impl Ord for SkillCatalogEntryIdentity {
    fn cmp(&self, other: &Self) -> Ordering {
        self.stable_name
            .cmp(&other.stable_name)
            .then_with(|| {
                source_precedence(&self.source_kind).cmp(&source_precedence(&other.source_kind))
            })
            .then_with(|| self.root_label.cmp(&other.root_label))
            .then_with(|| self.relative_package_path.cmp(&other.relative_package_path))
    }
}
impl PartialOrd for SkillCatalogEntryIdentity {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
fn source_precedence(kind: &SkillPackageSourceKind) -> u8 {
    match kind {
        SkillPackageSourceKind::Workspace => 0,
        SkillPackageSourceKind::Profile => 1,
        SkillPackageSourceKind::Static => 2,
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SkillAvailabilityEvaluationInput {
    pub package_disabled: bool,
    pub scan_blocked: bool,
    pub budget_blocked: bool,
    pub setup_required: bool,
    pub required_tool_missing: bool,
    pub required_runtime_missing: bool,
    pub lifecycle_review_needed: bool,
    pub no_active_version: bool,
    pub scan_warning: bool,
    pub authoring_diagnostics_present: bool,
    pub rollback_available: bool,
    pub effectiveness_insufficient_data: bool,
    pub source_shadowed: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAvailabilityEvaluation {
    pub availability: SkillAvailability,
    pub next_action: SkillActionReasonCode,
    pub reason_codes: Vec<SkillReasonCode>,
}

pub fn evaluate_skill_availability(
    input: SkillAvailabilityEvaluationInput,
) -> SkillAvailabilityEvaluation {
    let mut reason_codes = Vec::new();
    let (availability, next_action) = if input.package_disabled {
        reason_codes.push(SkillReasonCode::PackageDisabled);
        (
            SkillAvailability::Disabled,
            SkillActionReasonCode::EnablePackage,
        )
    } else if input.scan_blocked {
        reason_codes.push(SkillReasonCode::ScanBlocked);
        (
            SkillAvailability::Blocked,
            SkillActionReasonCode::InspectPackage,
        )
    } else if input.budget_blocked {
        reason_codes.push(SkillReasonCode::BudgetBlocked);
        (
            SkillAvailability::Blocked,
            SkillActionReasonCode::InspectPackage,
        )
    } else if input.setup_required || input.required_tool_missing || input.required_runtime_missing
    {
        if input.setup_required {
            reason_codes.push(SkillReasonCode::SetupRequired);
        }
        if input.required_tool_missing {
            reason_codes.push(SkillReasonCode::RequiredToolMissing);
        }
        if input.required_runtime_missing {
            reason_codes.push(SkillReasonCode::RequiredRuntimeMissing);
        }
        (
            SkillAvailability::SetupNeeded,
            SkillActionReasonCode::CompleteSetup,
        )
    } else if input.lifecycle_review_needed || input.no_active_version {
        if input.lifecycle_review_needed {
            reason_codes.push(SkillReasonCode::LifecycleReviewNeeded);
        }
        if input.no_active_version {
            reason_codes.push(SkillReasonCode::NoActiveVersion);
        }
        (
            SkillAvailability::ReviewNeeded,
            SkillActionReasonCode::ReviewLifecycle,
        )
    } else {
        reason_codes.push(SkillReasonCode::ActiveVersionReady);
        (
            SkillAvailability::Ready,
            SkillActionReasonCode::UseActiveVersion,
        )
    };
    if input.scan_warning {
        reason_codes.push(SkillReasonCode::ScanWarning);
    }
    if input.authoring_diagnostics_present {
        reason_codes.push(SkillReasonCode::AuthoringDiagnosticsPresent);
    }
    if input.rollback_available {
        reason_codes.push(SkillReasonCode::RollbackAvailable);
    }
    if input.effectiveness_insufficient_data {
        reason_codes.push(SkillReasonCode::EffectivenessInsufficientData);
    }
    if input.source_shadowed {
        reason_codes.push(SkillReasonCode::SourceShadowed);
    }
    SkillAvailabilityEvaluation {
        availability,
        next_action,
        reason_codes,
    }
}

pub fn catalog_reason_from_package_readiness(
    reason: SkillPackageReadinessReasonCode,
) -> SkillReasonCode {
    match reason {
        SkillPackageReadinessReasonCode::Ready
        | SkillPackageReadinessReasonCode::NotAttachable
        | SkillPackageReadinessReasonCode::PromptContextSourceOnly => {
            SkillReasonCode::ActiveVersionReady
        }
        SkillPackageReadinessReasonCode::SetupNeeded => SkillReasonCode::SetupRequired,
        SkillPackageReadinessReasonCode::Disabled => SkillReasonCode::PackageDisabled,
        SkillPackageReadinessReasonCode::BlockedScan => SkillReasonCode::ScanBlocked,
        SkillPackageReadinessReasonCode::WarnScan
        | SkillPackageReadinessReasonCode::ScriptWarning
        | SkillPackageReadinessReasonCode::UnsafeLinkedFile
        | SkillPackageReadinessReasonCode::OversizedLinkedFile => SkillReasonCode::ScanWarning,
        SkillPackageReadinessReasonCode::MissingRequiredTool
        | SkillPackageReadinessReasonCode::MissingRequiredToolset => {
            SkillReasonCode::RequiredToolMissing
        }
        SkillPackageReadinessReasonCode::PlatformMismatch => {
            SkillReasonCode::RequiredRuntimeMissing
        }
    }
}
pub fn catalog_reason_from_lifecycle(reason: SkillLifecycleReadinessReasonCode) -> SkillReasonCode {
    match reason {
        SkillLifecycleReadinessReasonCode::Ready => SkillReasonCode::ActiveVersionReady,
        SkillLifecycleReadinessReasonCode::NoActiveVersions => SkillReasonCode::NoActiveVersion,
        SkillLifecycleReadinessReasonCode::RollbackAvailable => SkillReasonCode::RollbackAvailable,
        SkillLifecycleReadinessReasonCode::ReviewNeeded => SkillReasonCode::LifecycleReviewNeeded,
    }
}
#[cfg(test)]
mod skill_recommendation_codes_tests {
    use super::{
        SkillActionReasonCode, SkillAuthoringIssueCode, SkillAuthoringPosture,
        SkillAuthoringSeverity, SkillAuthoringSourceKind, SkillReasonCode,
        SkillRecommendationPosture,
    };

    #[test]
    fn skill_recommendation_codes_have_stable_strings() {
        assert_eq!(
            SkillReasonCode::RecommendationNameMatched.as_str(),
            "skill.recommendation.name_matched"
        );
        assert_eq!(
            SkillReasonCode::RecommendationFallbackSkipped.as_str(),
            "skill.recommendation.fallback_skipped"
        );
        assert_eq!(
            SkillActionReasonCode::UseRecommendedSkill.as_str(),
            "skill.recommendation.use_skill"
        );
        assert_eq!(
            SkillRecommendationPosture::AlreadyActive.as_str(),
            "skill.recommendation.already_active"
        );
    }

    #[test]
    fn skill_recommendation_codes_preserve_unknown_values() {
        let reason: SkillReasonCode =
            serde_json::from_str("\"skill.recommendation.future_reason\"").unwrap();
        let posture: SkillRecommendationPosture =
            serde_json::from_str("\"skill.recommendation.future_posture\"").unwrap();

        assert_eq!(reason.as_str(), "skill.recommendation.future_reason");
        assert_eq!(posture.as_str(), "skill.recommendation.future_posture");
        assert_eq!(
            serde_json::to_string(&posture).unwrap(),
            "\"skill.recommendation.future_posture\""
        );
    }

    #[test]
    fn skill_authoring_codes_have_stable_strings() {
        assert_eq!(SkillAuthoringPosture::Pass.as_str(), "skill.authoring.pass");
        assert_eq!(
            SkillAuthoringPosture::CreatedButValidationFailed.as_str(),
            "skill.authoring.created_but_validation_failed"
        );
        assert_eq!(
            SkillAuthoringSeverity::Error.as_str(),
            "skill.authoring.severity.error"
        );
        assert_eq!(
            SkillAuthoringSourceKind::SkillManifest.as_str(),
            "skill.authoring.source.skill_manifest"
        );
        assert_eq!(
            SkillAuthoringIssueCode::InvalidName.as_str(),
            "skill.authoring.invalid_name"
        );
        assert_eq!(
            SkillReasonCode::AuthoringPathRejected.as_str(),
            "skill.authoring.path_rejected"
        );
        assert_eq!(
            SkillActionReasonCode::CreateSkillPackage.as_str(),
            "skill.authoring.create_package"
        );
    }

    #[test]
    fn skill_authoring_codes_preserve_unknown_values() {
        let posture: SkillAuthoringPosture =
            serde_json::from_str("\"skill.authoring.future_posture\"").unwrap();
        let issue: SkillAuthoringIssueCode =
            serde_json::from_str("\"skill.authoring.future_issue\"").unwrap();
        assert_eq!(posture.as_str(), "skill.authoring.future_posture");
        assert_eq!(issue.as_str(), "skill.authoring.future_issue");
        assert_eq!(
            serde_json::to_string(&issue).unwrap(),
            "\"skill.authoring.future_issue\""
        );
    }
}
