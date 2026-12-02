//! Stable text codes used by skill projections outside the protobuf transport.

use crate::control::*;

macro_rules! skill_codes {
    ($kind:ty { $($variant:ident => $code:literal),+ $(,)? }) => {
        impl $kind {
            pub fn from_code(code: &str) -> Option<Self> {
                match code {
                    $($code => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub fn code(self) -> &'static str {
                match self {
                    $(Self::$variant => $code,)+
                    Self::Unspecified => "unspecified",
                }
            }
        }
    };
}

skill_codes!(SkillSourceKind {
    Workspace => "workspace",
    Profile => "profile",
    Static => "static",
});

skill_codes!(SkillRuntimeStateKind {
    Enabled => "enabled",
    Disabled => "disabled",
});

skill_codes!(SkillScanVerdictKind {
    Allow => "allow",
    Warn => "warn",
    Block => "block",
});

skill_codes!(SkillEffectivenessPostureKind {
    InsufficientData => "insufficient_data",
    Healthy => "healthy",
    NeedsReview => "needs_review",
    ConsiderDisable => "consider_disable",
    Unavailable => "unavailable",
    Observed => "observed",
});

skill_codes!(SkillProposalDecisionKind {
    Accept => "accept",
    Reject => "reject",
});

skill_codes!(SkillFeedbackPolarityKind {
    Helpful => "skill.feedback.operator_helpful",
    Unhelpful => "skill.feedback.operator_unhelpful",
    NeedsReview => "skill.feedback.operator_needs_review",
});

skill_codes!(SkillUsageAction {
    Use => "use",
    Confirm => "confirm",
    Remove => "remove",
    Setup => "setup",
    Inspect => "inspect",
    ManageLifecycle => "manage_lifecycle",
    Refresh => "refresh",
    None => "none",
});
