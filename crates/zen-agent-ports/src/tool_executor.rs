use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use zen_agent_domain::{
    ContextReductionPolicy, SandboxProfile, ToolBackend, ToolOutputCompactionEvidence,
};

use crate::ExecutionCancellationSafety;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolExecutionContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub sandbox_profile: SandboxProfile,
}

impl ToolExecutionContext {
    pub fn test_default() -> Self {
        Self {
            workspace_id: "default".to_owned(),
            session_id: "00000000-0000-0000-0000-000000000000".to_owned(),
            task_id: "00000000-0000-0000-0000-000000000000".to_owned(),
            authorization_root: std::env::temp_dir().join("workspace-root"),
            working_directory: std::env::temp_dir().join("workspace-root"),
            sandbox_profile: SandboxProfile::no_external_access(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolExecutionRequest {
    pub tool_name: String,
    pub input_json: String,
    pub context: ToolExecutionContext,
    pub backend: Option<ToolBackend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_result_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolExecutionStatus {
    Succeeded,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolExecutionResult {
    pub output_json: String,
    pub status: ToolExecutionStatus,
}

impl ToolExecutionResult {
    pub fn succeeded(output_json: impl Into<String>) -> Self {
        Self {
            output_json: output_json.into(),
            status: ToolExecutionStatus::Succeeded,
        }
    }

    pub fn failed_with_evidence(
        message: impl Into<String>,
        output_json: impl Into<String>,
    ) -> Self {
        Self {
            output_json: output_json.into(),
            status: ToolExecutionStatus::Failed {
                message: message.into(),
            },
        }
    }

    pub fn is_failed(&self) -> bool {
        matches!(self.status, ToolExecutionStatus::Failed { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutputCompactionRequest {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub original_output_json: String,
    pub reduction_policy: ContextReductionPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutputCompactionResult {
    pub compacted_output_json: String,
    pub evidence: ToolOutputCompactionEvidence,
}

#[async_trait]
pub trait ToolExecutorPort: Send + Sync {
    fn cancellation_safety(&self, _request: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Unbounded
    }

    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult>;
}

#[async_trait]
pub trait ToolOutputCompactorPort: Send + Sync {
    async fn compact_tool_output(
        &self,
        request: ToolOutputCompactionRequest,
    ) -> Result<ToolOutputCompactionResult>;
}
