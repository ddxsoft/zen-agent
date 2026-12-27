use anyhow::Result;
use serde_json::json;
use zen_agent_domain::ToolPermissionLevel;

#[derive(Debug, Clone)]
pub struct McpMutationAuditInput {
    pub approval_request_id: Option<String>,
    pub approval_binding_digest: String,
    pub risk_class: String,
    pub scope_summary: String,
    pub result_category: String,
    pub rollback_hint: Option<String>,
    pub normalized_tool_name: String,
    pub server_id: Option<String>,
    pub input_digest: Option<String>,
    pub reason_code: Option<String>,
    pub message: Option<String>,
    pub original_bytes: Option<u64>,
    pub returned_bytes: Option<u64>,
    pub truncated: Option<bool>,
    pub mutation_scope: Option<String>,
    pub network_scope: Option<String>,
    pub config_digest: Option<String>,
    pub policy_revision: Option<String>,
    pub approval_scope: Option<String>,
    pub result_summary: Option<String>,
}

fn bounded_redacted_text(text: &str, max_bytes: usize) -> String {
    let redacted = zen_agent_domain::redact_metadata_text(text);
    if redacted.len() <= max_bytes {
        return redacted;
    }
    const SUFFIX: &str = "[truncated]";
    let limit = max_bytes.saturating_sub(SUFFIX.len());
    let mut end = limit.min(redacted.len());
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{SUFFIX}", &redacted[..end])
}

fn raw_tool_name_from_normalized(normalized_tool_name: &str) -> Option<String> {
    normalized_tool_name
        .strip_prefix("mcp.")
        .and_then(|rest| rest.split_once('.'))
        .map(|(_, raw)| raw.to_owned())
}

fn server_id_from_normalized(normalized_tool_name: &str) -> Option<String> {
    normalized_tool_name
        .strip_prefix("mcp.")
        .and_then(|rest| rest.split_once('.'))
        .map(|(server, _)| server.to_owned())
}

pub fn mcp_mutation_risk_class(permission_level: ToolPermissionLevel) -> &'static str {
    match permission_level {
        ToolPermissionLevel::Read => "read_only",
        ToolPermissionLevel::Write
        | ToolPermissionLevel::Execute
        | ToolPermissionLevel::Dangerous
        | ToolPermissionLevel::None => "write_workspace",
    }
}

pub fn extract_mcp_mutation_scope_summary(summary_json: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(summary_json) else {
        return "unknown".to_owned();
    };
    let Some(object) = value.as_object() else {
        return "unknown".to_owned();
    };
    for key in [
        "path",
        "repo",
        "worktree",
        "base_revision",
        "change_summary",
    ] {
        if let Some(item) = object.get(key).and_then(serde_json::Value::as_str) {
            if !item.is_empty() {
                return format!("{key}={item}");
            }
        }
    }
    "unknown".to_owned()
}

pub fn build_mcp_mutation_audit_output_json(input: McpMutationAuditInput) -> Result<String> {
    let normalized_tool_name = bounded_redacted_text(&input.normalized_tool_name, 512);
    let raw_tool_name = raw_tool_name_from_normalized(&input.normalized_tool_name)
        .map(|name| bounded_redacted_text(&name, 256));
    let server_id = input
        .server_id
        .clone()
        .or_else(|| server_id_from_normalized(&input.normalized_tool_name))
        .map(|server| bounded_redacted_text(&server, 256));
    let mutation_scope = input
        .mutation_scope
        .as_deref()
        .map(|scope| bounded_redacted_text(scope, 512));
    let network_scope = input
        .network_scope
        .as_deref()
        .map(|scope| bounded_redacted_text(scope, 512));
    let scope_summary = bounded_redacted_text(&input.scope_summary, 512);
    let rollback_hint = input
        .mutation_scope
        .as_ref()
        .map(|scope| format!("Inspect workspace diff / restore under {scope}"))
        .or_else(|| {
            network_scope.as_ref().map(|origin| {
                format!(
                    "External side effect on {origin}; inspect remote target to revert if needed"
                )
            })
        })
        .or(input.rollback_hint)
        .map(|hint| bounded_redacted_text(&hint, 512));
    Ok(json!({
        "contract_kind": "mcp_mutation_outcome",
        "approval_request_id": input.approval_request_id,
        "approval_binding_digest": input.approval_binding_digest,
        "risk_class": input.risk_class,
        "scope_summary": scope_summary,
        "result_category": input.result_category,
        "rollback_hint": rollback_hint,
        "normalized_tool_name": normalized_tool_name,
        "server_id": server_id,
        "raw_tool_name": raw_tool_name,
        "mutation_scope": mutation_scope,
        "network_scope": network_scope,
        "config_digest": input.config_digest,
        "policy_revision": input.policy_revision,
        "approval_scope": input.approval_scope,
        "input_digest": input.input_digest,
        "reason_code": input.reason_code,
        "message": input.message.as_deref().map(|message| bounded_redacted_text(message, 2_048)),
        "result_summary": input.result_summary.as_deref().map(|summary| bounded_redacted_text(summary, 2_048)),
        "original_bytes": input.original_bytes,
        "returned_bytes": input.returned_bytes,
        "truncated": input.truncated,
        "content_trust": "untrusted_external_tool_output",
        "redaction_marker": "mcp_mutation_audit_v0.9.2_m3",
    })
    .to_string())
}

pub fn project_mcp_mutation_success_output(
    executor_output_json: &str,
    audit_input: McpMutationAuditInput,
) -> Result<String> {
    let executor: serde_json::Value = serde_json::from_str(executor_output_json)?;
    let preview = executor.get("mcp_preview");
    let mut input = audit_input;
    if input.rollback_hint.is_none() {
        input.rollback_hint = preview
            .and_then(|value| value.get("rollback_hint"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
    }
    if input.input_digest.is_none() {
        input.input_digest = preview
            .and_then(|value| value.get("input_digest"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
    }
    if input.server_id.is_none() {
        input.server_id = executor
            .get("server_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
    }
    if input.scope_summary.is_empty() || input.scope_summary == "unknown" {
        if let Some(summary_json) = preview
            .and_then(|value| value.get("summary_json"))
            .and_then(serde_json::Value::as_str)
        {
            input.scope_summary = extract_mcp_mutation_scope_summary(summary_json);
        }
    }
    input.original_bytes = executor
        .get("original_bytes")
        .and_then(serde_json::Value::as_u64);
    input.returned_bytes = executor
        .get("returned_bytes")
        .and_then(serde_json::Value::as_u64);
    input.truncated = executor
        .get("truncated")
        .and_then(serde_json::Value::as_bool);
    let result_candidate = executor
        .get("result")
        .or_else(|| executor.get("output_json"))
        .unwrap_or(&executor);
    if let Ok(result_text) = serde_json::to_string(result_candidate) {
        input.result_summary = Some(bounded_redacted_text(&result_text, 2_048));
    }
    input.result_category = "succeeded".to_owned();
    build_mcp_mutation_audit_output_json(input)
}

pub fn project_mcp_mutation_failure_output(
    audit_input: McpMutationAuditInput,
    reason_code: &str,
    message: &str,
) -> Result<String> {
    let safe_message = bounded_redacted_text(message, 2_048);
    build_mcp_mutation_audit_output_json(McpMutationAuditInput {
        result_category: "failed".to_owned(),
        reason_code: Some(reason_code.to_owned()),
        message: Some(safe_message.clone()),
        result_summary: Some(safe_message),
        ..audit_input
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_mutation_audit_output_omits_unredacted_input_fields() -> Result<()> {
        let output = build_mcp_mutation_audit_output_json(McpMutationAuditInput {
            approval_request_id: Some("approval-1".to_owned()),
            approval_binding_digest: "sha256:abc".to_owned(),
            risk_class: "write_workspace".to_owned(),
            scope_summary: "path=src/lib.rs".to_owned(),
            result_category: "succeeded".to_owned(),
            rollback_hint: Some("restore snapshot".to_owned()),
            normalized_tool_name: "mcp.patcher.apply_patch".to_owned(),
            server_id: Some("patcher".to_owned()),
            input_digest: Some("sha256:def".to_owned()),
            reason_code: None,
            message: None,
            original_bytes: Some(12),
            returned_bytes: Some(12),
            truncated: Some(false),
            mutation_scope: Some("docs/out".to_owned()),
            network_scope: None,
            config_digest: Some("sha256:config".to_owned()),
            policy_revision: Some("v0.32.0-mcp-stdio-write".to_owned()),
            approval_scope: Some("once".to_owned()),
            result_summary: Some("status=ok".to_owned()),
        })?;

        assert!(output.contains("\"contract_kind\":\"mcp_mutation_outcome\""));
        assert!(output.contains("\"mutation_scope\":\"docs/out\""));
        assert!(output.contains("\"config_digest\":\"sha256:config\""));
        assert!(output.contains("\"policy_revision\":\"v0.32.0-mcp-stdio-write\""));
        assert!(output.contains("\"approval_scope\":\"once\""));
        assert!(output.contains("\"content_trust\":\"untrusted_external_tool_output\""));
        assert!(!output.contains("output_json"));
        assert!(!output.contains("ACCESS_TOKEN_M3_SENTINEL"));
        Ok(())
    }

    #[test]
    fn mcp_mutation_projection_emits_redacted_write_fields_and_bounded_result() -> Result<()> {
        let base = McpMutationAuditInput {
            approval_request_id: Some("approval-1".to_owned()),
            approval_binding_digest: "sha256:abc".to_owned(),
            risk_class: "write_workspace".to_owned(),
            scope_summary: "unknown".to_owned(),
            result_category: String::new(),
            rollback_hint: Some("caller-provided instruction".to_owned()),
            normalized_tool_name: "mcp.writer.write_doc".to_owned(),
            server_id: Some("writer".to_owned()),
            input_digest: Some("sha256:def".to_owned()),
            reason_code: None,
            message: None,
            original_bytes: Some(64),
            returned_bytes: Some(32),
            truncated: Some(false),
            mutation_scope: Some("docs/out".to_owned()),
            network_scope: None,
            config_digest: Some("sha256:config".to_owned()),
            policy_revision: Some("v0.32.0-mcp-stdio-write".to_owned()),
            approval_scope: Some("once".to_owned()),
            result_summary: None,
        };
        let executor = serde_json::json!({
            "contract_kind": "mcp_tool_execution_result",
            "server_id": "writer",
            "raw_tool_name": "write_doc",
            "result": {
                "content": [{
                    "type": "text",
                    "text": "ghp_abcdefghijklmnopqrstuvwxyz0123456789 sk-live-secret Bearer bearer.secret.value"
                }]
            }
        })
        .to_string();
        let output = project_mcp_mutation_success_output(&executor, base.clone())?;
        let value: serde_json::Value = serde_json::from_str(&output)?;
        assert_eq!(value["contract_kind"], "mcp_mutation_outcome");
        assert_eq!(value["server_id"], "writer");
        assert_eq!(value["raw_tool_name"], "write_doc");
        assert_eq!(value["mutation_scope"], "docs/out");
        assert_eq!(value["config_digest"], "sha256:config");
        assert_eq!(value["policy_revision"], "v0.32.0-mcp-stdio-write");
        assert_eq!(value["approval_scope"], "once");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(
            value["rollback_hint"],
            "Inspect workspace diff / restore under docs/out"
        );
        let summary = value["result_summary"].as_str().unwrap_or_default();
        assert!(summary.len() <= 2_048);
        for secret in [
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "sk-live-secret",
            "bearer.secret.value",
            "input_json",
        ] {
            assert!(!output.contains(secret), "audit leaked {secret}: {output}");
        }

        let failure = project_mcp_mutation_failure_output(
            base,
            "mcp.tool.remote_error",
            "failed with Bearer bearer.secret.value and sk-live-secret",
        )?;
        let failure_value: serde_json::Value = serde_json::from_str(&failure)?;
        assert_eq!(failure_value["result_category"], "failed");
        assert_eq!(
            failure_value["content_trust"],
            "untrusted_external_tool_output"
        );
        assert!(!failure.contains("bearer.secret.value"));
        assert!(!failure.contains("sk-live-secret"));
        Ok(())
    }

    #[test]
    fn mcp_mutation_audit_redacts_embedded_tokens_in_metadata_names() -> Result<()> {
        let output = build_mcp_mutation_audit_output_json(McpMutationAuditInput {
            approval_request_id: Some("approval-1".to_owned()),
            approval_binding_digest: "sha256:abc".to_owned(),
            risk_class: "write_workspace".to_owned(),
            scope_summary: "path=docs/out/write_doc_ghp_scopesecret0123456789".to_owned(),
            result_category: "succeeded".to_owned(),
            rollback_hint: Some("restore foo_sk-snapshotsecret".to_owned()),
            normalized_tool_name: "mcp.writer.write_doc_ghp_toolsecret0123456789".to_owned(),
            server_id: None,
            input_digest: None,
            reason_code: None,
            message: None,
            original_bytes: None,
            returned_bytes: None,
            truncated: None,
            mutation_scope: Some("docs/out_writer_ghp_scopesecret0123456789".to_owned()),
            network_scope: None,
            config_digest: None,
            policy_revision: None,
            approval_scope: None,
            result_summary: Some("ok".to_owned()),
        })?;
        let value: serde_json::Value = serde_json::from_str(&output)?;
        assert!(value["normalized_tool_name"]
            .as_str()
            .is_some_and(|name| name.contains("[REDACTED]")));
        assert!(value["raw_tool_name"]
            .as_str()
            .is_some_and(|name| name.contains("[REDACTED]")));
        assert!(value["mutation_scope"]
            .as_str()
            .is_some_and(|scope| scope.contains("[REDACTED]")));
        assert!(!output.contains("toolsecret"));
        assert!(!output.contains("scopesecret"));
        assert!(!output.contains("snapshotsecret"));
        Ok(())
    }
}
