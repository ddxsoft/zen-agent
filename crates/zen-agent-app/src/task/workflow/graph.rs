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
