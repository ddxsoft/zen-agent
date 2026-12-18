//! Normative v0.20.0 security vocabulary.
//!
//! These types describe enforceable authority contracts. They are intentionally
//! separate from the legacy descriptive `sandbox` and `approval` modules.

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde::{Deserialize, Deserializer, Serialize};

macro_rules! stable_security_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            pub fn parse_canonical(value: &str) -> Result<Self> {
                match value {
                    $($wire => Ok(Self::$variant),)+
                    _ => bail!(concat!("unknown ", stringify!($name), " value")),
                }
            }
        }
    };
}

stable_security_enum!(RiskClass {
    Read => "read",
    WorkspaceWrite => "workspace_write",
    ProcessExecute => "process_execute",
    Network => "network",
    Install => "install",
    Destructive => "destructive",
    CredentialAccess => "credential_access",
    HostElevation => "host_elevation",
});

stable_security_enum!(ApprovalMode {
    Allow => "allow",
    Approve => "approve",
    ApproveOnce => "approve_once",
    Deny => "deny",
});

stable_security_enum!(ApprovalScope {
    Once => "once",
    Session => "session",
    ExactRule => "exact_rule",
});

stable_security_enum!(ExecutionOrigin {
    LocalInteractive => "local_interactive",
    Acp => "acp",
    Channel => "channel",
    Scheduler => "scheduler",
    LocalExecutable => "local_executable",
    McpStdio => "mcp_stdio",
    RemoteHttp => "remote_http",
    RemoteSse => "remote_sse",
});

stable_security_enum!(BackendKind {
    BrokeredInProcess => "brokered_in_process",
    RemoteEgress => "remote_egress",
    Docker => "docker",
    WindowsNative => "windows_native",
    LinuxNative => "linux_native",
    HostElevated => "host_elevated",
});

stable_security_enum!(ExecutionMode {
    OneShot => "one_shot",
    ProcessSession => "process_session",
});

stable_security_enum!(ProcessOperationKind {
    OpaqueShell => "opaque_shell",
    ShellReadOnly => "shell_read_only",
    LocalSkillExecutable => "local_skill_executable",
    LocalPluginExecutable => "local_plugin_executable",
    McpStdioServer => "mcp_stdio_server",
    ManagedRuntimeVersionProbe => "managed_runtime_version_probe",
    ReadonlyGitQuery => "readonly_git_query",
    DocumentRender => "document_render",
    ConstrainedSnapshotBuild => "constrained_snapshot_build",
    ConstrainedSnapshotTest => "constrained_snapshot_test",
    SessionContainerProgram => "session_container_program",
    FixedProgram => "fixed_program",
});

stable_security_enum!(ElevatedOperationKind {
    PrepullSandboxImage => "prepull_sandbox_image",
    InstallSandboxPrerequisite => "install_sandbox_prerequisite",
    RepairSandboxState => "repair_sandbox_state",
});

impl ApprovalMode {
    /// Joins two decisions using the explicit security precedence. Enum order is
    /// deliberately not consulted.
    pub const fn restrictive_join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Deny, _) | (_, Self::Deny) => Self::Deny,
            (Self::ApproveOnce, _) | (_, Self::ApproveOnce) => Self::ApproveOnce,
            (Self::Approve, _) | (_, Self::Approve) => Self::Approve,
            (Self::Allow, Self::Allow) => Self::Allow,
        }
    }

    pub const fn legal_scopes(self) -> &'static [ApprovalScope] {
        const NONE: &[ApprovalScope] = &[];
        const ONCE: &[ApprovalScope] = &[ApprovalScope::Once];
        const REUSABLE: &[ApprovalScope] = &[
            ApprovalScope::Once,
            ApprovalScope::Session,
            ApprovalScope::ExactRule,
        ];

        match self {
            Self::Allow | Self::Deny => NONE,
            Self::Approve => REUSABLE,
            Self::ApproveOnce => ONCE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RiskAssessment {
    classes: BTreeSet<RiskClass>,
    reason_codes: Vec<String>,
}

impl<'de> Deserialize<'de> for RiskAssessment {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            classes: BTreeSet<RiskClass>,
            reason_codes: Vec<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        Self::new(wire.classes, wire.reason_codes).map_err(serde::de::Error::custom)
    }
}

impl RiskAssessment {
    pub fn new<C, R, S>(classes: C, reason_codes: R) -> Result<Self>
    where
        C: IntoIterator<Item = RiskClass>,
        R: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let classes = classes.into_iter().collect::<BTreeSet<_>>();
        if classes.is_empty() {
            bail!("risk assessment must contain at least one risk class");
        }

        let mut reason_codes = reason_codes
            .into_iter()
            .map(Into::into)
            .collect::<Vec<String>>();
        for code in &reason_codes {
            if code.is_empty()
                || code.len() > 128
                || code.trim() != code
                || code.chars().any(char::is_control)
            {
                bail!("risk reason code must be trimmed, control-free, and 1..=128 bytes");
            }
        }
        reason_codes.sort_unstable();
        reason_codes.dedup();

        Ok(Self {
            classes,
            reason_codes,
        })
    }

    pub fn classes(&self) -> &BTreeSet<RiskClass> {
        &self.classes
    }

    pub fn reason_codes(&self) -> &[String] {
        &self.reason_codes
    }

    pub fn resolve(&self, rule: impl Fn(RiskClass) -> ApprovalMode) -> ApprovalMode {
        self.classes
            .iter()
            .copied()
            .map(rule)
            .fold(ApprovalMode::Allow, ApprovalMode::restrictive_join)
    }
}

/// Orthogonal approver authority dimension, distinct from policy decision and
/// authorization scope. `OrgAdmin` is intentionally absent because organization
/// administration never substitutes for owner or project-maintainer review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproverAuthorityLevel {
    None,
    SelfOwner,
    ProjectMaintainer,
}

impl ApproverAuthorityLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::SelfOwner => "self_owner",
            Self::ProjectMaintainer => "project_maintainer",
        }
    }

    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "none" => Ok(Self::None),
            "self_owner" => Ok(Self::SelfOwner),
            "project_maintainer" => Ok(Self::ProjectMaintainer),
            _ => bail!("unknown ApproverAuthorityLevel value"),
        }
    }
}

/// Effective caller role relative to the target session/task/project when
/// evaluating the normative Role × Risk × Scope approval authorization matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApprovalSubjectRole {
    LocalSingleUser,
    OwnerMember,
    NonOwnerMember,
    OwnerDeveloper,
    NonOwnerDeveloper,
    OwnerProjectMaintainer,
    DistinctProjectMaintainer,
    OtherProjectMaintainer,
    OrgAdmin,
    DelegatedActor,
    DisabledUser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalMatrixVerdict {
    Authorized,
    Deny(&'static str),
}

/// Normative Role × Risk × Scope matrix evaluator.
///
/// Guarantees:
/// - Policy `Deny` always overrides `Allow`/`RequireApproval`.
/// - Empty risk classes fail closed.
/// - `CredentialAccess` and `HostElevation` are never approvable in runtime.
/// - `Network`, `Install`, and `Destructive` are strictly `Once`-only.
/// - `SensitiveShared` / `ProjectMaintainer` route requires a distinct enabled
///   project maintainer (`DistinctProjectMaintainer`) with `Once` scope only;
///   self-approval, org admin, developers, other-project maintainers, delegated
///   actors, and disabled users are denied.
/// - `SelfApproval` route requires the active owner (`LocalSingleUser` or
///   `Owner*`); non-owners, org admins, delegated actors, and disabled users
///   are denied.
/// - `ExecuteProcess` allows `Once` or `Session` (never `ExactRule`).
pub fn evaluate_role_risk_scope_matrix(
    role: ApprovalSubjectRole,
    risk_classes: &BTreeSet<RiskClass>,
    tool_risk: Option<crate::ToolRiskClass>,
    requested_scope: ApprovalScope,
    policy_outcome: crate::PolicyDecisionOutcome,
    approver_route: crate::ApproverRoute,
) -> ApprovalMatrixVerdict {
    if policy_outcome == crate::PolicyDecisionOutcome::Deny {
        return ApprovalMatrixVerdict::Deny("policy.denied");
    }
    if risk_classes.is_empty() {
        return ApprovalMatrixVerdict::Deny("approval.risk_classes_empty");
    }
    if risk_classes.contains(&RiskClass::CredentialAccess) {
        return ApprovalMatrixVerdict::Deny("approval.credential_access_denied");
    }
    if risk_classes.contains(&RiskClass::HostElevation) {
        return ApprovalMatrixVerdict::Deny("sandbox.host_elevation.unavailable_v0200");
    }
    if matches!(
        role,
        ApprovalSubjectRole::DelegatedActor | ApprovalSubjectRole::DisabledUser
    ) {
        return ApprovalMatrixVerdict::Deny("team.approval.denied");
    }

    // Scope ceiling from fine-grained RiskClass and R0-R4 ToolRiskClass.
    let strictly_once = risk_classes.iter().any(|risk| {
        matches!(
            risk,
            RiskClass::Network | RiskClass::Install | RiskClass::Destructive
        )
    }) || matches!(
        tool_risk,
        Some(crate::ToolRiskClass::ExternalMutation | crate::ToolRiskClass::SensitiveShared)
    ) || approver_route == crate::ApproverRoute::ProjectMaintainer;

    if strictly_once && requested_scope != ApprovalScope::Once {
        return ApprovalMatrixVerdict::Deny("approval.scope.once_required");
    }
    if (risk_classes.contains(&RiskClass::ProcessExecute)
        || tool_risk == Some(crate::ToolRiskClass::ExecuteProcess))
        && requested_scope == ApprovalScope::ExactRule
    {
        return ApprovalMatrixVerdict::Deny("approval.scope.exact_rule_forbidden");
    }

    // Approver authority level check.
    let requires_maintainer = approver_route == crate::ApproverRoute::ProjectMaintainer
        || tool_risk == Some(crate::ToolRiskClass::SensitiveShared);
    if requires_maintainer {
        if approver_route != crate::ApproverRoute::ProjectMaintainer {
            return ApprovalMatrixVerdict::Deny("approval.route_policy_invalid");
        }
        return match role {
            ApprovalSubjectRole::DistinctProjectMaintainer => ApprovalMatrixVerdict::Authorized,
            ApprovalSubjectRole::OwnerMember
            | ApprovalSubjectRole::OwnerDeveloper
            | ApprovalSubjectRole::OwnerProjectMaintainer => {
                ApprovalMatrixVerdict::Deny("team.approval.self_forbidden")
            }
            _ => ApprovalMatrixVerdict::Deny("team.approval.maintainer_required"),
        };
    }

    match role {
        ApprovalSubjectRole::LocalSingleUser
        | ApprovalSubjectRole::OwnerMember
        | ApprovalSubjectRole::OwnerDeveloper
        | ApprovalSubjectRole::OwnerProjectMaintainer => ApprovalMatrixVerdict::Authorized,
        _ => ApprovalMatrixVerdict::Deny("team.approval.denied"),
    }
}
