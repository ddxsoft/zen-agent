//! Thin TUI adapters for shared presentation blocks.

use zen_agent_presentation::{PresentationBlock, PresentationDocument, StatusBlock};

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
