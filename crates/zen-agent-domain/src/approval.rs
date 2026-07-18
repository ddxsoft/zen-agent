use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{session::SessionId, task::TaskId, McpServerId, WorkspaceId};

fn ensure_binding_digest(label: &str, value: &str) -> anyhow::Result<()> {
    let Some(hex) = value.strip_prefix("sha256:") else {
        anyhow::bail!("{label} must use sha256:<hex>");
    };
    anyhow::ensure!(
        hex.len() == 64 && hex.chars().all(|ch| ch.is_ascii_hexdigit()),
        "{label} must use sha256:<64 hex characters>"
    );
    Ok(())
}

fn binding_digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpApprovalBindingInput {
    pub workspace_id: WorkspaceId,
    pub server_id: McpServerId,
    pub raw_tool_name: String,
    pub canonical_input_digest: String,
    pub grant_revision: String,
    pub policy_revision: String,
    pub config_digest: String,
    pub catalog_snapshot_digest: String,
    pub trust_digest: String,
    pub descriptor_digest: String,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct McpApprovalBindingDigest(String);

impl McpApprovalBindingDigest {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl McpApprovalBindingDigest {
    pub fn parse(value: impl Into<String>) -> anyhow::Result<Self> {
        let value = value.into();
        ensure_binding_digest("mcp_approval_binding_digest", &value)?;
        Ok(Self(value))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpApprovalBinding {
    workspace_id: WorkspaceId,
    server_id: McpServerId,
    raw_tool_name: String,
    canonical_input_digest: String,
    grant_revision: String,
    policy_revision: String,
    config_digest: String,
    catalog_snapshot_digest: String,
    trust_digest: String,
    descriptor_digest: String,
    expires_at: OffsetDateTime,
    approval_binding_digest: McpApprovalBindingDigest,
}

impl McpApprovalBinding {
    pub fn new(input: McpApprovalBindingInput) -> anyhow::Result<Self> {
        let raw_tool_name = input.raw_tool_name.trim().to_owned();
        anyhow::ensure!(
            !raw_tool_name.is_empty()
                && raw_tool_name.len() <= 128
                && !raw_tool_name.chars().any(char::is_whitespace)
                && !raw_tool_name.contains('/')
                && !raw_tool_name.contains('\\'),
            "raw_tool_name is invalid"
        );
        for (label, value) in [
            ("canonical_input_digest", &input.canonical_input_digest),
            ("config_digest", &input.config_digest),
            ("catalog_snapshot_digest", &input.catalog_snapshot_digest),
            ("trust_digest", &input.trust_digest),
            ("descriptor_digest", &input.descriptor_digest),
        ] {
            ensure_binding_digest(label, value)?;
        }
        anyhow::ensure!(
            !input.grant_revision.trim().is_empty() && !input.policy_revision.trim().is_empty(),
            "grant_revision and policy_revision must not be empty"
        );
        let expires_at = input.expires_at;
        let expires_at_string = expires_at.unix_timestamp().to_string();
        let approval_binding_digest = McpApprovalBindingDigest(binding_digest(&[
            &input.workspace_id.0,
            input.server_id.as_str(),
            &raw_tool_name,
            &input.canonical_input_digest,
            &input.grant_revision,
            &input.policy_revision,
            &input.config_digest,
            &input.catalog_snapshot_digest,
            &input.trust_digest,
            &input.descriptor_digest,
            &expires_at_string,
        ]));
        Ok(Self {
            workspace_id: input.workspace_id,
            server_id: input.server_id,
            raw_tool_name,
            canonical_input_digest: input.canonical_input_digest,
            grant_revision: input.grant_revision,
            policy_revision: input.policy_revision,
            config_digest: input.config_digest,
            catalog_snapshot_digest: input.catalog_snapshot_digest,
            trust_digest: input.trust_digest,
            descriptor_digest: input.descriptor_digest,
            expires_at,
            approval_binding_digest,
        })
    }

    pub fn digest(&self) -> &McpApprovalBindingDigest {
        &self.approval_binding_digest
    }
    pub fn expires_at(&self) -> OffsetDateTime {
        self.expires_at
    }
    pub fn allows_remembered_approval(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpApprovalConsumeOutcome {
    Consumed,
    AlreadyConsumed,
    Expired,
    BindingMismatch,
    NotEligible,
}

impl McpApprovalConsumeOutcome {
    pub fn as_reason_code(self) -> &'static str {
        match self {
            Self::Consumed => "mcp.tool.approval_consumed",
            Self::AlreadyConsumed => "mcp.tool.approval_replayed",
            Self::Expired => "mcp.tool.approval_expired",
            Self::BindingMismatch => "mcp.tool.binding_stale",
            Self::NotEligible => "mcp.tool.approval_not_eligible",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApprovalRequestId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalRequestState {
    Pending,
    Approved,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalSource {
    ExistingClient,
    AcpV0150FailClosed,
}

impl ApprovalSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExistingClient => "EXISTING_CLIENT",
            Self::AcpV0150FailClosed => "ACP_V0150_FAIL_CLOSED",
        }
    }

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "EXISTING_CLIENT" => Ok(Self::ExistingClient),
            "ACP_V0150_FAIL_CLOSED" => Ok(Self::AcpV0150FailClosed),
            _ => anyhow::bail!("unknown approval source"),
        }
    }
}

impl ApprovalRequestState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Approved => "APPROVED",
            Self::Denied => "DENIED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Pending, Self::Approved) | (Self::Pending, Self::Denied)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalSafetyContext {
    pub command: Option<String>,
    pub path: Option<String>,
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub authorization_root: Option<String>,
    #[serde(default)]
    pub working_directory: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub risk_reason: String,
    pub pattern_key: String,
    pub operator_explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedApprovalDecision {
    pub remembered_approval_id: String,
    pub profile_id: String,
    pub pattern_key: String,
    pub decision: String,
    pub note: String,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequestRecord {
    pub approval_request_id: ApprovalRequestId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub tool_call_id: String,
    pub source: ApprovalSource,
    pub expires_at: Option<OffsetDateTime>,
    pub requested_action: String,
    pub reason: String,
    pub safety_context: Option<ApprovalSafetyContext>,
    pub approval_pattern_key: Option<String>,
    pub operator_explanation: Option<String>,
    pub approval_state: ApprovalRequestState,
    pub resolution_note: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
}
