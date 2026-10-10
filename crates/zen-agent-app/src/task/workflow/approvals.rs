use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use zen_agent_domain::{ApprovalRequestRecord, ApprovalSafetyContext, PolicyDecision};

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
        approval_state: approval.approval_state.as_str().to_owned(),
        requested_action: "legacy approval".to_owned(),
        reason: "legacy approval details unavailable".to_owned(),
        resolution_note: approval.resolution_note.clone(),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: Some("Legacy approval; raw details are storage-only.".to_owned()),
        remembered_decision_state: "NONE".to_owned(),
        sandbox_approval: None,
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

pub(crate) fn build_approval_pattern_key(
    profile_id: &str,
    tool_name: &str,
    sandbox_profile_name: &str,
    input_json: &str,
) -> String {
    let value =
        serde_json::from_str::<serde_json::Value>(input_json).unwrap_or(serde_json::Value::Null);
    let command = value.get("command").and_then(|v| v.as_str()).unwrap_or("");
    let path = value.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let edit_identity = match tool_name {
        "native.fs.edit" => compact_edit_identity(&value),
        "native.fs.patch" => compact_patch_identity(&value),
        _ => String::new(),
    };
    format!(
        "profile:{profile_id}|tool:{tool_name}|sandbox:{sandbox_profile_name}|command:{command}|path:{path}{edit_identity}"
    )
}

fn compact_edit_identity(input: &serde_json::Value) -> String {
    let old_text = input
        .get("old_text")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let new_text = input
        .get("new_text")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let expected_file_sha256 = input
        .get("expected_file_sha256")
        .and_then(|value| value.as_str())
        .unwrap_or("");

    format!(
        "|old_len:{}|old_sha256:{}|new_len:{}|new_sha256:{}|expected_file_sha256:{}",
        old_text.len(),
        sha256_hex(old_text),
        new_text.len(),
        sha256_hex(new_text),
        expected_file_sha256
    )
}

fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn compact_patch_identity(input: &serde_json::Value) -> String {
    let patch = input
        .get("patch")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let expected_files = input
        .get("expected_files")
        .and_then(|value| value.as_array())
        .map(|files| {
            files
                .iter()
                .filter_map(|file| file.as_str())
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();

    format!(
        "|patch_len:{}|patch_sha256:{}|expected_files:{}",
        patch.len(),
        sha256_hex(patch),
        expected_files
    )
}

pub(crate) fn parse_approval_input_field(input_json: &str, field_name: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(input_json)
        .ok()
        .and_then(|value| {
            value
                .get(field_name)
                .and_then(|item| item.as_str())
                .map(ToOwned::to_owned)
        })
}

pub(crate) fn build_operator_explanation(tool_name: &str, sandbox_profile_name: &str) -> String {
    match tool_name {
        "native.shell.run" => "Runs a shell command inside the configured workspace.".to_owned(),
        "native.fs.write" => "Writes a file inside the configured workspace.".to_owned(),
        "native.fs.edit" => {
            "Applies an approved exact-text file edit inside the configured workspace and returns rollback context."
                .to_owned()
        }
        "native.fs.patch" => {
            "Applies an approved structured workspace patch with diff preview and rollback context."
                .to_owned()
        }
        "native.fs.read" => "Reads a file inside the configured workspace.".to_owned(),
        _ => format!("Runs {tool_name} inside sandbox profile {sandbox_profile_name}."),
    }
}

pub(crate) fn build_policy_approval_safety_context(
    local_approval_profile_id: &str,
    authorization_root: &std::path::Path,
    working_directory: &std::path::Path,
    tool_name: &str,
    input_json: &str,
    policy_decision: &PolicyDecision,
) -> ApprovalSafetyContext {
    let command = parse_approval_input_field(input_json, "command");
    let path = parse_approval_input_field(input_json, "path")
        .or_else(|| first_approval_input_array_string(input_json, "expected_files"));
    let operator_explanation =
        build_operator_explanation(tool_name, &policy_decision.sandbox_profile_name);
    let pattern_key = build_approval_pattern_key(
        local_approval_profile_id,
        tool_name,
        &policy_decision.sandbox_profile_name,
        input_json,
    );
    ApprovalSafetyContext {
        command,
        path,
        workspace_root: Some(authorization_root.to_string_lossy().to_string()),
        authorization_root: Some(authorization_root.to_string_lossy().to_string()),
        working_directory: Some(working_directory.to_string_lossy().to_string()),
        sandbox_profile_name: policy_decision.sandbox_profile_name.clone(),
        estimated_tool_units: policy_decision.estimated_tool_units,
        risk_reason: policy_decision
            .risk_reason
            .clone()
            .unwrap_or_else(|| policy_decision.reason.clone()),
        pattern_key,
        operator_explanation,
    }
}

fn first_approval_input_array_string(input_json: &str, field_name: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(input_json)
        .ok()
        .and_then(|value| {
            value
                .get(field_name)
                .and_then(|item| item.as_array())
                .and_then(|items| items.first())
                .and_then(|item| item.as_str())
                .map(ToOwned::to_owned)
        })
}

pub(crate) fn parse_approval_prompt(prompt_text: &str) -> Option<String> {
    prompt_text
        .strip_prefix("approval:")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}
