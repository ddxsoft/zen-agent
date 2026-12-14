//! Persistable approval authority lifecycle contracts for v0.20.0 M3.

use std::collections::BTreeSet;
use std::fmt;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    canonical_bytes, ApprovalScope, ApprovalTtlPolicy, BackendKind, CanonicalInteger,
    CanonicalJsonValue, ExecutionIdentity, ExecutionOrigin, GrantScope, LeaseNonce,
    LeaseOwnerToken, PreparedEvidenceRecord, RiskClass, SecurityDigest, SessionId, TaskId,
};

pub const APPROVAL_AUTHORITY_SCHEMA_REVISION: u16 = 1;
pub const APPROVAL_AUTHORITY_RUNTIME_EPOCH: &str = "v0.20.0-m6";
pub const MAX_APPROVAL_SUMMARY_FIELD_BYTES: usize = 2048;
pub const MAX_APPROVAL_PRESENTATION_BYTES: usize = 16_384;
pub const MAX_APPROVAL_ACTOR_BYTES: usize = 256;
pub const MAX_APPROVAL_NOTE_BYTES: usize = 2048;
pub const MAX_APPROVAL_REASON_CODE_BYTES: usize = 128;
pub const MAX_APPROVAL_IDENTITY_BYTES: usize = 1024;
pub const MAX_APPROVAL_TOOL_NAME_BYTES: usize = 128;
pub const MAX_APPROVAL_REASON_CODES: usize = 32;

macro_rules! stable_state {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}

stable_state!(ApprovalRequestLifecycle {
    Pending,
    Approved,
    Denied,
    Expired,
    Stale,
    Orphaned,
    Consumed
});
stable_state!(ApprovalGrantState {
    Active,
    Revoked,
    Expired
});
stable_state!(ExecutionAuditState {
    Intent,
    Prepared,
    Starting,
    Running,
    Succeeded,
    Failed,
    Aborted,
    StartAmbiguous
});
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionEffectKind {
    SandboxProcess,
    BrokeredOutputApply,
}

impl ExecutionEffectKind {
    pub const fn as_sql_label(self) -> &'static str {
        match self {
            Self::SandboxProcess => "SANDBOX_PROCESS",
            Self::BrokeredOutputApply => "BROKERED_OUTPUT_APPLY",
        }
    }

    pub fn parse_sql_label(value: &str) -> Result<Self> {
        match value {
            "SANDBOX_PROCESS" => Ok(Self::SandboxProcess),
            "BROKERED_OUTPUT_APPLY" => Ok(Self::BrokeredOutputApply),
            _ => bail!("invalid execution effect kind"),
        }
    }
}
stable_state!(AuditBreakerHealth {
    Unknown,
    Open,
    Closed
});
stable_state!(AuditIncidentState {
    Unresolved,
    Resolved
});

impl ApprovalRequestLifecycle {
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Pending,
                Self::Approved | Self::Denied | Self::Expired | Self::Stale | Self::Orphaned
            ) | (
                Self::Approved,
                Self::Consumed | Self::Expired | Self::Stale | Self::Orphaned
            )
        )
    }
}

impl ApprovalGrantState {
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!((self, next), (Self::Active, Self::Revoked | Self::Expired))
    }
}

impl ExecutionAuditState {
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Intent, Self::Prepared | Self::Aborted)
                | (Self::Prepared, Self::Starting | Self::Aborted)
                | (
                    Self::Starting,
                    Self::Running | Self::Failed | Self::Aborted | Self::StartAmbiguous
                )
                | (
                    Self::Running,
                    Self::Succeeded | Self::Failed | Self::Aborted
                )
        )
    }

    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Aborted | Self::StartAmbiguous
        )
    }
}

impl AuditIncidentState {
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!((self, next), (Self::Unresolved, Self::Resolved))
    }
}

macro_rules! uuid_identity {
    ($name:ident, $label:literal) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            pub fn parse(value: &str) -> Result<Self> {
                let parsed = Uuid::parse_str(value)?;
                if parsed.hyphenated().to_string() != value {
                    bail!(concat!($label, " must be a lowercase hyphenated UUID"));
                }
                Ok(Self(parsed))
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}", self.0.hyphenated())
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(&self.to_string())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::parse(&value).map_err(serde::de::Error::custom)
            }
        }
    };
}

uuid_identity!(ScopedApprovalRequestId, "scoped approval request identity");
uuid_identity!(ApprovalGrantId, "approval grant identity");
uuid_identity!(ApprovalAuditEventId, "approval audit event identity");
uuid_identity!(ExecutionAuditEventId, "execution audit event identity");
uuid_identity!(AuditBreakerIncidentId, "audit breaker incident identity");

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedactedApprovalSummary {
    pub safe_action: String,
    pub argument_shape_json: String,
    pub mount_summary_json: String,
    pub network_summary_json: String,
    pub resource_summary_json: String,
    pub environment_names_json: String,
}

impl RedactedApprovalSummary {
    pub fn new(
        safe_action: impl Into<String>,
        argument_shape_json: impl Into<String>,
        mount_summary_json: impl Into<String>,
        network_summary_json: impl Into<String>,
        resource_summary_json: impl Into<String>,
        environment_names_json: impl Into<String>,
    ) -> Result<Self> {
        let summary = Self {
            safe_action: safe_action.into(),
            argument_shape_json: argument_shape_json.into(),
            mount_summary_json: mount_summary_json.into(),
            network_summary_json: network_summary_json.into(),
            resource_summary_json: resource_summary_json.into(),
            environment_names_json: environment_names_json.into(),
        };
        for (label, value) in [
            ("safe action", summary.safe_action.as_str()),
            ("argument shape", summary.argument_shape_json.as_str()),
            ("mount summary", summary.mount_summary_json.as_str()),
            ("network summary", summary.network_summary_json.as_str()),
            ("resource summary", summary.resource_summary_json.as_str()),
            ("environment names", summary.environment_names_json.as_str()),
        ] {
            validate_text(label, value, MAX_APPROVAL_SUMMARY_FIELD_BYTES)?;
        }
        Ok(summary)
    }

    pub fn from_reusable_grant(grant: &GrantScope) -> Result<Self> {
        let input = grant.input();
        let mut argument_fields = vec![
            (
                "allowed_tool_family_digest".to_owned(),
                canonical_string(input.allowed_tool_family_digest.as_str()),
            ),
            (
                "approval_ceiling".to_owned(),
                canonical_string(input.approval_ceiling.as_str()),
            ),
            (
                "authorization_root".to_owned(),
                input.authorization_root.to_canonical_value(),
            ),
            (
                "backend_trust_revision".to_owned(),
                canonical_string(&input.backend_trust_revision),
            ),
            (
                "brokered_writeback".to_owned(),
                CanonicalJsonValue::Bool(input.brokered_writeback),
            ),
            (
                "policy_revision".to_owned(),
                canonical_string(&input.policy_revision),
            ),
            (
                "schema_revision".to_owned(),
                CanonicalJsonValue::Integer(CanonicalInteger::new(i64::from(
                    input.schema_revision,
                ))?),
            ),
            ("scope".to_owned(), canonical_string(input.scope.as_str())),
            (
                "workspace_id".to_owned(),
                canonical_string(&input.workspace_id),
            ),
        ];
        if let Some(value) = &input.session_id {
            argument_fields.push(("session_id".to_owned(), canonical_string(value)));
        }
        if let Some(value) = input.process_operation {
            argument_fields.push((
                "process_operation".to_owned(),
                canonical_string(value.as_str()),
            ));
            if value == crate::ProcessOperationKind::SessionContainerProgram {
                argument_fields.push(("grant_expires_at".to_owned(), canonical_string(
                    input.expires_at.format(&time::format_description::well_known::Rfc3339)?,
                )));
            }
        }
        if let Some(value) = &input.process_executable {
            argument_fields.push(("process_executable".to_owned(), value.to_canonical_value()));
        }
        if let Some(value) = &input.process_contract_digest {
            argument_fields.push((
                "process_contract_digest".to_owned(),
                canonical_string(value.as_str()),
            ));
        }
        if let Some(value) = &input.normalized_action_digest {
            argument_fields.push((
                "normalized_action_digest".to_owned(),
                canonical_string(value.as_str()),
            ));
        }

        Self::new(
            &input.allowed_tool_family,
            canonical_text(&CanonicalJsonValue::Object(argument_fields))?,
            if input.process_operation == Some(crate::ProcessOperationKind::SessionContainerProgram) {
                "[{\"target\":\"/workspace\",\"access\":\"read_write\"}]".to_owned()
            } else { canonical_text(&CanonicalJsonValue::Array(
                input
                    .mount_ceiling
                    .iter()
                    .map(|mount| mount.to_canonical_value())
                    .collect(),
            ))? },
            canonical_text(&CanonicalJsonValue::Object(vec![(
                "mode".to_owned(),
                canonical_string(input.network_ceiling.as_str()),
            )]))?,
            canonical_text(&input.resource_ceiling.to_canonical_value())?,
            canonical_text(&CanonicalJsonValue::Object(vec![
                (
                    "secret_references".to_owned(),
                    CanonicalJsonValue::Array(
                        input
                            .environment_ceiling
                            .secret_references()
                            .iter()
                            .map(canonical_string)
                            .collect(),
                    ),
                ),
                (
                    "variable_names".to_owned(),
                    CanonicalJsonValue::Array(
                        input
                            .environment_ceiling
                            .variable_names()
                            .iter()
                            .map(canonical_string)
                            .collect(),
                    ),
                ),
            ]))?,
        )
    }
}

impl fmt::Debug for RedactedApprovalSummary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RedactedApprovalSummary")
            .field("safe_action", &"[REDACTED]")
            .field("argument_shape_json", &"[REDACTED]")
            .field("mount_summary_json", &"[REDACTED]")
            .field("network_summary_json", &"[REDACTED]")
            .field("resource_summary_json", &"[REDACTED]")
            .field("environment_names_json", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalPresentationV1 {
    pub schema_revision: u16,
    pub execution_summary: RedactedApprovalSummary,
    pub reusable_scope_summary: Option<RedactedApprovalSummary>,
}

impl ApprovalPresentationV1 {
    pub fn from_exact_binding(
        tool_name: &str,
        execution_plan_digest: &SecurityDigest,
        reusable: Option<&GrantScope>,
    ) -> Result<Self> {
        let presentation = Self {
            schema_revision: 1,
            execution_summary: RedactedApprovalSummary::new(
                tool_name,
                canonical_text(&CanonicalJsonValue::Object(vec![(
                    "execution_plan_digest".to_owned(),
                    canonical_string(execution_plan_digest.as_str()),
                )]))?,
                "[]",
                "{}",
                "{}",
                "{}",
            )?,
            reusable_scope_summary: reusable
                .map(RedactedApprovalSummary::from_reusable_grant)
                .transpose()?,
        };
        presentation.validate()?;
        Ok(presentation)
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema_revision != 1 {
            bail!("approval presentation revision or aggregate size is invalid");
        }
        for summary in
            std::iter::once(&self.execution_summary).chain(self.reusable_scope_summary.iter())
        {
            RedactedApprovalSummary::new(
                &summary.safe_action,
                &summary.argument_shape_json,
                &summary.mount_summary_json,
                &summary.network_summary_json,
                &summary.resource_summary_json,
                &summary.environment_names_json,
            )?;
        }
        if serde_json::to_vec(self)?.len() > MAX_APPROVAL_PRESENTATION_BYTES {
            bail!("approval presentation exceeds aggregate ceiling");
        }
        Ok(())
    }

    pub fn validate_exact_binding(&self, tool_name: &str, digest: &SecurityDigest) -> Result<()> {
        self.validate()?;
        let shape: serde_json::Value =
            serde_json::from_str(&self.execution_summary.argument_shape_json)?;
        if self.execution_summary.safe_action != tool_name
            || shape
                .get("execution_plan_digest")
                .and_then(serde_json::Value::as_str)
                != Some(digest.as_str())
        {
            bail!("exact approval presentation does not match execution binding");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproverRoute {
    #[serde(rename = "self")]
    SelfApproval,
    ProjectMaintainer,
}

impl ApproverRoute {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelfApproval => "self",
            Self::ProjectMaintainer => "project_maintainer",
        }
    }

    pub fn from_persistence(value: &str) -> Result<Self> {
        match value {
            "self" => Ok(Self::SelfApproval),
            "project_maintainer" => Ok(Self::ProjectMaintainer),
            _ => bail!("approval.route_unknown"),
        }
    }

    pub const fn authority_level(self) -> crate::ApproverAuthorityLevel {
        match self {
            Self::SelfApproval => crate::ApproverAuthorityLevel::SelfOwner,
            Self::ProjectMaintainer => crate::ApproverAuthorityLevel::ProjectMaintainer,
        }
    }
}

/// Typed `v0.28.0` `trusted_session` binding persisted with an auto-approved
/// scoped approval decision (spec §4.4). Only the trust identity and the digests
/// that bind it to the exact run are recorded; no argv, secret, or output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedSessionApprovalBinding {
    pub trust_id: String,
    pub trust_policy_revision: String,
    pub runtime_epoch: String,
    pub program_registry_digest: SecurityDigest,
    pub executable_sha256: SecurityDigest,
    pub run_approval_digest: SecurityDigest,
}

impl TrustedSessionApprovalBinding {
    pub fn validate(&self) -> Result<()> {
        validate_text(
            "trust id",
            self.trust_id.as_str(),
            MAX_APPROVAL_IDENTITY_BYTES,
        )?;
        validate_text(
            "trust policy revision",
            self.trust_policy_revision.as_str(),
            MAX_APPROVAL_IDENTITY_BYTES,
        )?;
        validate_text(
            "trust runtime epoch",
            self.runtime_epoch.as_str(),
            MAX_APPROVAL_IDENTITY_BYTES,
        )?;
        Ok(())
    }

    pub fn to_persistence_json(&self) -> Result<String> {
        self.validate()?;
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_persistence_json(raw: &str) -> Result<Self> {
        let binding: Self =
            serde_json::from_str(raw).map_err(|_| anyhow!("approval.trust_binding_invalid"))?;
        binding.validate()?;
        Ok(binding)
    }
}

#[derive(Debug, Clone)]
pub struct ScopedApprovalRequestRecord {
    pub request_id: ScopedApprovalRequestId,
    pub requested_execution_id: ExecutionIdentity,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub turn_id: String,
    pub tool_call_id: String,
    pub origin: ExecutionOrigin,
    pub operator_routing_identity: String,
    pub approver_route: ApproverRoute,
    pub target_project_id: Option<crate::ProjectId>,
    pub tool_name: String,
    pub tool_descriptor_digest: SecurityDigest,
    pub risk_classes: BTreeSet<RiskClass>,
    pub reason_codes: BTreeSet<String>,
    pub summary: ApprovalPresentationV1,
    pub backend: BackendKind,
    pub execution_plan_digest: SecurityDigest,
    pub candidate_grant_scope_digest: Option<SecurityDigest>,
    pub candidate_grant_scope_json: Option<String>,
    pub requested_scope: ApprovalScope,
    pub legal_scopes: BTreeSet<ApprovalScope>,
    pub effective_scope: Option<ApprovalScope>,
    pub policy_revision: String,
    pub state: ApprovalRequestLifecycle,
    pub expires_at: OffsetDateTime,
    pub decision_actor: Option<String>,
    pub decision_note: Option<String>,
    /// Present only when a `trusted_session` grant auto-approved this request.
    pub trust_binding: Option<TrustedSessionApprovalBinding>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ScopedApprovalRequestRecord {
    pub fn validate(&self, ttl_policy: &ApprovalTtlPolicy) -> Result<()> {
        for (label, value, max) in [
            (
                "turn identity",
                self.turn_id.as_str(),
                MAX_APPROVAL_IDENTITY_BYTES,
            ),
            (
                "tool call identity",
                self.tool_call_id.as_str(),
                MAX_APPROVAL_IDENTITY_BYTES,
            ),
            (
                "operator routing identity",
                self.operator_routing_identity.as_str(),
                MAX_APPROVAL_IDENTITY_BYTES,
            ),
            (
                "tool name",
                self.tool_name.as_str(),
                MAX_APPROVAL_TOOL_NAME_BYTES,
            ),
            (
                "policy revision",
                self.policy_revision.as_str(),
                MAX_APPROVAL_IDENTITY_BYTES,
            ),
        ] {
            validate_text(label, value, max)?;
        }
        validate_reason_codes(&self.reason_codes)?;
        if (self.approver_route == ApproverRoute::SelfApproval && self.target_project_id.is_some())
            || (self.approver_route == ApproverRoute::ProjectMaintainer
                && (self.target_project_id.is_none()
                    || self.legal_scopes != BTreeSet::from([ApprovalScope::Once])
                    || self.requested_scope != ApprovalScope::Once
                    || self.candidate_grant_scope_json.is_some()))
        {
            bail!("approval.route_binding_invalid");
        }
        self.summary
            .validate_exact_binding(&self.tool_name, &self.execution_plan_digest)?;
        validate_optional_text(
            "decision actor",
            self.decision_actor.as_deref(),
            MAX_APPROVAL_ACTOR_BYTES,
        )?;
        validate_optional_text(
            "decision note",
            self.decision_note.as_deref(),
            MAX_APPROVAL_NOTE_BYTES,
        )?;
        if let Some(binding) = self.trust_binding.as_ref() {
            binding.validate()?;
        }
        if self.risk_classes.is_empty() || self.legal_scopes.is_empty() {
            bail!("request risk classes and legal scopes must not be empty");
        }
        if self.created_at > self.updated_at || self.expires_at <= self.created_at {
            bail!("request timestamps are invalid");
        }
        if self.expires_at
            > self.created_at + time::Duration::seconds(ttl_policy.request_ttl_seconds() as i64)
        {
            bail!("request expiry exceeds current TTL");
        }
        match (
            &self.candidate_grant_scope_json,
            &self.candidate_grant_scope_digest,
        ) {
            (None, None) => {
                if self.summary.reusable_scope_summary.is_some()
                    || self.legal_scopes != BTreeSet::from([ApprovalScope::Once])
                {
                    bail!("presentation cannot advertise an absent reusable candidate");
                }
            }
            (Some(json), Some(expected)) => {
                let grant = GrantScope::from_persistence_json(json, self.created_at, ttl_policy)?;
                let input = grant.input();
                let session_id = self.session_id.0.to_string();
                if grant.grant_scope_digest() != expected
                    || (self.requested_scope != ApprovalScope::Once
                        && grant.scope() != self.requested_scope)
                    || self.legal_scopes != BTreeSet::from([ApprovalScope::Once, grant.scope()])
                    || input.policy_revision != self.policy_revision
                    || input.session_id.as_deref() != Some(session_id.as_str())
                    || input.allowed_tool_family != if input.process_operation == Some(crate::ProcessOperationKind::SessionContainerProgram) {
                        crate::session_program_family(&self.tool_name)
                    } else { self.tool_name.clone() }
                    || input.allowed_tool_family_digest != self.tool_descriptor_digest
                    || input.allowed_risk_classes != self.risk_classes
                    || input.backend != self.backend
                    || Some(RedactedApprovalSummary::from_reusable_grant(&grant)?)
                        != self.summary.reusable_scope_summary
                {
                    bail!("reusable grant candidate does not match approval presentation");
                }
            }
            _ => bail!("candidate grant JSON and digest must be present together"),
        }
        if self.requested_scope != ApprovalScope::Once && self.candidate_grant_scope_json.is_none()
        {
            bail!("reusable approval request requires a grant candidate");
        }
        match self.state {
            ApprovalRequestLifecycle::Pending if self.effective_scope.is_some() => {
                bail!("pending request cannot have an effective scope")
            }
            ApprovalRequestLifecycle::Approved | ApprovalRequestLifecycle::Consumed
                if self.effective_scope.is_none() =>
            {
                bail!("approved request requires an effective scope")
            }
            _ => {}
        }
        if let Some(scope) = self.effective_scope {
            if !self.legal_scopes.contains(&scope) {
                bail!("effective approval scope is not legal");
            }
        }
        Ok(())
    }
}

fn canonical_string(value: impl AsRef<str>) -> CanonicalJsonValue {
    CanonicalJsonValue::String(value.as_ref().to_owned())
}

fn canonical_text(value: &CanonicalJsonValue) -> Result<String> {
    Ok(String::from_utf8(canonical_bytes(value)?)?)
}

#[derive(Debug, Clone)]
pub struct ApprovalGrantRecord {
    pub grant_id: ApprovalGrantId,
    pub source_request_id: ScopedApprovalRequestId,
    pub scope: GrantScope,
    pub state: ApprovalGrantState,
    pub use_count: u64,
    pub revoked_at: Option<OffsetDateTime>,
    pub revocation_actor: Option<String>,
    pub revocation_note: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Clone)]
pub struct ExecutionIntentRecord {
    pub execution_id: ExecutionIdentity,
    pub effect_kind: ExecutionEffectKind,
    pub request_id: ScopedApprovalRequestId,
    pub grant_id: Option<ApprovalGrantId>,
    pub execution_plan_digest: SecurityDigest,
    pub grant_scope_digest: Option<SecurityDigest>,
    pub state: ExecutionAuditState,
    pub state_revision: u64,
    pub lease_nonce: LeaseNonce,
    pub owner_token: LeaseOwnerToken,
    pub prepared_evidence: Option<PreparedEvidenceRecord>,
    pub activation_attempted_at: Option<OffsetDateTime>,
    pub final_reason_code: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl fmt::Debug for ExecutionIntentRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecutionIntentRecord")
            .field("execution_id", &self.execution_id)
            .field("effect_kind", &self.effect_kind)
            .field("request_id", &self.request_id)
            .field("grant_id", &self.grant_id)
            .field("execution_plan_digest", &self.execution_plan_digest)
            .field("grant_scope_digest", &self.grant_scope_digest)
            .field("state", &self.state)
            .field("state_revision", &self.state_revision)
            .field("lease_nonce", &self.lease_nonce)
            .field("owner_token", &"[REDACTED]")
            .field("prepared_evidence", &self.prepared_evidence)
            .field("activation_attempted_at", &self.activation_attempted_at)
            .field("final_reason_code", &self.final_reason_code)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct AuditBreakerIncidentRecord {
    pub incident_id: AuditBreakerIncidentId,
    pub execution_id: ExecutionIdentity,
    pub attempted_terminal_state: ExecutionAuditState,
    pub reason_code: String,
    pub state: AuditIncidentState,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolution_actor: Option<String>,
    pub resolution_note: Option<String>,
}

fn validate_text(label: &str, value: &str, max_bytes: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("{label} must be trimmed, control-free, and 1..={max_bytes} bytes");
    }
    Ok(())
}

fn validate_optional_text(label: &str, value: Option<&str>, max_bytes: usize) -> Result<()> {
    if let Some(value) = value {
        validate_text(label, value, max_bytes)?;
    }
    Ok(())
}

fn validate_reason_codes(reason_codes: &BTreeSet<String>) -> Result<()> {
    if reason_codes.is_empty() || reason_codes.len() > MAX_APPROVAL_REASON_CODES {
        bail!("approval reason codes must contain 1..={MAX_APPROVAL_REASON_CODES} entries");
    }
    for code in reason_codes {
        validate_text("approval reason code", code, MAX_APPROVAL_REASON_CODE_BYTES)?;
    }
    Ok(())
}
