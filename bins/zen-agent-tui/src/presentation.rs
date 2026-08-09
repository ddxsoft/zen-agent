//! Thin TUI adapters for shared presentation blocks.

use zen_agent_presentation::{
    ApprovalBlock, DiagnosticsBlock, PresentationBlock, PresentationDocument, StatusBlock,
    TaskStatusBlock, ToolCallBlock,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusDashboardSections {
    pub connection: String,
    pub version: String,
    pub registry: String,
    pub session_shell: String,
}

pub fn status_tab_lines(document: &PresentationDocument) -> Result<Vec<String>, &'static str> {
    let block = status_block(document)?;
    Ok(vec![
        format!(
            "service: {}",
            value(block, "service_name").unwrap_or_default()
        ),
        format!("status: {}", block.state),
        format!(
            "phase: {} | protocol: {} | crate: {}",
            value(block, "phase").unwrap_or_default(),
            value(block, "protocol_version").unwrap_or_default(),
            value(block, "crate_version").unwrap_or_default()
        ),
        format!(
            "session_store_ready: {}",
            value(block, "session_store_ready").unwrap_or_default()
        ),
        format!(
            "supported_rpcs: {}",
            values(block, "supported_rpc").join(" | ")
        ),
    ])
}

pub fn status_blocks_lines(document: &PresentationDocument) -> Vec<String> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            PresentationBlock::Status(status) => Some(status),
            _ => None,
        })
        .flat_map(|status| {
            let mut lines = if status.category == "skill_catalog_summary" {
                vec![status.summary.clone()]
            } else {
                vec![format!("{} availability={}", status.summary, status.state)]
            };
            lines.extend(
                status
                    .fields
                    .iter()
                    .map(|field| format!("{}: {}", field.key, field.value)),
            );
            lines
        })
        .collect()
}

pub fn status_dashboard_sections(
    document: &PresentationDocument,
) -> Result<StatusDashboardSections, &'static str> {
    let block = status_block(document)?;
    let registry_lines = values(block, "remote_registry");
    let proposal_lines = values(block, "remote_staged_proposal");
    let mut registry = if registry_lines.is_empty() {
        vec!["no remote registries reported by service".to_owned()]
    } else {
        registry_lines.into_iter().map(str::to_owned).collect()
    };
    registry.extend(proposal_lines.into_iter().map(str::to_owned));
    let rpc_lines = values(block, "supported_rpc")
        .chunks(5)
        .map(|chunk| chunk.join(" | "))
        .collect::<Vec<_>>()
        .join("\n");

    Ok(StatusDashboardSections {
        connection: format!(
            "service: {}\nstatus: {}",
            value(block, "service_name").unwrap_or_default(),
            block.state
        ),
        version: format!(
            "phase: {} | protocol: {} | crate: {}",
            value(block, "phase").unwrap_or_default(),
            value(block, "protocol_version").unwrap_or_default(),
            value(block, "crate_version").unwrap_or_default()
        ),
        registry: registry.join("\n"),
        session_shell: format!(
            "session_store_ready: {}\nsupported_rpcs:\n{}",
            value(block, "session_store_ready").unwrap_or_default(),
            rpc_lines
        ),
    })
}

pub fn task_board_body(document: &PresentationDocument) -> Result<String, &'static str> {
    Ok(task_blocks(document)
        .into_iter()
        .map(task_summary_line)
        .collect::<Vec<_>>()
        .join("\n"))
}

pub fn task_tab_lines(
    document: &PresentationDocument,
    selected_index: usize,
    detail_open: bool,
) -> Result<Vec<String>, &'static str> {
    let tasks = task_blocks(document);
    let mut lines = vec![
        "Active: Tasks".to_owned(),
        "keys: Up/Down select | Enter: detail | Esc: close detail | r: refresh".to_owned(),
    ];
    if tasks.is_empty() {
        lines.push("no tasks reported by service".to_owned());
        return Ok(lines);
    }
    for (index, task) in tasks.iter().enumerate() {
        let marker = if index == selected_index { ">" } else { " " };
        lines.push(format!("{marker} {}", task_summary_line(task)));
    }
    if detail_open {
        if let Some(task) = tasks.get(selected_index) {
            lines.extend([
                "Task Detail".to_owned(),
                format!("task_id: {}", task.task_id),
                format!(
                    "session_id: {}",
                    task_value(task, "session_id").unwrap_or_default()
                ),
                format!(
                    "workspace_id: {}",
                    task_value(task, "workspace_id").unwrap_or_default()
                ),
                format!("state: {}", task.state),
                format!(
                    "events: {}",
                    task_value(task, "task_event_count").unwrap_or_default()
                ),
                format!(
                    "last_event_type: {}",
                    task_value(task, "last_event_type").unwrap_or_default()
                ),
                format!(
                    "input: {}",
                    truncate_dashboard_value(task_value(task, "input_text").unwrap_or_default())
                ),
            ]);
        }
    }
    Ok(lines)
}

pub fn diagnostics_shadow_lines(
    document: &PresentationDocument,
) -> Result<Vec<String>, &'static str> {
    let block = diagnostics_block(document)?;
    let mut lines = block
        .codes
        .iter()
        .map(|code| format!("code: {code}"))
        .collect::<Vec<_>>();
    lines.extend(
        block
            .fields
            .iter()
            .map(|field| format!("{}: {}", field.key, field.value)),
    );
    Ok(lines)
}

pub fn pending_approval_description(
    document: &PresentationDocument,
) -> Result<String, &'static str> {
    let block = approval_block(document)?;
    let target = approval_value(block, "target").unwrap_or("approval required");
    Ok(match approval_value(block, "target_kind") {
        Some("path") => format!("waiting for approval to write {target}"),
        Some("command") => format!("waiting for approval to run `{target}`"),
        _ => format!("waiting for approval to proceed with {target}"),
    })
}

pub fn tool_call_activity(document: &PresentationDocument) -> Result<String, &'static str> {
    let block = tool_call_block(document)?;
    Ok(format!("{} {}", block.state, block.tool_name))
}

pub fn tool_diagnostics_item(document: &PresentationDocument) -> Result<String, &'static str> {
    let block = tool_call_block(document)?;
    Ok(format!("{} {}", block.tool_name, block.state))
}

pub fn tool_call_name(document: &PresentationDocument) -> Result<&str, &'static str> {
    Ok(tool_call_block(document)?.tool_name.as_str())
}

pub fn tool_event_activity(
    event_type: &str,
    document: &PresentationDocument,
    legacy_contract: &str,
) -> Result<String, &'static str> {
    let block = tool_call_block(document)?;
    if legacy_contract.is_empty() {
        Ok(format!("{event_type} {}", block.summary))
    } else {
        Ok(format!("{event_type} {} {legacy_contract}", block.summary))
    }
}

pub fn chat_event_activity(document: &PresentationDocument) -> Result<String, &'static str> {
    document
        .blocks
        .first()
        .map(|block| match block {
            PresentationBlock::UserMessage(message)
            | PresentationBlock::AssistantMessage(message) => message.text.clone(),
            PresentationBlock::Notice(notice) => notice.code.clone(),
            PresentationBlock::Error(error) => error.code.clone(),
            PresentationBlock::Approval(approval) => approval.summary.clone(),
            PresentationBlock::ToolCall(tool) => tool.summary.clone(),
            PresentationBlock::TaskStatus(task) => task.state.clone(),
            PresentationBlock::Unknown(unknown) => {
                format!("{} {}", unknown.event_type, unknown.omission_marker)
            }
            _ => String::new(),
        })
        .ok_or("missing chat block")
}

fn status_block(document: &PresentationDocument) -> Result<&StatusBlock, &'static str> {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::Status(status) if status.category == "status" => Some(status),
            _ => None,
        })
        .ok_or("missing status block")
}

fn value<'a>(block: &'a StatusBlock, key: &str) -> Option<&'a str> {
    block
        .fields
        .iter()
        .find(|field| field.key == key)
        .map(|field| field.value.as_str())
}

fn values<'a>(block: &'a StatusBlock, key: &str) -> Vec<&'a str> {
    block
        .fields
        .iter()
        .filter(|field| field.key == key)
        .map(|field| field.value.as_str())
        .collect()
}

fn task_blocks(document: &PresentationDocument) -> Vec<&TaskStatusBlock> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            PresentationBlock::TaskStatus(task) => Some(task),
            _ => None,
        })
        .collect()
}

fn task_value<'a>(block: &'a TaskStatusBlock, key: &str) -> Option<&'a str> {
    block
        .fields
        .iter()
        .find(|field| field.key == key)
        .map(|field| field.value.as_str())
}

fn task_summary_line(task: &TaskStatusBlock) -> String {
    format!(
        "{} | approval={} | background={} | {} | {} | {}",
        task.state,
        task_value(task, "latest_approval_request_state").unwrap_or_default(),
        task_value(task, "latest_background_job_state").unwrap_or_default(),
        task.task_id,
        task_value(task, "session_id").unwrap_or_default(),
        task_value(task, "last_event_type").unwrap_or_default(),
    )
}

fn truncate_dashboard_value(value: &str) -> String {
    const MAX_LEN: usize = 120;
    if value.chars().count() <= MAX_LEN {
        return value.to_owned();
    }
    let mut truncated = value.chars().take(MAX_LEN).collect::<String>();
    truncated.push_str("...");
    truncated
}

fn diagnostics_block(document: &PresentationDocument) -> Result<&DiagnosticsBlock, &'static str> {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::Diagnostics(diagnostics) => Some(diagnostics),
            _ => None,
        })
        .ok_or("missing diagnostics block")
}

fn approval_block(document: &PresentationDocument) -> Result<&ApprovalBlock, &'static str> {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::Approval(approval) => Some(approval),
            _ => None,
        })
        .ok_or("missing approval block")
}

fn approval_value<'a>(block: &'a ApprovalBlock, key: &str) -> Option<&'a str> {
    block
        .fields
        .iter()
        .find(|field| field.key == key)
        .map(|field| field.value.as_str())
}

fn tool_call_block(document: &PresentationDocument) -> Result<&ToolCallBlock, &'static str> {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::ToolCall(tool) => Some(tool),
            _ => None,
        })
        .ok_or("missing tool call block")
}
