use crate::error::ClientError;
use crate::mapping::{
    map_approval_snapshot, map_background_job_snapshot, map_task_event_delta_snapshot,
    map_task_snapshot, map_tool_call_snapshot,
};
use crate::snapshots::{
    ChannelPromptEvidenceSnapshot, CreateDelegatedTaskPlanCommand, DelegatedTaskPlanSnapshot,
    DelegatedTaskScopeSnapshot, DraftFollowUpResumeSnapshot, TaskDiagnosticsSnapshot,
    TaskGraphChildDiagnosticsSnapshot, TaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot, TaskSnapshot,
};
use crate::util::non_empty;
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient, task_control_client::TaskControlClient,
    CancelChildTaskRequest, CancelTaskGraphRequest, CancelTaskRequest,
    CreateDelegatedTaskPlanRequest,
    DraftFollowUpResumeSnapshot as ProtoDraftFollowUpResumeSnapshot, GetTaskDiagnosticsRequest,
    GetTaskGraphRequest, GetTaskRequest, ListTaskGraphsRequest, ListTasksRequest,
    ResumeParentFromTaskGraphRequest, ReviewDelegatedTaskPlanRequest,
    TaskGraphChildDiagnosticsSnapshot as ProtoTaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot as ProtoTaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot as ProtoTaskGraphResumeProjectionSnapshot,
};

pub async fn list_subagents(
    endpoint: String, session_id: String, task_id: String,
) -> Result<zen_agent_proto::control::ListSubagentsReply, ClientError> {
    let channel = crate::connect::connect_channel(&endpoint).await?;
    Ok(TaskControlClient::new(channel)
        .list_subagents(zen_agent_proto::control::ListSubagentsRequest { session_id, task_id })
        .await.map_err(crate::connect::map_status)?.into_inner())
}

pub async fn cancel_subagent(
    endpoint: String, session_id: String, task_id: String, child_id: String,
) -> Result<String, ClientError> {
    let channel = crate::connect::connect_channel(&endpoint).await?;
    Ok(TaskControlClient::new(channel)
        .cancel_subagent(zen_agent_proto::control::CancelSubagentRequest { session_id, task_id, child_id })
        .await.map_err(crate::connect::map_status)?.into_inner().state)
}

pub async fn list_tasks(endpoint: String) -> Result<Vec<TaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .list_tasks(ListTasksRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.tasks.into_iter().map(map_task_snapshot).collect())
}

pub async fn get_task(
    endpoint: String,
    task_id: String,
) -> Result<Option<TaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .get_task(GetTaskRequest { task_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.task.map(map_task_snapshot))
}

pub async fn get_task_diagnostics(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<TaskDiagnosticsSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .get_task_diagnostics(GetTaskDiagnosticsRequest {
            task_id,
            after_sequence_no,
            limit,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(TaskDiagnosticsSnapshot {
        task: map_task_snapshot(reply.task.ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "task should exist".to_owned(),
        })?),
        latest_approval: reply.latest_approval.map(map_approval_snapshot),
        background_jobs: reply
            .background_jobs
            .into_iter()
            .map(map_background_job_snapshot)
            .collect(),
        tool_calls: reply
            .tool_calls
            .into_iter()
            .map(map_tool_call_snapshot)
            .collect(),
        task_events: reply
            .task_events
            .into_iter()
            .map(map_task_event_delta_snapshot)
            .collect(),
        channel_prompt_evidence: reply
            .channel_prompt_evidence
            .map(map_channel_prompt_evidence_snapshot),
        draft_follow_up_resume: reply
            .draft_follow_up_resume
            .map(map_draft_follow_up_resume_snapshot),
        latest_failure_chain: reply.latest_failure_chain,
        latest_stuck_reason: reply.latest_stuck_reason,
        latest_recovery_path: reply.latest_recovery_path,
        latest_replay_rebuild_source: reply.latest_replay_rebuild_source,
    })
}

pub async fn list_task_graphs(
    endpoint: String,
    limit: usize,
) -> Result<Vec<TaskGraphDiagnosticsSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .list_task_graphs(ListTaskGraphsRequest {
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .graphs
        .into_iter()
        .map(map_task_graph_diagnostics_snapshot)
        .collect())
}

pub async fn get_task_graph(
    endpoint: String,
    task_id: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .get_task_graph(GetTaskGraphRequest { task_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.graph.map(map_task_graph_diagnostics_snapshot))
}

pub async fn create_delegated_task_plan(
    endpoint: String,
    command: CreateDelegatedTaskPlanCommand,
) -> Result<Option<DelegatedTaskPlanSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .create_delegated_task_plan(CreateDelegatedTaskPlanRequest {
            parent_task_id: command.parent_task_id,
            goal: command.goal,
            requested_toolsets: command.requested_toolsets,
            requested_sandbox_capabilities: command.requested_sandbox_capabilities,
            requested_budget_cap_units: command.requested_budget_cap_units,
            requested_approval_posture: command.requested_approval_posture,
            operator_reason: command.operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.plan.map(map_delegated_task_plan_snapshot))
}

pub async fn review_delegated_task_plan(
    endpoint: String,
    plan_id: String,
    decision: String,
    operator_reason: String,
) -> Result<Option<DelegatedTaskPlanSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
            plan_id,
            decision,
            operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.plan.map(map_delegated_task_plan_snapshot))
}

pub async fn cancel_child_task_graph(
    endpoint: String,
    child_task_id: String,
    note: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .cancel_child_task(CancelChildTaskRequest {
            child_task_id,
            note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.graph.map(map_task_graph_diagnostics_snapshot))
}

pub async fn cancel_task_graph(
    endpoint: String,
    root_task_id: String,
    note: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .cancel_task_graph(CancelTaskGraphRequest { root_task_id, note })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.graph.map(map_task_graph_diagnostics_snapshot))
}

pub async fn resume_parent_from_task_graph(
    endpoint: String,
    parent_task_id: String,
    operator_reason: String,
) -> Result<Option<TaskGraphResumeProjectionSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .resume_parent_from_task_graph(ResumeParentFromTaskGraphRequest {
            parent_task_id,
            operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .projection
        .map(map_task_graph_resume_projection_snapshot))
}

pub async fn cancel_task(
    endpoint: String,
    task_id: String,
    note: String,
) -> Result<TaskSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let reply = tasks
        .cancel_task(CancelTaskRequest { task_id, note })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_task_snapshot(reply.task.ok_or_else(|| {
        ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "task should exist".to_owned(),
        }
    })?))
}

fn map_channel_prompt_evidence_snapshot(
    snapshot: zen_agent_proto::control::ChannelPromptEvidenceSnapshot,
) -> ChannelPromptEvidenceSnapshot {
    ChannelPromptEvidenceSnapshot {
        task_id: snapshot.task_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        risk_class: snapshot.risk_class,
        external_message_id: snapshot.external_message_id,
        external_thread_id: snapshot.external_thread_id,
        external_user_id: snapshot.external_user_id,
        identity_binding_id: snapshot.identity_binding_id,
        thread_binding_id: snapshot.thread_binding_id,
        binding_state: snapshot.binding_state,
        attachment_skipped_reason: snapshot.attachment_skipped_reason,
        ingress_diagnostic_id: snapshot.ingress_diagnostic_id,
        source_ingress_event_id: snapshot.source_ingress_event_id,
        delivery_target: snapshot.delivery_target,
    }
}

fn map_draft_follow_up_resume_snapshot(
    snapshot: ProtoDraftFollowUpResumeSnapshot,
) -> DraftFollowUpResumeSnapshot {
    DraftFollowUpResumeSnapshot {
        follow_up_task_id: snapshot.follow_up_task_id,
        goal_id: snapshot.goal_id,
        source_session_id: snapshot.source_session_id,
        draft_task_id: snapshot.draft_task_id,
        status: snapshot.status,
        autonomy_decision_kind: snapshot.autonomy_decision_kind,
        blocked_reason: snapshot.blocked_reason,
        delegation_scope_id: snapshot.delegation_scope_id,
        channel_adapter_id: snapshot.channel_adapter_id,
        external_thread_id: snapshot.external_thread_id,
        source_channel_message_id: snapshot.source_channel_message_id,
        trigger_evidence: snapshot.trigger_evidence,
    }
}

fn map_task_graph_child_diagnostics_snapshot(
    child: ProtoTaskGraphChildDiagnosticsSnapshot,
) -> TaskGraphChildDiagnosticsSnapshot {
    TaskGraphChildDiagnosticsSnapshot {
        task_id: child.task_id,
        lifecycle_state: child.lifecycle_state,
        relationship_kind: child.relationship_kind,
        propagation_policy: child.propagation_policy,
        operator_reason: child.operator_reason,
        progress_state: child.progress_state,
    }
}

fn map_task_graph_diagnostics_snapshot(
    graph: ProtoTaskGraphDiagnosticsSnapshot,
) -> TaskGraphDiagnosticsSnapshot {
    TaskGraphDiagnosticsSnapshot {
        root_task_id: graph.root_task_id,
        inspected_task_id: graph.inspected_task_id,
        parent_task_id: non_empty(graph.parent_task_id),
        graph_depth: graph.graph_depth,
        child_count: graph.child_count,
        running_child_count: graph.running_child_count,
        completed_child_count: graph.completed_child_count,
        failed_child_count: graph.failed_child_count,
        canceled_child_count: graph.canceled_child_count,
        waiting_approval_child_count: graph.waiting_approval_child_count,
        progress_state: graph.progress_state,
        parent_propagation_state: graph.parent_propagation_state,
        resume_readiness: graph.resume_readiness,
        latest_child_failure: non_empty(graph.latest_child_failure),
        latest_child_approval: non_empty(graph.latest_child_approval),
        children: graph
            .children
            .into_iter()
            .map(map_task_graph_child_diagnostics_snapshot)
            .collect(),
        redaction_marker: graph.redaction_marker,
    }
}

fn map_delegated_task_scope_snapshot(
    scope: zen_agent_proto::control::DelegatedTaskScopeSnapshot,
) -> DelegatedTaskScopeSnapshot {
    DelegatedTaskScopeSnapshot {
        workspace_id: scope.workspace_id,
        session_id: scope.session_id,
        goal: scope.goal,
        input_summary: scope.input_summary,
        allowed_toolsets: scope.allowed_toolsets,
        denied_toolsets: scope.denied_toolsets,
        allowed_tools: scope.allowed_tools,
        sandbox_capabilities: scope.sandbox_capabilities,
        budget_cap_units: scope.budget_cap_units,
        approval_posture: scope.approval_posture,
        skill_attachment_policy: scope.skill_attachment_policy,
        memory_context_policy: scope.memory_context_policy,
        operator_reason: scope.operator_reason,
        redaction_marker: scope.redaction_marker,
    }
}

fn map_delegated_task_plan_snapshot(
    plan: zen_agent_proto::control::DelegatedTaskPlanSnapshot,
) -> DelegatedTaskPlanSnapshot {
    DelegatedTaskPlanSnapshot {
        plan_id: plan.plan_id,
        parent_task_id: plan.parent_task_id,
        state: plan.state,
        scope: plan.scope.map(map_delegated_task_scope_snapshot),
        propagation_policy: plan.propagation_policy,
        review_reason: plan.review_reason,
        child_task_id: non_empty(plan.child_task_id),
        redaction_marker: plan.redaction_marker,
    }
}

fn map_task_graph_resume_projection_snapshot(
    projection: ProtoTaskGraphResumeProjectionSnapshot,
) -> TaskGraphResumeProjectionSnapshot {
    TaskGraphResumeProjectionSnapshot {
        parent_task_id: projection.parent_task_id,
        progress_state: projection.progress_state,
        completed_child_count: projection.completed_child_count,
        failed_child_count: projection.failed_child_count,
        canceled_child_count: projection.canceled_child_count,
        child_completion_summary: projection.child_completion_summary,
        child_failure_summary: projection.child_failure_summary,
        bounded_output_summary: projection.bounded_output_summary,
        redaction_marker: projection.redaction_marker,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_task_graph_diagnostics_snapshot_maps_proto_graph() {
        let graph = ProtoTaskGraphDiagnosticsSnapshot {
            root_task_id: "root-1".to_owned(),
            inspected_task_id: "task-1".to_owned(),
            parent_task_id: String::new(),
            graph_depth: 2,
            child_count: 3,
            running_child_count: 1,
            completed_child_count: 1,
            failed_child_count: 0,
            canceled_child_count: 0,
            waiting_approval_child_count: 1,
            progress_state: "RUNNING".to_owned(),
            parent_propagation_state: "ACTIVE".to_owned(),
            resume_readiness: "READY".to_owned(),
            latest_child_failure: String::new(),
            latest_child_approval: "approval-1".to_owned(),
            children: vec![ProtoTaskGraphChildDiagnosticsSnapshot {
                task_id: "child-1".to_owned(),
                lifecycle_state: "RUNNING".to_owned(),
                relationship_kind: "DELEGATED".to_owned(),
                propagation_policy: "BUBBLE".to_owned(),
                operator_reason: String::new(),
                progress_state: "ACTIVE".to_owned(),
            }],
            redaction_marker: String::new(),
        };
        let snapshot = map_task_graph_diagnostics_snapshot(graph);
        assert_eq!(snapshot.root_task_id, "root-1");
        assert_eq!(snapshot.inspected_task_id, "task-1");
        assert_eq!(snapshot.parent_task_id, None);
        assert_eq!(
            snapshot.latest_child_approval,
            Some("approval-1".to_owned())
        );
        assert_eq!(snapshot.children.len(), 1);
        assert_eq!(snapshot.children[0].task_id, "child-1");
    }
}
