// Presentation consumes these DTOs through the snapshot-only boundary.
pub use crate::skill_usage::{
    SessionSkillUsageSnapshot, SkillUsageLastTurn, SkillUsageSelection, SkillUsageSourceKind,
    SkillUsageSourceScope, SkillUseReviewSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlaneStatusSnapshot {
    pub service_name: String,
    pub status: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
    pub skill_packages: Vec<SkillPackageSummarySnapshot>,
    pub remote_registries: Vec<RemoteRegistrySourceOperatorSnapshot>,
    pub remote_staged_proposals: Vec<RemoteRegistryStagedProposalSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryApplySnapshot {
    pub state: String,
    pub reason_code: String,
    pub config_revision: Option<String>,
    pub next_action: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedRuntimeStatusSnapshot {
    pub runtime_kind: String,
    pub enabled: bool,
    pub required_version: String,
    pub resolution_state: String,
    pub resolution_source: String,
    pub reason_code: String,
    pub resolved_version: Option<String>,
    pub path_label: Option<String>,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub operator_hint: Option<String>,
    pub side_effects: String,
    pub latest_bootstrap_state: Option<String>,
    pub latest_bootstrap_reason_code: Option<String>,
    pub latest_bootstrap_source: Option<String>,
    pub latest_bootstrap_cache_key: Option<String>,
    pub latest_bootstrap_checksum_state: Option<String>,
    pub latest_bootstrap_download_source_label: Option<String>,
    pub latest_bootstrap_path_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSourcePolicyRuleSnapshot {
    pub source_label: String,
    pub url_prefix: String,
    pub required_checksum: bool,
    pub supported_platforms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSourcePolicySnapshot {
    pub policy_id: String,
    pub enabled: bool,
    pub offline_mode: bool,
    pub rules: Vec<RuntimeSourcePolicyRuleSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationSnapshot {
    pub manager: String,
    pub state: String,
    pub reason_code: String,
    pub manifest_path_label: String,
    pub lockfile_path_label: Option<String>,
    pub dependency_root_label: Option<String>,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationCommandPreviewSnapshot {
    pub executable: String,
    pub args: Vec<String>,
    pub working_dir_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationProposalSnapshot {
    pub proposal_id: String,
    pub manager: String,
    pub state: String,
    pub reason_code: String,
    pub command: Option<DependencyPreparationCommandPreviewSnapshot>,
    pub workspace_impact_summary: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval: bool,
    pub run_policy: String,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationRunResult {
    pub proposal_id: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheEntrySnapshot {
    pub runtime_kind: String,
    pub cache_key: String,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub manifest_status: String,
    pub verification_state: Option<String>,
    pub checksum_state: Option<String>,
    pub source_label: Option<String>,
    pub path_label: String,
    pub reason_code: String,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCachePruneProposalSnapshot {
    pub proposal_id: String,
    pub dry_run: bool,
    pub entries: Vec<RuntimeCacheEntrySnapshot>,
    pub reason_code: String,
    pub requires_operator_intent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheCleanupEvidenceSnapshot {
    pub proposal_id: String,
    pub applied: bool,
    pub deleted_cache_keys: Vec<String>,
    pub skipped_cache_keys: Vec<String>,
    pub reason_code: String,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptItemSnapshot {
    pub sequence_no: u64,
    pub role: String,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptSnapshot {
    pub session_id: String,
    pub items: Vec<TranscriptItemSnapshot>,
    pub runtime_event_count: u64,
    pub last_event_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventSnapshot {
    pub session_id: String,
    pub sequence_no: u64,
    pub event_type: String,
    pub payload_json: String,
    pub recorded_at: String,
    pub requested_after_sequence_no: u64,
    pub latest_sequence_no: u64,
    pub replay_kind: String,
    pub stream_terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ExecutionTodoSnapshot {
    pub revision: u64,
    pub items: Vec<ExecutionTodoItemSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ExecutionTodoItemSnapshot {
    pub id: String,
    pub text: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // Public snapshot layout is retained for API compatibility.
pub enum RuntimeApprovalEventSnapshot {
    Required(ApprovalRequestSnapshot),
    Resolved {
        approval_request_id: String,
        approval_state: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantDeltaSnapshot {
    pub stream_id: String,
    pub accumulated_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramRunProgressSnapshot {
    pub run_id: String,
    pub program_id: String,
    pub subcommand: Option<String>,
    pub elapsed_ms: u64,
    pub line_redacted: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRunProgressSnapshot {
    pub execution_id: String,
    pub handle_id: Option<String>,
    pub stream: String,
    pub elapsed_ms: u64,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRunFinishedSnapshot {
    pub execution_id: String,
    pub handle_id: Option<String>,
    pub status: String,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub artifact_id: Option<String>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub truncated: bool,
    pub wakeup_disposition: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeToolCompletionSnapshot {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub outcome: String,
    pub output_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeEventPayloadError {
    Malformed,
    MissingField(&'static str),
}

impl RuntimeEventSnapshot {
    pub fn parse_execution_todo(&self) -> Result<ExecutionTodoSnapshot, RuntimeEventPayloadError> {
        if self.event_type != "ExecutionTodoChanged" {
            return Err(RuntimeEventPayloadError::Malformed);
        }
        serde_json::from_str(&self.payload_json).map_err(|_| RuntimeEventPayloadError::Malformed)
    }

    pub fn parse_approval_event(
        &self,
    ) -> Result<RuntimeApprovalEventSnapshot, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let string = |key: &'static str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or(RuntimeEventPayloadError::MissingField(key))
        };
        let optional_string = |key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
        };
        let approval_request_id = string("approval_request_id")?;
        if approval_request_id.trim().is_empty() {
            return Err(RuntimeEventPayloadError::MissingField(
                "approval_request_id",
            ));
        }
        if self.event_type == "ApprovalResolved" {
            let approval_state = optional_string("approval_state")
                .or_else(|| optional_string("decision"))
                .unwrap_or_else(|| "RESOLVED".to_owned());
            return Ok(RuntimeApprovalEventSnapshot::Resolved {
                approval_request_id,
                approval_state,
            });
        }
        if self.event_type != "ApprovalRequired" {
            return Err(RuntimeEventPayloadError::Malformed);
        }
        Ok(RuntimeApprovalEventSnapshot::Required(
            ApprovalRequestSnapshot {
                approval_request_id,
                task_id: optional_string("task_id").unwrap_or_default(),
                approval_state: optional_string("approval_state")
                    .unwrap_or_else(|| "PENDING".to_owned()),
                requested_action: {
                    let requested = optional_string("requested_action").unwrap_or_default();
                    if requested.trim().is_empty() {
                        optional_string("operator_explanation").unwrap_or_default()
                    } else {
                        requested
                    }
                },
                reason: optional_string("reason").unwrap_or_default(),
                resolution_note: String::new(),
                command: optional_string("command"),
                path: optional_string("path"),
                workspace_root: optional_string("workspace_root"),
                authorization_root: optional_string("authorization_root"),
                working_directory: optional_string("working_directory"),
                sandbox_profile_name: optional_string("sandbox_profile_name").unwrap_or_default(),
                estimated_tool_units: value
                    .get("estimated_tool_units")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default()
                    .min(u64::from(u32::MAX)) as u32,
                risk_reason: optional_string("risk_reason").unwrap_or_default(),
                pattern_key: optional_string("pattern_key").unwrap_or_default(),
                operator_explanation: String::new(),
                remembered_decision_state: String::new(),
                sandbox_approval: None,
            },
        ))
    }

    pub fn parse_user_prompt_text(&self) -> Result<String, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        value
            .get("prompt_text")
            .and_then(|text| text.as_str())
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .ok_or(RuntimeEventPayloadError::MissingField("prompt_text"))
    }

    pub fn parse_assistant_delta(
        &self,
    ) -> Result<AssistantDeltaSnapshot, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let accumulated_text = value
            .get("delta_text")
            .and_then(|text| text.as_str())
            .ok_or(RuntimeEventPayloadError::MissingField("delta_text"))?;
        let stream_id = value
            .get("stream_id")
            .and_then(|item| item.as_str())
            .filter(|id| !id.is_empty())
            .or_else(|| {
                value
                    .get("turn_id")
                    .and_then(|item| item.as_str())
                    .filter(|id| !id.is_empty())
            })
            .or_else(|| {
                value
                    .get("task_id")
                    .and_then(|item| item.as_str())
                    .filter(|id| !id.is_empty())
            })
            .unwrap_or("turn-default");
        Ok(AssistantDeltaSnapshot {
            stream_id: stream_id.to_owned(),
            accumulated_text: accumulated_text.to_owned(),
        })
    }

    pub fn parse_program_run_progress(
        &self,
    ) -> Result<ProgramRunProgressSnapshot, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let required_str = |key: &'static str| -> Result<String, RuntimeEventPayloadError> {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
                .ok_or(RuntimeEventPayloadError::MissingField(key))
        };
        let run_id = required_str("run_id")?;
        let program_id = required_str("program_id")?;
        let line_redacted = value
            .get("line_redacted")
            .or_else(|| value.get("redacted_line"))
            .and_then(|item| item.as_str())
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .ok_or(RuntimeEventPayloadError::MissingField("line_redacted"))?;
        let subcommand = value
            .get("subcommand")
            .and_then(|item| item.as_str())
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned);
        let elapsed_ms = value
            .get("elapsed_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        Ok(ProgramRunProgressSnapshot {
            run_id,
            program_id,
            subcommand,
            elapsed_ms,
            line_redacted,
        })
    }

    pub fn parse_shell_run_progress(
        &self,
    ) -> Result<ShellRunProgressSnapshot, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let required_str = |key: &'static str| -> Result<String, RuntimeEventPayloadError> {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
                .ok_or(RuntimeEventPayloadError::MissingField(key))
        };
        let optional_str = |key: &str| {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
        };
        let execution_id = required_str("execution_id")?;
        let handle_id = optional_str("handle_id");
        let stream = required_str("stream")?;
        let line = value
            .get("line")
            .and_then(|item| item.as_str())
            .map(str::to_owned)
            .ok_or(RuntimeEventPayloadError::MissingField("line"))?;
        let elapsed_ms = value
            .get("elapsed_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        Ok(ShellRunProgressSnapshot {
            execution_id,
            handle_id,
            stream,
            elapsed_ms,
            line,
        })
    }

    pub fn parse_shell_run_finished(
        &self,
    ) -> Result<ShellRunFinishedSnapshot, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let required_str = |key: &'static str| -> Result<String, RuntimeEventPayloadError> {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
                .ok_or(RuntimeEventPayloadError::MissingField(key))
        };
        let optional_str = |key: &str| {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
        };
        let execution_id = required_str("execution_id")?;
        let handle_id = optional_str("handle_id");
        let status = required_str("status")?;
        let exit_code = value
            .get("exit_code")
            .and_then(serde_json::Value::as_i64)
            .map(|code| code.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
        let elapsed_ms = value
            .get("elapsed_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let artifact_id = optional_str("artifact_id");
        let stdout_bytes = value
            .get("stdout_bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let stderr_bytes = value
            .get("stderr_bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let truncated = value
            .get("truncated")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let wakeup_disposition = required_str("wakeup_disposition")?;
        Ok(ShellRunFinishedSnapshot {
            execution_id,
            handle_id,
            status,
            exit_code,
            elapsed_ms,
            artifact_id,
            stdout_bytes,
            stderr_bytes,
            truncated,
            wakeup_disposition,
        })
    }

    pub fn parse_tool_completion(
        &self,
    ) -> Result<RuntimeToolCompletionSnapshot, RuntimeEventPayloadError> {
        #[derive(serde::Deserialize)]
        struct ToolCompletionWire {
            tool_call_id: Option<String>,
            task_id: Option<String>,
            tool_name: Option<String>,
            outcome: Option<String>,
            output_projection_json: Option<String>,
            output_json: Option<String>,
        }

        fn required_nonempty(
            value: Option<String>,
            field: &'static str,
        ) -> Result<String, RuntimeEventPayloadError> {
            value
                .filter(|text| !text.trim().is_empty())
                .ok_or(RuntimeEventPayloadError::MissingField(field))
        }

        let wire = serde_json::from_str::<ToolCompletionWire>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let output_text = wire
            .output_projection_json
            .filter(|text| !text.trim().is_empty())
            .or(wire.output_json)
            .unwrap_or_default();
        Ok(RuntimeToolCompletionSnapshot {
            tool_call_id: required_nonempty(wire.tool_call_id, "tool_call_id")?,
            task_id: required_nonempty(wire.task_id, "task_id")?,
            tool_name: required_nonempty(wire.tool_name, "tool_name")?,
            outcome: required_nonempty(wire.outcome, "outcome")?,
            output_text,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
    pub authorization_root: std::path::PathBuf,
    pub working_directory: std::path::PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedResourcePath {
    pub canonical_path: std::path::PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListItemSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: u64,
    pub last_event_type: Option<String>,
    pub last_activity_at: String,
    pub title_summary: String,
    pub authorization_root: std::path::PathBuf,
    pub working_directory: std::path::PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListSnapshot {
    pub items: Vec<SessionListItemSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptSnapshot {
    pub session_id: String,
    pub turn_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: String,
    pub approval_request_state: String,
    pub background_job_id: String,
    pub background_job_state: String,
    pub applied_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseSnapshot {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub request_id: String,
    pub effective_scope: ApprovalScopeSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalScopeSnapshot {
    Unspecified,
    Once,
    Session,
    ExactRule,
    Unknown(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrelatedApprovalResponseRequest {
    pub approval_request_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub request_id: String,
    pub decision: String,
    pub note: String,
    pub remember_for_profile: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedApprovalResponseRequest {
    pub approval_request_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub request_id: String,
    pub decision: String,
    pub note: String,
    pub approval_scope: ApprovalScopeSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTurnRequestSnapshot {
    pub session_id: String,
    pub turn_id: String,
    pub reason: String,
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelTurnOutcomeSnapshot {
    Accepted,
    AlreadyCancelling,
    AlreadyTerminal,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTurnSnapshot {
    pub session_id: String,
    pub turn_id: String,
    pub outcome: CancelTurnOutcomeSnapshot,
    pub terminal_state: Option<String>,
    pub last_event_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub input_text: String,
    pub task_event_count: u64,
    pub last_event_type: String,
    pub latest_approval_request_id: String,
    pub latest_approval_request_state: String,
    pub latest_background_job_id: String,
    pub latest_background_job_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEventSnapshot {
    pub task_id: String,
    pub sequence_no: u64,
    pub event_type: String,
    pub payload_json: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphChildDiagnosticsSnapshot {
    pub task_id: String,
    pub lifecycle_state: String,
    pub relationship_kind: String,
    pub propagation_policy: String,
    pub operator_reason: String,
    pub progress_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphDiagnosticsSnapshot {
    pub root_task_id: String,
    pub inspected_task_id: String,
    pub parent_task_id: Option<String>,
    pub graph_depth: u32,
    pub child_count: u64,
    pub running_child_count: u64,
    pub completed_child_count: u64,
    pub failed_child_count: u64,
    pub canceled_child_count: u64,
    pub waiting_approval_child_count: u64,
    pub progress_state: String,
    pub parent_propagation_state: String,
    pub resume_readiness: String,
    pub latest_child_failure: Option<String>,
    pub latest_child_approval: Option<String>,
    pub children: Vec<TaskGraphChildDiagnosticsSnapshot>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedTaskScopeSnapshot {
    pub workspace_id: String,
    pub session_id: String,
    pub goal: String,
    pub input_summary: String,
    pub allowed_toolsets: Vec<String>,
    pub denied_toolsets: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub sandbox_capabilities: Vec<String>,
    pub budget_cap_units: u32,
    pub approval_posture: String,
    pub skill_attachment_policy: String,
    pub memory_context_policy: String,
    pub operator_reason: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedTaskPlanSnapshot {
    pub plan_id: String,
    pub parent_task_id: String,
    pub state: String,
    pub scope: Option<DelegatedTaskScopeSnapshot>,
    pub propagation_policy: String,
    pub review_reason: String,
    pub child_task_id: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphResumeProjectionSnapshot {
    pub parent_task_id: String,
    pub progress_state: String,
    pub completed_child_count: u64,
    pub failed_child_count: u64,
    pub canceled_child_count: u64,
    pub child_completion_summary: Vec<String>,
    pub child_failure_summary: Vec<String>,
    pub bounded_output_summary: Vec<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateDelegatedTaskPlanCommand {
    pub parent_task_id: String,
    pub goal: String,
    pub requested_toolsets: Vec<String>,
    pub requested_sandbox_capabilities: Vec<String>,
    pub requested_budget_cap_units: u32,
    pub requested_approval_posture: String,
    pub operator_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetUsageSnapshot {
    pub session_id: String,
    pub consumed_tool_units: u32,
    pub max_tool_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallSnapshot {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub lifecycle_state: String,
    pub output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequestSnapshot {
    pub approval_request_id: String,
    pub task_id: String,
    pub approval_state: String,
    pub requested_action: String,
    pub reason: String,
    pub resolution_note: String,
    pub command: Option<String>,
    pub path: Option<String>,
    pub workspace_root: Option<String>,
    pub authorization_root: Option<String>,
    pub working_directory: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub risk_reason: String,
    pub pattern_key: String,
    pub operator_explanation: String,
    pub remembered_decision_state: String,
    pub sandbox_approval: Option<SandboxApprovalProtocolSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalMountSnapshot {
    pub target: String,
    pub access: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalEnvironmentPolicySnapshot {
    pub name: String,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResourceCeilingsSnapshot {
    pub memory_bytes: u64,
    pub cpu_millis: u32,
    pub process_count: u32,
    pub timeout_millis: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedProgramApprovalPresentationSnapshot {
    pub program_id: String,
    pub display_name: String,
    pub subcommand: String,
    pub classification: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub env_names: Vec<String>,
    pub secret_names: Vec<String>,
    pub network: String,
    pub isolation: String,
    pub timeout_secs: u64,
    pub registry_digest: String,
    pub intent_id: Option<String>,
    pub recovery_of: Option<String>,
    pub prior_unknown_run_id: Option<String>,
    pub prior_unknown_started_at: Option<String>,
    pub idempotency_key_prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramSummarySnapshot {
    pub program_id: String,
    pub display_name: String,
    pub executable_path: String,
    pub executable_sha256: String,
    pub working_dir_mode: String,
    pub network_mode: String,
    pub write_enabled: bool,
    pub read_session_grant_allowed: bool,
    pub read_subcommands: Vec<String>,
    pub write_subcommands: Vec<String>,
    pub env_names: Vec<String>,
    pub secret_names: Vec<String>,
    pub envelope_mode: String,
    pub max_timeout_secs: u64,
    pub prepend_args: Vec<String>,
    pub pass_env_allowlist: Vec<String>,
    pub max_file_size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramDiagnosticSnapshot {
    pub program_id: Option<String>,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramListSnapshot {
    pub registry_digest: String,
    pub programs: Vec<ProgramSummarySnapshot>,
    pub diagnostics: Vec<ProgramDiagnosticSnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramRunListQuery {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub program_id: Option<String>,
    pub intent_id: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramRunSummarySnapshot {
    pub run_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub program_id: String,
    pub registry_digest: String,
    pub subcommand: String,
    pub classification: String,
    pub argv: Vec<String>,
    pub argv_digest: String,
    pub intent_id: String,
    pub recovery_of: Option<String>,
    pub state: String,
    pub outcome: Option<String>,
    pub exit_code: Option<i32>,
    pub elapsed_ms: Option<u64>,
    pub link_json: Option<String>,
    #[serde(default)]
    pub handle_id: Option<String>,
    #[serde(default)]
    pub artifact_refs_json: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramRunListSnapshot {
    pub runs: Vec<ProgramRunSummarySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedApprovalSummarySnapshot {
    pub safe_action: String,
    pub target: String,
    pub workspace_id: String,
    pub operation_family: String,
    pub risks: Vec<String>,
    pub policy_revision: String,
    pub backend: String,
    pub bounded_attestation: String,
    pub resource_identity_changed: bool,
    pub mounts: Vec<ApprovalMountSnapshot>,
    pub network_mode: String,
    pub environment_policy: Option<ApprovalEnvironmentPolicySnapshot>,
    pub resource_ceilings: Option<ApprovalResourceCeilingsSnapshot>,
    pub expires_at: String,
    pub execution_state: String,
    pub breaker_state: String,
    pub fixed_program: Option<FixedProgramApprovalPresentationSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxReadinessSnapshot {
    pub state: String,
    pub blocking_reasons: Vec<String>,
    pub backend: String,
    pub attestation: String,
    pub authority_store_state: String,
    pub audit_breaker_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxApprovalProtocolSnapshot {
    pub execution_summary: Option<TypedApprovalSummarySnapshot>,
    pub reusable_scope_summary: Option<TypedApprovalSummarySnapshot>,
    pub legal_scopes: Vec<ApprovalScopeSnapshot>,
    pub requested_scope: ApprovalScopeSnapshot,
    pub effective_scope: ApprovalScopeSnapshot,
    pub origin: String,
    pub sandbox_readiness: Option<SandboxReadinessSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobSnapshot {
    pub background_job_id: String,
    pub task_id: String,
    pub lifecycle_state: String,
    pub job_type: String,
    pub due_at: String,
    pub output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelReliabilitySnapshot {
    pub transient_recovery_enabled: bool,
    pub max_attempts_per_provider: u32,
    pub max_total_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    pub client_rebuild_after_failures: Option<u32>,
    pub fallback_enabled: bool,
    pub active_attempt_id: Option<String>,
    pub provider_generation: u32,
    pub recovery_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantTerminalSnapshot {
    pub category: String,
    pub display_message: String,
    pub partial_output_preserved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextEvidenceReasonSnapshot {
    Known(String),
    Unknown,
}

impl ContextEvidenceReasonSnapshot {
    pub fn canonical_name(&self) -> &str {
        match self {
            Self::Known(value) => value.as_str(),
            Self::Unknown => "unknown",
        }
    }
}

impl serde::Serialize for ContextEvidenceReasonSnapshot {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.canonical_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ContextEvidenceReasonCountClientSnapshot {
    pub reason: ContextEvidenceReasonSnapshot,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BudgetEvidenceV2ClientSnapshot {
    pub section_schema_revision: u32,
    pub estimator_revision: u32,
    pub provider_window_units: u32,
    pub output_reserve_units: u32,
    pub protocol_overhead_units: u32,
    pub hard_input_limit_units: u32,
    pub raw_estimated_input_units: u32,
    pub effective_estimated_input_units: u32,
    pub pressure_state: String,
    pub degraded_reason: Option<ContextEvidenceReasonSnapshot>,
    pub final_guard_evaluation: String,
    pub final_guard_state: Option<String>,
    pub final_guard_reason: Option<ContextEvidenceReasonSnapshot>,
    pub provider_call_allowed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AssemblyEvidenceV2ClientSnapshot {
    pub section_schema_revision: u32,
    pub request_source: String,
    pub policy_source: String,
    pub normalization_reason: Option<ContextEvidenceReasonSnapshot>,
    pub candidate_count: u32,
    pub decision_count: u32,
    pub selected_candidate_count: u32,
    pub dropped_candidate_count: u32,
    pub decision_reason_counts: Vec<ContextEvidenceReasonCountClientSnapshot>,
    pub estimated_input_units: u32,
    pub rendered_input_units: u32,
    pub estimate_drift_units: i64,
    pub requires_reduction: bool,
    pub planning_latency_micros: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReductionEvidenceV2ClientSnapshot {
    pub section_schema_revision: u32,
    pub invocation: String,
    pub apply_mode: String,
    pub effective_units_before: u32,
    pub effective_units_after: u32,
    pub applied_stages: Vec<ContextEvidenceReasonSnapshot>,
    pub skipped_reasons: Vec<ContextEvidenceReasonSnapshot>,
    pub degraded_reasons: Vec<ContextEvidenceReasonSnapshot>,
    pub stage_remeasure_count: u32,
    pub final_estimated_input_units: u32,
    pub final_guard_evaluation: String,
    pub final_guard_state: Option<String>,
    pub final_guard_reason: Option<ContextEvidenceReasonSnapshot>,
    pub provider_call_allowed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FrontierEvidenceV2ClientSnapshot {
    pub section_schema_revision: u32,
    pub configured_mode: String,
    pub effective_mode: String,
    pub policy_source: String,
    pub resolution_reason: ContextEvidenceReasonSnapshot,
    pub selection: String,
    pub skip_reason: Option<ContextEvidenceReasonSnapshot>,
    pub terminal_reason: Option<ContextEvidenceReasonSnapshot>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
    pub checkpoint_id: Option<String>,
    pub projection_through_sequence_no: Option<i64>,
    pub cas_count: u32,
    pub cas_outcome: String,
    pub final_guard_required: bool,
    pub semantic_fold: Option<SemanticFoldEvidenceV2ClientSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SemanticFoldEvidenceV2ClientSnapshot {
    pub evaluation: String,
    pub mode: String,
    pub attempt_state: String,
    pub fallback_reason: Option<String>,
    pub outbound_digest_sha256: Option<String>,
    pub outbound_policy_decision: Option<String>,
    pub outbound_policy_revision: u32,
    pub outbound_data_classes: Vec<String>,
    pub summary_bytes: Option<u32>,
    pub summary_units: Option<u32>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub estimated_cost_micros: Option<u64>,
    pub cost_state: String,
    pub latency_micros: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RecallEvidenceV2ClientSnapshot {
    pub section_schema_revision: u32,
    pub score_revision: u32,
    pub configured_mode: String,
    pub production_path: String,
    pub runtime_reason: ContextEvidenceReasonSnapshot,
    pub channel_count: u32,
    pub raw_hit_count: u32,
    pub unique_identity_count: u32,
    pub merged_candidate_count: u32,
    pub scored_count: u32,
    pub post_gate_count: u32,
    pub selected_count: u32,
    pub reason_counts: Vec<ContextEvidenceReasonCountClientSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CalibrationEvidenceV2ClientSnapshot {
    pub section_schema_revision: u32,
    pub evaluation: String,
    pub state: Option<String>,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub estimator_revision: u32,
    pub policy_revision: u32,
    pub configured_mode: String,
    pub production_path: Option<String>,
    pub runtime_reason: Option<ContextEvidenceReasonSnapshot>,
    pub estimate_reason: Option<ContextEvidenceReasonSnapshot>,
    pub invalid_reason: Option<ContextEvidenceReasonSnapshot>,
    pub raw_estimated_input_units: u32,
    pub effective_estimated_input_units: u32,
    pub effective_ratio_millis: Option<u32>,
    pub canary_bucket: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ContextControlEvidenceV2ClientSnapshot {
    pub schema_revision: u32,
    pub budget: Option<BudgetEvidenceV2ClientSnapshot>,
    pub assembly: Option<AssemblyEvidenceV2ClientSnapshot>,
    pub reduction: Option<ReductionEvidenceV2ClientSnapshot>,
    pub frontier: Option<FrontierEvidenceV2ClientSnapshot>,
    pub recall: Option<RecallEvidenceV2ClientSnapshot>,
    pub calibration: Option<CalibrationEvidenceV2ClientSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDiagnosticsSnapshot {
    pub session: SessionSnapshot,
    pub latest_task: Option<TaskSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
    pub tool_diagnostics: Option<ToolDiagnosticsSnapshot>,
    pub local_ecosystem: Option<LocalEcosystemSnapshot>,
    pub budget_usage: BudgetUsageSnapshot,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
    pub latest_thinking_delta_count: Option<u32>,
    pub latest_thinking_event_summary: Option<String>,
    pub latest_provider_usage_summary: Option<String>,
    pub latest_provider_cost_summary: Option<String>,
    pub latest_context_pressure_state: Option<String>,
    pub latest_context_used_units: Option<u32>,
    pub latest_context_max_units: Option<u32>,
    pub context_effective_units_before: Option<u32>,
    pub context_effective_units_after: Option<u32>,
    pub reduction_apply_mode: Option<String>,
    pub reduction_apply_degraded_reason: Option<String>,
    pub context_control_evidence_v2: Option<ContextControlEvidenceV2ClientSnapshot>,
    pub context_evidence_authority_source: Option<String>,
    pub context_evidence_conflict_count: u32,
    pub context_evidence_degraded_reason: Option<String>,
    pub model_reliability: Option<ModelReliabilitySnapshot>,
    pub assistant_terminal: Option<AssistantTerminalSnapshot>,
    pub memory_recall_state: Option<String>,
    pub memory_recall_count: Option<u32>,
    pub latest_memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationSnapshot>,
    pub memory_recall_adapter_path: Option<String>,
    pub memory_recall_candidate_count: Option<u32>,
    pub memory_recall_scored_count: Option<u32>,
    pub memory_recall_post_min_score_count: Option<u32>,
    pub memory_recall_selected_count: Option<u32>,
    pub memory_recall_zero_match_bucket: Option<String>,
    pub memory_recall_degraded_reason: Option<String>,
    pub memory_recall_top_result_breakdown: Option<String>,
    pub tool_rule_projection_state: Option<String>,
    pub tool_rule_projection_count: Option<u32>,
    pub tool_rule_projection_rendered_chars: Option<u32>,
    pub tool_rule_projection_truncated: Option<bool>,
    pub tool_rule_projection_note: Option<String>,
    pub memory_deposition: Option<MemoryDepositionDiagnosticsSnapshot>,
    pub memory_recall_tool: Option<MemoryRecallToolDiagnosticsSnapshot>,
    pub memory_write_state: Option<String>,
    pub recovery_projection_state: Option<String>,
    pub latest_compression_summary: Option<String>,
    pub latest_checkpoint_id: Option<String>,
    pub latest_checkpoint_layer: Option<String>,
    pub latest_checkpoint_trigger_reason: Option<String>,
    pub latest_checkpoint_source_sequence_start: Option<i64>,
    pub latest_checkpoint_source_sequence_end: Option<i64>,
    pub latest_checkpoint_gap: Option<i64>,
    pub microcompact_available: Option<bool>,
    pub reactive_retry_available: Option<bool>,
    pub latest_retry_attempt_id: Option<String>,
    pub latest_retry_state: Option<String>,
    pub latest_retry_trigger_error: Option<String>,
    pub latest_retry_input_units_before: Option<u32>,
    pub latest_retry_input_units_after: Option<u32>,
    pub llm_compaction_policy_enabled: Option<bool>,
    pub llm_compaction_configured_mode: Option<String>,
    pub llm_compaction_active_mode: Option<String>,
    pub llm_compaction_breaker_state: Option<String>,
    pub llm_compaction_breaker_reason: Option<String>,
    pub llm_compaction_consecutive_failures: Option<u32>,
    pub latest_llm_compaction_attempt_id: Option<String>,
    pub latest_llm_compaction_attempt_layer: Option<String>,
    pub latest_llm_compaction_attempt_state: Option<String>,
    pub latest_llm_compaction_provider: Option<String>,
    pub latest_llm_compaction_model: Option<String>,
    pub latest_llm_compaction_input_units: Option<u32>,
    pub latest_llm_compaction_output_units: Option<u32>,
    pub latest_llm_compaction_fallback_reason: Option<String>,
    pub latest_llm_compaction_validation_failure: Option<String>,
    pub latest_llm_compaction_cost_micros: Option<u64>,
    pub llm_compaction_deterministic_fallback_available: Option<bool>,
    pub latest_provider_error_category: Option<String>,
    pub latest_provider_error_message: Option<String>,
    pub latest_provider_error_provider: Option<String>,
    pub latest_provider_error_model: Option<String>,
    pub latest_provider_error_note: Option<String>,
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub active_streaming_state: Option<String>,
    pub active_streaming_unsupported_reason: Option<String>,
    pub active_tool_calls_state: Option<String>,
    pub active_tool_calls_unsupported_reason: Option<String>,
    pub active_max_context_units: Option<u32>,
    pub latest_policy_tool_category: Option<String>,
    pub latest_policy_tool_scope: Option<String>,
    pub latest_policy_tool_permission_level: Option<String>,
    pub latest_policy_tool_toolset: Option<String>,
    pub latest_policy_tool_source: Option<String>,
    pub latest_policy_tool_availability: Option<String>,
    pub latest_policy_requires_approval_hint: Option<bool>,
    pub latest_sandbox_required_capabilities: Vec<String>,
    pub latest_sandbox_tool_permission_level: Option<String>,
    pub latest_sandbox_tool_toolset: Option<String>,
    pub latest_budget_tool_toolset: Option<String>,
    pub latest_budget_tool_source: Option<String>,
    pub latest_budget_default_compaction_rule: Option<String>,
    pub latest_tool_name: String,
    pub latest_tool_outcome: String,
    pub latest_tool_contract_kind: String,
    pub latest_tool_not_executed: bool,
    pub latest_tool_message: String,
    pub latest_failure_chain: Option<String>,
    pub latest_stuck_reason: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
    pub latest_experience_id: Option<String>,
    pub latest_experience_outcome: Option<String>,
    pub latest_experience_extraction_status: Option<String>,
    pub latest_experience_summary: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_user_id: Option<String>,
    pub latest_channel_identity_binding_id: Option<String>,
    pub latest_channel_thread_binding_id: Option<String>,
    pub latest_channel_attachment_skipped_reason: Option<String>,
    pub latest_channel_ingress_diagnostic_id: Option<String>,
    pub latest_channel_source_event_id: Option<String>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
    pub active_skill_version_count: Option<u32>,
    pub latest_active_skill_version_ids: Vec<String>,
    pub skill_context_state: Option<String>,
    pub learning_intent_count: Option<u32>,
    pub pending_learning_intent_count: Option<u32>,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecallCitationSnapshot {
    pub memory_id: String,
    pub scope: String,
    pub score: u32,
    pub reason: String,
    pub matched_terms: Vec<String>,
    pub title: String,
    pub updated_at: String,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDepositionHygieneSnapshot {
    pub run_retention_limit: u32,
    pub candidate_retention_limit: u32,
    pub duplicate_window: u32,
    pub observed_run_count: u32,
    pub observed_candidate_count: u32,
    pub duplicate_count: u32,
    pub latest_duplicate_reason: Option<String>,
    pub accepted_count: u32,
    pub accepted_sanitized_count: u32,
    pub zero_accepted_run_streak: u32,
    pub misconfiguration_hints: Vec<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDepositionDiagnosticsSnapshot {
    pub policy_enabled: bool,
    pub archivist_mode: String,
    pub archivist_trigger: String,
    pub archivist_preset: String,
    pub threshold_opt_in_effective: bool,
    pub threshold_turn_count: u32,
    pub threshold_tool_call_count: u32,
    pub threshold_context_pressure_basis_points: u32,
    pub latest_threshold_outcome: Option<String>,
    pub latest_run_trigger: Option<String>,
    pub latest_run_source_sequence_start: Option<i64>,
    pub latest_run_source_sequence_end: Option<i64>,
    pub proposed_count: u32,
    pub skipped_count: u32,
    pub accepted_count: u32,
    pub degraded_count: u32,
    pub duplicate_count: u32,
    pub latest_candidate_kind: Option<String>,
    pub latest_candidate_state: Option<String>,
    pub latest_skip_reason: Option<String>,
    pub latest_degraded_reason: Option<String>,
    pub latest_confidence_label: Option<String>,
    pub accepted_write_count: u32,
    pub accepted_write_sanitization_posture: String,
    pub confidence_vs_recall_score_note: String,
    pub diagnostics_degraded_reason: Option<String>,
    pub hygiene: Option<MemoryDepositionHygieneSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecallToolDiagnosticsSnapshot {
    pub state: String,
    pub reason: String,
    pub citation_count: u32,
    pub summary: Option<String>,
    pub rendered_chars: u64,
    pub diagnostics_degraded_reason: Option<String>,
    pub adapter_path: String,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub top_result_breakdown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecallOnDemandSnapshot {
    pub state: String,
    pub reason: String,
    pub summary: Option<String>,
    pub citations: Vec<MemoryRecallCitationSnapshot>,
    pub rendered_chars: u64,
    pub adapter_path: String,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub top_result_breakdown: Option<String>,
}

impl SessionDiagnosticsSnapshot {
    pub fn empty_for_test() -> Self {
        Self {
            session: SessionSnapshot {
                session_id: String::new(),
                lifecycle_state: String::new(),
                workspace_id: String::new(),
                runtime_event_count: 0,
                last_event_type: String::new(),
                authorization_root: std::path::PathBuf::new(),
                working_directory: std::path::PathBuf::new(),
            },
            latest_task: None,
            latest_approval: None,
            latest_background_job: None,
            tool_diagnostics: None,
            local_ecosystem: None,
            budget_usage: BudgetUsageSnapshot {
                session_id: String::new(),
                consumed_tool_units: 0,
                max_tool_units: 0,
            },
            runtime_events: Vec::new(),
            latest_thinking_delta_count: None,
            latest_thinking_event_summary: None,
            latest_provider_usage_summary: None,
            latest_provider_cost_summary: None,
            latest_context_pressure_state: None,
            latest_context_used_units: None,
            latest_context_max_units: None,
            context_effective_units_before: None,
            context_effective_units_after: None,
            reduction_apply_mode: None,
            reduction_apply_degraded_reason: None,
            context_control_evidence_v2: None,
            context_evidence_authority_source: None,
            context_evidence_conflict_count: 0,
            context_evidence_degraded_reason: None,
            model_reliability: None,
            assistant_terminal: None,
            memory_recall_state: None,
            memory_recall_count: None,
            latest_memory_recall_summary: None,
            memory_recall_citations: Vec::new(),
            memory_recall_adapter_path: None,
            memory_recall_candidate_count: None,
            memory_recall_scored_count: None,
            memory_recall_post_min_score_count: None,
            memory_recall_selected_count: None,
            memory_recall_zero_match_bucket: None,
            memory_recall_degraded_reason: None,
            memory_recall_top_result_breakdown: None,
            tool_rule_projection_state: None,
            tool_rule_projection_count: None,
            tool_rule_projection_rendered_chars: None,
            tool_rule_projection_truncated: None,
            tool_rule_projection_note: None,
            memory_deposition: None,
            memory_recall_tool: None,
            memory_write_state: None,
            recovery_projection_state: None,
            latest_compression_summary: None,
            latest_checkpoint_id: None,
            latest_checkpoint_layer: None,
            latest_checkpoint_trigger_reason: None,
            latest_checkpoint_source_sequence_start: None,
            latest_checkpoint_source_sequence_end: None,
            latest_checkpoint_gap: None,
            microcompact_available: None,
            reactive_retry_available: None,
            latest_retry_attempt_id: None,
            latest_retry_state: None,
            latest_retry_trigger_error: None,
            latest_retry_input_units_before: None,
            latest_retry_input_units_after: None,
            llm_compaction_policy_enabled: None,
            llm_compaction_configured_mode: None,
            llm_compaction_active_mode: None,
            llm_compaction_breaker_state: None,
            llm_compaction_breaker_reason: None,
            llm_compaction_consecutive_failures: None,
            latest_llm_compaction_attempt_id: None,
            latest_llm_compaction_attempt_layer: None,
            latest_llm_compaction_attempt_state: None,
            latest_llm_compaction_provider: None,
            latest_llm_compaction_model: None,
            latest_llm_compaction_input_units: None,
            latest_llm_compaction_output_units: None,
            latest_llm_compaction_fallback_reason: None,
            latest_llm_compaction_validation_failure: None,
            latest_llm_compaction_cost_micros: None,
            llm_compaction_deterministic_fallback_available: None,
            latest_provider_error_category: None,
            latest_provider_error_message: None,
            latest_provider_error_provider: None,
            latest_provider_error_model: None,
            latest_provider_error_note: None,
            active_provider: None,
            active_model: None,
            active_streaming_state: None,
            active_streaming_unsupported_reason: None,
            active_tool_calls_state: None,
            active_tool_calls_unsupported_reason: None,
            active_max_context_units: None,
            latest_policy_tool_category: None,
            latest_policy_tool_scope: None,
            latest_policy_tool_permission_level: None,
            latest_policy_tool_toolset: None,
            latest_policy_tool_source: None,
            latest_policy_tool_availability: None,
            latest_policy_requires_approval_hint: None,
            latest_sandbox_required_capabilities: Vec::new(),
            latest_sandbox_tool_permission_level: None,
            latest_sandbox_tool_toolset: None,
            latest_budget_tool_toolset: None,
            latest_budget_tool_source: None,
            latest_budget_default_compaction_rule: None,
            latest_tool_name: String::new(),
            latest_tool_outcome: String::new(),
            latest_tool_contract_kind: String::new(),
            latest_tool_not_executed: false,
            latest_tool_message: String::new(),
            latest_failure_chain: None,
            latest_stuck_reason: None,
            latest_recovery_path: None,
            latest_replay_rebuild_source: None,
            latest_experience_id: None,
            latest_experience_outcome: None,
            latest_experience_extraction_status: None,
            latest_experience_summary: None,
            latest_channel_message_id: None,
            latest_channel_user_id: None,
            latest_channel_identity_binding_id: None,
            latest_channel_thread_binding_id: None,
            latest_channel_attachment_skipped_reason: None,
            latest_channel_ingress_diagnostic_id: None,
            latest_channel_source_event_id: None,
            profile_context_state: None,
            profile_context_count: None,
            active_skill_version_count: None,
            latest_active_skill_version_ids: Vec::new(),
            skill_context_state: None,
            learning_intent_count: None,
            pending_learning_intent_count: None,
            latest_learning_intent_kind: None,
            latest_learning_intent_state: None,
            latest_learning_route_target: None,
            learning_degraded_reason: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalEcosystemSnapshot {
    pub ecosystem_ready: bool,
    pub source_count: u32,
    pub visible_tool_count: u32,
    pub hidden_tool_count: u32,
    pub mcp_server_count: u32,
    pub skill_package_count: u32,
    pub plugin_source_count: u32,
    pub invalid_count: u32,
    pub trust_blocked_count: u32,
    pub credential_missing_count: u32,
    pub degraded_count: u32,
    pub conflicted_count: u32,
    pub side_effects: String,
    pub next_actions: Vec<String>,
    pub sources: Vec<EcosystemSourceSnapshot>,
    pub tools: Vec<EcosystemToolSnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcosystemSourceSnapshot {
    pub source_id: String,
    pub display_name: String,
    pub source_kind: String,
    pub state: String,
    pub reason_code: String,
    pub original_reason_code: String,
    pub trust_state: String,
    pub credential_refs: Vec<String>,
    pub lifecycle_state: String,
    pub rollback_posture: String,
    pub latest_evidence: String,
    pub next_actions: Vec<String>,
    pub recoverable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcosystemToolSnapshot {
    pub tool_name: String,
    pub source_id: String,
    pub visibility: String,
    pub reason_code: String,
    pub original_reason_code: String,
    pub requires_approval: bool,
    pub required_sandbox_capabilities: Vec<String>,
    pub next_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRegistryConflictSnapshot {
    pub tool_name: String,
    pub source_names: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDiagnosticsEntrySnapshot {
    pub name: String,
    pub description: String,
    pub source: String,
    pub category: String,
    pub scope: String,
    pub permission_level: String,
    pub toolset: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_hint: bool,
    pub availability: String,
    pub is_high_frequency: bool,
    pub max_result_bytes: Option<u32>,
    pub default_compaction_rule: String,
    pub concurrency_safe: bool,
    pub model_visible: bool,
    pub visibility_reason_code: String,
    pub visibility_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceDiagnosticsSnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub source_version: String,
    pub display_name: String,
    pub enabled: bool,
    pub state: String,
    pub reason_code: String,
    pub trust_policy_ref: Option<String>,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_count: u32,
    pub tool_count: u32,
    pub normalized_tool_names: Vec<String>,
    pub required_env_names: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub conflict_tool_names: Vec<String>,
    pub conflict_source_names: Vec<String>,
    pub next_action: Option<String>,
    pub lifecycle_state: String,
    pub latest_lifecycle_reason_code: String,
    pub latest_lifecycle_reason: String,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_runtime_kind: String,
    pub latest_runtime_source: String,
    pub latest_runtime_state: String,
    pub latest_runtime_version: String,
    pub latest_runtime_path_label: String,
    pub latest_runtime_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDiagnosticsSnapshot {
    pub registered_tool_count: u32,
    pub visible_tool_count: u32,
    pub conflict_count: u32,
    pub toolsets: Vec<String>,
    pub tools: Vec<ToolDiagnosticsEntrySnapshot>,
    pub conflicts: Vec<ToolRegistryConflictSnapshot>,
    pub executable_sources: Vec<ExecutableSourceDiagnosticsSnapshot>,
    pub mcp_runtime: Option<McpRuntimeDiagnosticsSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerDiagnosticsSnapshot {
    pub server_id: String,
    pub transport: String,
    pub endpoint_summary: String,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub connection_state: String,
    pub catalog_state: String,
    pub trust_state: String,
    pub read_only: bool,
    pub tool_count: u32,
    pub resource_count: u32,
    pub conflict_owners: Vec<String>,
    pub reason_code: String,
    pub degraded_reason: String,
    pub latest_check_reason_code: String,
    pub latest_check_message: String,
    pub latest_check_checked_at: String,
    pub latest_check_transport: String,
    pub latest_check_network_egress_posture: String,
    pub latest_check_tls_policy: String,
    pub latest_runtime_kind: String,
    pub latest_runtime_source: String,
    pub latest_runtime_state: String,
    pub latest_runtime_version: String,
    pub latest_runtime_path_label: String,
    pub latest_runtime_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerCheckEvidenceSnapshot {
    pub evidence_id: String,
    pub workspace_id: String,
    pub server_id: String,
    pub config_digest: String,
    pub runtime_state: String,
    pub reason_code: String,
    pub message: String,
    pub credential_refs: Vec<String>,
    pub trust_state: String,
    pub startup_result: String,
    pub timeout_ms: u64,
    pub tool_count: u32,
    pub resource_count: u32,
    pub degraded_resource_count: u32,
    pub degraded_tool_count: u32,
    pub transport: String,
    pub endpoint_summary: String,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub response_byte_bound: u64,
    pub transport_error_category: String,
    pub redaction_marker: String,
    pub checked_at: String,
    pub runtime_kind: String,
    pub runtime_source: String,
    pub runtime_resolution_state: String,
    pub runtime_version: String,
    pub runtime_path_label: String,
    pub runtime_reason_code: String,
    pub grant_status: Option<String>,
    pub active_mutation_grant_count: u32,
    pub mutation_scope: Option<String>,
    pub descriptor_hint_conflicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerOperatorSnapshot {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub endpoint_summary: String,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub runtime_state: String,
    pub reason_code: String,
    pub config_digest: String,
    pub catalog_digest: String,
    pub startup_policy: String,
    pub read_only: bool,
    pub operator_attest_read_only: bool,
    pub read_only_source: String,
    pub credential_refs: Vec<String>,
    pub trust_state: String,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub latest_check: Option<McpServerCheckEvidenceSnapshot>,
    pub next_action: String,
    pub runtime_kind: String,
    pub runtime_source: String,
    pub runtime_resolution_state: String,
    pub runtime_version: String,
    pub runtime_path_label: String,
    pub runtime_reason_code: String,
    pub authorization_state: Option<String>,
    pub authorization_reason_code: Option<String>,
    pub authorization_expiry: Option<String>,
    pub authorization_redaction_marker: Option<String>,
    pub grant_status: Option<String>,
    pub active_mutation_grant_count: u32,
    pub mutation_scope: Option<String>,
    pub descriptor_hint_conflicts: Vec<String>,
    pub mutation_risk_class: Option<String>,
    pub network_scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerAuthorizationStartSnapshot {
    pub server_id: String,
    pub job_id: String,
    pub verification_uri: String,
    pub user_code: String,
    pub expires_at: String,
    pub poll_interval_secs: u64,
    pub state: String,
    pub reason_code: String,
    pub redaction_marker: String,
    pub grant_type: String,
    pub authorization_url: String,
    pub redirect_uri: String,
    pub callback_address: String,
    pub binding_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationSnapshot {
    pub server_id: String,
    pub state: String,
    pub reason_code: String,
    pub job_id: String,
    pub job_state: String,
    pub next_action: String,
    pub redaction_marker: String,
    pub grant_type: String,
    pub binding_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceLifecycleEvidenceSnapshot {
    pub evidence_id: String,
    pub workspace_id: String,
    pub source_kind: String,
    pub source_id: String,
    pub tool_names: Vec<String>,
    pub action: String,
    pub previous_state: String,
    pub next_state: String,
    pub reason_code: String,
    pub reason: String,
    pub operator_intent_id: String,
    pub trust_state: String,
    pub credential_refs: Vec<String>,
    pub manifest_digest: String,
    pub tool_metadata_digest: String,
    pub rollback_posture: String,
    pub next_action: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceLifecycleSnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub state: String,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_transition: Option<ExecutableSourceLifecycleEvidenceSnapshot>,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpResourceReadOutcomeSnapshot {
    pub server_id: String,
    pub transport: String,
    pub normalized_resource_uri: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolInvokeOutcomeSnapshot {
    pub server_id: String,
    pub transport: String,
    pub normalized_tool_name: String,
    pub raw_tool_name: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRuntimeDiagnosticsSnapshot {
    pub configured_server_count: u32,
    pub active_connection_count: u32,
    pub degraded_connection_count: u32,
    pub conflict_count: u32,
    pub servers: Vec<McpServerDiagnosticsSnapshot>,
    pub latest_resource_read: Option<McpResourceReadOutcomeSnapshot>,
    pub latest_tool_invoke: Option<McpToolInvokeOutcomeSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRouteSummarySnapshot {
    pub provider: String,
    pub model: String,
    pub route_id: String,
    pub api_format: String,
    pub streaming_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatusSnapshot {
    pub provider: String,
    pub api_format: String,
    pub configured_tool_name_policy: String,
    pub effective_tool_name_policy: String,
    pub provider_family: String,
    pub api_version: Option<String>,
    pub active_model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout_secs: u64,
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub runtime_implementation: String,
    pub active_route_summary: String,
    pub fallback_routes: Vec<ProviderRouteSummarySnapshot>,
    pub streaming_mode: String,
    pub catalog_validation_state: String,
    pub rollback_hint: String,
    pub latest_provider_check_status: String,
    pub latest_provider_check_reason: String,
    pub latest_provider_fallback_summary: String,
    pub latest_provider_error_category: String,
    pub latest_provider_error_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderProfileSnapshot {
    pub profile_id: String,
    pub profile_name: String,
    pub provider: String,
    pub provider_family: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub endpoint_posture: String,
    pub auth_source: String,
    pub credential_ref: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub default_model: String,
    pub active_model: String,
    pub allowed_model_count: u32,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub max_context_units: u32,
    pub auto_compact_threshold: u32,
    pub readiness_state: String,
    pub trust_policy_ref: Option<String>,
    pub latest_check: Option<ProviderCheckEvidenceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCheckEvidenceSnapshot {
    pub provider: String,
    pub provider_family: String,
    pub profile_name: String,
    pub profile_id: String,
    pub active_model: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub transport: String,
    pub credential_ref: Option<String>,
    pub trust_state: String,
    pub endpoint_posture: String,
    pub redaction_marker: String,
    pub checked_at: String,
    pub status: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSourceTrustPolicySnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub allowed_credential_scopes: Vec<String>,
    pub allowed_tool_permission_levels: Vec<String>,
    pub allowed_transports: Vec<String>,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub secret_injection_mode: String,
    pub diagnostics_visibility: String,
    pub approval_requirement_override: Option<String>,
    pub redaction_policy_ref: Option<String>,
    pub readiness_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSourceTrustUpsertRequest {
    pub source_kind: String,
    pub source_id: String,
    pub transport: String,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub credential_scope: String,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDescriptorSnapshot {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDiagnosticsSnapshot {
    pub task: TaskSnapshot,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub background_jobs: Vec<BackgroundJobSnapshot>,
    pub tool_calls: Vec<ToolCallSnapshot>,
    pub task_events: Vec<TaskEventSnapshot>,
    pub channel_prompt_evidence: Option<ChannelPromptEvidenceSnapshot>,
    pub draft_follow_up_resume: Option<DraftFollowUpResumeSnapshot>,
    pub latest_failure_chain: String,
    pub latest_stuck_reason: String,
    pub latest_recovery_path: String,
    pub latest_replay_rebuild_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPromptEvidenceSnapshot {
    pub task_id: String,
    pub adapter_id: String,
    pub channel_kind: String,
    pub risk_class: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub identity_binding_id: String,
    pub thread_binding_id: String,
    pub binding_state: String,
    pub attachment_skipped_reason: String,
    pub ingress_diagnostic_id: String,
    pub source_ingress_event_id: String,
    pub delivery_target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySnapshot {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnapshot {
    pub name: String,
    pub description: String,
    pub allowed_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSnapshot {
    pub name: String,
    pub description: String,
    pub context_titles: Vec<String>,
    pub source: String,
    pub format: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub linked_file_count: u32,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionsCatalogSnapshot {
    pub gateways: Vec<GatewaySnapshot>,
    pub plugins: Vec<PluginSnapshot>,
    pub skills: Vec<SkillSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageSummarySnapshot {
    pub manifest_sha256: Option<String>,
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub readiness_state: String,
    pub linked_file_count: u32,
    pub latest_evidence_kind: String,
    pub latest_evidence_reason_code: String,
    pub latest_evidence_reason: String,
    pub reason_code: String,
    pub attach_decision: String,
    pub script_warning_count: u32,
    pub unsafe_linked_file_count: u32,
    pub oversized_linked_file_count: u32,
    pub redaction_marker: String,
    pub authoring_status: String,
    pub authoring_issue_count: u32,
    pub authoring_error_count: u32,
    pub authoring_warning_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageLinkedFileSnapshot {
    pub relative_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub scan_state: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDiagnosticIssueSnapshot {
    pub severity: String,
    pub reason_code: String,
    pub source: String,
    pub message: String,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDiagnosticsSnapshot {
    pub skill_name: String,
    pub package_path: String,
    pub status: String,
    pub issue_count: u32,
    pub issues: Vec<SkillAuthoringDiagnosticIssueSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageInspectSnapshot {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub platforms: Vec<String>,
    pub requires_toolsets: Vec<String>,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub scan_verdict: String,
    pub scan_reasons: Vec<String>,
    pub is_attachable: bool,
    pub linked_files: Vec<SkillPackageLinkedFileSnapshot>,
    pub reason_code: String,
    pub attach_decision: String,
    pub script_warning_count: u32,
    pub unsafe_linked_file_count: u32,
    pub oversized_linked_file_count: u32,
    pub redaction_marker: String,
    pub authoring_diagnostics: Option<SkillAuthoringDiagnosticsSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageStateSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageFileViewSnapshot {
    pub skill_name: String,
    pub relative_path: String,
    pub content: String,
    pub size_bytes: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExplanationSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub attach_decision: String,
    pub reason_code: String,
    pub reason: String,
    pub scan_verdict: String,
    pub disabled_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryRefreshSnapshot {
    pub evidence_id: String,
    pub registry_id: String,
    pub transport: String,
    pub reason_code: String,
    pub index_url_summary: String,
    pub entry_count: u64,
    pub blocked_entry_count: u64,
    pub degraded_entry_count: u64,
    pub redaction_marker: String,
    pub refreshed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistrySourceOperatorSnapshot {
    pub registry_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub index_url_summary: String,
    pub trust_policy_ref: Option<String>,
    pub credential_ref: Option<String>,
    pub latest_refresh_reason_code: Option<String>,
    pub latest_refresh_entry_count: u64,
    pub latest_refresh_blocked_entry_count: u64,
    pub redaction_marker: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteCatalogEntryOperatorSnapshot {
    pub registry_id: String,
    pub entry_id: String,
    pub kind: String,
    pub state: String,
    pub name: String,
    pub summary: String,
    pub publisher: String,
    pub version: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub declared_tools: Vec<String>,
    pub declared_resources: Vec<String>,
    pub sandbox_projection: String,
    pub approval_projection: String,
    pub budget_projection: String,
    pub compatibility_warnings: Vec<String>,
    pub reason_code: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryInstallReviewSnapshot {
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub entry_kind: String,
    pub entry_name: String,
    pub entry_version: String,
    pub publisher: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub sandbox_projection: String,
    pub approval_projection: String,
    pub budget_projection: String,
    pub compatibility_warnings: Vec<String>,
    pub target_kind: String,
    pub target_summary: String,
    pub stageable: bool,
    pub decision: String,
    pub reason_code: String,
    pub reviewed_by: Option<String>,
    pub review_note: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryStagedProposalSnapshot {
    pub proposal_id: String,
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub source_digest_algorithm: String,
    pub source_digest: String,
    pub target_kind: String,
    pub target_summary: String,
    pub state: String,
    pub next_action: String,
    pub created_at: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityEntrySnapshot {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: String,
    pub operator_action: String,
    pub evidence_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayPromptSnapshot {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub applied_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSnapshot {
    pub adapter_id: String,
    pub kind: String,
    pub state: String,
    pub risk_class: String,
    pub capabilities: Vec<String>,
    pub channel_trace_id: Option<String>,
    pub governance_decision: Option<String>,
    pub governance_reason_code: Option<String>,
    pub next_eligible_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelThreadBindingSnapshot {
    pub thread_binding_id: String,
    pub adapter_id: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIdentityBindingSnapshot {
    pub identity_binding_id: String,
    pub adapter_id: String,
    pub external_user_id: String,
    pub workspace_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingsSnapshot {
    pub identity_bindings: Vec<ChannelIdentityBindingSnapshot>,
    pub thread_bindings: Vec<ChannelThreadBindingSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingResetSnapshot {
    pub identity_binding: Option<ChannelIdentityBindingSnapshot>,
    pub thread_binding: Option<ChannelThreadBindingSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingDecisionSnapshot {
    pub binding_decision_id: String,
    pub adapter_id: String,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub decision_kind: String,
    pub reason: String,
    pub operator_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressDiagnosticSnapshot {
    pub ingress_diagnostic_id: String,
    pub adapter_id: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub binding_state: String,
    pub duplicate_reason: String,
    pub out_of_order_reason: String,
    pub attachment_skipped_reason: String,
    pub payload_hash: String,
    pub cursor: String,
    pub received_at: String,
    pub normalized_at: String,
    pub binding_decision_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAttemptSnapshot {
    pub delivery_attempt_id: String,
    pub egress_event_id: String,
    pub state: String,
    pub details: String,
    pub retry_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: String,
    pub last_error: String,
    pub terminal_reason: String,
    pub adapter_payload_hash: String,
    pub channel_trace_id: Option<String>,
    pub governance_decision: Option<String>,
    pub governance_reason_code: Option<String>,
    pub next_eligible_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryTickSnapshot {
    pub processed_attempts: u32,
    pub sent: u32,
    pub retry_scheduled: u32,
    pub degraded: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryWorkerStatusSnapshot {
    pub enabled: bool,
    pub lease_name: String,
    pub lease_acquired: bool,
    pub holder_summary: String,
    pub held_by_current_process: bool,
    pub heartbeat_at: String,
    pub expires_at: String,
    pub last_tick_started_at: String,
    pub last_tick_finished_at: String,
    pub last_tick_result_summary: String,
    pub contention_state: String,
    pub backoff_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTestResultSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportTestResultSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportPollSnapshot {
    pub adapter_id: String,
    pub cursor: String,
    pub next_cursor: String,
    pub polled_messages: u32,
    pub accepted_messages: u32,
    pub review_needed: u32,
    pub duplicate_messages: u32,
    pub degraded_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportPilotSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
    pub next_cursor: String,
    pub polled_messages: u32,
    pub accepted_messages: u32,
    pub review_needed: u32,
    pub duplicate_messages: u32,
    pub degraded_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuCheckSnapshot {
    pub adapter_id: String,
    pub state: String,
    pub reason_code: String,
    pub transport: String,
    pub endpoint_host_summary: String,
    pub credential_ref_summary: Vec<String>,
    pub trust_posture: String,
    pub network_egress_posture: String,
    pub redaction_marker: String,
    pub message: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressSubmitSnapshot {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub duplicate_ingress: bool,
    pub binding_state: String,
    pub binding_decision_id: String,
    pub ingress_diagnostic_id: String,
    pub duplicate_reason: String,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedIngressRequest {
    pub ingress_kind: IngressKind,
    pub adapter_id: String,
    pub external_message_id: Option<String>,
    pub external_thread_id: String,
    pub external_user_id: Option<String>,
    pub text: String,
    pub attachments_json: Option<String>,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnifiedIngressResult {
    Gateway(GatewayPromptSnapshot),
    Channel(ChannelIngressSubmitSnapshot),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedIngressSnapshot {
    pub ingress_kind: IngressKind,
    pub adapter_id: String,
    pub result: UnifiedIngressResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StewardshipGoalSnapshot {
    pub goal_id: String,
    pub title: String,
    pub state: String,
    pub success_criteria: String,
    pub stewardship_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpTaskSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub session_id: String,
    pub action_summary: String,
    pub state: String,
    pub ready_reason: String,
    pub cancel_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub draft_task_id: String,
    pub status: String,
    pub autonomy_decision_kind: String,
    pub blocked_reason: String,
    pub delegation_scope_id: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub source_channel_message_id: String,
    pub trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchTriggerSnapshot {
    pub watch_trigger_id: String,
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub kind: String,
    pub state: String,
    pub due_at: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub task_id: String,
    pub fire_reason: String,
    pub cancel_reason: String,
    pub origin_schedule_intent_id: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub last_fired_at: String,
    pub run_count: u32,
    pub failure_count: u32,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub pause_reason: String,
    pub degraded_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduleIntentSnapshot {
    pub schedule_intent_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub goal_proposal: String,
    pub action_summary: String,
    pub recurrence_kind: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub target_action: String,
    pub target_channel_id: String,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
    pub source_text: String,
    pub prompt_guard_verdict: String,
    pub state: String,
    pub review_state: String,
    pub review_note: String,
    pub blocked_reason: String,
    pub cancel_reason: String,
    pub watch_trigger_created: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduleRunPreviewSnapshot {
    pub schedule_intent_id: String,
    pub watch_trigger_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub action_summary: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub upcoming_due_at: Vec<String>,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub missed_run_policy: String,
    pub missed_run_outcome: String,
    pub retry_policy: String,
    pub retry_posture: String,
    pub reason_code: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub side_effects: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalMemoryLinkSnapshot {
    pub goal_memory_link_id: String,
    pub goal_id: String,
    pub kind: String,
    pub source_id: String,
    pub source_description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationRunSnapshot {
    pub scheduled_automation_run_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub watch_trigger_id: String,
    pub origin_schedule_intent_id: String,
    pub trigger_run_count: u32,
    pub kind: String,
    pub state: String,
    pub dedupe_key: String,
    pub action_summary: String,
    pub autonomy_level: String,
    pub autonomy_decision_kind: String,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub prompt_guard_verdict: String,
    pub approval_request_id: String,
    pub delivery_attempt_id: String,
    pub tool_call_id: String,
    pub draft_task_id: String,
    pub audit_event_id: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub graph_evidence_pointer: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationTickResult {
    pub inspected_count: u64,
    pub observed_count: u64,
    pub draft_created_count: u64,
    pub approval_created_count: u64,
    pub delivery_queued_count: u64,
    pub tool_executed_count: u64,
    pub blocked_count: u64,
    pub degraded_count: u64,
    pub deduped_count: u64,
    pub missed_count: u64,
    pub retry_scheduled_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEvidenceProvenanceSnapshot {
    pub source_kind: String,
    pub source_identity: String,
    pub source_session_id: String,
    pub source_task_id: String,
    pub source_goal_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEvidenceSnapshot {
    pub chunk_id: String,
    pub workspace_id: String,
    pub normalized_content: String,
    pub chunk_index: u32,
    pub score: u32,
    pub lifecycle_state: String,
    pub review_state: String,
    pub provenance: MemoryEvidenceProvenanceSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryImportanceSnapshot {
    pub workspace_id: String,
    pub memory_id: String,
    pub tag: String,
    pub signal: String,
    pub source: String,
    pub review_state: String,
    pub operator_note: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryQualitySnapshot {
    pub workspace_id: String,
    pub active_memory_count: u32,
    pub archived_memory_count: u32,
    pub deposition_pending_count: u32,
    pub deposition_accepted_count: u32,
    pub deposition_skipped_count: u32,
    pub deposition_rejected_count: u32,
    pub committed_importance_count: u32,
    pub skipped_deposition_rate_basis_points: u32,
    pub recall_zero_match_rate_basis_points: u32,
    pub recall_degraded_rate_basis_points: u32,
    pub recall_keyword_fallback_rate_basis_points: u32,
    pub recall_high_confidence_rate_basis_points: u32,
    pub vector_candidate_readiness: String,
    pub advisory_notes: Vec<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregatedDiagnosticsSnapshot {
    pub scope_kind: String,
    pub session_id: Option<String>,
    pub goal_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub active_goal_id: Option<String>,
    pub latest_task_id: Option<String>,
    pub latest_channel_adapter_id: Option<String>,
    pub latest_channel_thread_id: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_delivery_state: Option<String>,
    pub latest_autonomy_decision_kind: Option<String>,
    pub latest_draft_status: Option<String>,
    pub latest_draft_task_id: Option<String>,
    pub follow_up_count: u32,
    pub ready_follow_up_count: u32,
    pub watch_trigger_count: u32,
    pub goal_memory_link_count: u32,
    pub memory_evidence_chunk_count: u32,
    pub memory_evidence_pending_review_count: u32,
    pub latest_memory_evidence_chunk_id: Option<String>,
    pub latest_memory_evidence_source_kind: Option<String>,
    pub latest_memory_evidence_lifecycle_state: Option<String>,
    pub memory_evidence_degraded_reason: Option<String>,
    pub learning_intent_count: u32,
    pub pending_learning_intent_count: u32,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
    pub latest_prompt_guard_verdict: Option<String>,
    pub latest_prompt_guard_reason_code: Option<String>,
    pub latest_tool_compaction_rule_id: Option<String>,
    pub latest_tool_compaction_original_bytes: Option<u32>,
    pub latest_tool_compaction_compacted_bytes: Option<u32>,
    pub latest_tool_compaction_reason: Option<String>,
    pub tool_compaction_degraded_reason: Option<String>,
    pub tool_registered_count: u32,
    pub tool_visible_count: u32,
    pub tool_conflict_count: u32,
    pub toolsets: Vec<String>,
    pub schedule_intent_count: u32,
    pub pending_schedule_intent_count: u32,
    pub latest_schedule_intent_id: Option<String>,
    pub latest_schedule_intent_state: Option<String>,
    pub latest_schedule_next_due_at: Option<String>,
    pub schedule_intent_degraded_reason: Option<String>,
    pub recurring_trigger_count: u32,
    pub due_recurring_trigger_count: u32,
    pub latest_recurring_trigger_id: Option<String>,
    pub latest_recurring_next_due_at: Option<String>,
    pub latest_recurring_last_fired_at: Option<String>,
    pub latest_scheduler_gate_policy: Option<String>,
    pub latest_scheduler_gate_reason: Option<String>,
    pub recurring_trigger_degraded_reason: Option<String>,
    pub scheduled_automation_run_count: u32,
    pub latest_scheduled_automation_run_id: Option<String>,
    pub latest_scheduled_automation_state: Option<String>,
    pub latest_scheduled_automation_kind: Option<String>,
    pub latest_scheduled_automation_autonomy_decision_kind: Option<String>,
    pub latest_scheduled_automation_delivery_attempt_id: Option<String>,
    pub latest_scheduled_automation_tool_call_id: Option<String>,
    pub latest_scheduled_automation_approval_request_id: Option<String>,
    pub scheduled_automation_degraded_reason: Option<String>,
    pub degraded_sections: Vec<String>,
    pub goal_memory_links: Vec<GoalMemoryLinkSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatWorkflowSnapshot {
    pub session: SessionSnapshot,
    pub transcript: SessionTranscriptSnapshot,
    pub latest_task: Option<TaskSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub budget_usage: BudgetUsageSnapshot,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
    pub latest_context_pressure_state: Option<String>,
    pub latest_context_used_units: Option<u32>,
    pub latest_context_max_units: Option<u32>,
    pub memory_recall_state: Option<String>,
    pub memory_recall_count: Option<u32>,
    pub latest_memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationSnapshot>,
    pub memory_write_state: Option<String>,
    pub recovery_projection_state: Option<String>,
    pub latest_compression_summary: Option<String>,
    pub latest_provider_error_category: Option<String>,
    pub latest_provider_error_message: Option<String>,
    pub latest_provider_error_provider: Option<String>,
    pub latest_provider_error_model: Option<String>,
    pub latest_provider_error_note: Option<String>,
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub active_streaming_state: Option<String>,
    pub active_streaming_unsupported_reason: Option<String>,
    pub active_tool_calls_state: Option<String>,
    pub active_tool_calls_unsupported_reason: Option<String>,
    pub active_max_context_units: Option<u32>,
    pub latest_tool_name: String,
    pub latest_tool_outcome: String,
    pub latest_tool_contract_kind: String,
    pub latest_tool_not_executed: bool,
    pub latest_tool_message: String,
    pub latest_failure_chain: Option<String>,
    pub latest_stuck_reason: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionMetricsRollupSnapshot {
    pub workspace_id: String,
    pub policy_digest: String,
    pub policy_source: String,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: String,
    pub sample_schema_revision: u32,
    pub window_start_unix_secs: i64,
    pub window_end_unix_secs: i64,
    pub eligible_invocation_count: u64,
    pub apply_success_count: u64,
    pub noop_count: u64,
    pub context_exhausted_count: u64,
    pub compaction_disabled_count: u64,
    pub replay_baseline_skip_count: u64,
    pub degraded_reason_nonzero_count: u64,
    pub llm_attempt_count: u64,
    pub llm_breaker_open_count: u64,
    pub llm_validation_failure_count: u64,
    pub llm_provider_timeout_count: u64,
    pub effective_units_ratio_p95_x100: Option<u32>,
    pub insufficient_data: bool,
    pub insufficient_data_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionMetricsRollupKeySnapshot {
    pub workspace_id: String,
    pub policy_digest: String,
    pub policy_source: String,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: String,
    pub sample_schema_revision: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordCanaryPromotionAssessmentInput {
    pub workspace_id: String,
    pub baseline_key: ReductionMetricsRollupKeySnapshot,
    pub canary_key: ReductionMetricsRollupKeySnapshot,
    pub baseline_window_start_unix_secs: i64,
    pub baseline_window_end_unix_secs: i64,
    pub canary_window_start_unix_secs: i64,
    pub canary_window_end_unix_secs: i64,
    pub rollback_owner: String,
    pub operator_note: Option<String>,
    pub intent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryPromotionRecordSnapshot {
    pub record_id: String,
    pub workspace_id: String,
    pub baseline_policy_digest: String,
    pub canary_policy_digest: String,
    pub baseline_policy_source: String,
    pub canary_policy_source: String,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: String,
    pub sample_schema_revision: u32,
    pub baseline_window_start_unix_secs: i64,
    pub baseline_window_end_unix_secs: i64,
    pub canary_window_start_unix_secs: i64,
    pub canary_window_end_unix_secs: i64,
    pub baseline_eligible_invocation_count: u64,
    pub canary_eligible_invocation_count: u64,
    pub baseline_context_exhausted_rate_bps: u32,
    pub canary_context_exhausted_rate_bps: u32,
    pub baseline_compaction_disabled_rate_bps: u32,
    pub canary_compaction_disabled_rate_bps: u32,
    pub baseline_replay_baseline_skip_rate_bps: u32,
    pub canary_replay_baseline_skip_rate_bps: u32,
    pub baseline_llm_attempt_count: u64,
    pub canary_llm_attempt_count: u64,
    pub baseline_llm_breaker_open_count: u64,
    pub canary_llm_breaker_open_count: u64,
    pub baseline_llm_validation_failure_count: u64,
    pub canary_llm_validation_failure_count: u64,
    pub baseline_llm_provider_timeout_count: u64,
    pub canary_llm_provider_timeout_count: u64,
    pub baseline_pressure_p95_x100: Option<u32>,
    pub canary_pressure_p95_x100: Option<u32>,
    pub pressure_improvement_x100: Option<i32>,
    pub degraded_reason_nonzero: bool,
    pub slo_verdict: String,
    pub insufficient_data_reason: Option<String>,
    pub rollback_owner: String,
    pub operator_note: Option<String>,
    pub recorded_at_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessCheckSnapshot {
    pub check_id: String,
    pub category: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
    pub evidence_json: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadinessSummarySnapshot {
    pub ready_count: u32,
    pub warning_count: u32,
    pub blocked_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessSnapshot {
    pub snapshot_id: String,
    pub generated_at: String,
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub overall_state: String,
    pub checks: Vec<ReadinessCheckSnapshot>,
    pub summary: ReadinessSummarySnapshot,
    pub next_actions: Vec<String>,
    pub side_effects: String,
}

impl ReadinessSnapshot {
    pub fn for_test_blocked() -> Self {
        Self {
            snapshot_id: "snapshot-1".to_owned(),
            generated_at: "2026-05-21T00:00:00Z".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            overall_state: "blocked".to_owned(),
            checks: vec![ReadinessCheckSnapshot {
                check_id: "path.safety".to_owned(),
                category: "path".to_owned(),
                state: "blocked".to_owned(),
                reason_code: "readiness.path.sensitive_path".to_owned(),
                message: "path preview targets a sensitive path".to_owned(),
                evidence_json: r#"{"normalized_path_hint":".env"}"#.to_owned(),
                next_action: Some(
                    "Choose a non-sensitive workspace path before execution.".to_owned(),
                ),
            }],
            summary: ReadinessSummarySnapshot {
                ready_count: 0,
                warning_count: 0,
                blocked_count: 1,
            },
            next_actions: vec!["Choose a non-sensitive workspace path before execution.".to_owned()],
            side_effects: "none".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadinessCommand {
    pub session_id: Option<String>,
    pub prompt_text: Option<String>,
    pub skill_names: Vec<String>,
    pub shell_command: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerEvaluationSnapshot {
    pub fired_trigger_count: u64,
    pub ready_follow_up_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyLevelSnapshot {
    pub workspace_id: String,
    pub level: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationScopeSnapshot {
    pub delegation_scope_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub state: String,
    pub grant_reason: String,
    pub revoke_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyDecisionSnapshot {
    pub decision_kind: String,
    pub action_kind: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyAuditEventSnapshot {
    pub autonomy_audit_event_id: String,
    pub workspace_id: String,
    pub event_kind: String,
    pub delegation_scope_id: String,
    pub decision_kind: String,
    pub action_kind: String,
    pub reason: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantDelegationScopeCommand {
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub starts_at: String,
    pub expires_at: String,
    pub grant_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideAutonomyCommand {
    pub workspace_id: String,
    pub action_kind: String,
    pub goal_id: Option<String>,
    pub session_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub tool_name: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RememberedApprovalDecisionSnapshot {
    pub remembered_approval_id: String,
    pub profile_id: String,
    pub pattern_key: String,
    pub decision: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFactSnapshot {
    pub profile_fact_id: String,
    pub profile_key: String,
    pub workspace_id: Option<String>,
    pub kind: String,
    pub scope: String,
    pub state: String,
    pub value: String,
    pub explanation: String,
    pub confidence: u32,
    pub stable_evidence_count: u32,
    pub source_experience_ids: Vec<String>,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileExplanationSnapshot {
    pub profile_fact_id: String,
    pub explanation: String,
    pub source_experience_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateContentBlockSnapshot {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSnapshot {
    pub skill_candidate_id: String,
    pub dedupe_key: String,
    pub title: String,
    pub rationale: String,
    pub proposed_blocks: Vec<SkillCandidateContentBlockSnapshot>,
    pub source_links: Vec<SkillCandidateSourceSnapshot>,
    pub risk_label: String,
    pub state: String,
    pub confidence: u32,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentRouteResultSnapshot {
    pub target: String,
    pub target_id: String,
    pub status: String,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentSnapshot {
    pub learning_intent_id: String,
    pub workspace_id: String,
    pub kind: String,
    pub proposed_content: String,
    pub confidence: u32,
    pub risk_label: String,
    pub dedupe_key: String,
    pub review_state: String,
    pub source_session_id: String,
    pub source_task_id: String,
    pub source_goal_id: String,
    pub source_links: Vec<LearningIntentSourceSnapshot>,
    pub route_result: Option<LearningIntentRouteResultSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVersionSnapshot {
    pub skill_version_id: String,
    pub version: u32,
    pub rollout_state: String,
    pub content_hash: String,
    pub context_titles: Vec<String>,
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub operator_correction_count: u64,
    pub latest_outcome: Option<String>,
    pub source_candidate_id: Option<String>,
    pub filesystem_provenance_kind: Option<String>,
    pub filesystem_package_name: Option<String>,
    pub filesystem_package_version: Option<String>,
    pub filesystem_package_path: Option<String>,
    pub filesystem_operator_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRegistryEntrySnapshot {
    pub skill_registry_entry_id: String,
    pub stable_name: String,
    pub display_name: String,
    pub description: String,
    pub state: String,
    pub active_version_id: Option<String>,
    pub source_candidate_id: Option<String>,
    pub versions: Vec<SkillVersionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExportSnapshot {
    pub skill_registry_entry_id: String,
    pub skill_version_id: String,
    pub stable_name: String,
    pub package_dir: String,
    pub skill_md_relative_path: String,
    pub content_hash: String,
    pub operator_note: String,
    pub overwritten: bool,
}

macro_rules! skill_catalog_wire_enum {
    ($name:ident { $($variant:ident => $wire:literal,)+ }) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $name {
            $($variant,)+
            Unknown(String),
        }

        impl $name {
            pub fn from_wire(value: String) -> Self {
                match value.as_str() {
                    $($wire => Self::$variant,)+
                    _ => Self::Unknown(value),
                }
            }

            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire,)+
                    Self::Unknown(value) => value,
                }
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                serializer.serialize_str(self.as_str())
            }
        }
    };
}

skill_catalog_wire_enum!(SkillCatalogAvailability {
    Ready => "skill.catalog.ready",
    SetupNeeded => "skill.catalog.setup_needed",
    Blocked => "skill.catalog.blocked",
    Disabled => "skill.catalog.disabled",
    ReviewNeeded => "skill.catalog.review_needed",
});
skill_catalog_wire_enum!(SkillCatalogReasonCode {
    PackageDisabled => "skill.catalog.package_disabled",
    ScanBlocked => "skill.catalog.scan_blocked",
    BudgetBlocked => "skill.catalog.budget_blocked",
    ScanWarning => "skill.catalog.scan_warning",
    SetupRequired => "skill.catalog.setup_required",
    RequiredToolMissing => "skill.catalog.required_tool_missing",
    RequiredRuntimeMissing => "skill.catalog.required_runtime_missing",
    LifecycleReviewNeeded => "skill.catalog.lifecycle_review_needed",
    NoActiveVersion => "skill.catalog.no_active_version",
    ActiveVersionReady => "skill.catalog.active_version_ready",
    RollbackAvailable => "skill.catalog.rollback_available",
    AuthoringDiagnosticsPresent => "skill.catalog.authoring_diagnostics_present",
    EffectivenessInsufficientData => "skill.catalog.effectiveness_insufficient_data",
    SourceShadowed => "skill.catalog.source_shadowed",
    RecommendationNameMatched => "skill.recommendation.name_matched",
    RecommendationTagMatched => "skill.recommendation.tag_matched",
    RecommendationCategoryMatched => "skill.recommendation.category_matched",
    RecommendationDescriptionMatched => "skill.recommendation.description_matched",
    RecommendationSemanticMatched => "skill.recommendation.semantic_matched",
    RecommendationEffectivenessPositive => "skill.recommendation.effectiveness_positive",
    RecommendationEffectivenessNegative => "skill.recommendation.effectiveness_negative",
    RecommendationAlreadyActive => "skill.recommendation.already_active",
    RecommendationCatalogEmpty => "skill.recommendation.catalog_empty",
    RecommendationNoRelevantSkill => "skill.recommendation.no_relevant_skill",
    RecommendationFallbackSkipped => "skill.recommendation.fallback_skipped",
    RecommendationUnknownActiveSkill => "skill.recommendation.unknown_active_skill",
    RecommendationOmittedByLimit => "skill.recommendation.omitted_by_limit",
});
skill_catalog_wire_enum!(SkillCatalogActionCode {
    InspectPackage => "skill.catalog.inspect_package",
    EnablePackage => "skill.catalog.enable_package",
    CompleteSetup => "skill.catalog.complete_setup",
    ReviewLifecycle => "skill.catalog.review_lifecycle",
    InspectDiagnostics => "skill.catalog.inspect_diagnostics",
    UseActiveVersion => "skill.catalog.use_active_version",
    UseRecommendedSkill => "skill.recommendation.use_skill",
    KeepActiveSkill => "skill.recommendation.keep_active",
    NoReliableRecommendation => "skill.recommendation.no_reliable_recommendation",
    CreateSkillPackage => "skill.authoring.create_package",
    CheckSkillPackage => "skill.authoring.check_package",
    FixAuthoringIssues => "skill.authoring.fix_issues",
    DryRunSkillPackage => "skill.authoring.dry_run_package",
});
skill_catalog_wire_enum!(SkillDailyPlanMode {
    Focus => "skill.daily_plan.focus",
    Recommendation => "skill.daily_plan.recommendation",
});
skill_catalog_wire_enum!(SkillRecommendationPosture {
    Recommended => "skill.recommendation.recommended",
    AlreadyActive => "skill.recommendation.already_active",
    SetupNeeded => "skill.recommendation.setup_needed",
    Blocked => "skill.recommendation.blocked",
});
skill_catalog_wire_enum!(SkillCatalogSourceKind {
    Workspace => "workspace",
    Profile => "profile",
    Static => "static",
});
skill_catalog_wire_enum!(SkillCatalogPackageFormat {
    DirectorySkillPackage => "directory_skill_package",
    LegacyJsonDescriptor => "legacy_json_descriptor",
    StaticCompatibility => "static_compatibility",
});
skill_catalog_wire_enum!(SkillCatalogScanVerdict {
    Allow => "allow",
    Warn => "warn",
    Block => "block",
});

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogSourceRootMetadataSnapshot {
    pub source_kind: SkillCatalogSourceKind,
    pub root_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogScopeMetadataSnapshot {
    pub workspace_id: String,
    pub source_roots: Vec<SkillCatalogSourceRootMetadataSnapshot>,
    pub readiness_revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogSourceIdentitySnapshot {
    pub source_kind: SkillCatalogSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogEntryIdentitySnapshot {
    pub source_kind: SkillCatalogSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
    pub stable_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogDiagnosticsSummarySnapshot {
    pub posture: String,
    pub highest_severity: Option<String>,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
    pub issue_count: u32,
    pub source_categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogReadinessSummarySnapshot {
    pub posture: String,
    pub missing_requirement_kinds: Vec<String>,
    pub missing_requirement_names: Vec<String>,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogEffectivenessSummarySnapshot {
    pub feedback: Option<crate::SkillEffectivenessFeedbackSnapshot>,
    pub posture: String,
    pub usage_count: u32,
    pub success_count: u32,
    pub failure_count: u32,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogLifecycleSummarySnapshot {
    pub has_registry_entry: bool,
    pub has_active_version: bool,
    pub rollback_available: bool,
    pub readiness_posture: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogEntrySnapshot {
    pub identity: SkillCatalogEntryIdentitySnapshot,
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
    pub format: SkillCatalogPackageFormat,
    pub runtime_state: String,
    pub scan_verdict: SkillCatalogScanVerdict,
    pub is_attachable: bool,
    pub diagnostics: SkillCatalogDiagnosticsSummarySnapshot,
    pub readiness: SkillCatalogReadinessSummarySnapshot,
    pub effectiveness: SkillCatalogEffectivenessSummarySnapshot,
    pub lifecycle: SkillCatalogLifecycleSummarySnapshot,
    pub availability: SkillCatalogAvailability,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
    pub next_action: SkillCatalogActionCode,
    pub shadowed_sources: Vec<SkillCatalogSourceIdentitySnapshot>,
    pub human_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogProjectionSnapshot {
    pub scope: SkillCatalogScopeMetadataSnapshot,
    pub generated_at: String,
    pub entries: Vec<SkillCatalogEntrySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogExplainSnapshot {
    pub scope: SkillCatalogScopeMetadataSnapshot,
    pub generated_at: String,
    pub entry: SkillCatalogEntrySnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRecommendationEntrySnapshot {
    pub identity: SkillCatalogEntryIdentitySnapshot,
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
    pub relevance_score: u32,
    pub effectiveness_adjustment: i32,
    pub effectiveness: Option<crate::SkillEffectivenessFeedbackSnapshot>,
    pub final_score: u32,
    pub posture: SkillRecommendationPosture,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
    pub human_summary: String,
    pub availability: SkillCatalogAvailability,
    pub next_action: SkillCatalogActionCode,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRecommendationOmittedCountsSnapshot {
    pub recommended: u32,
    pub already_active: u32,
    pub setup_needed: u32,
    pub blocked: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRecommendationSnapshot {
    pub catalog_scope: SkillCatalogScopeMetadataSnapshot,
    pub catalog_generated_at: String,
    pub entries: Vec<SkillRecommendationEntrySnapshot>,
    pub matched_count: u32,
    pub returned_count: u32,
    pub omitted_counts: SkillRecommendationOmittedCountsSnapshot,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
    pub human_summary: String,
    pub next_action: Option<SkillCatalogActionCode>,
    pub unknown_active_skill_names: Vec<String>,
    pub omitted_unknown_active_skill_count: u32,
}

skill_catalog_wire_enum!(SkillPreviewPostureSnapshot {
    Ready => "ready",
    Warn => "warn",
    SetupRequired => "setup_required",
    Blocked => "blocked",
    BudgetBlocked => "budget_blocked",
    Degraded => "degraded",
});
skill_catalog_wire_enum!(SkillPreviewNextActionSnapshot {
    Confirm => "confirm",
    CompleteSetup => "complete_setup",
    Inspect => "inspect",
    Retry => "retry",
    None => "none",
});
skill_catalog_wire_enum!(SkillPreviewProposalStatusSnapshot {
    Pending => "pending",
    Accepted => "accepted",
    Rejected => "rejected",
    Expired => "expired",
    Stale => "stale",
    Superseded => "superseded",
});
skill_catalog_wire_enum!(SkillPreviewLinkedFileKindSnapshot {
    Reference => "reference",
    Template => "template",
    Script => "script",
    Asset => "asset",
    Other => "other",
});
skill_catalog_wire_enum!(SkillPreviewBudgetPostureSnapshot {
    Fits => "fits",
    NearLimit => "near_limit",
    Blocked => "blocked",
});

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewContentIdentitySnapshot {
    pub identity_version: u32,
    pub stable_skill_name: String,
    pub source_kind: String,
    pub source_root_identity: String,
    pub package_version: Option<String>,
    pub lifecycle_version_id: Option<String>,
    pub content_hash: String,
    pub catalog_scope_fingerprint: String,
    pub attachment_decision_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewMetadataSnapshot {
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewDiagnosticsSnapshot {
    pub scan_verdict: String,
    pub reason_codes: Vec<String>,
    pub issue_count: u32,
    pub missing_requirement_names: Vec<String>,
    pub required_tools: Vec<String>,
    pub required_toolsets: Vec<String>,
    pub required_runtimes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewLinkedFileSnapshot {
    pub kind: SkillPreviewLinkedFileKindSnapshot,
    pub relative_path: String,
    pub size_bytes: u64,
    pub content_digest: String,
    pub scan_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewBudgetSnapshot {
    pub estimated_context_bytes: u32,
    pub estimated_context_tokens: u32,
    pub context_limit_tokens: Option<u32>,
    pub posture: SkillPreviewBudgetPostureSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewExecutableSummarySnapshot {
    pub declaration_count: u32,
    pub state: String,
    pub enabled: bool,
    pub approval_required_count: u32,
    pub required_sandbox_capabilities: Vec<String>,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewProposalSummarySnapshot {
    pub proposal_id: String,
    pub status: SkillPreviewProposalStatusSnapshot,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewOmittedCountsSnapshot {
    pub diagnostics: u32,
    pub requirements: u32,
    pub linked_files: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillPreviewSnapshot {
    pub contract_kind: String,
    pub content_identity: SkillPreviewContentIdentitySnapshot,
    pub metadata: SkillPreviewMetadataSnapshot,
    pub catalog_generated_at: String,
    pub posture: SkillPreviewPostureSnapshot,
    pub match_reason_codes: Vec<String>,
    pub diagnostics: SkillPreviewDiagnosticsSnapshot,
    pub linked_files: Vec<SkillPreviewLinkedFileSnapshot>,
    pub budget: SkillPreviewBudgetSnapshot,
    pub executable: SkillPreviewExecutableSummarySnapshot,
    pub proposal: Option<SkillPreviewProposalSummarySnapshot>,
    pub reason_codes: Vec<String>,
    pub next_action: SkillPreviewNextActionSnapshot,
    pub omitted_counts: SkillPreviewOmittedCountsSnapshot,
    pub human_summary: String,
}

skill_catalog_wire_enum!(SessionSkillMutationPostureSnapshot {
    Attached => "attached",
    Reattached => "reattached",
    AlreadyAttached => "already_attached",
    Detached => "detached",
    AlreadyDetached => "already_detached",
    Accepted => "accepted",
    AlreadyAccepted => "already_accepted",
    Rejected => "rejected",
    RevisionConflict => "revision_conflict",
    ProposalConflict => "proposal_conflict",
    ActiveLimitReached => "active_limit_reached",
    Updated => "updated",
});
skill_catalog_wire_enum!(SessionSkillNextActionSnapshot {
    None => "none",
    RetryWithLatestRevision => "retry_with_latest_revision",
    PreviewAgain => "preview_again",
    Inspect => "inspect",
});
skill_catalog_wire_enum!(SessionSkillProposalStatusSnapshot {
    Pending => "pending",
    Accepted => "accepted",
    Rejected => "rejected",
    Expired => "expired",
    Stale => "stale",
    Superseded => "superseded",
});
skill_catalog_wire_enum!(SessionSkillAttachedBySnapshot {
    OperatorCli => "operator_cli",
    OperatorTui => "operator_tui",
    OperatorApi => "operator_api",
});

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionSkillAttachmentSnapshot {
    pub stable_skill_name: String,
    pub content_identity_digest: String,
    pub proposal_id: Option<String>,
    pub attached_by: SessionSkillAttachedBySnapshot,
    pub attached_at_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionSkillPendingProposalSnapshot {
    pub proposal_id: String,
    pub stable_skill_name: String,
    pub status: SessionSkillProposalStatusSnapshot,
    pub content_identity_digest: String,
    pub created_at_unix_secs: i64,
    pub expires_at_unix_secs: i64,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionSkillStateSnapshot {
    pub session_id: String,
    pub revision: u64,
    pub active: Vec<SessionSkillAttachmentSnapshot>,
    pub pending: Vec<SessionSkillPendingProposalSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_stage: Option<String>,
    pub updated_at_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionSkillMutationSnapshot {
    pub posture: SessionSkillMutationPostureSnapshot,
    pub reason_code: String,
    pub next_action: SessionSkillNextActionSnapshot,
    pub human_summary: String,
    pub state: SessionSkillStateSnapshot,
    pub proposal: Option<SessionSkillPendingProposalSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillDailyActionItemSnapshot {
    pub stable_name: String,
    pub display_name: String,
    pub availability: SkillCatalogAvailability,
    pub recommendation_posture: Option<SkillRecommendationPosture>,
    pub recommendation_score: Option<u32>,
    pub effectiveness: Option<crate::SkillEffectivenessFeedbackSnapshot>,
    pub reason_codes: Vec<SkillCatalogReasonCode>,
    pub next_action: SkillCatalogActionCode,
    pub command_hint: Option<String>,
    pub requires_confirmation: bool,
    pub is_directly_usable: bool,
    pub human_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillDailyPlanSnapshot {
    pub mode: SkillDailyPlanMode,
    pub catalog_generated_at: String,
    pub generated_at: String,
    pub active_skill_names: Vec<String>,
    pub items: Vec<SkillDailyActionItemSnapshot>,
    pub unknown_active_skill_names: Vec<String>,
    pub next_action: Option<SkillCatalogActionCode>,
    pub human_summary: String,
}
skill_catalog_wire_enum!(SkillAuthoringPosture {
    Pass => "skill.authoring.pass",
    Warnings => "skill.authoring.warnings",
    Blocked => "skill.authoring.blocked",
    Created => "skill.authoring.created",
    CreatedButValidationFailed => "skill.authoring.created_but_validation_failed",
});
skill_catalog_wire_enum!(SkillAuthoringSimulationPosture {
    Attachable => "skill.authoring.simulation.attachable",
    SetupNeeded => "skill.authoring.simulation.setup_needed",
    Blocked => "skill.authoring.simulation.blocked",
    OverBudget => "skill.authoring.simulation.over_budget",
});
skill_catalog_wire_enum!(SkillAuthoringBudgetPosture {
    WithinLimit => "skill.authoring.budget.within_limit",
    ExceedsLimit => "skill.authoring.budget.exceeds_limit",
});
skill_catalog_wire_enum!(SkillAuthoringRequirementKind {
    Tool => "skill.authoring.requirement.tool",
    Toolset => "skill.authoring.requirement.toolset",
    Environment => "skill.authoring.requirement.environment",
    Config => "skill.authoring.requirement.config",
    Executable => "skill.authoring.requirement.executable",
    Mcp => "skill.authoring.requirement.mcp",
});
skill_catalog_wire_enum!(SkillAuthoringWouldRequireKind {
    Readiness => "skill.authoring.would_require.readiness",
    Approval => "skill.authoring.would_require.approval",
    Sandbox => "skill.authoring.would_require.sandbox",
    Budget => "skill.authoring.would_require.budget",
});
skill_catalog_wire_enum!(SkillAuthoringSeverity {
    Error => "skill.authoring.severity.error",
    Warning => "skill.authoring.severity.warning",
    Info => "skill.authoring.severity.info",
});
skill_catalog_wire_enum!(SkillAuthoringSourceKind {
    Request => "skill.authoring.source.request",
    WorkspacePath => "skill.authoring.source.workspace_path",
    SkillManifest => "skill.authoring.source.skill_manifest",
    LinkedFile => "skill.authoring.source.linked_file",
    Readiness => "skill.authoring.source.readiness",
    PackageState => "skill.authoring.source.package_state",
    Simulation => "skill.authoring.source.simulation",
});
skill_catalog_wire_enum!(SkillAuthoringIssueCode {
    FileTooLarge => "skill.io.file_too_large",
    NonRegularFile => "skill.io.non_regular_file",
    PackageBudgetExceeded => "skill.io.package_budget_exceeded",
    CatalogBudgetExceeded => "skill.io.catalog_budget_exceeded",
    PackageUnreadable => "skill.io.package_unreadable",
    InvalidDescriptor => "skill.io.invalid_descriptor",
    SourceCoverageUnknown => "skill.io.source_coverage_unknown",
    InvalidName => "skill.authoring.invalid_name",
    InvalidDescription => "skill.authoring.invalid_description",
    InvalidCategory => "skill.authoring.invalid_category",
    InvalidTag => "skill.authoring.invalid_tag",
    TooManyTags => "skill.authoring.too_many_tags",
    EmptyPrompt => "skill.authoring.empty_prompt",
    PromptTooLarge => "skill.authoring.prompt_too_large",
    PathRejected => "skill.authoring.path_rejected",
    MetadataMissing => "skill.authoring.metadata_missing",
    MetadataNameMismatch => "skill.authoring.metadata_name_mismatch",
    LinkedFileUnsafe => "skill.authoring.linked_file_unsafe",
    SecretLikeContent => "skill.authoring.secret_like_content",
    ScriptPresent => "skill.authoring.script_present",
    RequiredToolMissing => "skill.authoring.required_tool_missing",
    RequiredRuntimeMissing => "skill.authoring.required_runtime_missing",
});
skill_catalog_wire_enum!(SkillAuthoringReasonCode {
    FileTooLarge => "skill.io.file_too_large",
    NonRegularFile => "skill.io.non_regular_file",
    PackageBudgetExceeded => "skill.io.package_budget_exceeded",
    CatalogBudgetExceeded => "skill.io.catalog_budget_exceeded",
    PackageUnreadable => "skill.io.package_unreadable",
    InvalidDescriptor => "skill.io.invalid_descriptor",
    SourceCoverageUnknown => "skill.io.source_coverage_unknown",
    ActiveVersionReady => "skill.catalog.active_version_ready",
    ScanWarning => "skill.catalog.scan_warning",
    AuthoringDiagnosticsPresent => "skill.catalog.authoring_diagnostics_present",
    WriteCheckDegraded => "skill.authoring.write_check_degraded",
    SideEffectsNone => "skill.authoring.side_effects.none",
});
skill_catalog_wire_enum!(SkillAuthoringActionCode {
    CreatePackage => "skill.authoring.create_package",
    CheckPackage => "skill.authoring.check_package",
    FixIssues => "skill.authoring.fix_issues",
    DryRunPackage => "skill.authoring.dry_run_package",
    InspectDiagnostics => "skill.catalog.inspect_diagnostics",
});

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringIssueCountsSnapshot {
    pub errors: u32,
    pub warnings: u32,
    pub infos: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringIssueSnapshot {
    pub severity: SkillAuthoringSeverity,
    pub code: SkillAuthoringIssueCode,
    pub source_kind: SkillAuthoringSourceKind,
    pub relative_source_path: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: String,
    pub next_action: SkillAuthoringActionCode,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringCheckSnapshot {
    pub workspace_id: String,
    pub stable_name: String,
    pub catalog_fingerprint: String,
    pub posture: SkillAuthoringPosture,
    pub issues: Vec<SkillAuthoringIssueSnapshot>,
    pub counts: SkillAuthoringIssueCountsSnapshot,
    pub next_action: SkillAuthoringActionCode,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringCreateSnapshot {
    pub workspace_id: String,
    pub stable_name: String,
    pub relative_package_path: String,
    pub posture: SkillAuthoringPosture,
    pub check: SkillAuthoringCheckSnapshot,
    pub failure_reason: Option<SkillAuthoringReasonCode>,
    pub next_action: SkillAuthoringActionCode,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringBlockSummarySnapshot {
    pub title: String,
    pub estimated_bytes: u32,
    pub included: bool,
    pub reason: Option<SkillAuthoringReasonCode>,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringRequirementSnapshot {
    pub kind: SkillAuthoringRequirementKind,
    pub name: String,
    pub available: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringWouldRequireSnapshot {
    pub kind: SkillAuthoringWouldRequireKind,
    pub reason: SkillAuthoringReasonCode,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillAuthoringDryRunSnapshot {
    pub check: SkillAuthoringCheckSnapshot,
    pub simulation_posture: SkillAuthoringSimulationPosture,
    pub attachment_reasons: Vec<SkillAuthoringReasonCode>,
    pub blocks: Vec<SkillAuthoringBlockSummarySnapshot>,
    pub rendered_preview: String,
    pub rendered_digest: String,
    pub estimated_bytes: u32,
    pub estimated_tokens: u32,
    pub limit_bytes: u32,
    pub budget_posture: SkillAuthoringBudgetPosture,
    pub requirements: Vec<SkillAuthoringRequirementSnapshot>,
    pub would_require: Vec<SkillAuthoringWouldRequireSnapshot>,
    pub side_effects: SkillAuthoringReasonCode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPairingChallengeSnapshot {
    pub pairing_challenge_id: String,
    pub channel_trace_id: Option<String>,
    pub adapter_id: String,
    pub external_user_summary: String,
    pub external_thread_summary: String,
    pub state: String,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub expires_at: String,
    pub disposition: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceSnapshot {
    pub trace_state: String,
    pub channel_trace_id: Option<String>,
    pub adapter_id: Option<String>,
    pub ingress_disposition: Option<String>,
    pub delivery_state: Option<String>,
    pub governance_reason_code: Option<String>,
    pub provider_message_id_summary: Option<String>,
    pub adapter_payload_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceListItemSnapshot {
    pub channel_trace_id: String,
    pub adapter_id: String,
    pub channel_kind: String,
    pub ingress_disposition: Option<String>,
    pub delivery_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeCapabilitiesSnapshot {
    pub keyword: bool,
    pub vector: bool,
    pub hybrid: bool,
    pub metadata_filter: bool,
    pub fetch: bool,
    pub freshness: bool,
    pub citations: bool,
    pub max_query_bytes: u32,
    pub max_top_k: u32,
    pub max_result_count: u32,
    pub max_result_bytes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeSourceSnapshot {
    pub backend_id: Option<String>,
    pub source_scope: String,
    pub source_label: String,
    pub state: String,
    pub final_source: bool,
    pub shadowed_sources: Vec<String>,
    pub enabled: Option<bool>,
    pub required: Option<bool>,
    pub prompt_retrieval: Option<String>,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeCheckSnapshot {
    pub backend_id: String,
    pub state: String,
    pub reason_code: String,
    pub inspected_count: u32,
    pub readable_count: u32,
    pub failure_count: u32,
    pub latency_bucket: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeBackendSnapshot {
    pub backend_id: String,
    pub display_name: String,
    pub adapter_kind: String,
    pub enabled: bool,
    pub required: bool,
    pub prompt_retrieval: String,
    pub source_scope: String,
    pub location_label: String,
    pub allow_network: bool,
    pub allow_local_process: bool,
    pub capabilities: KnowledgeCapabilitiesSnapshot,
    pub source: Option<KnowledgeSourceSnapshot>,
    pub latest_check: Option<KnowledgeCheckSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeValidationSnapshot {
    pub backend_id: Option<String>,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeListSnapshot {
    pub backends: Vec<KnowledgeBackendSnapshot>,
    pub sources: Vec<KnowledgeSourceSnapshot>,
    pub invalid_sources: Vec<KnowledgeSourceSnapshot>,
    pub validation_errors: Vec<KnowledgeValidationSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeReferenceSnapshot {
    pub backend_id: String,
    pub source_id: String,
    pub document_id: String,
    pub chunk_id: Option<String>,
    pub uri: Option<String>,
    pub content_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeCitationSnapshot {
    pub reference: KnowledgeReferenceSnapshot,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeHitSnapshot {
    pub citation: KnowledgeCitationSnapshot,
    pub excerpt: String,
    pub backend_rank: u32,
    pub score_millis: Option<u32>,
    pub updated_at: Option<String>,
    pub metadata: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeBackendDiagnosticSnapshot {
    pub backend_id: String,
    pub state: String,
    pub reason_code: String,
    pub candidate_count: u32,
    pub selected_count: u32,
    pub latency_bucket: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeSearchDiagnosticsSnapshot {
    pub state: String,
    pub reason_code: String,
    pub configured_backend_count: u32,
    pub selected_backend_count: u32,
    pub ready_backend_count: u32,
    pub zero_match_backend_count: u32,
    pub degraded_backend_count: u32,
    pub timeout_backend_count: u32,
    pub candidate_count: u32,
    pub deduplicated_count: u32,
    pub selected_hit_count: u32,
    pub citation_count: u32,
    pub latency_bucket: String,
    pub backend_diagnostics: Vec<KnowledgeBackendDiagnosticSnapshot>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KnowledgeSearchSnapshot {
    pub hits: Vec<KnowledgeHitSnapshot>,
    pub diagnostics: KnowledgeSearchDiagnosticsSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingStatusSnapshot {
    pub identity_binding: Option<ChannelIdentityBindingSnapshot>,
    pub thread_binding: Option<ChannelThreadBindingSnapshot>,
    pub latest_decision: Option<ChannelBindingDecisionSnapshot>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_type: &str, payload_json: &str) -> RuntimeEventSnapshot {
        RuntimeEventSnapshot {
            session_id: "session-1".to_owned(),
            sequence_no: 7,
            event_type: event_type.to_owned(),
            payload_json: payload_json.to_owned(),
            recorded_at: "2026-12-21T00:00:00Z".to_owned(),
            requested_after_sequence_no: 6,
            latest_sequence_no: 7,
            replay_kind: "LIVE".to_owned(),
            stream_terminal: false,
        }
    }

    #[test]
    fn parse_shell_run_progress_reads_fields_and_optional_handle() {
        let progress = event(
            "shell.run.progress",
            r#"{"execution_id":"exec-1","handle_id":"sh_exec-1","stream":"stdout","elapsed_ms":42,"line":"building"}"#,
        );
        assert_eq!(
            progress.parse_shell_run_progress(),
            Ok(ShellRunProgressSnapshot {
                execution_id: "exec-1".to_owned(),
                handle_id: Some("sh_exec-1".to_owned()),
                stream: "stdout".to_owned(),
                elapsed_ms: 42,
                line: "building".to_owned(),
            })
        );

        let stderr_progress = event(
            "shell.run.progress",
            r#"{"execution_id":"exec-2","stream":"stderr","elapsed_ms":8,"line":"warning"}"#,
        );
        assert_eq!(
            stderr_progress.parse_shell_run_progress(),
            Ok(ShellRunProgressSnapshot {
                execution_id: "exec-2".to_owned(),
                handle_id: None,
                stream: "stderr".to_owned(),
                elapsed_ms: 8,
                line: "warning".to_owned(),
            })
        );
    }

    #[test]
    fn parse_shell_run_progress_rejects_missing_and_malformed() {
        assert_eq!(
            event(
                "shell.run.progress",
                r#"{"execution_id":"exec-1","line":"x"}"#
            )
            .parse_shell_run_progress(),
            Err(RuntimeEventPayloadError::MissingField("stream"))
        );
        assert_eq!(
            event(
                "shell.run.progress",
                r#"{"execution_id":"exec-1","stream":"stdout"}"#
            )
            .parse_shell_run_progress(),
            Err(RuntimeEventPayloadError::MissingField("line"))
        );
        assert_eq!(
            event("shell.run.progress", "not-json-secret").parse_shell_run_progress(),
            Err(RuntimeEventPayloadError::Malformed)
        );
    }

    #[test]
    fn parse_shell_run_finished_reads_fields_and_optional_values() {
        let finished = event(
            "shell.run.finished",
            r#"{"execution_id":"exec-1","handle_id":"sh_exec-1","status":"completed","exit_code":0,"elapsed_ms":150,"artifact_id":"art-1","stdout_bytes":12,"stderr_bytes":3,"truncated":true,"wakeup_disposition":"notified"}"#,
        );
        assert_eq!(
            finished.parse_shell_run_finished(),
            Ok(ShellRunFinishedSnapshot {
                execution_id: "exec-1".to_owned(),
                handle_id: Some("sh_exec-1".to_owned()),
                status: "completed".to_owned(),
                exit_code: Some(0),
                elapsed_ms: 150,
                artifact_id: Some("art-1".to_owned()),
                stdout_bytes: 12,
                stderr_bytes: 3,
                truncated: true,
                wakeup_disposition: "notified".to_owned(),
            })
        );

        let inline_finished = event(
            "shell.run.finished",
            r#"{"execution_id":"exec-2","status":"cancelled","elapsed_ms":5,"wakeup_disposition":"inline"}"#,
        );
        assert_eq!(
            inline_finished.parse_shell_run_finished(),
            Ok(ShellRunFinishedSnapshot {
                execution_id: "exec-2".to_owned(),
                handle_id: None,
                status: "cancelled".to_owned(),
                exit_code: None,
                elapsed_ms: 5,
                artifact_id: None,
                stdout_bytes: 0,
                stderr_bytes: 0,
                truncated: false,
                wakeup_disposition: "inline".to_owned(),
            })
        );
    }

    #[test]
    fn parse_shell_run_finished_rejects_missing_and_malformed() {
        assert_eq!(
            event(
                "shell.run.finished",
                r#"{"execution_id":"exec-1","wakeup_disposition":"notified"}"#
            )
            .parse_shell_run_finished(),
            Err(RuntimeEventPayloadError::MissingField("status"))
        );
        assert_eq!(
            event(
                "shell.run.finished",
                r#"{"execution_id":"exec-1","status":"completed"}"#
            )
            .parse_shell_run_finished(),
            Err(RuntimeEventPayloadError::MissingField("wakeup_disposition"))
        );
        assert_eq!(
            event("shell.run.finished", "not-json-secret").parse_shell_run_finished(),
            Err(RuntimeEventPayloadError::Malformed)
        );
    }
}
