use anyhow::Result;
use std::collections::BTreeSet;
use time::OffsetDateTime;
use zen_agent_domain::{
    DelegatedTaskScope, TaskGraphEdge, TaskGraphEdgeId, TaskGraphPropagationPolicy, TaskId,
    TaskRecord, TaskRelationshipKind,
};

use crate::task::snapshot::{
    StaticTaskGraphChildSnapshot, StaticTaskGraphSnapshot, TaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot, TaskGraphResumeProjectionSnapshot,
};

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

pub(crate) fn build_task_graph_diagnostics_snapshot(
    inspected: &TaskRecord,
    incoming_edge: Option<&TaskGraphEdge>,
    child_edges: Vec<(TaskGraphEdge, TaskRecord)>,
) -> Result<TaskGraphDiagnosticsSnapshot> {
    let mut seen_children = BTreeSet::new();
    let mut children = Vec::new();
    let mut running_child_count = 0;
    let mut completed_child_count = 0;
    let mut failed_child_count = 0;
    let mut canceled_child_count = 0;
    let mut waiting_approval_child_count = 0;
    let mut blocked_child_count = 0;
    let mut latest_child_failure = None;
    let mut latest_child_approval = None;
    let mut required_failure = false;

    for (edge, child) in child_edges {
        if !seen_children.insert(child.task_id.0) {
            continue;
        }

        let child_progress_state = child_progress_state(&child);
        match child_progress_state {
            "children_running" => running_child_count += 1,
            "all_children_completed" => completed_child_count += 1,
            "child_failed" => {
                failed_child_count += 1;
                latest_child_failure = Some(child.task_id.0.to_string());
                if edge.propagation_policy
                    == TaskGraphPropagationPolicy::BlockParentOnRequiredChildFailure
                {
                    required_failure = true;
                }
            }
            "child_canceled" => canceled_child_count += 1,
            "children_waiting_approval" => {
                waiting_approval_child_count += 1;
                latest_child_approval = Some(child.task_id.0.to_string());
            }
            "child_blocked" => blocked_child_count += 1,
            _ => {}
        }

        children.push(TaskGraphChildDiagnosticsSnapshot {
            task_id: child.task_id.0.to_string(),
            lifecycle_state: child.lifecycle_state.as_str().to_owned(),
            relationship_kind: edge.relationship_kind.as_str().to_owned(),
            propagation_policy: edge.propagation_policy.as_str().to_owned(),
            operator_reason: edge.scope.operator_reason.clone(),
            progress_state: child_progress_state.to_owned(),
        });
    }

    let child_count = children.len();
    let progress_state = if child_count > 0 && completed_child_count == child_count {
        "all_children_completed"
    } else if required_failure {
        "parent_blocked_by_child"
    } else if failed_child_count > 0 {
        "child_failed"
    } else if blocked_child_count > 0 {
        "child_blocked"
    } else if waiting_approval_child_count > 0 {
        "children_waiting_approval"
    } else if running_child_count > 0 {
        "children_running"
    } else if canceled_child_count > 0 {
        "child_canceled"
    } else {
        "parent_resumable"
    };
    let parent_propagation_state = if required_failure {
        "parent_blocked_by_child"
    } else if completed_child_count > 0 || failed_child_count > 0 || canceled_child_count > 0 {
        "parent_resumable"
    } else {
        "children_running"
    };
    let resume_readiness = if required_failure {
        "blocked"
    } else if completed_child_count > 0 || failed_child_count > 0 || canceled_child_count > 0 {
        "ready"
    } else {
        "waiting_for_child_evidence"
    };

    Ok(TaskGraphDiagnosticsSnapshot {
        root_task_id: incoming_edge
            .map(|edge| edge.parent_task_id.0.to_string())
            .unwrap_or_else(|| inspected.task_id.0.to_string()),
        inspected_task_id: inspected.task_id.0.to_string(),
        parent_task_id: incoming_edge.map(|edge| edge.parent_task_id.0.to_string()),
        graph_depth: if incoming_edge.is_some() { 1 } else { 0 },
        child_count,
        running_child_count,
        completed_child_count,
        failed_child_count,
        canceled_child_count,
        waiting_approval_child_count,
        progress_state: progress_state.to_owned(),
        parent_propagation_state: parent_propagation_state.to_owned(),
        resume_readiness: resume_readiness.to_owned(),
        latest_child_failure,
        latest_child_approval,
        children,
        redaction_marker: "names_only".to_owned(),
    })
}

pub(crate) fn build_parent_resume_projection_from_graph_diagnostics(
    diagnostics: &TaskGraphDiagnosticsSnapshot,
) -> TaskGraphResumeProjectionSnapshot {
    let mut child_completion_summary = Vec::new();
    let mut child_failure_summary = Vec::new();
    let mut bounded_output_summary = Vec::new();

    for child in &diagnostics.children {
        match child.progress_state.as_str() {
            "all_children_completed" => child_completion_summary.push(format!(
                "child={} state={} relationship={} policy={}",
                child.task_id,
                child.lifecycle_state,
                child.relationship_kind,
                child.propagation_policy
            )),
            "child_failed" => child_failure_summary.push(format!(
                "child={} state={} relationship={} policy={}",
                child.task_id,
                child.lifecycle_state,
                child.relationship_kind,
                child.propagation_policy
            )),
            _ => {}
        }
        if matches!(
            child.progress_state.as_str(),
            "all_children_completed" | "child_failed" | "child_canceled"
        ) {
            bounded_output_summary.push(format!(
                "child={} progress={} state={}",
                child.task_id, child.progress_state, child.lifecycle_state
            ));
        }
    }

    TaskGraphResumeProjectionSnapshot {
        parent_task_id: diagnostics.inspected_task_id.clone(),
        progress_state: diagnostics.progress_state.clone(),
        completed_child_count: diagnostics.completed_child_count,
        failed_child_count: diagnostics.failed_child_count,
        canceled_child_count: diagnostics.canceled_child_count,
        child_completion_summary,
        child_failure_summary,
        bounded_output_summary,
        redaction_marker: diagnostics.redaction_marker.clone(),
    }
}

fn child_progress_state(child: &TaskRecord) -> &'static str {
    match child.lifecycle_state {
        zen_agent_domain::TaskLifecycleState::Queued
        | zen_agent_domain::TaskLifecycleState::Planned
        | zen_agent_domain::TaskLifecycleState::Executing
        | zen_agent_domain::TaskLifecycleState::WaitingTool => "children_running",
        zen_agent_domain::TaskLifecycleState::WaitingApproval => "children_waiting_approval",
        zen_agent_domain::TaskLifecycleState::WaitingInteraction => "children_waiting_interaction",
        zen_agent_domain::TaskLifecycleState::Completed => "all_children_completed",
        zen_agent_domain::TaskLifecycleState::Failed => "child_failed",
        zen_agent_domain::TaskLifecycleState::Canceled => "child_canceled",
    }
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
    if !approval_posture_is_not_weaker(parent_approval_posture, &input.requested_approval_posture) {
        return Err(anyhow::anyhow!(
            "delegated task scope cannot weaken parent approval"
        ));
    }

    let scope = DelegatedTaskScope {
        preset: Default::default(),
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
            preset: Default::default(),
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
