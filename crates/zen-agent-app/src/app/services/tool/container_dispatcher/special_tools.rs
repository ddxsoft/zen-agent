use serde::Deserialize;
use zen_agent_ports::ToolExecutionResult;

use crate::memory::workflow::on_demand_recall::MemoryOnDemandRecallProjection;

use super::super::ToolService;

impl ToolService {
    pub(crate) async fn execute_memory_recall_tool(
        &self,
        context: crate::app::contracts::TrustedModelRecallContext,
        input_json: &str,
    ) -> ToolExecutionResult {
        let projection = match serde_json::from_str::<
            crate::memory::workflow::on_demand_recall::ModelMemoryRecallArgs,
        >(input_json)
        {
            Ok(arguments) => {
                let limit = arguments.limit;
                let budget = arguments.char_budget;
                match self
                    .deps
                    .memory_recall
                    .recall_memory_for_model(context, arguments)
                    .await
                {
                    Ok(outcome) => {
                        let projected =
                            crate::memory::workflow::on_demand_recall::project_model_recall_results(
                                outcome, limit, budget,
                            );
                        return match projected.and_then(|p| Ok(serde_json::to_string(&p)?)) {
                            Ok(json) => ToolExecutionResult::succeeded(json),
                            Err(_) => ToolExecutionResult::failed_with_evidence(
                                "memory.recall.payload_budget_exceeded",
                                r#"{"state":"failed","reason":"memory.recall.payload_budget_exceeded"}"#,
                            ),
                        };
                    }
                    Err(error) => {
                        let denied = error.chain().any(|cause| {
                            cause.to_string().contains(".denied")
                                || cause.to_string().contains("scope_mismatch")
                        });
                        let invalid = error.to_string().starts_with("memory recall")
                            || error
                                .to_string()
                                .starts_with("memory.external_scope_invalid");
                        degraded_memory_recall_projection(if denied {
                            "team.retrieval.denied"
                        } else if invalid {
                            "validation_failed"
                        } else {
                            "service_unavailable"
                        })
                    }
                }
            }
            Err(_) => degraded_memory_recall_projection("validation_failed"),
        };
        ToolExecutionResult::succeeded(serde_json::to_string(&projection).unwrap_or_else(|_| {
            r#"{"state":"degraded","reason":"serialization_failed","citations":[]}"#.to_owned()
        }))
    }

    pub(crate) async fn execute_skill_recommend_tool(
        &self,
        session_id: &zen_agent_domain::SessionId,
        input_json: &str,
    ) -> (
        ToolExecutionResult,
        Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) {
        let arguments = match serde_json::from_str::<SkillRecommendToolArguments>(input_json) {
            Ok(arguments) => arguments,
            Err(_) => {
                return (
                    degraded_skill_discovery_result(
                        "skill.recommend",
                        "skill.discovery.validation_failed",
                    ),
                    Vec::new(),
                )
            }
        };
        match self
            .deps
            .skill_discovery
            .recommend_skills_for_session(crate::SessionSkillRecommendationRequest {
                session_id: session_id.clone(),
                query_text: arguments.query_text,
                limit: arguments.limit,
            })
            .await
        {
            Ok(execution) => {
                let mut value = serde_json::to_value(&execution.snapshot)
                    .unwrap_or_else(|_| serde_json::json!({}));
                if let Some(object) = value.as_object_mut() {
                    object.insert(
                        "contract_kind".to_owned(),
                        serde_json::Value::String("skill_recommendation".to_owned()),
                    );
                }
                let output = serde_json::to_string(&value).unwrap_or_default();
                if output.len() > crate::MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES {
                    return (
                        degraded_skill_discovery_result(
                            "skill.recommend",
                            "skill.discovery.output_too_large",
                        ),
                        Vec::new(),
                    );
                }
                (ToolExecutionResult::succeeded(output), execution.evidence)
            }
            Err(_) => (
                degraded_skill_discovery_result(
                    "skill.recommend",
                    "skill.discovery.service_unavailable",
                ),
                Vec::new(),
            ),
        }
    }

    pub(crate) async fn execute_skill_preview_tool(
        &self,
        session_id: &zen_agent_domain::SessionId,
        input_json: &str,
    ) -> (
        ToolExecutionResult,
        Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) {
        let arguments = match serde_json::from_str::<SkillPreviewToolArguments>(input_json) {
            Ok(arguments) => arguments,
            Err(_) => {
                return (
                    degraded_skill_discovery_result(
                        "skill.preview",
                        "skill.discovery.validation_failed",
                    ),
                    Vec::new(),
                )
            }
        };
        match self
            .deps
            .skill_discovery
            .preview_skill_for_session(crate::PreviewSkillForSessionRequest {
                session_id: session_id.0.to_string(),
                skill_name: arguments.skill_name,
                intent_summary: arguments.intent_summary,
            })
            .await
        {
            Ok(execution) => match crate::project_skill_preview_tool_json(&execution.snapshot) {
                Ok(output) => (ToolExecutionResult::succeeded(output), execution.evidence),
                Err(_) => (
                    degraded_skill_discovery_result(
                        "skill.preview",
                        "skill.discovery.unsafe_projection",
                    ),
                    Vec::new(),
                ),
            },
            Err(error) => (
                degraded_skill_discovery_result("skill.preview", error.reason_code()),
                Vec::new(),
            ),
        }
    }

    pub(crate) async fn execute_skill_read_reference_tool(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task_id: &zen_agent_domain::TaskId,
        tool_call_id: &zen_agent_domain::ToolCallId,
        input_json: &str,
    ) -> (
        ToolExecutionResult,
        Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) {
        let now = time::OffsetDateTime::now_utc();
        let task_id_str = task_id.0.to_string();
        let tool_call_id_str = tool_call_id.0.to_string();
        let arguments = match serde_json::from_str::<SkillReadReferenceToolArguments>(input_json) {
            Ok(arguments) => arguments,
            Err(_) => {
                let reason = "skill.reference_invalid_request";
                return (
                    degraded_skill_discovery_result("skill.read_reference", reason),
                    vec![
                        crate::extensions::skill_reference_reader::skill_reference_denied_evidence(
                            session_id,
                            Some(task_id_str.as_str()),
                            Some(tool_call_id_str.as_str()),
                            "",
                            "",
                            reason,
                            now,
                        ),
                    ],
                );
            }
        };
        let requested_skill_name = arguments.skill_name.clone();
        let requested_relative_path = arguments.relative_path.clone();
        match self
            .deps
            .skill_discovery
            .read_skill_reference_for_session(crate::ReadSkillReferenceRequest {
                session_id: session_id.0.to_string(),
                skill_name: arguments.skill_name,
                relative_path: arguments.relative_path,
                task_id: Some(task_id_str.clone()),
                tool_call_id: Some(tool_call_id_str.clone()),
            })
            .await
        {
            Ok(execution) => match serde_json::to_string(&execution.result) {
                Ok(output)
                    if output.len()
                        <= crate::extensions::skill_reference_reader::MAX_SKILL_REFERENCE_RESULT_BYTES =>
                {
                    (ToolExecutionResult::succeeded(output), execution.evidence)
                }
                _ => {
                    let reason = "skill.reference_unavailable";
                    (
                        degraded_skill_discovery_result("skill.read_reference", reason),
                        vec![
                            crate::extensions::skill_reference_reader::skill_reference_denied_evidence(
                                session_id,
                                Some(task_id_str.as_str()),
                                Some(tool_call_id_str.as_str()),
                                &requested_skill_name,
                                &requested_relative_path,
                                reason,
                                now,
                            ),
                        ],
                    )
                }
            },
            Err(error) => {
                let reason = error.reason_code();
                (
                    degraded_skill_discovery_result("skill.read_reference", reason),
                    vec![
                        crate::extensions::skill_reference_reader::skill_reference_denied_evidence(
                            session_id,
                            Some(task_id_str.as_str()),
                            Some(tool_call_id_str.as_str()),
                            &requested_skill_name,
                            &requested_relative_path,
                            reason,
                            now,
                        ),
                    ],
                )
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillRecommendToolArguments {
    pub(crate) query_text: String,
    #[serde(default = "default_skill_recommendation_limit")]
    pub(crate) limit: u32,
}

pub(crate) fn default_skill_recommendation_limit() -> u32 {
    5
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillPreviewToolArguments {
    pub(crate) skill_name: String,
    #[serde(default)]
    pub(crate) intent_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillReadReferenceToolArguments {
    pub(crate) skill_name: String,
    pub(crate) relative_path: String,
}

pub(crate) fn degraded_skill_discovery_result(
    tool_name: &str,
    reason_code: &str,
) -> ToolExecutionResult {
    let contract_kind = if tool_name == "skill.recommend" {
        "skill_recommendation"
    } else if tool_name == "skill.read_reference" {
        "skill_reference/v1"
    } else {
        "skill_preview"
    };
    let next_action = if tool_name == "skill.read_reference" {
        if reason_code == "skill.reference_invalid_request" {
            "fix_arguments"
        } else {
            "report_blocker"
        }
    } else {
        "retry"
    };
    ToolExecutionResult::succeeded(
        serde_json::json!({
            "contract_kind": contract_kind,
            "state": "degraded",
            "reason_code": reason_code,
            "next_action": next_action,
        })
        .to_string(),
    )
}

pub(crate) fn degraded_memory_recall_projection(reason: &str) -> MemoryOnDemandRecallProjection {
    MemoryOnDemandRecallProjection {
        state: "degraded".to_owned(),
        reason: reason.to_owned(),
        summary: (reason == "validation_failed").then(|| "Memory recall was not executed: invalid arguments. Retry with nonblank query_text (1..512 characters), nonempty scopes containing only USER, WORKSPACE, or SESSION (case-sensitive), limit 1..20, and optional char_budget 1..8192 and min_score 0..4294967295. SESSION requires a valid current session.".to_owned()),
        citations: Vec::new(),
        rendered_chars: 0,
        adapter_path: "unknown".to_owned(),
        candidate_count: 0,
        scored_count: 0,
        post_min_score_count: 0,
        selected_count: 0,
        zero_match_bucket: None,
        degraded_reason: Some(reason.to_owned()),
        top_result_breakdown: None,
    }
}
