use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelIdentityBindingId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelThreadBindingId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelTraceId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelPairingChallengeId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IngressEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EgressEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeliveryAttemptId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelDeliveryQuotaChargeId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelBindingDecisionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelIngressDiagnosticId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelTaskDeliveryLinkId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FeishuChannelConfigId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FeishuCallbackReceiptId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelTraceRecord {
    pub channel_trace_id: ChannelTraceId,
    pub channel_id: ChannelId,
    pub external_message_id: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ChannelTraceRecord {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty(
            "channel trace external message id",
            &self.external_message_id,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelPairingState {
    Pending,
    Approved,
    Rejected,
    Expired,
    Locked,
}

impl ChannelPairingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Expired => "EXPIRED",
            Self::Locked => "LOCKED",
        }
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ChannelPairingCode(String);

impl ChannelPairingCode {
    pub fn parse(value: &str) -> Result<Self> {
        const ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let value = value.trim();
        ensure!(
            value.len() == 8 && value.chars().all(|ch| ALPHABET.contains(ch)),
            "pairing code must be exactly 8 unambiguous Base32 characters"
        );
        Ok(Self(value.to_owned()))
    }

    pub fn expose_for_verification(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ChannelPairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChannelPairingCode([REDACTED])")
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPairingChallenge {
    pub pairing_challenge_id: ChannelPairingChallengeId,
    pub channel_trace_id: ChannelTraceId,
    pub channel_id: ChannelId,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub identity_binding_id: Option<ChannelIdentityBindingId>,
    pub thread_binding_id: Option<ChannelThreadBindingId>,
    pub code_digest: String,
    pub code_derivation_key_ref: String,
    pub state: ChannelPairingState,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub expires_at: OffsetDateTime,
    pub created_at: OffsetDateTime,
    pub consumed_at: Option<OffsetDateTime>,
}

impl ChannelPairingChallenge {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty("channel pairing external user id", &self.external_user_id)?;
        ensure_non_empty(
            "channel pairing external thread id",
            &self.external_thread_id,
        )?;
        ensure!(
            self.code_digest.starts_with("hmac-sha256:")
                && self.code_digest.len() > "hmac-sha256:".len(),
            "channel pairing code digest must use hmac-sha256"
        );
        ensure_non_empty(
            "channel pairing code derivation key ref",
            &self.code_derivation_key_ref,
        )?;
        ensure!(
            self.max_attempts > 0,
            "channel pairing max attempts must be positive"
        );
        ensure!(
            self.attempt_count <= self.max_attempts,
            "channel pairing attempt count exceeds maximum"
        );
        ensure!(
            self.expires_at > self.created_at,
            "channel pairing expiry must follow creation"
        );
        if self.state == ChannelPairingState::Pending {
            ensure!(
                self.consumed_at.is_none(),
                "pending channel pairing challenge cannot be consumed"
            );
        }
        if matches!(
            self.state,
            ChannelPairingState::Approved | ChannelPairingState::Rejected
        ) {
            ensure!(
                self.consumed_at.is_some(),
                "approved or rejected channel pairing challenge must be consumed"
            );
        }
        Ok(())
    }
}

impl std::fmt::Debug for ChannelPairingChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelPairingChallenge")
            .field("pairing_challenge_id", &self.pairing_challenge_id)
            .field("channel_trace_id", &self.channel_trace_id)
            .field("channel_id", &self.channel_id)
            .field("external_user_id", &self.external_user_id)
            .field("external_thread_id", &self.external_thread_id)
            .field("code_digest", &"[REDACTED]")
            .field("code_derivation_key_ref", &"[REDACTED]")
            .field("state", &self.state)
            .field("attempt_count", &self.attempt_count)
            .field("max_attempts", &self.max_attempts)
            .field("expires_at", &self.expires_at)
            .field("created_at", &self.created_at)
            .field("consumed_at", &self.consumed_at)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelControlKind {
    Stop,
    Status,
    PairingApprove,
    PairingReject,
    Delivery,
}

impl ChannelControlKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Status => "status",
            Self::PairingApprove => "pairing_approve",
            Self::PairingReject => "pairing_reject",
            Self::Delivery => "delivery",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelControlDisposition {
    Succeeded,
    AlreadyApplied,
    Denied,
    Unavailable,
}

impl ChannelControlDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::AlreadyApplied => "already_applied",
            Self::Denied => "denied",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelControlOutcome {
    pub command_kind: ChannelControlKind,
    pub disposition: ChannelControlDisposition,
    pub reason_code: String,
    pub response_text: String,
}

impl ChannelControlOutcome {
    pub fn new(
        command_kind: ChannelControlKind,
        disposition: ChannelControlDisposition,
        reason_code: impl Into<String>,
        response_text: impl Into<String>,
    ) -> Result<Self> {
        let outcome = Self {
            command_kind,
            disposition,
            reason_code: reason_code.into(),
            response_text: response_text.into(),
        };
        ensure_control_reason_code(&outcome.reason_code)?;
        ensure_control_response_text(&outcome.response_text)?;
        Ok(outcome)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelControlIntent {
    Stop,
    Status,
    PairingApprove { code: ChannelPairingCode },
    PairingReject { code: ChannelPairingCode },
    Delivery,
}

impl ChannelControlIntent {
    pub fn kind(&self) -> ChannelControlKind {
        match self {
            Self::Stop => ChannelControlKind::Stop,
            Self::Status => ChannelControlKind::Status,
            Self::PairingApprove { .. } => ChannelControlKind::PairingApprove,
            Self::PairingReject { .. } => ChannelControlKind::PairingReject,
            Self::Delivery => ChannelControlKind::Delivery,
        }
    }
}

pub fn parse_channel_control_intent(text: &str) -> Option<ChannelControlIntent> {
    let text = text.trim();
    match text {
        "#zen stop" => Some(ChannelControlIntent::Stop),
        "#zen status" => Some(ChannelControlIntent::Status),
        "#zen delivery" => Some(ChannelControlIntent::Delivery),
        _ => {
            let parts = text.split_ascii_whitespace().collect::<Vec<_>>();
            match parts.as_slice() {
                ["#zen", "pairing", "approve", code] => ChannelPairingCode::parse(code)
                    .ok()
                    .map(|code| ChannelControlIntent::PairingApprove { code }),
                ["#zen", "pairing", "reject", code] => ChannelPairingCode::parse(code)
                    .ok()
                    .map(|code| ChannelControlIntent::PairingReject { code }),
                _ => None,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelKind {
    Feishu,
    Email,
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feishu => "FEISHU",
            Self::Email => "EMAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelState {
    Disabled,
    Enabled,
}

impl ChannelState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "DISABLED",
            Self::Enabled => "ENABLED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelCapability {
    InboundText,
    OutboundText,
}

impl ChannelCapability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InboundText => "INBOUND_TEXT",
            Self::OutboundText => "OUTBOUND_TEXT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelRiskClass {
    TeamCollaboration,
    AsyncPersonal,
}

impl ChannelRiskClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TeamCollaboration => "TEAM_COLLABORATION",
            Self::AsyncPersonal => "ASYNC_PERSONAL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeishuCallbackEventMode {
    CallbackHttp,
}

impl FeishuCallbackEventMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CallbackHttp => "callback_http",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeishuChannelReadinessState {
    Ready,
    Warning,
    Blocked,
}

impl FeishuChannelReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Warning => "warning",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeishuChannelReasonCode {
    ConfigReady,
    ConfigMissing,
    CredentialMissing,
    CallbackInvalid,
    CallbackSignatureRejected,
    CallbackDecryptFailed,
    EventDuplicate,
    BindingReviewNeeded,
    DeliveryReady,
    DeliveryRateLimited,
    DeliveryAuthRejected,
    DeliveryPermissionMissing,
    DeliveryTimeout,
    DeliverySchemaMismatch,
    DeliveryHttpFailed,
    DeliveryNetworkEgressDenied,
    DeliveryBindingUnapproved,
    DeliveryConfigMissing,
}

impl FeishuChannelReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigReady => "channel.feishu.config.ready",
            Self::ConfigMissing => "channel.feishu.config.missing",
            Self::CredentialMissing => "channel.feishu.credential.missing",
            Self::CallbackInvalid => "channel.feishu.callback.invalid",
            Self::CallbackSignatureRejected => "channel.feishu.callback.signature_rejected",
            Self::CallbackDecryptFailed => "channel.feishu.callback.decrypt_failed",
            Self::EventDuplicate => "channel.feishu.event.duplicate",
            Self::BindingReviewNeeded => "channel.feishu.binding.review_needed",
            Self::DeliveryReady => "channel.feishu.delivery.ready",
            Self::DeliveryRateLimited => "channel.feishu.delivery.rate_limited",
            Self::DeliveryAuthRejected => "channel.feishu.delivery.auth_rejected",
            Self::DeliveryPermissionMissing => "channel.feishu.delivery.permission_missing",
            Self::DeliveryTimeout => "channel.feishu.delivery.timeout",
            Self::DeliverySchemaMismatch => "channel.feishu.delivery.schema_mismatch",
            Self::DeliveryHttpFailed => "channel.feishu.delivery.http_failed",
            Self::DeliveryNetworkEgressDenied => "channel.feishu.delivery.network_egress_denied",
            Self::DeliveryBindingUnapproved => "channel.feishu.delivery.binding_unapproved",
            Self::DeliveryConfigMissing => "channel.feishu.delivery.config_missing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuCallbackReceipt {
    pub receipt_id: FeishuCallbackReceiptId,
    pub adapter_id: String,
    pub event_id_dedupe_key: String,
    pub message_id_dedupe_key: String,
    pub event_id_summary: String,
    pub message_id_summary: String,
    pub payload_hash_summary: String,
    pub reason_code: FeishuChannelReasonCode,
    pub redaction_marker: String,
    pub observed_at: OffsetDateTime,
}

impl FeishuCallbackReceipt {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty("feishu callback receipt adapter id", &self.adapter_id)?;
        ensure_sha256_key(
            "feishu callback event id dedupe key",
            &self.event_id_dedupe_key,
        )?;
        ensure_sha256_key(
            "feishu callback message id dedupe key",
            &self.message_id_dedupe_key,
        )?;
        ensure_non_empty(
            "feishu callback receipt redaction marker",
            &self.redaction_marker,
        )?;
        for summary in [
            self.event_id_summary.as_str(),
            self.message_id_summary.as_str(),
            self.payload_hash_summary.as_str(),
        ] {
            ensure_redaction_safe_summary("feishu callback receipt summary", summary)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuCallbackNormalizedTextEvent {
    #[serde(default, skip_serializing)]
    pub app_id: String,
    #[serde(default, skip_serializing)]
    pub tenant_key: String,
    pub event_id_summary: String,
    pub message_id: String,
    pub chat_id: String,
    pub sender_id: String,
    pub tenant_key_summary: String,
    pub text: String,
    pub event_timestamp: OffsetDateTime,
    pub payload_hash_summary: String,
}

impl FeishuCallbackNormalizedTextEvent {
    pub fn validate(&self) -> Result<()> {
        ensure_redaction_safe_summary("feishu callback event id summary", &self.event_id_summary)?;
        ensure_non_empty("feishu callback message id", &self.message_id)?;
        ensure_non_empty("feishu callback chat id", &self.chat_id)?;
        ensure_non_empty("feishu callback sender id", &self.sender_id)?;
        ensure_redaction_safe_summary(
            "feishu callback tenant key summary",
            &self.tenant_key_summary,
        )?;
        ensure_redaction_safe_summary(
            "feishu callback payload hash summary",
            &self.payload_hash_summary,
        )?;
        ensure_non_empty("feishu callback text", &self.text)?;
        ensure!(
            !contains_protocol_secret_marker(&self.text),
            "feishu callback text must not contain protocol secret fields"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalCardActionValue {
    pub zen: String,
    pub request_id: crate::ScopedApprovalRequestId,
    pub decision: String,
    pub scope: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expected_updated_at: OffsetDateTime,
    pub card_nonce: String,
}

impl ApprovalCardActionValue {
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(self.zen == "approval_decision_v1"
            && matches!(self.decision.as_str(), "approve" | "reject")
            && matches!(self.scope.as_str(), "once" | "session")
            && uuid::Uuid::parse_str(&self.card_nonce).is_ok(), "approval.card.invalid_action");
        Ok(())
    }
}

/// Construct only after verifying the callback envelope, never from chat text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuCallbackNormalizedCardAction {
    pub app_id: String,
    pub tenant_key: String,
    pub event_id_summary: String,
    pub operator_open_id: String,
    pub open_message_id: String,
    pub action: ApprovalCardActionValue,
    pub event_timestamp: OffsetDateTime,
    pub payload_hash_summary: String,
}

impl FeishuCallbackNormalizedCardAction {
    pub fn validate(&self) -> Result<()> {
        crate::ExternalIdentity::feishu(&self.app_id, &self.tenant_key, &self.operator_open_id)?;
        ensure_non_empty("approval card message", &self.open_message_id)?;
        ensure_redaction_safe_summary("approval card event", &self.event_id_summary)?;
        ensure_redaction_safe_summary("approval card payload", &self.payload_hash_summary)?;
        self.action.validate()
    }
}

/// Delivery correlation only. Scoped approvals remain the authority ledger.
#[derive(Debug, Clone)]
pub struct ApprovalCardRecord {
    pub request_id: crate::ScopedApprovalRequestId,
    pub approver_user_id: crate::UserId,
    pub provider: String,
    pub card_nonce: String,
    pub request_updated_at: OffsetDateTime,
    pub provider_message_id: Option<String>,
    pub delivered_updated_at: Option<OffsetDateTime>,
    pub delivery_status: String,
    pub last_error_code: Option<String>,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeishuCallbackHandlerDisposition {
    Challenge {
        challenge: String,
    },
    AcceptedText(FeishuCallbackNormalizedTextEvent),
    AcceptedApproval(FeishuCallbackNormalizedCardAction),
    Duplicate {
        event_id_summary: String,
        message_id_summary: String,
    },
    Skipped {
        reason_code: FeishuChannelReasonCode,
        message: String,
    },
    Rejected {
        reason_code: FeishuChannelReasonCode,
        message: String,
    },
}

impl FeishuCallbackHandlerDisposition {
    pub fn reason_code(&self) -> FeishuChannelReasonCode {
        match self {
            Self::Challenge { .. } | Self::AcceptedText(_) | Self::AcceptedApproval(_) => FeishuChannelReasonCode::ConfigReady,
            Self::Duplicate { .. } => FeishuChannelReasonCode::EventDuplicate,
            Self::Skipped { reason_code, .. } | Self::Rejected { reason_code, .. } => *reason_code,
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Challenge { challenge } => ensure_non_empty("feishu challenge", challenge),
            Self::AcceptedText(event) => event.validate(),
            Self::AcceptedApproval(event) => event.validate(),
            Self::Duplicate {
                event_id_summary,
                message_id_summary,
            } => {
                ensure_redaction_safe_summary(
                    "feishu duplicate event id summary",
                    event_id_summary,
                )?;
                ensure_redaction_safe_summary(
                    "feishu duplicate message id summary",
                    message_id_summary,
                )
            }
            Self::Skipped { message, .. } | Self::Rejected { message, .. } => {
                ensure_redaction_safe_message("feishu callback disposition message", message)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuChannelConfig {
    /// Exact runtime scope; summaries below are display-only. Absent on legacy configs.
    #[serde(default, skip_serializing)]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing)]
    pub tenant_key: Option<String>,
    pub config_id: FeishuChannelConfigId,
    pub adapter_id: String,
    pub tenant_key_summary: String,
    pub app_id_summary: String,
    pub app_secret_ref: String,
    pub verification_token_ref: String,
    pub encrypt_key_ref: Option<String>,
    pub encrypted_callback_enabled: bool,
    pub bot_user_id_summary: String,
    pub base_url_host_summary: String,
    pub callback_public_url_summary: String,
    pub event_mode: FeishuCallbackEventMode,
    pub enabled_event_types: Vec<String>,
    pub allowed_chat_types: Vec<String>,
    pub outbound_text_enabled: bool,
    pub network_egress_policy_ref: Option<String>,
    pub trust_policy_ref: Option<String>,
    pub readiness_state: FeishuChannelReadinessState,
    pub reason_code: FeishuChannelReasonCode,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl FeishuChannelConfig {
    pub fn validate(&self) -> Result<()> {
        match (&self.app_id, &self.tenant_key) {
            (Some(app), Some(tenant)) => {
                crate::ExternalIdentity::feishu(app, tenant, "validation")?;
            }
            (None, None) => {}
            _ => anyhow::bail!("channel.feishu.identity_scope_incomplete"),
        }
        ensure_non_empty("feishu adapter id", &self.adapter_id)?;
        ensure_non_empty("feishu app secret ref", &self.app_secret_ref)?;
        ensure_non_empty(
            "feishu verification token ref",
            &self.verification_token_ref,
        )?;
        if self.encrypted_callback_enabled {
            ensure!(
                self.encrypt_key_ref
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|value| !value.is_empty()),
                "feishu encrypt key ref is required when encrypted callback is enabled"
            );
        }
        ensure_non_empty("feishu base url host summary", &self.base_url_host_summary)?;
        ensure_non_empty(
            "feishu callback public url summary",
            &self.callback_public_url_summary,
        )?;
        ensure!(
            !contains_query_secret(&self.callback_public_url_summary),
            "feishu callback public url summary must not include query credentials"
        );
        ensure!(
            !self.enabled_event_types.is_empty(),
            "feishu enabled event types are required"
        );
        ensure!(
            !self.allowed_chat_types.is_empty(),
            "feishu allowed chat types are required"
        );
        for value in [
            self.tenant_key_summary.as_str(),
            self.app_id_summary.as_str(),
            self.bot_user_id_summary.as_str(),
            self.base_url_host_summary.as_str(),
            self.callback_public_url_summary.as_str(),
        ] {
            ensure!(
                !looks_like_raw_secret(value),
                "feishu config summaries must not contain raw secret values"
            );
        }
        Ok(())
    }

    pub fn has_required_credential_refs(&self) -> bool {
        !self.app_secret_ref.trim().is_empty() && !self.verification_token_ref.trim().is_empty()
    }

    pub fn credential_ref_presence_summary(&self) -> Vec<String> {
        let mut refs = vec![
            "app secret ref:present".to_owned(),
            "verification token ref:present".to_owned(),
        ];
        if self
            .encrypt_key_ref
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            refs.push("encrypt key ref:present".to_owned());
        }
        refs
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuChannelCheckEvidence {
    pub evidence_id: String,
    pub adapter_id: String,
    pub state: FeishuChannelReadinessState,
    pub reason_code: FeishuChannelReasonCode,
    pub transport: String,
    pub endpoint_host_summary: String,
    pub credential_ref_summary: Vec<String>,
    pub trust_posture: String,
    pub network_egress_posture: String,
    pub redaction_marker: String,
    pub message: Option<String>,
    pub checked_at: OffsetDateTime,
}

impl FeishuChannelCheckEvidence {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty("feishu check evidence id", &self.evidence_id)?;
        ensure_non_empty("feishu check adapter id", &self.adapter_id)?;
        ensure_non_empty("feishu check transport", &self.transport)?;
        ensure_non_empty("feishu check redaction marker", &self.redaction_marker)?;
        ensure_redaction_safe_summary(
            "feishu check endpoint host summary",
            &self.endpoint_host_summary,
        )?;
        ensure_redaction_safe_summary("feishu check trust posture", &self.trust_posture)?;
        ensure_redaction_safe_summary(
            "feishu check network egress posture",
            &self.network_egress_posture,
        )?;
        for summary in &self.credential_ref_summary {
            ensure!(
                !looks_like_raw_secret(summary)
                    && !contains_query_secret(summary)
                    && !contains_protocol_secret_marker(summary),
                "feishu credential ref summary must be redacted"
            );
        }
        if let Some(message) = self.message.as_deref() {
            ensure!(
                !looks_like_raw_secret(message) && !contains_query_secret(message),
                "feishu check diagnostic message must be redacted"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuCallbackEvidence {
    pub evidence_id: String,
    pub adapter_id: String,
    pub state: FeishuChannelReadinessState,
    pub reason_code: FeishuChannelReasonCode,
    pub event_id_summary: String,
    pub payload_hash_summary: String,
    pub redaction_marker: String,
    pub message: Option<String>,
    pub observed_at: OffsetDateTime,
}

impl FeishuCallbackEvidence {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty("feishu callback evidence id", &self.evidence_id)?;
        ensure_non_empty("feishu callback adapter id", &self.adapter_id)?;
        ensure_non_empty("feishu callback redaction marker", &self.redaction_marker)?;
        for summary in [
            self.event_id_summary.as_str(),
            self.payload_hash_summary.as_str(),
        ] {
            ensure!(
                !looks_like_raw_secret(summary),
                "feishu callback evidence summaries must be redacted"
            );
        }
        if let Some(message) = self.message.as_deref() {
            ensure!(
                !looks_like_raw_secret(message) && !contains_query_secret(message),
                "feishu callback diagnostic message must be redacted"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelIdentityBindingState {
    Unbound,
    ReviewNeeded,
    Active,
    Rejected,
    Reset,
}

impl ChannelIdentityBindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unbound => "UNBOUND",
            Self::ReviewNeeded => "REVIEW_NEEDED",
            Self::Active => "ACTIVE",
            Self::Rejected => "REJECTED",
            Self::Reset => "RESET",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelThreadBindingState {
    Unbound,
    ReviewNeeded,
    Active,
    Rejected,
    Reset,
    Closed,
}

impl ChannelThreadBindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unbound => "UNBOUND",
            Self::ReviewNeeded => "REVIEW_NEEDED",
            Self::Active => "ACTIVE",
            Self::Rejected => "REJECTED",
            Self::Reset => "RESET",
            Self::Closed => "CLOSED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelBindingDecisionKind {
    Observed,
    Approved,
    Rejected,
    Reset,
    Rebound,
    PairingApproved,
    PairingRejected,
    PairingExpired,
    PairingLocked,
}
impl ChannelBindingDecisionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Observed => "OBSERVED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Reset => "RESET",
            Self::Rebound => "REBOUND",
            Self::PairingApproved => "PAIRING_APPROVED",
            Self::PairingRejected => "PAIRING_REJECTED",
            Self::PairingExpired => "PAIRING_EXPIRED",
            Self::PairingLocked => "PAIRING_LOCKED",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngressEventKind {
    MessageReceived,
}

impl IngressEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MessageReceived => "MESSAGE_RECEIVED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EgressEventKind {
    AssistantResponse,
}

impl EgressEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AssistantResponse => "ASSISTANT_RESPONSE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryAttemptState {
    Queued,
    InProgress,
    Sent,
    RetryScheduled,
    Degraded,
    Failed,
    Canceled,
}

impl DeliveryAttemptState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::InProgress => "IN_PROGRESS",
            Self::Sent => "SENT",
            Self::RetryScheduled => "RETRY_SCHEDULED",
            Self::Degraded => "DEGRADED",
            Self::Failed => "FAILED",
            Self::Canceled => "CANCELED",
        }
    }
}

pub const CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY: &str = "task_completion_reply";
pub const CHANNEL_DELIVERY_WORKER_LEASE_NAME: &str = "channel_delivery_worker";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelDeliveryPurpose {
    #[default]
    TaskCompletionReply,
    PairingChallenge,
    PairingResult,
    ControlResult,
    Scheduled,
    Delegated,
}
impl ChannelDeliveryPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskCompletionReply => CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
            Self::PairingChallenge => "pairing_challenge",
            Self::PairingResult => "pairing_result",
            Self::ControlResult => "control_result",
            Self::Scheduled => "scheduled",
            Self::Delegated => "delegated",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChannelDeliveryGovernancePolicy {
    pub enforcement_enabled: bool,
    pub rate_window_seconds: u32,
    pub rate_max_messages: u64,
    pub rate_max_body_bytes: u64,
    pub quota_window_seconds: u32,
    pub quota_max_messages: u64,
    pub quota_max_body_bytes: u64,
}

impl ChannelDeliveryGovernancePolicy {
    pub fn validate(&self) -> Result<()> {
        if !self.enforcement_enabled {
            return Ok(());
        }
        ensure!(
            (1..=86_400).contains(&self.rate_window_seconds),
            "delivery governance rate window must be between 1 and 86400 seconds"
        );
        ensure!(
            (60..=2_592_000).contains(&self.quota_window_seconds),
            "delivery governance quota window must be between 60 and 2592000 seconds"
        );
        ensure!(
            (1..=1_000_000).contains(&self.rate_max_messages)
                && (1..=1_000_000).contains(&self.quota_max_messages),
            "delivery governance message limits must be between 1 and 1000000"
        );
        ensure!(
            (1..=1_073_741_824).contains(&self.rate_max_body_bytes)
                && (1..=1_073_741_824).contains(&self.quota_max_body_bytes),
            "delivery governance byte limits must be between 1 and 1073741824"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelDeliveryGovernanceDisposition {
    Allow,
    Paused,
    Retry,
    DeadLetter,
}

impl ChannelDeliveryGovernanceDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Paused => "PAUSED",
            Self::Retry => "RETRY",
            Self::DeadLetter => "DEAD_LETTER",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliverySourceEvidence {
    pub workspace_id: String,
    pub source_reference_id: Option<String>,
    pub scheduler_allowed: bool,
    pub autonomy_allowed: bool,
    pub delegation_allowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelDeliveryGovernanceReason {
    ChannelMissing,
    ChannelDisabled,
    CapabilityUnsupported,
    BindingNotActive,
    PairingContextInvalid,
    OutboundDisabled,
    CredentialNotReady,
    NetworkDenied,
    RateLimited,
    QuotaExceeded,
    SchedulerDenied,
    AutonomyDenied,
    DelegationDenied,
    DependencyUnavailable,
}

impl ChannelDeliveryGovernanceReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ChannelMissing => "channel.delivery.channel_missing",
            Self::ChannelDisabled => "channel.delivery.channel_disabled",
            Self::CapabilityUnsupported => "channel.delivery.capability_unsupported",
            Self::BindingNotActive => "channel.delivery.binding_not_active",
            Self::PairingContextInvalid => "channel.delivery.pairing_context_invalid",
            Self::OutboundDisabled => "channel.delivery.outbound_disabled",
            Self::CredentialNotReady => "channel.delivery.credential_not_ready",
            Self::NetworkDenied => "channel.delivery.network_denied",
            Self::RateLimited => "channel.delivery.rate_limited",
            Self::QuotaExceeded => "channel.delivery.quota_exceeded",
            Self::SchedulerDenied => "channel.delivery.scheduler_denied",
            Self::AutonomyDenied => "channel.delivery.autonomy_denied",
            Self::DelegationDenied => "channel.delivery.delegation_denied",
            Self::DependencyUnavailable => "channel.delivery.dependency_unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelDeliveryGovernanceDecision {
    Allow,
    Defer {
        reason: ChannelDeliveryGovernanceReason,
        next_eligible_at: Option<OffsetDateTime>,
    },
    Reject {
        reason: ChannelDeliveryGovernanceReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryLimitEvidence {
    pub allowed: bool,
    pub next_eligible_at: Option<OffsetDateTime>,
}

impl ChannelDeliveryLimitEvidence {
    pub fn allowed() -> Self {
        Self {
            allowed: true,
            next_eligible_at: None,
        }
    }

    pub fn blocked(next_eligible_at: OffsetDateTime) -> Self {
        Self {
            allowed: false,
            next_eligible_at: Some(next_eligible_at),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryGovernanceInput {
    pub channel_exists: bool,
    pub channel_enabled: bool,
    pub outbound_capability: bool,
    pub binding_state: ChannelThreadBindingState,
    pub delivery_purpose: ChannelDeliveryPurpose,
    pub pairing_context_valid: bool,
    pub outbound_enabled: bool,
    pub credential_ready: bool,
    pub network_egress_allowed: bool,
    pub rate: ChannelDeliveryLimitEvidence,
    pub quota: ChannelDeliveryLimitEvidence,
    pub scheduler_allowed: bool,
    pub autonomy_allowed: bool,
    pub delegation_allowed: bool,
}

pub fn evaluate_channel_delivery_governance(
    input: &ChannelDeliveryGovernanceInput,
) -> ChannelDeliveryGovernanceDecision {
    use ChannelDeliveryGovernanceDecision::{Allow, Defer, Reject};
    use ChannelDeliveryGovernanceReason::*;

    if !input.channel_exists {
        return Reject {
            reason: ChannelMissing,
        };
    }
    if !input.channel_enabled {
        return Defer {
            reason: ChannelDisabled,
            next_eligible_at: None,
        };
    }
    if !input.outbound_capability {
        return Reject {
            reason: CapabilityUnsupported,
        };
    }

    let pairing_purpose = matches!(
        input.delivery_purpose,
        ChannelDeliveryPurpose::PairingChallenge | ChannelDeliveryPurpose::PairingResult
    );
    if pairing_purpose {
        if input.binding_state != ChannelThreadBindingState::ReviewNeeded
            || !input.pairing_context_valid
        {
            return Reject {
                reason: PairingContextInvalid,
            };
        }
    } else if input.binding_state != ChannelThreadBindingState::Active {
        return Reject {
            reason: BindingNotActive,
        };
    }

    if !input.outbound_enabled {
        return Defer {
            reason: OutboundDisabled,
            next_eligible_at: None,
        };
    }
    if !input.credential_ready {
        return Defer {
            reason: CredentialNotReady,
            next_eligible_at: None,
        };
    }
    if !input.network_egress_allowed {
        return Reject {
            reason: NetworkDenied,
        };
    }
    if !input.rate.allowed {
        return Defer {
            reason: RateLimited,
            next_eligible_at: input.rate.next_eligible_at,
        };
    }
    if !input.quota.allowed {
        return Defer {
            reason: QuotaExceeded,
            next_eligible_at: input.quota.next_eligible_at,
        };
    }
    if matches!(
        input.delivery_purpose,
        ChannelDeliveryPurpose::Scheduled | ChannelDeliveryPurpose::Delegated
    ) && !input.scheduler_allowed
    {
        return Reject {
            reason: SchedulerDenied,
        };
    }
    if matches!(
        input.delivery_purpose,
        ChannelDeliveryPurpose::Scheduled | ChannelDeliveryPurpose::Delegated
    ) && !input.autonomy_allowed
    {
        return Reject {
            reason: AutonomyDenied,
        };
    }
    if input.delivery_purpose == ChannelDeliveryPurpose::Delegated && !input.delegation_allowed {
        return Reject {
            reason: DelegationDenied,
        };
    }
    Allow
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryRateWindow {
    pub workspace_id: String,
    pub channel_id: ChannelId,
    pub window_started_at: OffsetDateTime,
    pub window_ends_at: OffsetDateTime,
    pub message_count: u64,
    pub body_bytes: u64,
    pub updated_at: OffsetDateTime,
}

impl ChannelDeliveryRateWindow {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty(
            "channel delivery rate window workspace id",
            &self.workspace_id,
        )?;
        ensure!(
            self.message_count > 0,
            "channel delivery rate window message count must be positive"
        );
        ensure!(
            self.window_ends_at > self.window_started_at,
            "channel delivery rate window end must follow start"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryQuotaCharge {
    pub quota_charge_id: ChannelDeliveryQuotaChargeId,
    pub delivery_attempt_id: DeliveryAttemptId,
    pub workspace_id: String,
    pub channel_id: ChannelId,
    pub message_count: u64,
    pub body_bytes: u64,
    pub created_at: OffsetDateTime,
}

impl ChannelDeliveryQuotaCharge {
    pub fn validate(&self) -> Result<()> {
        ensure_non_empty(
            "channel delivery quota charge workspace id",
            &self.workspace_id,
        )?;
        ensure!(
            self.message_count > 0,
            "channel delivery quota charge message count must be positive"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryQuotaUsage {
    pub message_count: u64,
    pub body_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliverySource {
    pub delivery_purpose: ChannelDeliveryPurpose,
    pub task_id: Option<String>,
    pub reason_code: Option<String>,
}

impl ChannelDeliverySource {
    pub fn task_completion_reply(task_id: impl Into<String>) -> Self {
        Self {
            delivery_purpose: ChannelDeliveryPurpose::TaskCompletionReply,
            task_id: Some(task_id.into()),
            reason_code: Some("task_completion_reply".to_owned()),
        }
    }

    pub fn stream_finalized_reply(task_id: impl Into<String>) -> Self {
        Self {
            delivery_purpose: ChannelDeliveryPurpose::TaskCompletionReply,
            task_id: Some(task_id.into()),
            reason_code: Some("stream_finalized".to_owned()),
        }
    }

    pub fn stream_fallback_reply(
        task_id: impl Into<String>,
        reason_code: impl Into<String>,
    ) -> Self {
        Self {
            delivery_purpose: ChannelDeliveryPurpose::TaskCompletionReply,
            task_id: Some(task_id.into()),
            reason_code: Some(reason_code.into()),
        }
    }

    pub fn delivery_purpose(&self) -> &'static str {
        self.delivery_purpose.as_str()
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(task_id) = self.task_id.as_deref() {
            ensure_redaction_safe_summary("channel delivery source task id", task_id)?;
        }
        if let Some(reason_code) = self.reason_code.as_deref() {
            ensure_redaction_safe_summary("channel delivery source reason code", reason_code)?;
        }
        Ok(())
    }
}

pub fn build_external_thread_key(
    channel_family: impl AsRef<str>,
    external_thread_id: impl AsRef<str>,
) -> Result<String> {
    let family = channel_family.as_ref().trim().to_ascii_lowercase();
    let thread_id = external_thread_id.as_ref().trim();
    ensure_redaction_safe_summary("channel external thread key family", &family)?;
    ensure_redaction_safe_summary("channel external thread id", thread_id)?;
    ensure!(
        family.chars().all(|ch| ch.is_ascii_lowercase()
            || ch.is_ascii_digit()
            || ch == '.'
            || ch == '-'
            || ch == '_'),
        "channel external thread key family must be canonical"
    );
    Ok(format!("{family}:{thread_id}"))
}

pub fn build_delivery_target(
    adapter_id: impl AsRef<str>,
    external_thread_key: impl AsRef<str>,
) -> Result<String> {
    let adapter_id = adapter_id.as_ref().trim();
    let external_thread_key = external_thread_key.as_ref().trim();
    ensure_redaction_safe_summary("channel delivery target adapter id", adapter_id)?;
    ensure_redaction_safe_summary("channel delivery target thread key", external_thread_key)?;
    Ok(format!("{adapter_id}:{external_thread_key}"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPairingPolicy {
    pub enabled: bool,
    pub ttl_seconds: u32,
    pub max_attempts: u32,
    pub code_derivation_key_ref: Option<String>,
}
impl Default for ChannelPairingPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            ttl_seconds: 600,
            max_attempts: 5,
            code_derivation_key_ref: None,
        }
    }
}
impl ChannelPairingPolicy {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (60..=3600).contains(&self.ttl_seconds),
            "channel pairing ttl must be 60..=3600 seconds"
        );
        ensure!(
            (1..=10).contains(&self.max_attempts),
            "channel pairing max attempts must be 1..=10"
        );
        if self.enabled {
            let key_ref = self.code_derivation_key_ref.as_deref().unwrap_or_default();
            ensure_non_empty("channel pairing code derivation key ref", key_ref)?;
            crate::CredentialReference::new(key_ref.to_owned())?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub channel_id: ChannelId,
    pub kind: ChannelKind,
    pub adapter_id: String,
    pub state: ChannelState,
    pub risk_class: ChannelRiskClass,
    pub capabilities: Vec<ChannelCapability>,
    #[serde(default)]
    pub pairing_policy: ChannelPairingPolicy,
    #[serde(default)]
    pub im_controls_enabled: bool,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
impl Channel {
    pub fn new(
        channel_id: ChannelId,
        kind: ChannelKind,
        adapter_id: impl Into<String>,
        risk_class: ChannelRiskClass,
        capabilities: Vec<ChannelCapability>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            channel_id,
            kind,
            adapter_id: adapter_id.into(),
            state: ChannelState::Disabled,
            risk_class,
            capabilities,
            pairing_policy: ChannelPairingPolicy::default(),
            im_controls_enabled: false,
            created_at: now,
            updated_at: now,
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.adapter_id.trim().is_empty(),
            "channel adapter id is required"
        );
        ensure!(
            !self.capabilities.is_empty(),
            "channel capabilities are required"
        );
        self.pairing_policy.validate()?;
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelIdentityBinding {
    pub identity_binding_id: ChannelIdentityBindingId,
    pub channel_id: ChannelId,
    pub external_user_id: String,
    pub workspace_id: String,
    pub state: ChannelIdentityBindingState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ChannelIdentityBinding {
    pub fn new(
        identity_binding_id: Uuid,
        channel_id: ChannelId,
        external_user_id: impl Into<String>,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            identity_binding_id: ChannelIdentityBindingId(identity_binding_id),
            channel_id,
            external_user_id: external_user_id.into(),
            workspace_id: workspace_id.into(),
            state: ChannelIdentityBindingState::Active,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "external user id is required"
        );
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        Ok(())
    }

    pub fn unbound(
        identity_binding_id: Uuid,
        channel_id: ChannelId,
        external_user_id: impl Into<String>,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            identity_binding_id: ChannelIdentityBindingId(identity_binding_id),
            channel_id,
            external_user_id: external_user_id.into(),
            workspace_id: workspace_id.into(),
            state: ChannelIdentityBindingState::Unbound,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelThreadBinding {
    pub thread_binding_id: ChannelThreadBindingId,
    pub channel_id: ChannelId,
    pub external_thread_id: String,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub state: ChannelThreadBindingState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ChannelThreadBinding {
    pub fn new(
        thread_binding_id: Uuid,
        channel_id: ChannelId,
        external_thread_id: impl Into<String>,
        session_id: SessionId,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            thread_binding_id: ChannelThreadBindingId(thread_binding_id),
            channel_id,
            external_thread_id: external_thread_id.into(),
            session_id,
            workspace_id: workspace_id.into(),
            state: ChannelThreadBindingState::Active,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "external thread id is required"
        );
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        Ok(())
    }

    pub fn review_needed(
        thread_binding_id: Uuid,
        channel_id: ChannelId,
        external_thread_id: impl Into<String>,
        session_id: SessionId,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            thread_binding_id: ChannelThreadBindingId(thread_binding_id),
            channel_id,
            external_thread_id: external_thread_id.into(),
            session_id,
            workspace_id: workspace_id.into(),
            state: ChannelThreadBindingState::ReviewNeeded,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelBindingDecision {
    pub binding_decision_id: ChannelBindingDecisionId,
    #[serde(default)]
    pub channel_trace_id: Option<ChannelTraceId>,
    pub channel_id: ChannelId,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub identity_binding_id: Option<ChannelIdentityBindingId>,
    pub thread_binding_id: Option<ChannelThreadBindingId>,
    pub decision_kind: ChannelBindingDecisionKind,
    pub reason: String,
    pub operator_id: String,
    pub created_at: OffsetDateTime,
}

impl ChannelBindingDecision {
    #[allow(clippy::too_many_arguments)]
    pub fn approved(
        binding_decision_id: ChannelBindingDecisionId,
        channel_id: ChannelId,
        external_user_id: impl Into<String>,
        external_thread_id: impl Into<String>,
        identity_binding_id: Option<ChannelIdentityBindingId>,
        thread_binding_id: Option<ChannelThreadBindingId>,
        reason: impl Into<String>,
        operator_id: impl Into<String>,
        created_at: OffsetDateTime,
    ) -> Self {
        Self {
            binding_decision_id,
            channel_trace_id: None,
            channel_id,
            external_user_id: external_user_id.into(),
            external_thread_id: external_thread_id.into(),
            identity_binding_id,
            thread_binding_id,
            decision_kind: ChannelBindingDecisionKind::Approved,
            reason: reason.into(),
            operator_id: operator_id.into(),
            created_at,
        }
    }

    pub fn with_channel_trace_id(mut self, channel_trace_id: ChannelTraceId) -> Self {
        self.channel_trace_id = Some(channel_trace_id);
        self
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "binding decision external user id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "binding decision external thread id is required"
        );
        ensure!(
            !self.reason.trim().is_empty(),
            "binding decision reason is required"
        );
        ensure!(
            !self.operator_id.trim().is_empty(),
            "binding decision operator id is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelIngressDiagnostic {
    pub ingress_diagnostic_id: ChannelIngressDiagnosticId,
    #[serde(default)]
    pub channel_trace_id: Option<ChannelTraceId>,
    pub channel_id: ChannelId,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub cursor: String,
    pub payload_hash: String,
    pub received_at: OffsetDateTime,
    pub normalized_at: OffsetDateTime,
    pub duplicate_reason: Option<String>,
    pub out_of_order_reason: Option<String>,
    pub attachment_skipped_reason: Option<String>,
    pub binding_decision_id: Option<ChannelBindingDecisionId>,
    pub degraded_marker: Option<String>,
    #[serde(default)]
    pub command_kind: Option<String>,
    #[serde(default)]
    pub command_outcome: Option<String>,
}

impl ChannelIngressDiagnostic {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ingress_diagnostic_id: ChannelIngressDiagnosticId,
        channel_id: ChannelId,
        external_message_id: impl Into<String>,
        external_thread_id: impl Into<String>,
        external_user_id: impl Into<String>,
        cursor: impl Into<String>,
        payload_hash: impl Into<String>,
        received_at: OffsetDateTime,
        normalized_at: OffsetDateTime,
    ) -> Self {
        Self {
            ingress_diagnostic_id,
            channel_trace_id: None,
            channel_id,
            external_message_id: external_message_id.into(),
            external_thread_id: external_thread_id.into(),
            external_user_id: external_user_id.into(),
            cursor: cursor.into(),
            payload_hash: payload_hash.into(),
            received_at,
            normalized_at,
            duplicate_reason: None,
            out_of_order_reason: None,
            attachment_skipped_reason: None,
            binding_decision_id: None,
            degraded_marker: None,
            command_kind: None,
            command_outcome: None,
        }
    }

    pub fn with_channel_trace_id(mut self, channel_trace_id: ChannelTraceId) -> Self {
        self.channel_trace_id = Some(channel_trace_id);
        self
    }

    pub fn with_attachment_skipped_reason(mut self, reason: impl Into<String>) -> Self {
        self.attachment_skipped_reason = Some(reason.into());
        self
    }

    pub fn with_binding_decision_id(
        mut self,
        binding_decision_id: ChannelBindingDecisionId,
    ) -> Self {
        self.binding_decision_id = Some(binding_decision_id);
        self
    }

    pub fn with_duplicate_reason(mut self, reason: impl Into<String>) -> Self {
        self.duplicate_reason = Some(reason.into());
        self
    }

    pub fn with_command_outcome(
        mut self,
        command_kind: impl Into<String>,
        command_outcome: impl Into<String>,
    ) -> Self {
        self.command_kind = Some(command_kind.into());
        self.command_outcome = Some(command_outcome.into());
        self
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_message_id.trim().is_empty(),
            "ingress diagnostic external message id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "ingress diagnostic external thread id is required"
        );
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "ingress diagnostic external user id is required"
        );
        ensure!(
            !self.payload_hash.trim().is_empty(),
            "ingress diagnostic payload hash is required"
        );
        if let Some(command_kind) = self.command_kind.as_deref() {
            ensure_redaction_safe_summary("channel command kind", command_kind)?;
        }
        if let Some(command_outcome) = self.command_outcome.as_deref() {
            ensure_redaction_safe_summary("channel command outcome", command_outcome)?;
        }
        ensure!(
            self.command_kind.is_some() == self.command_outcome.is_some(),
            "channel command kind and outcome must be recorded together"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngressEvent {
    pub ingress_event_id: IngressEventId,
    #[serde(default)]
    pub channel_trace_id: Option<ChannelTraceId>,
    pub channel_id: ChannelId,
    pub kind: IngressEventKind,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub text: String,
    pub attachments_json: String,
    pub created_at: OffsetDateTime,
}

impl IngressEvent {
    pub fn received_text(
        ingress_event_id: Uuid,
        channel_id: ChannelId,
        external_message_id: impl Into<String>,
        external_thread_id: impl Into<String>,
        external_user_id: impl Into<String>,
        text: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            ingress_event_id: IngressEventId(ingress_event_id),
            channel_trace_id: None,
            channel_id,
            kind: IngressEventKind::MessageReceived,
            external_message_id: external_message_id.into(),
            external_thread_id: external_thread_id.into(),
            external_user_id: external_user_id.into(),
            text: text.into(),
            attachments_json: "[]".to_owned(),
            created_at: now,
        }
    }

    pub fn with_channel_trace_id(mut self, channel_trace_id: ChannelTraceId) -> Self {
        self.channel_trace_id = Some(channel_trace_id);
        self
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_message_id.trim().is_empty(),
            "external message id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "external thread id is required"
        );
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "external user id is required"
        );
        ensure!(!self.text.trim().is_empty(), "ingress text is required");
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressEvent {
    pub egress_event_id: EgressEventId,
    #[serde(default)]
    pub channel_trace_id: Option<ChannelTraceId>,
    pub channel_id: ChannelId,
    pub thread_binding_id: ChannelThreadBindingId,
    pub kind: EgressEventKind,
    #[serde(default)]
    pub delivery_purpose: ChannelDeliveryPurpose,
    #[serde(default)]
    pub delivery_reference_id: Option<String>,
    #[serde(default)]
    pub source_evidence: Option<ChannelDeliverySourceEvidence>,
    pub body_text: String,
    pub created_at: OffsetDateTime,
}
impl EgressEvent {
    pub fn assistant_response(
        egress_event_id: Uuid,
        channel_id: ChannelId,
        thread_binding_id: ChannelThreadBindingId,
        body_text: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            egress_event_id: EgressEventId(egress_event_id),
            channel_trace_id: None,
            channel_id,
            thread_binding_id,
            kind: EgressEventKind::AssistantResponse,
            delivery_purpose: ChannelDeliveryPurpose::TaskCompletionReply,
            delivery_reference_id: None,
            source_evidence: None,
            body_text: body_text.into(),
            created_at: now,
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn pairing_template(
        egress_event_id: Uuid,
        channel_trace_id: ChannelTraceId,
        channel_id: ChannelId,
        thread_binding_id: ChannelThreadBindingId,
        delivery_purpose: ChannelDeliveryPurpose,
        delivery_reference_id: impl Into<String>,
        template_key: &str,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            egress_event_id: EgressEventId(egress_event_id),
            channel_trace_id: Some(channel_trace_id),
            channel_id,
            thread_binding_id,
            kind: EgressEventKind::AssistantResponse,
            delivery_purpose,
            delivery_reference_id: Some(delivery_reference_id.into()),
            source_evidence: None,
            body_text: format!("template:{template_key}"),
            created_at: now,
        }
    }
    pub fn control_result(
        egress_event_id: Uuid,
        channel_trace_id: ChannelTraceId,
        channel_id: ChannelId,
        thread_binding_id: ChannelThreadBindingId,
        body_text: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        let delivery_reference_id = channel_trace_id.0.to_string();
        Self {
            egress_event_id: EgressEventId(egress_event_id),
            channel_trace_id: Some(channel_trace_id),
            channel_id,
            thread_binding_id,
            kind: EgressEventKind::AssistantResponse,
            delivery_purpose: ChannelDeliveryPurpose::ControlResult,
            delivery_reference_id: Some(delivery_reference_id),
            source_evidence: None,
            body_text: body_text.into(),
            created_at: now,
        }
    }
    pub fn with_channel_trace_id(mut self, channel_trace_id: ChannelTraceId) -> Self {
        self.channel_trace_id = Some(channel_trace_id);
        self
    }
    pub fn with_source_evidence(mut self, evidence: ChannelDeliverySourceEvidence) -> Self {
        self.source_evidence = Some(evidence);
        self
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.body_text.trim().is_empty(),
            "egress body text is required"
        );
        if let Some(evidence) = self.source_evidence.as_ref() {
            ensure!(
                !evidence.workspace_id.trim().is_empty(),
                "delivery source workspace id is required"
            );
            if let Some(reference) = evidence.source_reference_id.as_deref() {
                ensure!(
                    !reference.trim().is_empty() && reference.len() <= 256,
                    "delivery source reference must be non-empty and bounded"
                );
            }
        }
        let pairing = matches!(
            self.delivery_purpose,
            ChannelDeliveryPurpose::PairingChallenge | ChannelDeliveryPurpose::PairingResult
        );
        let control = self.delivery_purpose == ChannelDeliveryPurpose::ControlResult;
        let source_bound = matches!(
            self.delivery_purpose,
            ChannelDeliveryPurpose::Scheduled | ChannelDeliveryPurpose::Delegated
        );
        let reference_required = pairing || control || source_bound;
        ensure!(
            reference_required
                == self
                    .delivery_reference_id
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty()),
            "delivery reference must match pairing, control, scheduled, or delegated purpose"
        );
        if source_bound {
            let evidence = self
                .source_evidence
                .as_ref()
                .context("scheduled and delegated delivery requires source evidence")?;
            ensure!(
                evidence.source_reference_id == self.delivery_reference_id,
                "delivery source reference must match delivery reference"
            );
        }
        if pairing {
            let expected = match self.delivery_purpose {
                ChannelDeliveryPurpose::PairingChallenge => "template:channel_pairing_challenge_v1",
                ChannelDeliveryPurpose::PairingResult => "template:channel_pairing_result_v1",
                _ => unreachable!(),
            };
            ensure!(
                self.body_text == expected,
                "pairing egress must store fixed template metadata"
            );
            ensure!(
                self.channel_trace_id.is_some(),
                "pairing egress requires channel trace id"
            );
        }
        if control {
            let trace_id = self
                .channel_trace_id
                .as_ref()
                .context("control egress requires channel trace id")?;
            ensure!(
                self.delivery_reference_id.as_deref() == Some(trace_id.0.to_string().as_str()),
                "control delivery reference must equal channel trace id"
            );
            ensure_control_response_text(&self.body_text)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryAttempt {
    pub delivery_attempt_id: DeliveryAttemptId,
    #[serde(default)]
    pub channel_trace_id: Option<ChannelTraceId>,
    pub egress_event_id: EgressEventId,
    pub state: DeliveryAttemptState,
    pub details: String,
    pub retry_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: Option<OffsetDateTime>,
    pub last_error: Option<String>,
    pub terminal_reason: Option<String>,
    pub adapter_payload_hash: Option<String>,
    #[serde(default)]
    pub provider_message_id_summary: Option<String>,
    #[serde(default)]
    pub governance_decision: Option<String>,
    #[serde(default)]
    pub governance_reason_code: Option<String>,
    #[serde(default)]
    pub next_eligible_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl DeliveryAttempt {
    pub fn queued(
        delivery_attempt_id: Uuid,
        egress_event_id: EgressEventId,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            delivery_attempt_id: DeliveryAttemptId(delivery_attempt_id),
            channel_trace_id: None,
            egress_event_id,
            state: DeliveryAttemptState::Queued,
            details: String::new(),
            retry_count: 0,
            max_attempts: 3,
            next_attempt_at: None,
            last_error: None,
            terminal_reason: None,
            adapter_payload_hash: None,
            provider_message_id_summary: None,
            governance_decision: None,
            governance_reason_code: None,
            next_eligible_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn with_channel_trace_id(mut self, channel_trace_id: ChannelTraceId) -> Self {
        self.channel_trace_id = Some(channel_trace_id);
        self
    }

    pub fn governance_deferred(
        mut self,
        disposition: ChannelDeliveryGovernanceDisposition,
        reason: ChannelDeliveryGovernanceReason,
        next_eligible_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Self {
        debug_assert!(matches!(
            disposition,
            ChannelDeliveryGovernanceDisposition::Paused
                | ChannelDeliveryGovernanceDisposition::Retry
        ));
        self.state = DeliveryAttemptState::RetryScheduled;
        self.governance_decision = Some(disposition.as_str().to_owned());
        self.governance_reason_code = Some(reason.as_str().to_owned());
        self.next_eligible_at = Some(next_eligible_at);
        self.next_attempt_at = Some(next_eligible_at);
        self.last_error = Some(reason.as_str().to_owned());
        self.updated_at = now;
        self
    }

    pub fn governance_rejected(
        mut self,
        reason: ChannelDeliveryGovernanceReason,
        now: OffsetDateTime,
    ) -> Self {
        self.state = DeliveryAttemptState::Failed;
        self.governance_decision = Some(
            ChannelDeliveryGovernanceDisposition::DeadLetter
                .as_str()
                .to_owned(),
        );
        self.governance_reason_code = Some(reason.as_str().to_owned());
        self.next_eligible_at = None;
        self.next_attempt_at = None;
        self.terminal_reason = Some(reason.as_str().to_owned());
        self.updated_at = now;
        self
    }

    pub fn in_progress(mut self, now: OffsetDateTime) -> Self {
        self.state = DeliveryAttemptState::InProgress;
        self.next_attempt_at = None;
        self.updated_at = now;
        self
    }

    pub fn sent(self, adapter_payload_hash: impl Into<String>, now: OffsetDateTime) -> Self {
        self.sent_with_provider_summary(adapter_payload_hash, None, now)
    }

    pub fn sent_with_provider_summary(
        mut self,
        adapter_payload_hash: impl Into<String>,
        provider_message_id_summary: Option<String>,
        now: OffsetDateTime,
    ) -> Self {
        self.state = DeliveryAttemptState::Sent;
        self.next_attempt_at = None;
        self.last_error = None;
        self.terminal_reason = None;
        self.adapter_payload_hash = Some(adapter_payload_hash.into());
        self.provider_message_id_summary = provider_message_id_summary;
        self.updated_at = now;
        self
    }

    pub fn retry_scheduled(
        mut self,
        last_error: impl Into<String>,
        next_attempt_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Self {
        self.state = DeliveryAttemptState::RetryScheduled;
        self.retry_count += 1;
        self.next_attempt_at = Some(next_attempt_at);
        self.last_error = Some(last_error.into());
        self.updated_at = now;
        self
    }

    pub fn degraded(mut self, terminal_reason: impl Into<String>, now: OffsetDateTime) -> Self {
        self.state = DeliveryAttemptState::Degraded;
        self.next_attempt_at = None;
        self.terminal_reason = Some(terminal_reason.into());
        self.updated_at = now;
        self
    }

    pub fn failed(mut self, terminal_reason: impl Into<String>, now: OffsetDateTime) -> Self {
        self.state = DeliveryAttemptState::Failed;
        self.next_attempt_at = None;
        self.terminal_reason = Some(terminal_reason.into());
        self.updated_at = now;
        self
    }

    pub fn canceled(mut self, terminal_reason: impl Into<String>, now: OffsetDateTime) -> Self {
        self.state = DeliveryAttemptState::Canceled;
        self.next_attempt_at = None;
        self.terminal_reason = Some(terminal_reason.into());
        self.updated_at = now;
        self
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.max_attempts > 0,
            "delivery max attempts must be positive"
        );
        ensure!(
            self.retry_count <= self.max_attempts,
            "delivery retry count cannot exceed max attempts"
        );
        if matches!(self.state, DeliveryAttemptState::RetryScheduled) {
            ensure!(
                self.next_attempt_at.is_some(),
                "retry scheduled delivery requires next attempt time"
            );
            ensure!(
                self.last_error
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|value| !value.is_empty()),
                "retry scheduled delivery requires last error"
            );
        }
        if matches!(
            self.state,
            DeliveryAttemptState::Degraded
                | DeliveryAttemptState::Failed
                | DeliveryAttemptState::Canceled
        ) {
            ensure!(
                self.terminal_reason
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|value| !value.is_empty()),
                "terminal delivery state requires terminal reason"
            );
        }
        if matches!(self.state, DeliveryAttemptState::Sent) {
            ensure!(
                self.adapter_payload_hash
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|value| !value.is_empty()),
                "sent delivery requires adapter payload hash"
            );
        }
        if let Some(summary) = self.provider_message_id_summary.as_deref() {
            ensure!(
                summary.len() <= 128
                    && !summary.chars().any(char::is_whitespace)
                    && (summary.starts_with("provider:***") || summary.starts_with("om:***")),
                "provider message id summary must be bounded and redacted"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelTaskDeliveryLink {
    pub task_delivery_link_id: ChannelTaskDeliveryLinkId,
    pub task_id: TaskId,
    pub delivery_purpose: String,
    pub egress_event_id: EgressEventId,
    pub delivery_attempt_id: DeliveryAttemptId,
    pub created_at: OffsetDateTime,
}

impl ChannelTaskDeliveryLink {
    pub fn validate(&self) -> Result<()> {
        ensure_redaction_safe_summary("channel task delivery purpose", &self.delivery_purpose)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryWorkerLeaseRecord {
    pub lease_name: String,
    pub holder_id: String,
    pub acquired_at: OffsetDateTime,
    pub heartbeat_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub last_tick_started_at: Option<OffsetDateTime>,
    pub last_tick_finished_at: Option<OffsetDateTime>,
    pub last_tick_result_summary: Option<String>,
}

impl ChannelDeliveryWorkerLeaseRecord {
    pub fn validate(&self) -> Result<()> {
        ensure_redaction_safe_summary("channel delivery worker lease name", &self.lease_name)?;
        ensure_redaction_safe_holder_id("channel delivery worker holder id", &self.holder_id)?;
        ensure!(
            self.expires_at > self.heartbeat_at,
            "channel delivery worker lease expiry must be after heartbeat"
        );
        if let (Some(started), Some(finished)) =
            (self.last_tick_started_at, self.last_tick_finished_at)
        {
            ensure!(
                finished >= started,
                "channel delivery worker tick finish cannot precede start"
            );
        }
        if let Some(summary) = self.last_tick_result_summary.as_deref() {
            ensure_redaction_safe_tick_summary("channel delivery worker tick summary", summary)?;
        }
        Ok(())
    }

    pub fn holder_summary(&self) -> Result<String> {
        summarize_channel_delivery_worker_holder(&self.holder_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryWorkerLeaseStatus {
    pub enabled: bool,
    pub lease_name: String,
    pub holder_summary: Option<String>,
    pub held_by_current_process: bool,
    pub heartbeat_at: Option<OffsetDateTime>,
    pub expires_at: Option<OffsetDateTime>,
    pub last_tick_started_at: Option<OffsetDateTime>,
    pub last_tick_finished_at: Option<OffsetDateTime>,
    pub last_tick_result_summary: Option<String>,
    pub contention_state: String,
    pub backoff_reason: Option<String>,
}

pub fn summarize_channel_delivery_worker_holder(holder_id: &str) -> Result<String> {
    ensure_redaction_safe_holder_id("channel delivery worker holder id", holder_id)?;
    let suffix = holder_id
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    Ok(format!("holder:***{suffix}"))
}

pub fn summarize_channel_delivery_tick_result(
    processed_attempts: usize,
    sent: usize,
    retry_scheduled: usize,
    degraded: usize,
    failed: usize,
) -> Result<String> {
    let summary = format!(
        "processed={processed_attempts} sent={sent} retry_scheduled={retry_scheduled} degraded={degraded} failed={failed}"
    );
    ensure_redaction_safe_tick_summary("channel delivery worker tick summary", &summary)?;
    Ok(summary)
}

fn ensure_non_empty(label: &str, value: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{label} is required");
    Ok(())
}

fn ensure_sha256_key(label: &str, value: &str) -> Result<()> {
    ensure_non_empty(label, value)?;
    ensure!(is_sha256_key(value), "{label} must use sha256:<hex>");
    Ok(())
}

fn ensure_control_reason_code(value: &str) -> Result<()> {
    ensure_non_empty("channel control reason code", value)?;
    ensure!(
        value.len() <= 96
            && value.contains('.')
            && value.chars().all(|character| {
                character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || matches!(character, '.' | '_' | '-')
            })
            && !contains_protocol_secret_marker(value),
        "channel control reason code must be a stable redaction-safe code"
    );
    Ok(())
}

fn ensure_control_response_text(value: &str) -> Result<()> {
    ensure_non_empty("channel control response", value)?;
    ensure!(
        value.len() <= 512,
        "channel control response must be at most 512 UTF-8 bytes"
    );
    ensure!(
        !contains_query_secret(value)
            && !looks_like_raw_callback_json(value)
            && !contains_protocol_secret_marker(value)
            && !contains_bearer_token_marker(value),
        "channel control response must be redaction safe"
    );
    ensure!(
        !value
            .split(|character: char| !character.is_ascii_alphanumeric())
            .any(|token| ChannelPairingCode::parse(token).is_ok()),
        "channel control response must not contain pairing-code-shaped tokens"
    );
    Ok(())
}

fn ensure_redaction_safe_summary(label: &str, value: &str) -> Result<()> {
    ensure_non_empty(label, value)?;
    ensure!(
        !looks_like_raw_secret(value)
            && !contains_query_secret(value)
            && !looks_like_raw_callback_json(value)
            && !contains_protocol_secret_marker(value),
        "{label} must be redaction safe"
    );
    Ok(())
}

fn ensure_redaction_safe_message(label: &str, value: &str) -> Result<()> {
    ensure_redaction_safe_summary(label, value)?;
    ensure!(value.len() <= 160, "{label} must be short");
    Ok(())
}

fn ensure_redaction_safe_holder_id(label: &str, value: &str) -> Result<()> {
    ensure_non_empty(label, value)?;
    ensure!(
        is_redaction_safe_holder_shape(value)
            && !looks_like_raw_holder_secret(value)
            && !contains_query_secret(value)
            && !looks_like_raw_callback_json(value)
            && !contains_protocol_secret_marker(value)
            && !contains_bearer_token_marker(value),
        "{label} must be redaction safe"
    );
    Ok(())
}

fn is_redaction_safe_holder_shape(value: &str) -> bool {
    value.len() <= 96
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
        && value.chars().any(|ch| matches!(ch, '-' | '_' | ':' | '.'))
}

fn looks_like_raw_holder_secret(value: &str) -> bool {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("sk-live")
        || (trimmed.len() >= 32 && trimmed.chars().all(|ch| ch.is_ascii_alphanumeric()))
}

fn ensure_redaction_safe_tick_summary(label: &str, value: &str) -> Result<()> {
    ensure_non_empty(label, value)?;
    ensure!(
        !contains_query_secret(value)
            && !looks_like_raw_callback_json(value)
            && !contains_protocol_secret_marker(value)
            && !contains_bearer_token_marker(value),
        "{label} must be redaction safe"
    );
    ensure!(value.len() <= 160, "{label} must be short");
    Ok(())
}

fn contains_query_secret(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("?token=")
        || lower.contains("&token=")
        || lower.contains("?secret=")
        || lower.contains("&secret=")
        || lower.contains("?key=")
        || lower.contains("&key=")
}

fn contains_protocol_secret_marker(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("app_secret")
        || lower.contains("verification_token")
        || lower.contains("encrypt_key")
        || lower.contains("tenant_access_token")
        || lower.contains("raw_payload")
        || lower.contains("raw_response")
        || lower.contains("\"token\"")
}

fn contains_bearer_token_marker(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("bearer ")
}

fn looks_like_raw_callback_json(value: &str) -> bool {
    let trimmed = value.trim();
    (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || trimmed.contains("\"schema\"")
        || trimmed.contains("\"header\"")
        || trimmed.contains("\"event\"")
}

fn is_sha256_key(value: &str) -> bool {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn looks_like_raw_secret(value: &str) -> bool {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if is_sha256_key(trimmed) {
        return false;
    }
    lower.contains("sk-live")
        || lower.contains("app_secret=")
        || lower.contains("verification_token=")
        || lower.contains("encrypt_key=")
        || (trimmed.len() >= 32 && !trimmed.contains("://") && !trimmed.contains("***"))
}
