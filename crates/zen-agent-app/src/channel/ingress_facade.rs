use std::fmt;

use super::api::{ChannelIngressRequest, ChannelIngressResult, GatewaySubmitPromptResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngressKind {
    Gateway,
    Channel,
}

impl IngressKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gateway => "gateway",
            Self::Channel => "channel",
        }
    }
}

impl TryFrom<&str> for IngressKind {
    type Error = SubmitIngressValidationError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "gateway" => Ok(Self::Gateway),
            "channel" => Ok(Self::Channel),
            _ => Err(SubmitIngressValidationError::UnsupportedIngressKind),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngressField {
    AdapterId,
    ExternalMessageId,
    ExternalThreadId,
    ExternalUserId,
    Text,
    AttachmentsJson,
}

impl IngressField {
    const fn as_str(self) -> &'static str {
        match self {
            Self::AdapterId => "adapter_id",
            Self::ExternalMessageId => "external_message_id",
            Self::ExternalThreadId => "external_thread_id",
            Self::ExternalUserId => "external_user_id",
            Self::Text => "text",
            Self::AttachmentsJson => "attachments_json",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitIngressValidationError {
    UnsupportedIngressKind,
    MissingRequiredField(IngressField),
    ForbiddenField(IngressField),
}

impl fmt::Display for SubmitIngressValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedIngressKind => {
                formatter.write_str("ingress kind must be gateway or channel")
            }
            Self::MissingRequiredField(field) => write!(
                formatter,
                "submit ingress field {} is required",
                field.as_str()
            ),
            Self::ForbiddenField(field) => write!(
                formatter,
                "submit ingress field {} is forbidden for this ingress kind",
                field.as_str()
            ),
        }
    }
}

impl std::error::Error for SubmitIngressValidationError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitIngressRequest {
    pub ingress_kind: String,
    pub adapter_id: String,
    pub external_message_id: Option<String>,
    pub external_thread_id: String,
    pub external_user_id: Option<String>,
    pub text: String,
    pub attachments_json: Option<String>,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayIngressRequest {
    pub gateway_name: String,
    pub external_thread_id: String,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidatedSubmitIngressRequest {
    Gateway(GatewayIngressRequest),
    Channel(ChannelIngressRequest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitIngressResult {
    Gateway(GatewaySubmitPromptResult),
    Channel(ChannelIngressResult),
}
