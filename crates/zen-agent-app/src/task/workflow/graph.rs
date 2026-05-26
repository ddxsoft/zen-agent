use anyhow::Result;
use std::collections::BTreeSet;
use time::OffsetDateTime;
use zen_agent_domain::{
    DelegatedTaskScope, TaskGraphEdge, TaskGraphEdgeId, TaskGraphPropagationPolicy, TaskId,
    TaskRecord, TaskRelationshipKind,
};

use crate::task::snapshot::{StaticTaskGraphChildSnapshot, StaticTaskGraphSnapshot};

pub(crate) fn build_static_task_graph_snapshot(
    inspected: &TaskRecord,
    incoming_edge: Option<&TaskGraphEdge>,
    child_edges: Vec<(TaskGraphEdge, TaskRecord)>,
) -> Result<StaticTaskGraphSnapshot> {
    let mut seen_children = BTreeSet::new();
    let mut children = Vec::new();
    for (edge, child) in child_edges {
        if !seen_children.insert(child.task_id.0) {
            continue;
        }
        children.push(StaticTaskGraphChildSnapshot {
            task_id: child.task_id.0.to_string(),
            lifecycle_state: child.lifecycle_state.as_str().to_owned(),
            relationship_kind: edge.relationship_kind.as_str().to_owned(),
            propagation_policy: edge.propagation_policy.as_str().to_owned(),
            operator_reason: edge.scope.operator_reason.clone(),
        });
    }

    let parent_task_id = incoming_edge.map(|edge| edge.parent_task_id.0.to_string());
    let relationship_kind = incoming_edge
        .map(|edge| edge.relationship_kind.as_str())
        .unwrap_or("root")
        .to_owned();
    let propagation_policy = incoming_edge.map(|edge| edge.propagation_policy.as_str().to_owned());
    let graph_depth = if incoming_edge.is_some() { 1 } else { 0 };

    Ok(StaticTaskGraphSnapshot {
        root_task_id: incoming_edge
            .map(|edge| edge.parent_task_id.0.to_string())
            .unwrap_or_else(|| inspected.task_id.0.to_string()),
        inspected_task_id: inspected.task_id.0.to_string(),
        parent_task_id,
        relationship_kind,
        propagation_policy,
        graph_depth,
        child_count: children.len(),
        children,
        redaction_marker: "names_only".to_owned(),
    })
}

pub(crate) fn require_distinct_parent_child(
    parent_task_id: &TaskId,
    child_task_id: &TaskId,
) -> Result<()> {
    if parent_task_id == child_task_id {
        return Err(anyhow::anyhow!("child task must differ from parent task"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct DelegatedTaskPlanInput {
    pub goal: String,
    pub requested_toolsets: Vec<String>,
    pub requested_sandbox_capabilities: Vec<String>,
    pub requested_budget_cap_units: u32,
    pub requested_approval_posture: String,
    pub operator_reason: String,
}

pub(crate) fn build_delegated_scope_from_parent(
    parent: &TaskRecord,
    input: DelegatedTaskPlanInput,
    parent_allowed_toolsets: &[String],
    parent_sandbox_capabilities: &[String],
    parent_remaining_budget_units: u32,
    parent_approval_posture: &str,
) -> Result<DelegatedTaskScope> {
    let requested_toolsets = normalize_set(input.requested_toolsets);
    let parent_toolsets = normalize_set(parent_allowed_toolsets.to_vec());
    let requested_sandbox = normalize_set(input.requested_sandbox_capabilities);
    let parent_sandbox = normalize_set(parent_sandbox_capabilities.to_vec());

    if requested_toolsets
        .iter()
        .any(|toolset| !parent_toolsets.contains(toolset))
    {
        return Err(anyhow::anyhow!(
            "delegated task scope cannot widen parent toolsets"
        ));
    }
    if requested_sandbox
        .iter()
        .any(|capability| !parent_sandbox.contains(capability))
    {
        return Err(anyhow::anyhow!(
            "delegated task scope cannot widen parent sandbox"
        ));
    }
    if input.requested_budget_cap_units == 0
        || input.requested_budget_cap_units > parent_remaining_budget_units
    {
        return Err(anyhow::anyhow!(
            "delegated task scope cannot widen parent budget"
        ));
    }
    if !approval_posture_is_not_weaker(
        parent_approval_posture,
        &input.requested_approval_posture,
    ) {
        return Err(anyhow::anyhow!(
            "delegated task scope cannot weaken parent approval"
        ));
    }

    let scope = DelegatedTaskScope {
        workspace_id: parent.workspace_id.clone(),
        session_id: parent.session_id.clone(),
        goal: input.goal,
        input_summary: "service-owned bounded parent task projection".to_owned(),
        allowed_toolsets: requested_toolsets,
        denied_toolsets: Vec::new(),
        allowed_tools: vec!["native.echo".to_owned()],
        sandbox_capabilities: requested_sandbox,
        budget_cap_units: input.requested_budget_cap_units,
        approval_posture: input.requested_approval_posture,
        skill_attachment_policy: "inherit_bounded".to_owned(),
        memory_context_policy: "projected_only".to_owned(),
        operator_reason: input.operator_reason,
        redaction_marker: "names_only".to_owned(),
    };
    scope.validate()?;
    Ok(scope)
}

pub(crate) fn build_static_task_graph_edge_for_test(
    edge_id: TaskGraphEdgeId,
    parent: &TaskRecord,
    child: &TaskRecord,
    operator_reason: String,
    created_at: OffsetDateTime,
) -> Result<TaskGraphEdge> {
    require_distinct_parent_child(&parent.task_id, &child.task_id)?;
    if parent.workspace_id != child.workspace_id {
        return Err(anyhow::anyhow!(
            "task graph edge must stay within one workspace"
        ));
    }
    TaskGraphEdge::new(
        edge_id,
        parent.task_id.clone(),
        child.task_id.clone(),
        TaskRelationshipKind::DelegatedSubtask,
        TaskGraphPropagationPolicy::NoAutoCancel,
        DelegatedTaskScope {
            workspace_id: parent.workspace_id.clone(),
            session_id: child.session_id.clone(),
            goal: child.input_text.clone(),
            input_summary: "static child task snapshot".to_owned(),
            allowed_toolsets: vec!["core".to_owned()],
            denied_toolsets: vec!["shell".to_owned()],
            allowed_tools: vec!["native.echo".to_owned()],
            sandbox_capabilities: vec!["workspace_read".to_owned()],
            budget_cap_units: 1,
            approval_posture: "parent_or_stricter".to_owned(),
            skill_attachment_policy: "inherit_bounded".to_owned(),
            memory_context_policy: "projected_only".to_owned(),
            operator_reason,
            redaction_marker: "names_only".to_owned(),
        },
        created_at,
    )
}

fn normalize_set(values: Vec<String>) -> Vec<String> {
    let mut normalized = values
        .into_iter()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    normalized.sort();
    normalized.dedup();
    normalized
}

fn approval_posture_is_not_weaker(parent: &str, child: &str) -> bool {
    matches!(
        (parent, child),
        ("parent_or_stricter", "parent_or_stricter")
            | ("ask_before_action", "ask_before_action")
            | ("ask_before_action", "parent_or_stricter")
    )
}
