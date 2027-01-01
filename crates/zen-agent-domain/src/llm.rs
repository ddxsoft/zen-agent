use serde::{Deserialize, Serialize};

use crate::ToolSpec;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelMessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelMessage {
    pub role: ModelMessageRole,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub tool_calls: Vec<ModelToolCall>,
}

impl ModelMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: ModelMessageRole::System,
            content: content.into(),
            reasoning_content: None,
            tool_call_id: None,
            tool_name: None,
            tool_calls: Vec::new(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ModelMessageRole::User,
            content: content.into(),
            reasoning_content: None,
            tool_call_id: None,
            tool_name: None,
            tool_calls: Vec::new(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ModelMessageRole::Assistant,
            content: content.into(),
            reasoning_content: None,
            tool_call_id: None,
            tool_name: None,
            tool_calls: Vec::new(),
        }
    }

    pub fn assistant_tool_calls(tool_calls: Vec<ModelToolCall>) -> Self {
        Self::assistant_tool_calls_with_reasoning(tool_calls, None)
    }

    pub fn assistant_tool_calls_with_reasoning(
        tool_calls: Vec<ModelToolCall>,
        reasoning_content: Option<String>,
    ) -> Self {
        Self {
            role: ModelMessageRole::Assistant,
            content: String::new(),
            reasoning_content: reasoning_content.filter(|text| !text.is_empty()),
            tool_call_id: None,
            tool_name: None,
            tool_calls,
        }
    }

    pub fn with_reasoning_content(mut self, reasoning_content: Option<String>) -> Self {
        self.reasoning_content = reasoning_content.filter(|text| !text.is_empty());
        self
    }

    pub fn tool(
        tool_call_id: impl Into<String>,
        tool_name: Option<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: ModelMessageRole::Tool,
            content: content.into(),
            reasoning_content: None,
            tool_call_id: Some(tool_call_id.into()),
            tool_name,
            tool_calls: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionRequest {
    pub messages: Vec<ModelMessage>,
    pub tools: Vec<ToolSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelToolCall {
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatCompletionOutcome {
    FinalAssistantMessage { assistant_message: ModelMessage },
    ToolCalls { tool_calls: Vec<ModelToolCall> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionResult {
    pub outcome: ChatCompletionOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatModelStreamEvent {
    MessageStarted,
    AssistantTextDelta {
        delta: String,
    },
    ThinkingDelta {
        delta: String,
    },
    ToolCallStarted {
        id: String,
        name: String,
    },
    ToolCallArgumentsDelta {
        id: String,
        delta: String,
    },
    ToolCallEnded {
        id: String,
    },
    ToolCallsReady {
        tool_calls: Vec<ModelToolCall>,
    },
    Usage {
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    },
    MessageEnded {
        finish_reason: Option<String>,
    },
}
