//! Generic remote access contracts. Authentication and result admission are server boundaries.
use crate::ExecutionOrigin;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fmt, path::PathBuf};
use time::OffsetDateTime;
use uuid::Uuid;

pub type AccessResult<T> = Result<T, AccessError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessError {
    pub code: String,
    pub status: u16,
    pub retryable: bool,
}
impl AccessError {
    pub fn new(code: impl Into<String>, status: u16, retryable: bool) -> Self {
        Self {
            code: code.into(),
            status,
            retryable,
        }
    }
    pub fn invalid_input() -> Self {
        Self::new("invalid_input", 422, false)
    }
    pub fn invalid_result() -> Self {
        Self::new("invalid_result", 502, false)
    }
    pub fn unavailable() -> Self {
        Self::new("service_unavailable", 503, true)
    }
    pub fn not_found() -> Self {
        Self::new("not_found", 404, false)
    }
    pub fn conflict() -> Self {
        Self::new("conflict", 409, false)
    }
    pub fn remote(code: &str, retryable: bool) -> AccessResult<Self> {
        if code.is_empty()
            || code.len() > 64
            || !code.as_bytes()[0].is_ascii_lowercase()
            || !code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(Self::invalid_result());
        }
        let status = if code == "result_too_large" {
            413
        } else if retryable {
            503
        } else {
            422
        };
        Ok(Self::new(code, status, retryable))
    }
}
impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.code)
    }
}
impl std::error::Error for AccessError {}

pub mod json;
pub use json::parse_json_strict;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerKey {
    issuer: String,
    subject: String,
    instance_id: String,
}
impl OwnerKey {
    pub fn new(
        issuer: impl Into<String>,
        subject: impl Into<String>,
        instance_id: impl Into<String>,
    ) -> AccessResult<Self> {
        let value = Self {
            issuer: issuer.into(),
            subject: subject.into(),
            instance_id: instance_id.into(),
        };
        if [&value.issuer, &value.subject, &value.instance_id]
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 2048)
        {
            return Err(AccessError::invalid_input());
        }
        Ok(value)
    }
    pub fn issuer(&self) -> &str {
        &self.issuer
    }
    pub fn subject(&self) -> &str {
        &self.subject
    }
    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }
}

/// No Deserialize: HTTP cannot construct authentication by submitting an owner.
#[derive(Debug, Clone)]
pub struct AuthenticatedPrincipal {
    pub owner: OwnerKey,
    pub valid_until: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SchemaDocument {
    pub path: String,
    pub pointer: String,
    pub sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExpectedValue {
    Literal { value: Value },
    ArgumentPointer { pointer: String },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VersionAssertion {
    pub output_pointer: String,
    pub expected: ExpectedValue,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ToolBinding {
    pub id: String,
    pub revision: String,
    pub server_id: String,
    pub raw_tool_name: String,
    pub input_schema: SchemaDocument,
    pub output_schema: SchemaDocument,
    pub content_kind: String,
    pub request_id_pointer: String,
    pub version_assertions: Vec<VersionAssertion>,
    pub max_mcp_result_bytes: usize,
    pub max_executor_bytes: usize,
}
impl ToolBinding {
    pub fn normalized_tool_name(&self) -> String {
        format!("mcp.{}.{}", self.server_id, self.raw_tool_name)
    }
}

/// This value is produced by result admission, never by a public HTTP extractor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedToolResult {
    pub payload: Value,
    pub schema_digest: String,
    pub binding_revision: String,
    pub mcp_bytes: usize,
    pub executor_bytes: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
    pub owner: OwnerKey,
    pub binding_id: String,
    #[serde(default)]
    pub kind: String,
    pub request_id: String,
    pub input_digest: String,
    pub result: VerifiedToolResult,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: String,
    pub owner: OwnerKey,
    pub source_result_id: String,
    pub binding_id: String,
    pub title: Option<String>,
    pub content: VerifiedToolResult,
    pub input_digest: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}
#[derive(Debug, Clone)]
pub struct ArtifactSaveOutcome {
    pub artifact: Artifact,
    pub created: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnedSession {
    pub session_id: String,
    pub owner: OwnerKey,
    pub title: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}
#[derive(Debug, Clone)]
pub struct PageQuery {
    pub limit: usize,
    pub cursor: Option<String>,
    pub kind: Option<String>,
}
impl PageQuery {
    pub fn new(limit: usize, cursor: Option<String>, kind: Option<String>) -> AccessResult<Self> {
        if !(1..=100).contains(&limit)
            || cursor.as_ref().is_some_and(|v| v.len() > 2048)
            || kind.as_ref().is_some_and(|v| v.len() > 128)
        {
            return Err(AccessError::invalid_input());
        }
        Ok(Self {
            limit,
            cursor,
            kind,
        })
    }
}
impl Default for PageQuery {
    fn default() -> Self {
        Self {
            limit: 20,
            cursor: None,
            kind: None,
        }
    }
}
#[derive(Debug, Clone)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicTurnStatus {
    Queued,
    Running,
    AwaitingApproval,
    Cancelling,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}
impl PublicTurnStatus {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::AwaitingApproval | Self::Cancelling
        )
    }
    pub fn can_transition_to(self, next: Self) -> bool {
        self == next
            || match self {
                Self::Queued => matches!(
                    next,
                    Self::Running | Self::Cancelling | Self::Failed | Self::Interrupted
                ),
                Self::Running | Self::AwaitingApproval => matches!(
                    next,
                    Self::Running
                        | Self::AwaitingApproval
                        | Self::Cancelling
                        | Self::Succeeded
                        | Self::Failed
                        | Self::Cancelled
                        | Self::Interrupted
                ),
                Self::Cancelling => matches!(
                    next,
                    Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
                ),
                _ => false,
            }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageAdmission {
    pub owner: OwnerKey,
    pub session_id: String,
    pub client_message_id: String,
    pub turn_id: String,
    pub input_digest: String,
    pub status: PublicTurnStatus,
    pub revision: u64,
    pub owner_epoch: Uuid,
    pub execution_blocked: bool,
    pub final_message_id: Option<String>,
    pub reason_code: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}
#[derive(Debug, Clone)]
pub struct TurnUpdate {
    pub status: PublicTurnStatus,
    pub owner_epoch: Uuid,
    pub execution_blocked: bool,
    pub final_message_id: Option<String>,
    pub reason_code: Option<String>,
}
#[derive(Debug, Clone)]
pub enum AdmissionClaim {
    Created(MessageAdmission),
    Replay(MessageAdmission),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCallCommand {
    pub tool_binding_id: String,
    pub request_id: String,
    pub arguments: Value,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveArtifactCommand {
    pub source_result_id: String,
    #[serde(default)]
    pub title: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSessionCommand {
    #[serde(default)]
    pub title: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    pub artifact_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageCommand {
    pub client_message_id: String,
    pub text: String,
    pub context_refs: Vec<ArtifactRef>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessageRecord {
    pub admission: MessageAdmission,
    pub command: MessageCommand,
    pub assistant: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct PublicMessage {
    pub message_id: String,
    pub turn_id: String,
    pub role: String,
    pub text: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// In-process server context, not a wire DTO. Never infer it from HTTP fields.
#[derive(Debug, Clone)]
pub struct TrustedReadonlyIngress {
    owner: OwnerKey,
    workspace_id: String,
    invocation_id: String,
    authorization_root: PathBuf,
    origin: ExecutionOrigin,
}
impl TrustedReadonlyIngress {
    pub fn remote_http(
        owner: OwnerKey,
        workspace_id: String,
        invocation_id: String,
        authorization_root: PathBuf,
    ) -> Self {
        Self {
            owner,
            workspace_id,
            invocation_id,
            authorization_root,
            origin: ExecutionOrigin::RemoteHttp,
        }
    }
    pub fn owner(&self) -> &OwnerKey {
        &self.owner
    }
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn invocation_id(&self) -> &str {
        &self.invocation_id
    }
    pub fn authorization_root(&self) -> &std::path::Path {
        &self.authorization_root
    }
    pub fn origin(&self) -> ExecutionOrigin {
        self.origin
    }
}

pub mod outputs;
pub use outputs::*;
