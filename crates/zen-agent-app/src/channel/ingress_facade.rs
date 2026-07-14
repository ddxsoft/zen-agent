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

fn require_non_blank(value: &str, field: IngressField) -> Result<(), SubmitIngressValidationError> {
    if value.trim().is_empty() {
        Err(SubmitIngressValidationError::MissingRequiredField(field))
    } else {
        Ok(())
    }
}

fn take_required(
    value: Option<String>,
    field: IngressField,
) -> Result<String, SubmitIngressValidationError> {
    match value {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(SubmitIngressValidationError::MissingRequiredField(field)),
    }
}

fn reject_present(
    value: &Option<String>,
    field: IngressField,
) -> Result<(), SubmitIngressValidationError> {
    if value.is_some() {
        Err(SubmitIngressValidationError::ForbiddenField(field))
    } else {
        Ok(())
    }
}

pub fn validate_submit_ingress_request(
    request: SubmitIngressRequest,
) -> Result<ValidatedSubmitIngressRequest, SubmitIngressValidationError> {
    let SubmitIngressRequest {
        ingress_kind,
        adapter_id,
        external_message_id,
        external_thread_id,
        external_user_id,
        text,
        attachments_json,
        skill_names,
    } = request;

    let ingress_kind = IngressKind::try_from(ingress_kind.as_str())?;
    require_non_blank(&adapter_id, IngressField::AdapterId)?;
    require_non_blank(&external_thread_id, IngressField::ExternalThreadId)?;
    require_non_blank(&text, IngressField::Text)?;

    match ingress_kind {
        IngressKind::Gateway => {
            reject_present(&external_message_id, IngressField::ExternalMessageId)?;
            reject_present(&external_user_id, IngressField::ExternalUserId)?;
            reject_present(&attachments_json, IngressField::AttachmentsJson)?;
            Ok(ValidatedSubmitIngressRequest::Gateway(
                GatewayIngressRequest {
                    gateway_name: adapter_id,
                    external_thread_id,
                    prompt_text: text,
                    skill_names,
                },
            ))
        }
        IngressKind::Channel => Ok(ValidatedSubmitIngressRequest::Channel(
            ChannelIngressRequest {
                adapter_id,
                external_message_id: take_required(
                    external_message_id,
                    IngressField::ExternalMessageId,
                )?,
                external_thread_id,
                external_user_id: take_required(external_user_id, IngressField::ExternalUserId)?,
                text,
                attachments_json: attachments_json.unwrap_or_default(),
                cursor: None,
                received_at: None,
                skill_names,
            },
        )),
    }
}
