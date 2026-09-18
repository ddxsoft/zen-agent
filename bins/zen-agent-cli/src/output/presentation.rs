//! Thin CLI adapters for shared presentation blocks.

use zen_agent_presentation::{
    ApprovalBlock, DiagnosticsBlock, PresentationBlock, PresentationDocument, StatusBlock,
    TaskStatusBlock, ToolCallBlock, ToolResultBlock,
};

pub fn format_control_plane_status(
    document: &PresentationDocument,
) -> Result<String, &'static str> {
    let block = status_block(document, "status")?;
    Ok(format!(
        concat!(
            "service: {service}\n",
            "status: {status}\n",
            "phase: {phase}\n",
            "protocol: {protocol}\n",
            "crate_version: {crate_version}\n",
            "session_store_ready: {session_store_ready}\n",
            "supported_rpcs: {supported_rpcs}\n"
        ),
        service = value(block, "service_name").unwrap_or_default(),
        status = block.state,
        phase = value(block, "phase").unwrap_or_default(),
        protocol = value(block, "protocol_version").unwrap_or_default(),
        crate_version = value(block, "crate_version").unwrap_or_default(),
        session_store_ready = value(block, "session_store_ready").unwrap_or_default(),
        supported_rpcs = values(block, "supported_rpc").join(","),
    ))
}

pub fn format_readiness(document: &PresentationDocument) -> Result<String, &'static str> {
    let block = status_block(document, "readiness")?;
    let mut lines = vec![
        format!("readiness: {}", block.state),
        format!("summary: {}", block.summary),
        format!(
            "side_effects: {}",
            value(block, "side_effects").unwrap_or_default()
        ),
    ];
    lines.extend(values(block, "check").into_iter().map(str::to_owned));
    lines.extend(
        values(block, "sandbox")
            .into_iter()
            .map(|value| format!("sandbox: {value}")),
    );
    let next_actions = values(block, "next_action");
    if !next_actions.is_empty() {
        lines.push("next_actions:".to_owned());
        lines.extend(next_actions.into_iter().map(|action| format!("- {action}")));
    }
    Ok(lines.join("\n") + "\n")
}

pub fn format_tasks(document: &PresentationDocument) -> Result<String, &'static str> {
    task_blocks(document)
        .into_iter()
        .map(|task| {
            Ok(format!(
                "task_id: {}\nsession_id: {}\nstate: {}\ninput: {}\nlatest_approval_request_state: {}\nlatest_background_job_state: {}",
                task.task_id,
                task_value(task, "session_id").unwrap_or_default(),
                task.state,
                task_value(task, "input_text").unwrap_or_default(),
                task_value(task, "latest_approval_request_state").unwrap_or_default(),
                task_value(task, "latest_background_job_state").unwrap_or_default(),
            ))
        })
        .collect::<Result<Vec<_>, &'static str>>()
        .map(|items| items.join("\n\n"))
}

pub fn format_diagnostics_shadow(document: &PresentationDocument) -> Result<String, &'static str> {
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
    Ok(lines.join("\n"))
}

pub fn format_approval(document: &PresentationDocument) -> Result<String, &'static str> {
    let block = approval_block(document)?;
    Ok(format!(
        "approval_digest: {}\nstate: {}\nsummary: {}",
        block.request_digest, block.state, block.summary
    ))
}

pub fn format_tool_call(document: &PresentationDocument) -> Result<String, &'static str> {
    let block = tool_call_block(document)?;
    Ok(format!(
        "tool: {}\nstate: {}\nsummary: {}",
        block.tool_name, block.state, block.summary
    ))
}

pub fn format_tool_call_list_item(document: &PresentationDocument) -> Result<String, &'static str> {
    let block = tool_call_block(document)?;
    Ok(format!("- {} {}", block.tool_name, block.state))
}

pub fn format_tool_result(document: &PresentationDocument) -> Result<String, &'static str> {
    Ok(tool_result_block(document)?.text.clone())
}

pub fn format_runtime_tool_completion_line(
    event: &zen_agent_client::snapshots::RuntimeEventSnapshot,
    document: &PresentationDocument,
) -> Result<String, &'static str> {
    let summary = format_tool_result(document)?;
    let replay = if event.replay_kind.is_empty() {
        "SNAPSHOT"
    } else {
        event.replay_kind.as_str()
    };
    let terminal = if event.stream_terminal {
        " terminal"
    } else {
        ""
    };
    Ok(format!(
        "{}/{} {}{} {} {}",
        event.sequence_no, event.latest_sequence_no, replay, terminal, event.event_type, summary
    ))
}

pub fn format_chat_runtime_event_line(
    event: &zen_agent_client::snapshots::RuntimeEventSnapshot,
    document: &PresentationDocument,
) -> Result<String, &'static str> {
    let summary = chat_summary(document)?;
    let replay = if event.replay_kind.is_empty() {
        "SNAPSHOT"
    } else {
        event.replay_kind.as_str()
    };
    let terminal = if event.stream_terminal {
        " terminal"
    } else {
        ""
    };
    Ok(format!(
        "{}/{} {}{} {} {}",
        event.sequence_no, event.latest_sequence_no, replay, terminal, event.event_type, summary
    ))
}

fn chat_summary(document: &PresentationDocument) -> Result<&str, &'static str> {
    document
        .blocks
        .first()
        .map(|block| match block {
            PresentationBlock::UserMessage(message)
            | PresentationBlock::AssistantMessage(message) => message.text.as_str(),
            PresentationBlock::Notice(notice) => notice.code.as_str(),
            PresentationBlock::Error(error) => error.code.as_str(),
            PresentationBlock::Approval(approval) => approval.summary.as_str(),
            PresentationBlock::ToolCall(tool) => tool.summary.as_str(),
            PresentationBlock::TaskStatus(task) => task.state.as_str(),
            PresentationBlock::Unknown(unknown) => unknown.omission_marker.as_str(),
            _ => "",
        })
        .ok_or("missing chat block")
}

fn status_block<'a>(
    document: &'a PresentationDocument,
    category: &str,
) -> Result<&'a StatusBlock, &'static str> {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::Status(status) if status.category == category => Some(status),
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

fn tool_result_block(document: &PresentationDocument) -> Result<&ToolResultBlock, &'static str> {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::ToolResult(tool) => Some(tool),
            _ => None,
        })
        .ok_or("missing tool result block")
}
