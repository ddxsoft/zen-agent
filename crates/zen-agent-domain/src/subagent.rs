use serde::{Deserialize, Serialize};

use crate::TaskId;

pub const SUBAGENT_READONLY_TOOLS: [&str; 4] = [
    "native.fs.read",
    "native.fs.list",
    "native.fs.glob",
    "native.fs.grep",
];

pub const SUBAGENT_WEB_RESEARCH_TOOLS: [&str; 2] = ["native.web.search", "native.web.fetch"];

pub const SUBAGENT_PARENT_TOOL_PREFIX: &str = "native.agent.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentPreset {
    Readonly,
    WebResearch,
    #[default]
    Legacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubagentState {
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Canceled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentResourceLimit {
    pub model_steps: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentResult {
    pub child_id: TaskId,
    pub preset: SubagentPreset,
    pub state: SubagentState,
    pub summary: String,
    pub body_digest: String,
    pub sources: Vec<String>,
    pub gaps: Vec<String>,
}
