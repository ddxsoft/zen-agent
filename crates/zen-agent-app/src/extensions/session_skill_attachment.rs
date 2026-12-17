use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zen_agent_domain::{
    SessionId, SessionSkillAttachedBy, SessionSkillAttachment, SessionSkillName, SessionSkillState,
    SkillAttachmentProposal, SkillAttachmentProposalId,
};

use super::skill_preview::SkillDiscoveryEvidenceRecord;

pub const MAX_SESSION_SKILL_MUTATION_SUMMARY_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolveSkillAttachmentProposalDecision {
    Accept,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionSkillOperatorSource {
    Cli,
    Tui,
    Api,
}

impl SessionSkillOperatorSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "operator_cli",
            Self::Tui => "operator_tui",
            Self::Api => "operator_api",
        }
    }

    pub(crate) fn attached_by(self) -> SessionSkillAttachedBy {
        match self {
            Self::Cli => SessionSkillAttachedBy::OperatorCli,
            Self::Tui => SessionSkillAttachedBy::OperatorTui,
            Self::Api => SessionSkillAttachedBy::OperatorApi,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveSkillAttachmentProposalRequest {
    pub session_id: String,
    pub proposal_id: String,
    pub decision: ResolveSkillAttachmentProposalDecision,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachSessionSkillDirectRequest {
    pub session_id: String,
    pub skill_name: String,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachSessionSkillRequest {
    pub session_id: String,
    pub skill_name: String,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSessionSkillStateRequest {
    pub session_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedResolveSkillAttachmentProposalRequest {
    pub session_id: SessionId,
    pub proposal_id: SkillAttachmentProposalId,
    pub decision: ResolveSkillAttachmentProposalDecision,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedAttachSessionSkillDirectRequest {
    pub session_id: SessionId,
    pub skill_name: SessionSkillName,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedDetachSessionSkillRequest {
    pub session_id: SessionId,
    pub skill_name: SessionSkillName,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

impl ResolveSkillAttachmentProposalRequest {
    pub(crate) fn validate(
        self,
    ) -> Result<ValidatedResolveSkillAttachmentProposalRequest, SessionSkillAttachmentServiceError>
    {
        Ok(ValidatedResolveSkillAttachmentProposalRequest {
            session_id: parse_session_id(&self.session_id)?,
            proposal_id: SkillAttachmentProposalId(
                Uuid::parse_str(self.proposal_id.trim())
                    .map_err(|_| invalid("skill.proposal.invalid_id"))?,
            ),
            decision: self.decision,
            expected_revision: self.expected_revision,
            operator_source: self.operator_source,
        })
    }
}

impl AttachSessionSkillDirectRequest {
    pub(crate) fn validate(
        self,
    ) -> Result<ValidatedAttachSessionSkillDirectRequest, SessionSkillAttachmentServiceError> {
        Ok(ValidatedAttachSessionSkillDirectRequest {
            session_id: parse_session_id(&self.session_id)?,
            skill_name: parse_skill_name(self.skill_name)?,
            expected_revision: self.expected_revision,
            operator_source: self.operator_source,
        })
    }
}

impl DetachSessionSkillRequest {
    pub(crate) fn validate(
        self,
    ) -> Result<ValidatedDetachSessionSkillRequest, SessionSkillAttachmentServiceError> {
        Ok(ValidatedDetachSessionSkillRequest {
            session_id: parse_session_id(&self.session_id)?,
            skill_name: SessionSkillName::new(self.skill_name.as_str())
                .or_else(|_| SessionSkillName::from_stored_name(self.skill_name))
                .map_err(|_| invalid("skill.session.invalid_skill_name"))?,
            expected_revision: self.expected_revision,
            operator_source: self.operator_source,
        })
    }
}

impl GetSessionSkillStateRequest {
    pub(crate) fn validate(self) -> Result<SessionId, SessionSkillAttachmentServiceError> {
        parse_session_id(&self.session_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSkillAttachmentServiceErrorKind {
    InvalidArgument,
    NotFound,
    Conflict,
    Unavailable,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillAttachmentServiceError {
    kind: SessionSkillAttachmentServiceErrorKind,
    reason_code: &'static str,
}

impl SessionSkillAttachmentServiceError {
    pub(crate) fn new(
        kind: SessionSkillAttachmentServiceErrorKind,
        reason_code: &'static str,
    ) -> Self {
        Self { kind, reason_code }
    }

    pub fn kind(&self) -> SessionSkillAttachmentServiceErrorKind {
        self.kind
    }

    pub fn reason_code(&self) -> &'static str {
        self.reason_code
    }
}

impl fmt::Display for SessionSkillAttachmentServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.reason_code)
    }
}

impl std::error::Error for SessionSkillAttachmentServiceError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillAttachmentSnapshot {
    stable_skill_name: String,
    content_identity_digest: String,
    proposal_id: Option<String>,
    attached_by: String,
    attached_at_unix_secs: i64,
}

impl SessionSkillAttachmentSnapshot {
    pub fn stable_skill_name(&self) -> &str {
        &self.stable_skill_name
    }
    pub fn content_identity_digest(&self) -> &str {
        &self.content_identity_digest
    }
    pub fn proposal_id(&self) -> Option<&str> {
        self.proposal_id.as_deref()
    }
    pub fn attached_by(&self) -> &str {
        &self.attached_by
    }
    pub fn attached_at_unix_secs(&self) -> i64 {
        self.attached_at_unix_secs
    }
}

impl From<&SessionSkillAttachment> for SessionSkillAttachmentSnapshot {
    fn from(value: &SessionSkillAttachment) -> Self {
        Self {
            stable_skill_name: value.skill_identity.stable_skill_name.as_str().to_owned(),
            content_identity_digest: value.skill_identity.binding_digest(),
            proposal_id: value
                .proposal_id
                .as_ref()
                .map(|proposal_id| proposal_id.0.to_string()),
            attached_by: value.attached_by.as_str().to_owned(),
            attached_at_unix_secs: value.attached_at.unix_timestamp(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillPendingProposalSnapshot {
    proposal_id: String,
    stable_skill_name: String,
    status: String,
    content_identity_digest: String,
    created_at_unix_secs: i64,
    expires_at_unix_secs: i64,
    reason_codes: Vec<String>,
}

impl SessionSkillPendingProposalSnapshot {
    pub fn proposal_id(&self) -> &str {
        &self.proposal_id
    }
    pub fn stable_skill_name(&self) -> &str {
        &self.stable_skill_name
    }
    pub fn status(&self) -> &str {
        &self.status
    }
    pub fn content_identity_digest(&self) -> &str {
        &self.content_identity_digest
    }
    pub fn created_at_unix_secs(&self) -> i64 {
        self.created_at_unix_secs
    }
    pub fn expires_at_unix_secs(&self) -> i64 {
        self.expires_at_unix_secs
    }
    pub fn reason_codes(&self) -> &[String] {
        &self.reason_codes
    }
}

impl From<&SkillAttachmentProposal> for SessionSkillPendingProposalSnapshot {
    fn from(value: &SkillAttachmentProposal) -> Self {
        Self {
            proposal_id: value.proposal_id.0.to_string(),
            stable_skill_name: value.skill_identity.stable_skill_name.as_str().to_owned(),
            status: value.status.as_str().to_owned(),
            content_identity_digest: value.skill_identity.binding_digest(),
            created_at_unix_secs: value.created_at.unix_timestamp(),
            expires_at_unix_secs: value.expires_at.unix_timestamp(),
            reason_codes: value
                .reason_codes
                .iter()
                .map(|reason| reason.as_str().to_owned())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillStateSnapshot {
    session_id: String,
    revision: u64,
    active: Vec<SessionSkillAttachmentSnapshot>,
    pending: Vec<SessionSkillPendingProposalSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_stage: Option<String>,
    updated_at_unix_secs: i64,
}

impl SessionSkillStateSnapshot {
    pub(crate) fn from_state(
        state: &SessionSkillState,
        pending: &[SkillAttachmentProposal],
    ) -> Self {
        Self {
            session_id: state.session_id.0.to_string(),
            revision: state.revision,
            active: state
                .active_attachments
                .iter()
                .map(SessionSkillAttachmentSnapshot::from)
                .collect(),
            pending: pending
                .iter()
                .map(SessionSkillPendingProposalSnapshot::from)
                .collect(),
            active_stage: state.active_stage.clone(),
            updated_at_unix_secs: state.updated_at.unix_timestamp(),
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn active(&self) -> &[SessionSkillAttachmentSnapshot] {
        &self.active
    }
    pub fn pending(&self) -> &[SessionSkillPendingProposalSnapshot] {
        &self.pending
    }
    pub fn active_stage(&self) -> Option<&str> {
        self.active_stage.as_deref()
    }
    pub fn updated_at_unix_secs(&self) -> i64 {
        self.updated_at_unix_secs
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillMutationSnapshot {
    posture: String,
    reason_code: String,
    next_action: String,
    human_summary: String,
    state: SessionSkillStateSnapshot,
    proposal: Option<SessionSkillPendingProposalSnapshot>,
}

impl SessionSkillMutationSnapshot {
    pub(crate) fn new(
        posture: &str,
        reason_code: &str,
        next_action: &str,
        human_summary: &str,
        state: SessionSkillStateSnapshot,
        proposal: Option<SessionSkillPendingProposalSnapshot>,
    ) -> Result<Self, SessionSkillAttachmentServiceError> {
        for value in [posture, reason_code, next_action, human_summary] {
            if value.is_empty()
                || value.len() > MAX_SESSION_SKILL_MUTATION_SUMMARY_BYTES
                || value.chars().any(char::is_control)
            {
                return Err(SessionSkillAttachmentServiceError::new(
                    SessionSkillAttachmentServiceErrorKind::Internal,
                    "skill.session.unsafe_projection",
                ));
            }
        }
        Ok(Self {
            posture: posture.to_owned(),
            reason_code: reason_code.to_owned(),
            next_action: next_action.to_owned(),
            human_summary: human_summary.to_owned(),
            state,
            proposal,
        })
    }

    pub fn posture(&self) -> &str {
        &self.posture
    }
    pub fn reason_code(&self) -> &str {
        &self.reason_code
    }
    pub fn next_action(&self) -> &str {
        &self.next_action
    }
    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }
    pub fn state(&self) -> &SessionSkillStateSnapshot {
        &self.state
    }
    pub fn proposal(&self) -> Option<&SessionSkillPendingProposalSnapshot> {
        self.proposal.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionSkillMutationExecution {
    pub session_id: SessionId,
    pub snapshot: SessionSkillMutationSnapshot,
    pub evidence: Vec<SkillDiscoveryEvidenceRecord>,
}

fn parse_session_id(value: &str) -> Result<SessionId, SessionSkillAttachmentServiceError> {
    Uuid::parse_str(value.trim())
        .map(SessionId)
        .map_err(|_| invalid("skill.session.invalid_id"))
}

fn parse_skill_name(value: String) -> Result<SessionSkillName, SessionSkillAttachmentServiceError> {
    SessionSkillName::new(value).map_err(|_| invalid("skill.session.invalid_skill_name"))
}

fn invalid(reason_code: &'static str) -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::InvalidArgument,
        reason_code,
    )
}
