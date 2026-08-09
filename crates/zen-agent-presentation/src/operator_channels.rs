use zen_agent_client::snapshots::{
    ChannelBindingDecisionSnapshot, ChannelBindingsSnapshot, ChannelIngressDiagnosticSnapshot,
};

use crate::{
    block_id_from_parts, redact_operator_text, semantic_digest_of_redacted_fields, BlockMeta,
    CollapsePosture, PresentationField, ProjectionSession, Sensitivity, StatusBlock,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorChannelRow {
    pub block: StatusBlock,
    pub adapter_id: Option<String>,
    pub external_user_id: Option<String>,
    pub external_thread_id: Option<String>,
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub identity_binding_id: Option<String>,
    pub thread_binding_id: Option<String>,
}

pub fn project_operator_channels(
    bindings: &ChannelBindingsSnapshot,
    decisions: &[ChannelBindingDecisionSnapshot],
    diagnostics: &[ChannelIngressDiagnosticSnapshot],
    session: &mut ProjectionSession,
) -> Vec<OperatorChannelRow> {
    let mut rows = Vec::new();
    for identity in &bindings.identity_bindings {
        let diagnostic = diagnostics.iter().rev().find(|diagnostic| {
            diagnostic.adapter_id == identity.adapter_id
                && diagnostic.external_user_id == identity.external_user_id
                && !diagnostic.external_thread_id.is_empty()
        });
        let thread = diagnostic.and_then(|diagnostic| {
            bindings.thread_bindings.iter().find(|thread| {
                thread.adapter_id == identity.adapter_id
                    && thread.external_thread_id == diagnostic.external_thread_id
            })
        });
        let latest_decision = diagnostic.and_then(|diagnostic| {
            decisions.iter().rev().find(|decision| {
                decision.adapter_id == identity.adapter_id
                    && decision.external_user_id == identity.external_user_id
                    && decision.external_thread_id == diagnostic.external_thread_id
            })
        });
        rows.push(project_row(
            &identity.adapter_id,
            Some(identity.external_user_id.as_str()),
            diagnostic.map(|value| value.external_thread_id.as_str()),
            Some(identity.workspace_id.as_str()),
            thread.map(|value| value.session_id.as_str()),
            &identity.state,
            Some(identity.identity_binding_id.as_str()),
            thread.map(|value| value.thread_binding_id.as_str()),
            latest_decision.map(|value| value.decision_kind.as_str()),
            session,
        ));
    }
    for thread in &bindings.thread_bindings {
        if rows.iter().any(|row| {
            row.adapter_id.as_deref() == Some(thread.adapter_id.as_str())
                && row.external_thread_id.as_deref() == Some(thread.external_thread_id.as_str())
        }) {
            continue;
        }
        rows.push(project_row(
            &thread.adapter_id,
            None,
            Some(thread.external_thread_id.as_str()),
            None,
            Some(thread.session_id.as_str()),
            &thread.state,
            None,
            Some(thread.thread_binding_id.as_str()),
            None,
            session,
        ));
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn project_row(
    adapter_id: &str,
    external_user_id: Option<&str>,
    external_thread_id: Option<&str>,
    workspace_id: Option<&str>,
    session_id: Option<&str>,
    state: &str,
    identity_binding_id: Option<&str>,
    thread_binding_id: Option<&str>,
    latest_decision_kind: Option<&str>,
    session: &mut ProjectionSession,
) -> OperatorChannelRow {
    let adapter = safe_identifier(adapter_id);
    let user = external_user_id.and_then(safe_identifier);
    let thread = external_thread_id.and_then(safe_identifier);
    let workspace = workspace_id.and_then(safe_identifier);
    let typed_session_id = session_id.and_then(safe_identifier);
    let identity_binding_id = identity_binding_id.and_then(safe_identifier);
    let thread_binding_id = thread_binding_id.and_then(safe_identifier);
    let display_adapter = safe_display(adapter_id);
    let display_user = external_user_id.map(safe_display);
    let display_thread = external_thread_id.map(safe_display);
    let display_workspace = workspace_id.map(safe_display);
    let display_session = session_id.map(safe_display);
    let safe_state = safe_display(state);
    let decision = latest_decision_kind.map(safe_display);
    let fields = vec![
        field("adapter_id", &display_adapter),
        field(
            "external_user_id",
            display_user.as_deref().unwrap_or("none"),
        ),
        field(
            "external_thread_id",
            display_thread.as_deref().unwrap_or("none"),
        ),
        field(
            "workspace_id",
            display_workspace.as_deref().unwrap_or("none"),
        ),
        field("session_id", display_session.as_deref().unwrap_or("none")),
        field("latest_decision", decision.as_deref().unwrap_or("none")),
    ];
    let summary = format!(
        "{} {} {}",
        display_adapter,
        display_user.as_deref().unwrap_or("none"),
        display_thread.as_deref().unwrap_or("none")
    );
    let id = block_id_from_parts(&[
        "operator",
        "channel",
        adapter.as_deref().unwrap_or("restricted"),
        user.as_deref().or(thread.as_deref()).unwrap_or("unbound"),
    ]);
    let mut digest = vec![safe_state.as_str(), summary.as_str()];
    for value in &fields {
        digest.extend([value.key, value.value.as_str()]);
    }
    let update = session.observe_snapshot_block(&id, &semantic_digest_of_redacted_fields(&digest));
    OperatorChannelRow {
        block: StatusBlock {
            meta: BlockMeta {
                id: update.block_id,
                revision: update.revision,
                stream_key: None,
                sequence_no: None,
                occurred_at: None,
                sensitivity: Sensitivity::OperatorSafe,
                collapse: CollapsePosture::Expanded,
            },
            category: "channel_binding",
            state: safe_state,
            summary,
            fields,
            reason_codes: Vec::new(),
        },
        adapter_id: adapter,
        external_user_id: user,
        external_thread_id: thread,
        workspace_id: workspace,
        session_id: typed_session_id,
        identity_binding_id,
        thread_binding_id,
    }
}

fn safe_identifier(value: &str) -> Option<String> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    let (safe, redacted) = redact_operator_text(value);
    (!redacted).then_some(safe)
}

fn safe_display(value: &str) -> String {
    if value.chars().any(char::is_control) {
        return "REDACTED".to_owned();
    }
    redact_operator_text(value).0
}

fn field(key: &'static str, value: impl Into<String>) -> PresentationField {
    PresentationField {
        key,
        value: value.into(),
    }
}
