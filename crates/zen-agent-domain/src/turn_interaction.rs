use std::collections::HashSet;

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    ApprovalSource, ExecutionOrigin, ModelMessage, ModelMessageRole, ModelToolCall, SessionId,
    TaskId, UserId,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InteractionId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    Question,
    PlanReview,
}

impl InteractionKind {
    pub fn tool_name(self) -> &'static str {
        match self {
            Self::Question => "ask_user_question",
            Self::PlanReview => "plan.submit",
        }
    }

    pub fn for_tool(name: &str) -> Option<Self> {
        match name {
            "ask_user_question" => Some(Self::Question),
            "plan.submit" => Some(Self::PlanReview),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionModelRoute {
    pub route_id: String,
    pub provider: String,
    pub model: String,
    pub profile_id: Option<String>,
}

impl InteractionModelRoute {
    pub fn matches(&self, route_id: &str, provider: &str, model: &str) -> bool {
        self.route_id == route_id && self.provider == provider && self.model == model
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionPromptMode {
    #[default]
    Normal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionCheckpoint {
    pub origin: ExecutionOrigin,
    pub project_id: Option<crate::ProjectId>,
    pub route: InteractionModelRoute,
    pub capabilities: Vec<InteractionKind>,
    #[serde(default)]
    pub prompt_mode: InteractionPromptMode,
    pub approval_source: ApprovalSource,
    pub remaining_model_steps: usize,
    pub unknown_or_invisible_reject_count: u32,
    pub next_event_sequence: i64,
    pub messages: Vec<ModelMessage>,
}

impl InteractionCheckpoint {
    pub fn batch(&self, kind: InteractionKind, call_id: &str) -> Result<InteractionBatch> {
        let last = self
            .messages
            .last()
            .ok_or_else(|| anyhow::anyhow!("interaction.missing_batch"))?;
        ensure!(
            last.role == ModelMessageRole::Assistant,
            "interaction.missing_batch"
        );
        InteractionBatch::select(&last.tool_calls, |call| {
            call.tool_call_id == call_id && call.tool_name == kind.tool_name()
        })?
        .ok_or_else(|| anyhow::anyhow!("interaction.missing_batch"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionState {
    Pending,
    Resolved,
    Cancelled,
    Expired,
}

impl InteractionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Resolved => "resolved",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionBinding {
    pub owner_id: UserId,
    pub workspace_id: String,
    pub session_id: SessionId,
    pub task_id: TaskId,
    pub turn_id: String,
    pub tool_call_id: String,
}

/// Server-created pause request. The checkpoint is private to the turn executor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTurnInteraction {
    pub interaction_id: InteractionId,
    pub binding: InteractionBinding,
    pub kind: InteractionKind,
    pub payload: Value,
    pub plan_mode_default: bool,
    pub checkpoint: InteractionCheckpoint,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnInteraction {
    pub interaction_id: InteractionId,
    pub binding: InteractionBinding,
    pub kind: InteractionKind,
    pub state: InteractionState,
    pub revision: u64,
    pub payload: Value,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserQuestion {
    pub question: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    pub allow_free_text: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanSubmission {
    pub markdown: String,
    pub expected_revision: Option<u64>,
}

impl PlanSubmission {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.markdown.trim().is_empty() && self.markdown.len() <= 16 * 1024,
            "interaction.invalid_plan"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanReview {
    pub plan_id: String,
    pub plan_revision: u64,
    pub digest: String,
    pub markdown: String,
}

impl UserQuestion {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.question.len() <= 1024 && !self.question.trim().is_empty(),
            "interaction.invalid_question"
        );
        ensure!(self.options.len() <= 4, "interaction.invalid_options");
        let mut ids = HashSet::new();
        for option in &self.options {
            ensure!(
                !option.id.is_empty()
                    && option.id.len() <= 64
                    && option
                        .id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                    && !option.label.trim().is_empty()
                    && option.label.len() <= 256
                    && ids.insert(&option.id),
                "interaction.invalid_options"
            );
        }
        Ok(())
    }

    pub fn allows_text(&self) -> bool {
        self.options.is_empty() || self.allow_free_text.unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InteractionDecision {
    ChooseOption {
        option_id: String,
    },
    AnswerText {
        text: String,
    },
    ApprovePlan {
        plan_id: String,
        plan_revision: u64,
        digest: String,
    },
    ReturnPlan {
        plan_id: String,
        plan_revision: u64,
        digest: String,
        feedback: String,
    },
    CancelInteraction,
}

impl InteractionDecision {
    pub fn for_plan(&self, plan: &PlanReview) -> Result<(InteractionState, Value)> {
        let (id, revision, digest, status, feedback) = match self {
            Self::ApprovePlan {
                plan_id,
                plan_revision,
                digest,
            } => (plan_id, plan_revision, digest, "approved", None),
            Self::ReturnPlan {
                plan_id,
                plan_revision,
                digest,
                feedback,
            } => {
                ensure!(
                    !feedback.trim().is_empty() && feedback.len() <= 4096,
                    "interaction.invalid_decision"
                );
                (plan_id, plan_revision, digest, "returned", Some(feedback))
            }
            Self::CancelInteraction => {
                return Ok((
                    InteractionState::Cancelled,
                    serde_json::json!({"status": "cancelled"}),
                ));
            }
            _ => anyhow::bail!("interaction.invalid_decision"),
        };
        ensure!(
            id == &plan.plan_id && *revision == plan.plan_revision && digest == &plan.digest,
            "interaction.revision_conflict"
        );
        let mut result = serde_json::json!({
            "status": status, "plan_id": id, "plan_revision": revision, "digest": digest
        });
        if let Some(feedback) = feedback {
            result["feedback"] = serde_json::json!(feedback);
        }
        Ok((InteractionState::Resolved, result))
    }

    pub fn for_question(&self, question: &UserQuestion) -> Result<(InteractionState, Value)> {
        let result = match self {
            Self::ChooseOption { option_id }
                if question
                    .options
                    .iter()
                    .any(|option| &option.id == option_id) =>
            {
                serde_json::json!({"status": "answered", "option_id": option_id})
            }
            Self::AnswerText { text }
                if question.allows_text() && !text.trim().is_empty() && text.len() <= 4096 =>
            {
                serde_json::json!({"status": "answered", "text": text})
            }
            Self::CancelInteraction => {
                return Ok((
                    InteractionState::Cancelled,
                    serde_json::json!({"status": "cancelled"}),
                ))
            }
            _ => anyhow::bail!("interaction.invalid_decision"),
        };
        Ok((InteractionState::Resolved, result))
    }
}

/// A provider batch with exactly one call admitted for interaction processing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionBatch {
    calls: Vec<ModelToolCall>,
    interactive_index: usize,
}

impl InteractionBatch {
    pub fn select(
        calls: &[ModelToolCall],
        is_visible_interaction: impl FnMut(&ModelToolCall) -> bool,
    ) -> Result<Option<Self>> {
        let Some(interactive_index) = calls.iter().position(is_visible_interaction) else {
            return Ok(None);
        };

        let mut seen = HashSet::with_capacity(calls.len());
        ensure!(
            calls.iter().all(|call| {
                !call.tool_call_id.is_empty() && seen.insert(call.tool_call_id.as_str())
            }),
            "interaction.invalid_provider_call_ids"
        );

        Ok(Some(Self {
            calls: calls.to_vec(),
            interactive_index,
        }))
    }

    pub fn interactive_call(&self) -> &ModelToolCall {
        &self.calls[self.interactive_index]
    }

    /// Pair the admitted call's result and synthetic skip results with the original declaration.
    pub fn complete(&self, result: ModelMessage) -> Result<Vec<ModelMessage>> {
        let call = self.interactive_call();
        ensure!(
            result.role == ModelMessageRole::Tool
                && result.tool_call_id.as_deref() == Some(call.tool_call_id.as_str())
                && result.tool_name.as_deref() == Some(call.tool_name.as_str())
                && result.tool_calls.is_empty(),
            "interaction.result_call_mismatch"
        );

        let skipped = |call: &ModelToolCall| {
            ModelMessage::tool(
                &call.tool_call_id,
                Some(call.tool_name.clone()),
                r#"{"status":"skipped","reason_code":"interaction.batch_skipped"}"#,
            )
        };
        let mut messages = Vec::with_capacity(self.calls.len());
        messages.extend(self.calls[..self.interactive_index].iter().map(skipped));
        messages.push(result);
        messages.extend(self.calls[self.interactive_index + 1..].iter().map(skipped));
        Ok(messages)
    }
}
