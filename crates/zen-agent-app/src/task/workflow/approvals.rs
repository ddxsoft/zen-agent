use anyhow::{anyhow, Result};
use zen_agent_domain::ApprovalRequestRecord;

use crate::task::snapshot::ApprovalRequestSnapshot;

#[derive(Debug, Clone)]
pub(crate) struct PolicyToolApprovalAction {
    pub(crate) web_approval_binding: Option<crate::retrieval::admission::WebApprovalBinding>,
    pub(crate) tool_name: String,
    pub(crate) input_json: String,
    pub(crate) estimated_tool_units: u32,
    pub(crate) sandbox_profile_name: String,
    pub(crate) completion_mode: String,
    pub(crate) provider_tool_call_id: Option<String>,
    pub(crate) mcp_approval_binding_digest: Option<String>,
}

pub(crate) fn build_approval_request_snapshot(
    approval: &ApprovalRequestRecord,
) -> ApprovalRequestSnapshot {
    let mut snapshot = ApprovalRequestSnapshot {
        approval_request_id: approval.approval_request_id.0.to_string(),
        task_id: approval.task_id.0.to_string(),
        session_id: approval.session_id.0.to_string(),
        turn_id: None,
        tool_call_id: Some(approval.tool_call_id.clone()),
        approval_state: approval.approval_state.as_str().to_owned(),
        requested_action: "legacy approval".to_owned(),
        reason: "legacy approval details unavailable".to_owned(),
        resolution_note: approval.resolution_note.clone(),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: Some("Legacy approval; raw details are storage-only.".to_owned()),
        remembered_decision_state: "NONE".to_owned(),
        sandbox_approval: None,
        created_at: Some(
            approval
                .created_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
        ),
        updated_at: approval
            .updated_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        expires_at: approval.expires_at.map(|expires_at| {
            expires_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default()
        }),
        requested_scope: None,
        effective_scope: None,
        policy_revision: None,
        backend: None,
        cwd_relative: None,
        classification: None,
        execpolicy_family: None,
        execpolicy_digest: None,
    };
    if let Ok(Some(action)) = parse_policy_tool_approval_action(&approval.requested_action) {
        if action.web_approval_binding.is_some() {
            use crate::retrieval::contract::{parse_retrieval_input, RetrievalToolInput};
            use zen_agent_domain::{ExtractDepth, SearchDepth, WebFetchInput};
            let summary = match parse_retrieval_input(&action.tool_name, &action.input_json) {
                Ok(RetrievalToolInput::WebSearch(input)) => Some(format!(
                    "Tavily 搜索：{}；包含域名：{}；排除域名：{}；预计费用上限：{} credits",
                    input.query,
                    input.include_domains.join(", "),
                    input.exclude_domains.join(", "),
                    if input.search_depth == SearchDepth::Advanced {
                        2
                    } else {
                        1
                    },
                )),
                Ok(RetrievalToolInput::WebFetch(WebFetchInput::Initial { extract, .. })) => {
                    let domains = extract
                        .urls
                        .iter()
                        .filter_map(|url| {
                            zen_agent_adapters::normalize_web_url(url)
                                .ok()
                                .and_then(|url| url.split('/').nth(2).map(str::to_owned))
                        })
                        .collect::<std::collections::BTreeSet<_>>();
                    Some(format!(
                        "Tavily 正文提取；目标域名：{}；提取 URL 数：{}；预计费用上限：{} credits",
                        domains.into_iter().collect::<Vec<_>>().join(", "),
                        extract.urls.len(),
                        if extract.extract_depth == ExtractDepth::Advanced {
                            2
                        } else {
                            1
                        }
                    ))
                }
                Ok(RetrievalToolInput::WebFetch(WebFetchInput::Continue { .. })) => {
                    Some("Tavily 快照续读；提取 URL 数：0；预计费用上限：0 credits".to_owned())
                }
                _ => None,
            };
            if let Some(summary) = summary {
                snapshot.requested_action = summary;
                snapshot.reason =
                    "批准当前准确输入的网络检索调用；首轮请求会向 Tavily 外发查询或 URL。".into();
                snapshot.operator_explanation = Some(
                    "审批仅适用于本次输入，有效期 15 分钟；每次调用单独审批，续读使用本会话快照。"
                        .into(),
                );
            }
        }
    }
    snapshot
}

pub(crate) fn parse_policy_tool_approval_action(
    requested_action: &str,
) -> Result<Option<PolicyToolApprovalAction>> {
    let value: serde_json::Value = match serde_json::from_str(requested_action) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    if value.get("kind").and_then(|kind| kind.as_str()) != Some("policy_tool_approval") {
        return Ok(None);
    }
    let tool_name = value
        .get("tool_name")
        .and_then(|item| item.as_str())
        .ok_or_else(|| anyhow!("policy tool approval missing tool_name"))?;
    let input_json = value
        .get("input_json")
        .and_then(|item| item.as_str())
        .ok_or_else(|| anyhow!("policy tool approval missing input_json"))?;
    let estimated_tool_units = value
        .get("estimated_tool_units")
        .and_then(|item| item.as_u64())
        .ok_or_else(|| anyhow!("policy tool approval missing estimated_tool_units"))?;
    let sandbox_profile_name = value
        .get("sandbox_profile_name")
        .and_then(|item| item.as_str())
        .ok_or_else(|| anyhow!("policy tool approval missing sandbox_profile_name"))?;
    let completion_mode = value
        .get("completion_mode")
        .and_then(|item| item.as_str())
        .unwrap_or("tool_prompt");
    let provider_tool_call_id = value
        .get("provider_tool_call_id")
        .and_then(|item| item.as_str())
        .map(ToOwned::to_owned);
    let mcp_approval_binding_digest = value
        .get("mcp_approval_binding_digest")
        .and_then(|item| item.as_str())
        .map(ToOwned::to_owned);

    Ok(Some(PolicyToolApprovalAction {
        web_approval_binding: value
            .get("web_approval_binding")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?,
        tool_name: tool_name.to_owned(),
        input_json: input_json.to_owned(),
        estimated_tool_units: estimated_tool_units as u32,
        sandbox_profile_name: sandbox_profile_name.to_owned(),
        completion_mode: completion_mode.to_owned(),
        provider_tool_call_id,
        mcp_approval_binding_digest,
    }))
}

pub(crate) fn parse_approval_prompt(prompt_text: &str) -> Option<String> {
    prompt_text
        .strip_prefix("approval:")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) fn parse_shell_approval_metadata(
    command: &str,
) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    fn bracket_value(command: &str, marker: &str) -> Option<String> {
        let start = command.find(marker)? + marker.len();
        let value = command[start..].split(']').next()?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    }
    let cwd_relative = bracket_value(command, "[cwd_relative: ");
    let classification = bracket_value(command, "[classification: ")
        .and_then(|value| value.split_whitespace().next().map(str::to_owned));
    let execpolicy_family = bracket_value(command, "(execpolicy: ")
        .and_then(|value| value.strip_suffix(')').map(str::to_owned));
    let execpolicy_digest = bracket_value(command, "[execpolicy_digest: ");
    (
        cwd_relative,
        classification,
        execpolicy_family,
        execpolicy_digest,
    )
}
