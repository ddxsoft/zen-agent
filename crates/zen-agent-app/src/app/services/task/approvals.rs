use super::*;

// Carries both the registry reservation and the active approval phase across
// the handoff. Dropping an uncommitted plan rolls back a provisional turn.
pub(crate) struct PreparedApproval {
    pub(crate) claim: Option<crate::session::cancellation::ApprovalTurnGuard>,
    phase: Option<crate::session::cancellation::TurnPhaseGuard>,
    scoped: Arc<ScopedApprovalHandoff>,
    record: ScopedApprovalRequestRecord,
    task: TaskRecord,
    input: ApprovalResponseResolutionInput,
    turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    policy_binding: Option<zen_agent_domain::PolicyToolReplayInput>,
    execution_actor: Option<zen_agent_domain::ActorContext>,
    restriction: zen_agent_domain::SessionAuthorityRestriction,
    decision: ApprovalDecision,
    selected_scope: zen_agent_domain::ApprovalScope,
    decision_only: bool,
    next_sequence_no: i64,
    decision_recorded: bool,
}

impl PreparedApproval {
    pub(crate) fn is_policy_tool(&self) -> bool {
        self.policy_binding.is_some()
    }
}

fn validate_approval_expiry_limit(limit: usize) -> Result<()> {
    if !(1..=100).contains(&limit) {
        return Err(anyhow!("approval.expiry.limit.invalid"));
    }
    Ok(())
}

// All three admissions persist a policy binding on the same authority.
// Process approvals also share this authority and retain their own handoff.
fn is_policy_tool_request(record: &ScopedApprovalRequestRecord) -> bool {
    [
        zen_agent_domain::POLICY_TOOL_ONCE_REASON_CODE,
        zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE,
        zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE,
    ]
    .iter()
    .any(|code| record.reason_codes.contains(*code))
}

fn policy_turn_can_resume(
    record: &ScopedApprovalRequestRecord,
    binding: &zen_agent_domain::PolicyToolReplayInput,
    task: &TaskRecord,
    session: &zen_agent_domain::SessionRecord,
) -> Result<bool> {
    use zen_agent_domain::{
        ApprovalRequestLifecycle, ContinuationFencingState, SessionLifecycleState,
    };

    if !matches!(
        record.state,
        ApprovalRequestLifecycle::Pending | ApprovalRequestLifecycle::Approved
    ) || record.expires_at <= OffsetDateTime::now_utc()
        || task.lifecycle_state != TaskLifecycleState::WaitingApproval
        || task.task_id != record.task_id
        || task.turn_id != record.turn_id
        || task.session_id != record.session_id
        || session.session_id != record.session_id
        || session.lifecycle_state != SessionLifecycleState::Idle
        || task.workspace_id != session.workspace_id
        || binding.workspace_id != session.workspace_id
        || binding.authorization_root != session.authorization_root
        || binding.working_directory != session.working_directory
    {
        return Ok(false);
    }
    let sealed = binding
        .continuation
        .as_ref()
        .ok_or_else(|| anyhow!("approval.policy_tool.binding_missing"))?;
    sealed.validate_against_request(record, &binding.input_json)?;
    Ok(sealed.owner_id == session.owner_id
        && sealed.tenant_project_id == session.project_id
        && sealed.workspace_id == session.workspace_id
        && sealed.expires_at == record.expires_at
        && matches!(
            sealed.fencing_state,
            ContinuationFencingState::Pending | ContinuationFencingState::Approved
        ))
}

// Read only the binding of the last outstanding request. Previous tool
// results and the prompt are replay inputs, never approval credentials.
async fn pending_policy_approval_tail(
    store: &dyn zen_agent_ports::RuntimeEventStorePort,
    record: &ScopedApprovalRequestRecord,
    binding: &zen_agent_domain::PolicyToolReplayInput,
) -> Result<(i64, bool)> {
    let session = &record.session_id;
    let latest = store
        .get_latest_submitted_skill_turn(session)
        .await?
        .filter(|latest| latest.turn_id == record.turn_id)
        .ok_or_else(|| anyhow!("approval.correlation.mismatch"))?;
    let mut cursor = latest.prompt_sequence_no;
    let mut ids = Vec::with_capacity(3);
    while cursor < latest.through_sequence_no {
        let page = store
            .list_session_event_replay_metadata_page(
                session,
                Some(cursor),
                latest.through_sequence_no,
                256,
            )
            .await?;
        anyhow::ensure!(!page.is_empty(), "approval.correlation.mismatch");
        for event in page {
            anyhow::ensure!(
                event.sequence_no > cursor && event.sequence_no <= latest.through_sequence_no,
                "approval.correlation.mismatch"
            );
            cursor = event.sequence_no;
            match event.event_kind {
                RuntimeEventKind::AssistantTurnCompleted
                | RuntimeEventKind::AssistantTurnFailed
                | RuntimeEventKind::AssistantTurnInterrupted
                | RuntimeEventKind::TurnCancelled => bail!("turn.terminal_lost"),
                RuntimeEventKind::UserPromptSubmitted => bail!("approval.correlation.mismatch"),
                RuntimeEventKind::ToolCallStarted
                | RuntimeEventKind::ToolCallCompleted
                | RuntimeEventKind::ToolCallFailed => ids.clear(),
                RuntimeEventKind::ToolCallRequested => {
                    ids.clear();
                    ids.push(event.event_id);
                }
                RuntimeEventKind::ApprovalRequired | RuntimeEventKind::ApprovalResolved => {
                    anyhow::ensure!(ids.len() < 3, "approval.request.conflict");
                    ids.push(event.event_id);
                }
                _ => {}
            }
        }
    }
    let events = store
        .materialize_session_events_by_ids(session, &ids)
        .await?;
    anyhow::ensure!(
        (2..=3).contains(&ids.len())
            && events.len() == ids.len()
            && events
                .iter()
                .zip(&ids)
                .all(|(event, id)| &event.event_id == id && &event.session_id == session)
            && events[0].event_kind == RuntimeEventKind::ToolCallRequested
            && events[1].event_kind == RuntimeEventKind::ApprovalRequired,
        "approval.correlation.mismatch"
    );
    let call: ToolCallRequestedPayload = serde_json::from_str(&events[0].payload_json)
        .map_err(|_| anyhow!("approval.correlation.mismatch"))?;
    let required: ApprovalRequiredPayload = serde_json::from_str(&events[1].payload_json)
        .map_err(|_| anyhow!("approval.correlation.mismatch"))?;
    anyhow::ensure!(
        required.approval_request_id == record.request_id.to_string()
            && required.session_id == record.session_id.0.to_string()
            && required.task_id == record.task_id.0.to_string()
            && required.turn_id == record.turn_id
            && required.tool_call_id == record.tool_call_id
            && call.task_id == required.task_id
            && call.turn_id == required.turn_id
            && call.tool_call_id == required.tool_call_id
            && call.provider_tool_call_id == binding.provider_tool_call_id
            && call.tool_name == record.tool_name,
        "approval.correlation.mismatch"
    );
    if let Some(event) = events.get(2) {
        let resolution: ApprovalResolvedPayload = serde_json::from_str(&event.payload_json)
            .map_err(|_| anyhow!("approval.correlation.mismatch"))?;
        anyhow::ensure!(
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && record.state == zen_agent_domain::ApprovalRequestLifecycle::Approved
                && resolution.approval_request_id == required.approval_request_id
                && resolution.session_id == required.session_id
                && resolution.task_id == required.task_id
                && resolution.turn_id == required.turn_id
                && resolution.tool_call_id == required.tool_call_id
                && resolution.approval_state == "APPROVED"
                && resolution.decision == "APPROVED"
                && resolution.effective_scope.as_deref()
                    == record.effective_scope.map(|scope| scope.as_str()),
            "approval.request.conflict"
        );
    }
    Ok((cursor + 1, events.len() == 3))
}

impl TaskService {
    pub(crate) async fn approval_turn_binding(
        &self,
        approval_request_id: &str,
    ) -> Result<(zen_agent_domain::SessionId, String, Option<TaskId>)> {
        if let Some(policy) = &self.deps.policy_tool_approvals {
            let request_id = zen_agent_domain::ScopedApprovalRequestId::parse(approval_request_id)?;
            if let Some(record) = policy.get_request(&request_id).await? {
                if is_policy_tool_request(&record) {
                    let task = self
                        .deps
                        .tasks
                        .get_task(&record.task_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.policy_tool.task_missing"))?;
                    let binding = policy
                        .get_binding(&record.request_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.policy_tool.binding_missing"))?;
                    let session = self
                        .deps
                        .sessions
                        .get_session(&record.session_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.policy_tool.session_missing"))?;
                    let recoverable = policy_turn_can_resume(&record, &binding, &task, &session)?;
                    return Ok((
                        record.session_id,
                        record.turn_id,
                        recoverable.then_some(task.task_id),
                    ));
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(record) = scoped.get_scoped_request(approval_request_id).await? {
                let recoverable_output_task = if record.tool_name
                    == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                    && matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Pending
                            | zen_agent_domain::ApprovalRequestLifecycle::Approved
                            | zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    )
                    && record.expires_at > OffsetDateTime::now_utc()
                {
                    let binding = scoped
                        .get_pending_output_binding(&record.request_id)
                        .await?;
                    binding.validate_request(&record)?;
                    let task = self
                        .deps
                        .tasks
                        .get_task(&record.task_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.output.task_missing"))?;
                    let applied_output = if matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Approved
                            | zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    ) {
                        scoped.brokered_output_apply_succeeded(&record).await?
                    } else {
                        false
                    };
                    let planned_after_apply =
                        if task.lifecycle_state == TaskLifecycleState::Planned && applied_output {
                            let call = self
                                .deps
                                .tool_calls
                                .get_tool_call(binding.process_tool_call_id())
                                .await?
                                .ok_or_else(|| anyhow!("approval.output.process_call_missing"))?;
                            call.lifecycle_state == ToolCallLifecycleState::Succeeded
                                && call.task_id == task.task_id
                                && call.session_id == task.session_id
                                && call.tool_name == "constrained.snapshot.test"
                                && call.output_json.is_some()
                        } else {
                            false
                        };
                    anyhow::ensure!(
                        (task.lifecycle_state == TaskLifecycleState::WaitingApproval
                            || planned_after_apply)
                            && (record.state
                                != zen_agent_domain::ApprovalRequestLifecycle::Consumed
                                || applied_output)
                            && task.session_id == record.session_id
                            && task.turn_id == record.turn_id,
                        "approval.output.task_binding_mismatch"
                    );
                    Some(task.task_id)
                } else if record.tool_name == "approval.prompt"
                    && matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Pending
                            | zen_agent_domain::ApprovalRequestLifecycle::Approved
                            | zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    )
                    && record.expires_at > OffsetDateTime::now_utc()
                {
                    let task = self
                        .deps
                        .tasks
                        .get_task(&record.task_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.prompt.task_missing"))?;
                    if task.lifecycle_state == TaskLifecycleState::WaitingApproval
                        && task.session_id == record.session_id
                        && task.turn_id == record.turn_id
                    {
                        Some(task.task_id)
                    } else {
                        None
                    }
                } else {
                    None
                };
                return Ok((record.session_id, record.turn_id, recoverable_output_task));
            }
        }
        let approval_request_id = ApprovalRequestId(Uuid::parse_str(approval_request_id)?);
        let approval = self
            .deps
            .approvals
            .get_approval_request(&approval_request_id)
            .await?
            .ok_or_else(|| anyhow!("approval request not found"))?;
        let task = self
            .deps
            .tasks
            .get_task(&approval.task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for approval request"))?;
        Ok((task.session_id, task.turn_id, None))
    }

    /// Drain consumed policy approvals with an unfinished ToolCall or task.
    /// A terminal call does not prove task settlement completed before a crash.
    pub(crate) async fn reconcile_policy_tool_claims(&self, limit: usize) -> Result<u64> {
        let Some(policy) = self.deps.policy_tool_approvals.as_ref() else {
            return Ok(0);
        };
        let mut reconciled = 0u64;
        loop {
            let batch = policy.list_without_terminal_call(limit).await?;
            if batch.is_empty() {
                break;
            }
            for request in batch {
                let tool_call_id =
                    zen_agent_domain::ToolCallId(uuid::Uuid::parse_str(&request.tool_call_id)?);
                if let Some(mut call) = self.deps.tool_calls.get_tool_call(&tool_call_id).await? {
                    let next = match call.lifecycle_state {
                        ToolCallLifecycleState::Requested => Some(ToolCallLifecycleState::Denied),
                        ToolCallLifecycleState::Running => Some(ToolCallLifecycleState::Failed),
                        _ => None,
                    };
                    if let Some(next) = next {
                        let not_executed = next == ToolCallLifecycleState::Denied;
                        call.lifecycle_state = next;
                        call.output_json = Some(
                            serde_json::json!({
                                "contract_kind": "tool_failed",
                                "status": "AMBIGUOUS",
                                "not_executed": not_executed,
                                "reason_code": "policy_tool_execution_ambiguous",
                            })
                            .to_string(),
                        );
                        call.updated_at = OffsetDateTime::now_utc();
                        self.deps.tool_calls.update_tool_call(call).await?;
                    }
                }
                let Some(task) = self.deps.tasks.get_task(&request.task_id).await? else {
                    continue;
                };
                if matches!(
                    task.lifecycle_state,
                    TaskLifecycleState::Completed
                        | TaskLifecycleState::Failed
                        | TaskLifecycleState::Canceled
                ) {
                    reconciled += 1;
                    continue;
                }
                let mut next_sequence_no =
                    self.deps.journal.list(&request.session_id).await?.len() as i64 + 1;
                self.transition_record_and_runtime_event(
                    &request.session_id,
                    task,
                    TaskLifecycleState::Failed,
                    "policy_tool_execution_ambiguous",
                    &mut next_sequence_no,
                )
                .await?;
                reconciled += 1;
            }
        }
        Ok(reconciled)
    }

    pub(crate) async fn get_approval_decision_summary(
        &self,
        approval_request_id: String,
        actor: zen_agent_domain::ActorContext,
    ) -> Result<crate::ApprovalDecisionSummary> {
        let policy = self
            .deps
            .policy_tool_approvals
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("approval.route_authorization_unsupported"))?;
        let id = zen_agent_domain::ScopedApprovalRequestId::parse(&approval_request_id)?;
        policy
            .authority()
            .authorize_approval_decision(
                &id,
                Some(&actor),
                zen_agent_ports::ApprovalDecision::Approve,
            )
            .await?;
        let record = policy
            .get_request(&id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("approval request not found"))?;
        Ok(crate::ApprovalDecisionSummary {
            approval_request_id: record.request_id.to_string(),
            approval_state: serde_json::to_value(record.state)?
                .as_str()
                .unwrap_or("unknown")
                .to_ascii_uppercase(),
            approver_route: record.approver_route.as_str().to_owned(),
            target_project_id: record
                .target_project_id
                .map(|id| id.0.to_string())
                .unwrap_or_default(),
            safe_action: record.summary.execution_summary.safe_action,
            argument_shape_json: record.summary.execution_summary.argument_shape_json,
            expires_at: record
                .expires_at
                .format(&time::format_description::well_known::Rfc3339)?,
            updated_at: record
                .updated_at
                .format(&time::format_description::well_known::Rfc3339)?,
        })
    }

    pub(crate) async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        self.get_approval_request_with_events(approval_request_id, None)
            .await
    }

    async fn get_approval_request_with_events(
        &self,
        approval_request_id: String,
        preloaded_events: Option<&[zen_agent_domain::RuntimeEventRecord]>,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        if let Some(policy) = &self.deps.policy_tool_approvals {
            let request_id =
                zen_agent_domain::ScopedApprovalRequestId::parse(&approval_request_id)?;
            if let Some(record) = policy.get_request(&request_id).await? {
                if is_policy_tool_request(&record) {
                    return Ok(Some(scoped_compatibility_projection(&record)));
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(record) = scoped.get_scoped_request(&approval_request_id).await? {
                let mut projection = scoped_compatibility_projection(&record);
                if record.tool_name == "approval.prompt" {
                    // Surface the human-facing action the operator confirmed.
                    if let Some(task) = self.deps.tasks.get_task(&record.task_id).await? {
                        if let Some(action) =
                            crate::task::workflow::approvals::parse_approval_prompt(
                                &task.input_text,
                            )
                        {
                            projection.requested_action = action.clone();
                            projection.operator_explanation = Some(action);
                        }
                    }
                }
                if record.tool_name == "native.shell.run"
                    || record.tool_name.starts_with("native.shell.run:")
                {
                    if let Ok(shape) = serde_json::from_str::<serde_json::Value>(
                        &record.summary.execution_summary.argument_shape_json,
                    ) {
                        projection.cwd_relative = shape
                            .get("cwd_relative")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        projection.classification = shape
                            .get("classification")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        projection.execpolicy_family = shape
                            .get("execpolicy_family")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        projection.execpolicy_digest = shape
                            .get("execpolicy_digest")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        projection.policy_revision = shape
                            .get("policy_revision")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned)
                            .or(projection.policy_revision);
                    }
                    let owned_events;
                    let events = match preloaded_events {
                        Some(events) => events,
                        None => {
                            owned_events = self.deps.journal.list(&record.session_id).await?;
                            &owned_events
                        }
                    };
                    if let Some(command) = matching_shell_approval_command(
                        events,
                        &approval_request_id,
                        &projection.task_id,
                        &record.session_id,
                        &record.turn_id,
                        &record.tool_call_id,
                    ) {
                        projection.safety_context = Some(ApprovalSafetyContext {
                            command: Some(command),
                            path: None,
                            workspace_root: None,
                            authorization_root: None,
                            working_directory: None,
                            sandbox_profile_name: record.backend.as_str().to_owned(),
                            estimated_tool_units: 0,
                            risk_reason: projection.reason.clone(),
                            pattern_key: String::new(),
                            operator_explanation: projection.requested_action.clone(),
                        });
                    }
                }
                return Ok(Some(projection));
            }
        }
        let approval_request_id = ApprovalRequestId(Uuid::parse_str(&approval_request_id)?);
        let approval = self
            .deps
            .approvals
            .get_approval_request(&approval_request_id)
            .await?;
        Ok(approval.as_ref().map(build_approval_request_snapshot))
    }

    pub(crate) async fn list_session_approvals(
        &self,
        session_id: String,
        pending_only: bool,
    ) -> Result<Vec<ApprovalRequestSnapshot>> {
        let session_uuid = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        if self
            .deps
            .sessions
            .get_session(&session_uuid)
            .await?
            .is_none()
        {
            bail!("session not found");
        }
        const MAX_LISTED_SESSION_APPROVALS: usize = 200;
        let mut approval_ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut resolved_ids = std::collections::HashSet::new();
        let events = self.deps.journal.list(&session_uuid).await?;
        for event in &events {
            if event.event_kind != zen_agent_domain::RuntimeEventKind::ApprovalResolved {
                continue;
            }
            if let Ok(payload) = serde_json::from_str::<serde_json::Value>(&event.payload_json) {
                if let Some(id) = payload
                    .get("approval_request_id")
                    .and_then(|value| value.as_str())
                {
                    resolved_ids.insert(id.to_owned());
                }
            }
        }
        let mut push_id = |id: String| {
            if pending_only && resolved_ids.contains(&id) {
                return;
            }
            if approval_ids.len() < MAX_LISTED_SESSION_APPROVALS && seen.insert(id.clone()) {
                approval_ids.push(id);
            }
        };
        for task in self.queries.list_session_tasks(session_id.clone()).await? {
            if let Some(id) = task.latest_approval_request_id {
                push_id(id);
            }
        }
        for event in events.iter().rev() {
            if !matches!(
                event.event_kind,
                zen_agent_domain::RuntimeEventKind::ApprovalRequired
                    | zen_agent_domain::RuntimeEventKind::ApprovalResolved
            ) {
                continue;
            }
            if let Ok(payload) = serde_json::from_str::<serde_json::Value>(&event.payload_json) {
                if let Some(id) = payload
                    .get("approval_request_id")
                    .and_then(|value| value.as_str())
                {
                    push_id(id.to_owned());
                }
            }
        }
        let canonical_session_id = session_uuid.0.to_string();
        let mut snapshots = Vec::new();
        for approval_id in approval_ids {
            let snapshot = match self
                .get_approval_request_with_events(approval_id.clone(), Some(&events))
                .await
            {
                Ok(Some(snapshot)) => snapshot,
                Ok(None) => continue,
                Err(error) => {
                    tracing::debug!(
                        approval_request_id = %approval_id,
                        error = %error,
                        "skipping malformed approval history entry"
                    );
                    continue;
                }
            };
            if snapshot.session_id != canonical_session_id {
                continue;
            }
            if pending_only && snapshot.approval_state != "PENDING" {
                continue;
            }
            snapshots.push(snapshot);
        }
        let timestamp = |value: &str| {
            time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
        };
        snapshots.sort_by(|left, right| {
            match (timestamp(&left.updated_at), timestamp(&right.updated_at)) {
                (Some(left_time), Some(right_time)) => right_time
                    .cmp(&left_time)
                    .then_with(|| right.approval_request_id.cmp(&left.approval_request_id)),
                _ => right
                    .updated_at
                    .cmp(&left.updated_at)
                    .then_with(|| right.approval_request_id.cmp(&left.approval_request_id)),
            }
        });
        Ok(snapshots)
    }

    fn approval_authority(
        &self,
    ) -> Option<std::sync::Arc<dyn zen_agent_ports::ApprovalAuthorityStorePort>> {
        self.deps
            .scoped_approvals
            .as_ref()
            .map(|scoped| scoped.authority_handle())
            .or_else(|| {
                self.deps
                    .policy_tool_approvals
                    .as_ref()
                    .map(|policy| policy.authority())
            })
    }

    pub(crate) async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        let mut snapshots = Vec::new();
        if let Some(authority) = self.approval_authority() {
            let now = OffsetDateTime::now_utc();
            for grant in authority.list_active_grants(100, now).await? {
                let coverage = grant.scope.coverage_request();
                let pattern_key = format!(
                    "{}:{}",
                    coverage.scope.as_str(),
                    coverage.allowed_tool_family
                );
                let note = coverage
                    .session_id
                    .map(|session_id| format!("session:{session_id}"))
                    .unwrap_or_else(|| "scoped_grant".to_owned());
                snapshots.push(RememberedApprovalDecisionSnapshot {
                    remembered_approval_id: grant.grant_id.to_string(),
                    profile_id: self.deps.local_approval_profile_id.clone(),
                    pattern_key,
                    decision: "approve".to_owned(),
                    note,
                    created_at: grant
                        .created_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                });
            }
        }
        for decision in self
            .deps
            .approvals
            .list_remembered_approval_decisions(&self.deps.local_approval_profile_id)
            .await?
        {
            snapshots.push(RememberedApprovalDecisionSnapshot {
                remembered_approval_id: decision.remembered_approval_id,
                profile_id: decision.profile_id,
                pattern_key: decision.pattern_key,
                decision: decision.decision,
                note: decision.note,
                created_at: decision
                    .created_at
                    .format(&time::format_description::well_known::Rfc3339)?,
            });
        }
        Ok(snapshots)
    }

    pub(crate) async fn revoke_remembered_approval(
        &self,
        remembered_approval_id: String,
    ) -> Result<bool> {
        if remembered_approval_id.trim().is_empty()
            || remembered_approval_id.trim() != remembered_approval_id
            || remembered_approval_id.len() > 256
            || remembered_approval_id.chars().any(char::is_control)
        {
            bail!("approval.remembered.invalid_id");
        }
        if let (Ok(grant_id), Some(authority)) = (
            zen_agent_domain::ApprovalGrantId::parse(&remembered_approval_id),
            self.approval_authority(),
        ) {
            if let Some(grant) = authority.get_grant(&grant_id).await? {
                let outcome = authority
                    .revoke_grant(zen_agent_ports::RevokeGrantCommand {
                        grant_id,
                        expected_updated_at: grant.updated_at,
                        actor: "local_workbench".to_owned(),
                        note: "operator revoked remembered approval".to_owned(),
                        now: OffsetDateTime::now_utc(),
                    })
                    .await?;
                return Ok(matches!(
                    outcome,
                    zen_agent_ports::GrantRevocationOutcome::Revoked(_)
                ));
            }
        }
        let revoker = self
            .deps
            .remembered_approval_revoker
            .as_ref()
            .ok_or_else(|| anyhow!("approval.remembered.revoker_unavailable"))?;
        revoker
            .revoke_remembered_approval_decision(
                &self.deps.local_approval_profile_id,
                &remembered_approval_id,
            )
            .await
    }

    pub(crate) async fn resolve_approval_response(
        &self,
        input: ApprovalResponseResolutionInput,
        turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<PreparedApproval> {
        if let Some(policy) = &self.deps.policy_tool_approvals {
            let request_id =
                zen_agent_domain::ScopedApprovalRequestId::parse(&input.approval_request_id)?;
            if let Some(record) = policy.get_request(&request_id).await? {
                if is_policy_tool_request(&record) {
                    let scoped =
                        ScopedApprovalHandoff::new(policy.authority(), policy.ttl_policy().clone());
                    return self
                        .prepare_scoped_approval(Arc::new(scoped), record, input, turn_context)
                        .await;
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(record) = scoped
                .get_scoped_request(&input.approval_request_id)
                .await?
            {
                return self
                    .prepare_scoped_approval(scoped.clone(), record, input, turn_context)
                    .await;
            }
            // Once the v0.20 authority is installed, legacy approvals are
            // historical projections only and cannot authorize new effects.
            bail!("approval.legacy_authority_read_only_v0200");
        }
        bail!("approval.legacy_authority_read_only_v0200")
    }

    async fn prepare_scoped_approval(
        &self,
        scoped: Arc<ScopedApprovalHandoff>,
        record: ScopedApprovalRequestRecord,
        input: ApprovalResponseResolutionInput,
        turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<PreparedApproval> {
        let trusted_actor = input.ingress.actor().cloned();
        anyhow::ensure!(
            input
                .expected_updated_at
                .is_none_or(|expected| expected == record.updated_at),
            "approval.request.conflict"
        );
        let decision = match input.decision.to_ascii_lowercase().as_str() {
            "approve" => ApprovalDecision::Approve,
            "deny" => ApprovalDecision::Deny,
            _ => bail!("unsupported approval decision"),
        };
        let routed = record.approver_route == zen_agent_domain::ApproverRoute::ProjectMaintainer;
        let is_document = record.tool_name == "document.export";
        let policy_binding = match self.deps.policy_tool_approvals.as_ref() {
            Some(handoff) => handoff.get_binding(&record.request_id).await?,
            None => None,
        };
        let is_policy_tool = policy_binding.is_some();
        anyhow::ensure!(
            is_policy_tool == is_policy_tool_request(&record),
            "approval.policy_tool.binding_missing"
        );
        let waiting_policy = is_policy_tool
            && matches!(
                record.state,
                zen_agent_domain::ApprovalRequestLifecycle::Pending
                    | zen_agent_domain::ApprovalRequestLifecycle::Approved
            );
        let task = self
            .deps
            .tasks
            .get_task(&record.task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for approval request"))?;

        let execution_actor = if routed {
            self.deps
                .policy_tool_approvals
                .as_ref()
                .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?
                .authority()
                .authorize_approval_decision(&record.request_id, trusted_actor.as_ref(), decision)
                .await?;
            Some(
                self.deps
                    .sessions
                    .restore_execution_actor(&task.task_id)
                    .await?
                    .ok_or_else(|| anyhow!("team.execution.denied"))?,
            )
        } else {
            trusted_actor.clone()
        };
        self.deps
            .sessions
            .authorize_execution(&task, execution_actor.as_ref())
            .await?;
        let decision_only = routed
            && trusted_actor.as_ref().map(|actor| actor.user_id())
                != execution_actor.as_ref().map(|actor| actor.user_id());
        if let Some(context) = turn_context.as_ref() {
            let session = self
                .deps
                .sessions
                .get_session(&task.session_id)
                .await?
                .ok_or_else(|| anyhow!("session.not_found"))?;
            if let Some(binding) = policy_binding.as_ref().filter(|_| waiting_policy) {
                anyhow::ensure!(
                    policy_turn_can_resume(&record, binding, &task, &session)?
                        && context.task_id() == task.task_id.0.to_string()
                        && context.session_id() == task.session_id.0.to_string()
                        && context.turn_id() == task.turn_id,
                    "approval.request.conflict"
                );
            }
            let mut execution_ingress = if routed {
                crate::TrustedIngressContext::unclassified_control_plane()
            } else {
                input.ingress.clone()
            };
            if let Some(owner) = &execution_actor {
                execution_ingress = execution_ingress.with_actor(owner.clone())?;
            }
            context
                .bind_history_ingress_with_sessions(
                    &session,
                    &execution_ingress,
                    self.deps.sessions.as_ref(),
                )
                .await;
        }
        if is_document {
            anyhow::ensure!(
                record.origin == zen_agent_domain::ExecutionOrigin::RemoteHttp
                    && record.policy_revision
                        == zen_agent_domain::document_delivery::DOCUMENT_EXECUTION_POLICY
                    && record.legal_scopes
                        == std::collections::BTreeSet::from([
                            zen_agent_domain::ApprovalScope::Once
                        ])
                    && task.session_id == record.session_id
                    && task.turn_id == record.turn_id
                    && task.lifecycle_state == TaskLifecycleState::Completed,
                "approval.document.binding_mismatch"
            );
        }
        let correlations = [
            input.session_id.as_deref(),
            input.turn_id.as_deref(),
            input.tool_call_id.as_deref(),
            input.request_id.as_deref(),
        ];
        let present = correlations.iter().filter(|value| value.is_some()).count();
        if present != 0 {
            anyhow::ensure!(
                present == correlations.len(),
                "approval.correlation.partial"
            );
            anyhow::ensure!(
                input.session_id.as_deref() == Some(record.session_id.0.to_string().as_str())
                    && input.turn_id.as_deref() == Some(record.turn_id.as_str())
                    && input.tool_call_id.as_deref() == Some(record.tool_call_id.as_str()),
                "approval.correlation.mismatch"
            );
        }
        if !is_document
            && decision == ApprovalDecision::Approve
            && turn_context
                .as_ref()
                .is_some_and(|context| context.has_terminal_winner())
        {
            bail!("turn.terminal_lost");
        }
        let phase = if !is_document
            && (record.state == zen_agent_domain::ApprovalRequestLifecycle::Pending
                || waiting_policy)
        {
            let context = turn_context
                .as_ref()
                .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
            context.checkpoint()?;
            Some(context.enter_phase(crate::session::cancellation::TurnPhase::Approval)?)
        } else {
            None
        };
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&record.session_id)
            .await?;
        let (next_sequence_no, decision_recorded) = if let Some(binding) = &policy_binding {
            anyhow::ensure!(waiting_policy, "approval.request.conflict");
            let journal =
                pending_policy_approval_tail(self.deps.runtime_events.as_ref(), &record, binding)
                    .await?;
            let call_id = zen_agent_domain::ToolCallId(Uuid::parse_str(&record.tool_call_id)?);
            anyhow::ensure!(
                self.deps
                    .tool_calls
                    .get_tool_call(&call_id)
                    .await?
                    .is_none(),
                "approval.request.conflict"
            );
            journal
        } else {
            (
                self.deps
                    .journal
                    .archivist_latest_sequence(&record.session_id)
                    .await?
                    + 1,
                false,
            )
        };
        anyhow::ensure!(
            record.tool_name != crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                || decision != ApprovalDecision::Approve,
            "approval.output.path_retired"
        );
        let workspace_session_permitted = !input.ingress.is_local_workbench();
        let default_reusable_scope = record
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE)
            || (workspace_session_permitted
                && record
                    .reason_codes
                    .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE));
        let selected_scope = select_approval_scope(
            input.requested_scope.or_else(|| {
                (default_reusable_scope && !input.remember_for_profile)
                    .then_some(record.effective_scope.unwrap_or(record.requested_scope))
            }),
            input.remember_for_profile,
            &record.legal_scopes,
        )?;
        if is_policy_tool
            && decision == ApprovalDecision::Approve
            && !workspace_session_permitted
            && selected_scope != zen_agent_domain::ApprovalScope::Once
            && record
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            anyhow::bail!("approval.policy_tool.once_required");
        }
        Ok(PreparedApproval {
            claim: None,
            phase,
            scoped,
            record,
            task,
            input,
            turn_context,
            policy_binding,
            execution_actor,
            restriction,
            decision,
            selected_scope,
            decision_only,
            next_sequence_no,
            decision_recorded,
        })
    }

    pub(crate) async fn commit_approval_response(
        &self,
        prepared: PreparedApproval,
    ) -> Result<ApprovalResponseResolution> {
        let PreparedApproval {
            claim,
            phase: _phase,
            scoped,
            record,
            task,
            input,
            turn_context,
            policy_binding,
            execution_actor,
            restriction,
            decision,
            selected_scope,
            decision_only,
            mut next_sequence_no,
            decision_recorded,
        } = prepared;
        let is_policy_tool = policy_binding.is_some();
        let is_prompt = record.tool_name == "approval.prompt";
        let is_document = record.tool_name == "document.export";
        let workspace_session_permitted = !input.ingress.is_local_workbench();
        let trusted_actor = input.ingress.actor().cloned();
        let approval_source = input.ingress.approval_source();
        let now = OffsetDateTime::now_utc();
        let decide_outcome = if is_policy_tool {
            #[cfg(test)]
            if let Some(barrier) = self.before_policy_decision.get() {
                barrier.pause().await;
            }
            // A cancellation that won during preflight must precede this
            // decision, including the creation of any reusable grant.
            let context = turn_context
                .as_ref()
                .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
            context.checkpoint()?;
            anyhow::ensure!(!context.has_terminal_winner(), "turn.terminal_lost");
            // Reject stale requests while the user can still deny the pending
            // card. Recheck again at consumption after the async decision.
            if decision == ApprovalDecision::Approve {
                if let Some(binding) = &policy_binding {
                    crate::retrieval::admission::verify_policy_web_binding(
                        &record.tool_name,
                        &binding.input_json,
                        binding.web_binding_json.as_deref(),
                        self.deps.web_retrieval.as_deref(),
                        OffsetDateTime::now_utc(),
                    )?;
                }
            }
            self.deps
                .policy_tool_approvals
                .as_ref()
                .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?
                .decide_for_actor(
                    trusted_actor.clone(),
                    &record,
                    decision,
                    selected_scope,
                    approval_source.as_str().to_owned(),
                    input.note.clone(),
                    now,
                )
                .await?
        } else {
            scoped
                .decide_with_scope(
                    &record,
                    decision,
                    selected_scope,
                    input.ingress,
                    restriction,
                    input.note.clone(),
                    now,
                )
                .await?
        };
        let (resolved, newly_resolved) = match decide_outcome {
            DecideScopedApprovalOutcome::Resolved(record) => (record, true),
            DecideScopedApprovalOutcome::AlreadyResolved(current)
                if is_policy_tool
                    && (record.state != zen_agent_domain::ApprovalRequestLifecycle::Approved
                        || current.updated_at != record.updated_at) =>
            {
                bail!("approval.request.conflict")
            }
            DecideScopedApprovalOutcome::AlreadyResolved(record)
                if (decision == ApprovalDecision::Approve
                    && record.state == zen_agent_domain::ApprovalRequestLifecycle::Approved)
                    || (decision == ApprovalDecision::Deny
                        && record.state == zen_agent_domain::ApprovalRequestLifecycle::Denied) =>
            {
                (record, false)
            }
            DecideScopedApprovalOutcome::AlreadyResolved(record)
                if decision == ApprovalDecision::Approve
                    && record.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed =>
            {
                if is_document
                    && record.effective_scope == Some(zen_agent_domain::ApprovalScope::Once)
                    && selected_scope == zen_agent_domain::ApprovalScope::Once
                {
                    (record, false)
                } else if record.tool_name == "approval.prompt"
                    && record.effective_scope == Some(zen_agent_domain::ApprovalScope::Once)
                {
                    // A prompt has no side effects; a retried approve after a
                    // completed consume is idempotent rather than a hard error.
                    (record, false)
                } else {
                    anyhow::ensure!(
                        record.tool_name == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                            && record.effective_scope
                                == Some(zen_agent_domain::ApprovalScope::Once)
                            && selected_scope == zen_agent_domain::ApprovalScope::Once
                            && scoped.brokered_output_apply_succeeded(&record).await?,
                        "approval.request.conflict"
                    );
                    let binding = scoped
                        .get_pending_output_binding(&record.request_id)
                        .await?;
                    binding.validate_request(&record)?;
                    anyhow::ensure!(
                        binding.task_id() == &task.task_id
                            && binding.session_id() == &task.session_id,
                        "approval.output.task_binding_mismatch"
                    );
                    (record, false)
                }
            }
            DecideScopedApprovalOutcome::Expired(record) => {
                scoped
                    .discard_registered(&record.request_id.to_string())
                    .await?;
                bail!("approval.request.conflict")
            }
            DecideScopedApprovalOutcome::AlreadyResolved(_)
            | DecideScopedApprovalOutcome::ScopeUnavailable
            | DecideScopedApprovalOutcome::Conflict => bail!("approval.request.conflict"),
        };
        let session_id = resolved.session_id.clone();
        if newly_resolved || (is_policy_tool && !decision_recorded) {
            #[cfg(test)]
            if let Some(barrier) = self.before_policy_event.get() {
                barrier.pause().await;
            }
            self.append_scoped_approval_resolved_event(
                &resolved,
                &task,
                &mut next_sequence_no,
                resolved
                    .decision_note
                    .clone()
                    .unwrap_or_else(|| input.note.clone()),
            )
            .await?;
        }
        let mut policy_tool_action = None;
        if is_policy_tool {
            if let Some(binding) = &policy_binding {
                if decision == ApprovalDecision::Deny {
                    policy_tool_action = Some(
                        crate::app::policy_tool_approval_handoff::policy_tool_action(
                            &resolved, binding,
                        )?,
                    );
                }
            }
        }
        if is_policy_tool && decision == ApprovalDecision::Approve {
            anyhow::ensure!(
                resolved.effective_scope == Some(selected_scope),
                "approval.request.conflict"
            );
            let now = OffsetDateTime::now_utc();
            let context = turn_context
                .as_ref()
                .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
            context.checkpoint()?;
            anyhow::ensure!(!context.has_terminal_winner(), "turn.terminal_lost");
            if let Some(binding) = &policy_binding {
                crate::retrieval::admission::verify_policy_web_binding(
                    &resolved.tool_name,
                    &binding.input_json,
                    binding.web_binding_json.as_deref(),
                    self.deps.web_retrieval.as_deref(),
                    now,
                )?;
            }
            let session_scope_allowed = resolved
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE)
                || (workspace_session_permitted
                    && resolved
                        .reason_codes
                        .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE));
            anyhow::ensure!(
                selected_scope == zen_agent_domain::ApprovalScope::Once
                    || (selected_scope == zen_agent_domain::ApprovalScope::Session
                        && session_scope_allowed),
                "approval.policy_tool.once_required"
            );
            if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Approved {
                let handoff = self
                    .deps
                    .policy_tool_approvals
                    .as_ref()
                    .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?;
                let outcome = handoff
                    .consume_for_actor(
                        execution_actor.clone(),
                        &resolved.request_id,
                        resolved.updated_at,
                        now,
                    )
                    .await?;
                match outcome {
                    ConsumePolicyToolOutcome::Consumed(binding) => {
                        policy_tool_action = Some(
                            crate::app::policy_tool_approval_handoff::policy_tool_action(
                                &resolved, &binding,
                            )?,
                        );
                    }
                    ConsumePolicyToolOutcome::AlreadyConsumed => {
                        bail!("approval.request.conflict")
                    }
                    ConsumePolicyToolOutcome::Expired => bail!("approval.request.expired"),
                    ConsumePolicyToolOutcome::Rejected { reason_code } => bail!(reason_code),
                }
            } else if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed {
                bail!("approval.request.conflict");
            }
        }
        let projection = scoped_compatibility_projection(&resolved);
        let is_brokered_output =
            resolved.tool_name == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME;
        // Explicit prompts consume Once (no replay input) then complete the task
        // confirmation; they never dispatch a tool or resume a sandbox process.
        let mut prompt_consumed = false;
        if is_prompt {
            match decision {
                ApprovalDecision::Approve => {
                    anyhow::ensure!(
                        selected_scope == zen_agent_domain::ApprovalScope::Once,
                        "approval.prompt.once_required"
                    );
                    if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Approved {
                        match scoped
                            .consume_prompt(
                                trusted_actor.clone(),
                                &resolved.request_id,
                                resolved.updated_at,
                                now,
                            )
                            .await?
                        {
                            zen_agent_ports::ConsumePromptOutcome::Consumed => {
                                prompt_consumed = true;
                            }
                            zen_agent_ports::ConsumePromptOutcome::AlreadyConsumed => {
                                bail!("approval.request.conflict")
                            }
                            zen_agent_ports::ConsumePromptOutcome::Expired => {
                                bail!("approval.request.expired")
                            }
                            zen_agent_ports::ConsumePromptOutcome::Rejected { reason_code } => {
                                bail!(reason_code)
                            }
                        }
                    } else if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    {
                        prompt_consumed = true;
                    }
                }
                ApprovalDecision::Deny => {}
            }
        }
        let scoped_process_continuation =
            if is_policy_tool || is_brokered_output || is_document || is_prompt {
                None
            } else if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Approved {
                Some(
                    scoped
                        .resume_registered(&resolved.request_id.to_string(), now)
                        .await?,
                )
            } else {
                scoped
                    .discard_registered(&resolved.request_id.to_string())
                    .await?;
                None
            };
        let requested_action = if is_prompt {
            // The scoped record identifies the request as `approval.prompt`;
            // surface the human-facing action text the operator confirmed.
            crate::task::workflow::approvals::parse_approval_prompt(&task.input_text)
                .unwrap_or(projection.requested_action.clone())
        } else {
            projection.requested_action.clone()
        };
        if let Some(claim) = claim {
            claim.retain_turn();
        }
        Ok(ApprovalResponseResolution {
            decision_only,
            document_export: is_document,
            turn_context: if is_document { None } else { turn_context },
            approval_request_id: resolved.request_id.to_string(),
            tool_call_id: resolved.tool_call_id,
            request_id: input.request_id.unwrap_or_default(),
            approval_source,
            approval_state: if (is_policy_tool || is_brokered_output || is_document)
                && resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed
                || (is_prompt && prompt_consumed)
            {
                "APPROVED".to_owned()
            } else {
                scoped_lifecycle_label(resolved.state).to_owned()
            },
            effective_scope: selected_scope,
            task,
            session_id,
            requested_action,
            resolution_note: resolved.decision_note.unwrap_or_default(),
            policy_tool_action,
            scoped_process_continuation,
            scoped_output_request_id: is_brokered_output.then_some(resolved.request_id),
            next_sequence_no,
        })
    }

    pub(super) async fn append_scoped_approval_resolved_event(
        &self,
        approval: &ScopedApprovalRequestRecord,
        task: &TaskRecord,
        next_sequence_no: &mut i64,
        note: String,
    ) -> Result<()> {
        self.deps
            .journal
            .append(
                &approval.session_id,
                next_sequence_no,
                RuntimeEventKind::ApprovalResolved,
                serde_json::to_string(&ApprovalResolvedPayload {
                    approval_request_id: approval.request_id.to_string(),
                    task_id: task.task_id.0.to_string(),
                    session_id: approval.session_id.0.to_string(),
                    turn_id: approval.turn_id.clone(),
                    tool_call_id: approval.tool_call_id.clone(),
                    approval_state: scoped_lifecycle_label(approval.state).to_owned(),
                    expires_at: Some(
                        approval
                            .expires_at
                            .format(&time::format_description::well_known::Rfc3339)?,
                    ),
                    decision: scoped_lifecycle_label(approval.state).to_owned(),
                    note,
                    effective_scope: approval
                        .effective_scope
                        .map(|scope| scope.as_str().to_owned()),
                })?,
            )
            .await?;
        *next_sequence_no += 1;
        Ok(())
    }

    fn approval_resolution_from_record(
        &self,
        approval: ApprovalRequestRecord,
        task: TaskRecord,
        next_sequence_no: i64,
        request_id: String,
        turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<ApprovalResponseResolution> {
        anyhow::ensure!(
            approval.approval_state == ApprovalRequestState::Denied,
            "approval.legacy_authority_read_only_v0200"
        );
        let policy_tool_action = parse_policy_tool_approval_action(&approval.requested_action)?
            .map(|action| ApprovalPolicyToolAction {
                policy_decision: None,
                sealed_binding: None,
                tool_name: action.tool_name,
                input_json: action.input_json,
                estimated_tool_units: action.estimated_tool_units,
                sandbox_profile_name: action.sandbox_profile_name,
                completion_mode: action.completion_mode,
                provider_tool_call_id: action.provider_tool_call_id,
                web_approval_binding: action.web_approval_binding,
                mcp_approval_binding_digest: action.mcp_approval_binding_digest,
                mcp_grant_binding_digest: action.mcp_grant_binding_digest,
                mcp_mutation_scope: action.mcp_mutation_scope,
                mcp_network_scope: None,
                mcp_risk_class: None,
                mcp_grant_expires_at: action.mcp_grant_expires_at,
            });
        Ok(ApprovalResponseResolution {
            decision_only: false,
            document_export: false,
            turn_context,
            approval_request_id: approval.approval_request_id.0.to_string(),
            tool_call_id: approval.tool_call_id,
            request_id,
            approval_source: approval.source,
            approval_state: approval.approval_state.as_str().to_owned(),
            effective_scope: zen_agent_domain::ApprovalScope::Once,
            session_id: approval.session_id,
            requested_action: approval.requested_action,
            resolution_note: approval.resolution_note.unwrap_or_default(),
            policy_tool_action,
            scoped_process_continuation: None,
            scoped_output_request_id: None,
            next_sequence_no,
            task,
        })
    }

    async fn append_approval_resolved_event(
        &self,
        approval: &ApprovalRequestRecord,
        task: &TaskRecord,
        next_sequence_no: &mut i64,
        note: String,
    ) -> Result<()> {
        self.deps
            .journal
            .append(
                &approval.session_id,
                next_sequence_no,
                RuntimeEventKind::ApprovalResolved,
                serde_json::to_string(&ApprovalResolvedPayload {
                    approval_request_id: approval.approval_request_id.0.to_string(),
                    task_id: task.task_id.0.to_string(),
                    session_id: approval.session_id.0.to_string(),
                    turn_id: task.turn_id.clone(),
                    tool_call_id: approval.tool_call_id.clone(),
                    approval_state: approval.approval_state.as_str().to_owned(),
                    expires_at: approval.expires_at.and_then(|value| {
                        value
                            .format(&time::format_description::well_known::Rfc3339)
                            .ok()
                    }),
                    decision: approval.approval_state.as_str().to_owned(),
                    note,
                    effective_scope: None,
                })?,
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn expire_pending_approvals(
        &self,
        input: ExpirePendingApprovalsInput,
    ) -> Result<ApprovalExpirySweepResult> {
        validate_approval_expiry_limit(input.limit)?;
        let mut result = ApprovalExpirySweepResult::default();
        if let Some(scoped) = &self.deps.scoped_approvals {
            // Policy-tool and explicit-prompt Once requests share one sweep so
            // an expired request can never linger in PENDING/APPROVED and be
            // consumed later. Process/output/document keep their own paths.
            for request in scoped
                .list_expired_once_requests(input.limit, input.now)
                .await?
            {
                if request.tool_name == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                    || request.tool_name == "document.export"
                {
                    continue;
                }
                match scoped.expire_once_request(&request, input.now).await {
                    Ok(true) => result.expired_count += 1,
                    // AlreadyExpired/Conflict: still try to settle the task below
                    // so a prior partial sweep cannot strand it in WAITING_APPROVAL.
                    Ok(false) => {}
                    Err(_) => {
                        result.failed_count += 1;
                        continue;
                    }
                }
                // Finalize is idempotent (guarded by the ApprovalResolved scan),
                // so it is safe to attempt even when the transition was no-op.
                match self
                    .finalize_expired_once_request(&request, input.now)
                    .await
                {
                    Ok(true) => result.completed_count += 1,
                    Ok(false) => {}
                    Err(_) => result.failed_count += 1,
                }
            }
            // Pick up requests that a prior sweep already moved to EXPIRED but
            // whose task it never settled (crash between transition and finalize).
            for request in scoped
                .list_expired_once_needing_finalization(input.limit)
                .await?
            {
                match self
                    .finalize_expired_once_request(&request, input.now)
                    .await
                {
                    Ok(true) => result.completed_count += 1,
                    Ok(false) => {}
                    Err(_) => result.failed_count += 1,
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            for request in scoped
                .list_expired_pending_output_requests(input.limit, input.now)
                .await?
            {
                let expired = match scoped
                    .expire_pending_output_request(&request, input.now)
                    .await
                {
                    Ok(expired) => expired,
                    Err(_) => {
                        result.failed_count += 1;
                        continue;
                    }
                };
                if expired {
                    result.expired_count += 1;
                }
                match self.finalize_expired_output_request(&request).await {
                    Ok(completed) => {
                        if scoped
                            .retire_expired_output_binding(&request.request_id)
                            .await
                            .is_err()
                        {
                            result.failed_count += 1;
                        } else if completed {
                            result.completed_count += 1;
                        }
                    }
                    Err(_) => result.failed_count += 1,
                }
            }
        }
        Ok(result)
    }

    /// Close out a task still waiting on an expired Once prompt/policy request.
    /// The request is already EXPIRED; this only reconciles the task and emits
    /// one ApprovalResolved event, never re-dispatching or restoring authority.
    async fn finalize_expired_once_request(
        &self,
        request: &ScopedApprovalRequestRecord,
        now: OffsetDateTime,
    ) -> Result<bool> {
        let Some(task) = self.deps.tasks.get_task(&request.task_id).await? else {
            return Ok(false);
        };
        if task.lifecycle_state != TaskLifecycleState::WaitingApproval {
            return Ok(false);
        }
        let events = self.deps.journal.list(&request.session_id).await?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        let already_recorded = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json).is_ok_and(
                    |payload| payload.approval_request_id == request.request_id.to_string(),
                )
        });
        if !already_recorded {
            let mut expired = request.clone();
            expired.state = zen_agent_domain::ApprovalRequestLifecycle::Expired;
            self.append_scoped_approval_resolved_event(
                &expired,
                &task,
                &mut next_sequence_no,
                "approval_expired_fail_closed".to_owned(),
            )
            .await?;
        }
        // Policy-tool requests emitted a ToolCallRequested when admitted. Close
        // it with a terminal Denied outcome so the journal has no dangling call;
        // the binding is only used to build the display action, never to execute.
        let policy_tool_action = match self.deps.policy_tool_approvals.as_ref() {
            Some(handoff) => match handoff.get_binding(&request.request_id).await? {
                Some(binding) => Some(
                    crate::app::policy_tool_approval_handoff::policy_tool_action(
                        request, &binding,
                    )?,
                ),
                None => None,
            },
            None => None,
        };
        let resolution = ApprovalResponseResolution {
            decision_only: false,
            document_export: false,
            turn_context: None,
            approval_request_id: request.request_id.to_string(),
            tool_call_id: request.tool_call_id.clone(),
            request_id: String::new(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            approval_state: "DENIED".to_owned(),
            effective_scope: zen_agent_domain::ApprovalScope::Once,
            task,
            session_id: request.session_id.clone(),
            requested_action: scoped_compatibility_projection(request).requested_action,
            resolution_note: "approval_expired_fail_closed".to_owned(),
            policy_tool_action,
            scoped_process_continuation: None,
            scoped_output_request_id: None,
            next_sequence_no,
        };
        let _ = now;
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    async fn finalize_expired_output_request(
        &self,
        request: &ScopedApprovalRequestRecord,
    ) -> Result<bool> {
        let task = self
            .deps
            .tasks
            .get_task(&request.task_id)
            .await?
            .ok_or_else(|| anyhow!("approval.output.task_missing"))?;
        if matches!(
            task.lifecycle_state,
            TaskLifecycleState::Canceled
                | TaskLifecycleState::Completed
                | TaskLifecycleState::Failed
        ) {
            self.discard_brokered_output_candidate(&request.request_id)
                .await?;
            return Ok(false);
        }
        anyhow::ensure!(
            task.lifecycle_state == TaskLifecycleState::WaitingApproval,
            "approval.output.expiry_task_state_invalid"
        );
        let events = self.deps.journal.list(&request.session_id).await?;
        let mut next_sequence_no = events.len() as i64 + 1;
        let already_resolved = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json).is_ok_and(
                    |payload| payload.approval_request_id == request.request_id.to_string(),
                )
        });
        if !already_resolved {
            let mut expired = request.clone();
            expired.state = zen_agent_domain::ApprovalRequestLifecycle::Expired;
            self.append_scoped_approval_resolved_event(
                &expired,
                &task,
                &mut next_sequence_no,
                "approval_expired_fail_closed".to_owned(),
            )
            .await?;
        }
        self.discard_brokered_output_candidate(&request.request_id)
            .await?;
        let resolution = ApprovalResponseResolution {
            decision_only: false,
            document_export: false,
            turn_context: None,
            approval_request_id: request.request_id.to_string(),
            tool_call_id: request.tool_call_id.clone(),
            request_id: String::new(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            approval_state: "DENIED".to_owned(),
            effective_scope: zen_agent_domain::ApprovalScope::Once,
            task,
            session_id: request.session_id.clone(),
            requested_action: scoped_compatibility_projection(request).requested_action,
            resolution_note: "approval_expired_fail_closed".to_owned(),
            policy_tool_action: None,
            scoped_process_continuation: None,
            scoped_output_request_id: Some(request.request_id.clone()),
            next_sequence_no,
        };
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    pub(crate) async fn reconcile_fail_closed_approvals(
        &self,
        input: ExpirePendingApprovalsInput,
    ) -> Result<ApprovalExpirySweepResult> {
        validate_approval_expiry_limit(input.limit)?;
        let mut result = self.expire_pending_approvals(input).await?;
        let denied = self
            .deps
            .approvals
            .list_fail_closed_denied_approvals_needing_completion(input.limit)
            .await?;
        for approval in denied {
            match self.finalize_fail_closed_denial(approval).await {
                Ok(true) => result.completed_count += 1,
                Ok(false) => {}
                Err(_) => result.failed_count += 1,
            }
        }
        // Legacy approvals deauthorized by migration are already DENIED; only
        // terminate their still-waiting task so it never lingers in
        // WAITING_APPROVAL. The approval row itself is left untouched.
        let legacy_inactive = self
            .deps
            .approvals
            .list_legacy_inactive_denied_approvals_needing_completion(input.limit)
            .await?;
        for approval in legacy_inactive {
            match self.finalize_legacy_inactive_denial(approval).await {
                Ok(true) => result.completed_count += 1,
                Ok(false) => {}
                Err(_) => result.failed_count += 1,
            }
        }
        Ok(result)
    }

    /// Terminate a task still waiting on a migrated-away legacy approval. The
    /// approval stays DENIED/`v0200_legacy_inactive`; a user must explicitly
    /// retry to obtain a fresh Once request.
    async fn finalize_legacy_inactive_denial(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<bool> {
        let Some(task) = self.deps.tasks.get_task(&approval.task_id).await? else {
            return Ok(false);
        };
        if task.lifecycle_state != TaskLifecycleState::WaitingApproval {
            return Ok(false);
        }
        let events = self.deps.journal.list(&approval.session_id).await?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        let already_recorded = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json).is_ok_and(
                    |payload| {
                        payload.approval_request_id == approval.approval_request_id.0.to_string()
                    },
                )
        });
        if !already_recorded {
            self.append_approval_resolved_event(
                &approval,
                &task,
                &mut next_sequence_no,
                "v0200_legacy_inactive".to_owned(),
            )
            .await?;
        }
        let resolution = self.approval_resolution_from_record(
            approval,
            task,
            next_sequence_no,
            String::new(),
            None,
        )?;
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    async fn finalize_fail_closed_denial(&self, approval: ApprovalRequestRecord) -> Result<bool> {
        let task = self
            .deps
            .tasks
            .get_task(&approval.task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for fail-closed approval"))?;
        if task.lifecycle_state != TaskLifecycleState::WaitingApproval {
            return Ok(false);
        }
        let events = self.deps.journal.list(&approval.session_id).await?;
        let already_recorded = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json)
                    .map(|payload| {
                        payload.approval_request_id == approval.approval_request_id.0.to_string()
                    })
                    .unwrap_or(false)
        });
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        if !already_recorded {
            self.append_approval_resolved_event(
                &approval,
                &task,
                &mut next_sequence_no,
                approval
                    .resolution_note
                    .clone()
                    .unwrap_or_else(|| "approval_expired_fail_closed".to_owned()),
            )
            .await?;
        }
        let resolution = self.approval_resolution_from_record(
            approval,
            task,
            next_sequence_no,
            String::new(),
            None,
        )?;
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    pub(crate) async fn complete_resolved_approval_without_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<TaskRecord> {
        if resolution.document_export {
            return Ok(resolution.task);
        }
        if let Some(request_id) = resolution.scoped_output_request_id.clone() {
            return match resolution.approval_state.as_str() {
                "APPROVED" => Err(anyhow!("approval.output.requires_tool_continuation")),
                "DENIED" => {
                    self.discard_brokered_output_candidate(&request_id).await?;
                    self.complete_approval_denied(resolution).await
                }
                _ => Err(anyhow!("approval.output.authority_unavailable")),
            };
        }
        match resolution.approval_state.as_str() {
            "APPROVED" if resolution.policy_tool_action.is_none() => {
                self.complete_non_tool_approval_approved(resolution).await
            }
            "APPROVED" => Err(anyhow!(
                "approved policy tool approval requires tool continuation"
            )),
            "DENIED" => self.complete_approval_denied(resolution).await,
            _ => Err(anyhow!("unsupported approval resolution state")),
        }
    }

    async fn discard_brokered_output_candidate(
        &self,
        request_id: &zen_agent_domain::ScopedApprovalRequestId,
    ) -> Result<()> {
        let scoped = self
            .deps
            .scoped_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.output_broker_unavailable"))?;
        let binding = scoped.get_pending_output_binding(request_id).await?;
        bridge
            .discard_brokered_output_candidate(binding.candidate())
            .await
    }

    pub(crate) async fn prepare_approved_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovedToolContinuationPreparation> {
        if resolution.approval_state != "APPROVED" {
            return Err(anyhow!("approval response is not approved"));
        }
        if resolution.policy_tool_action.is_none()
            && resolution.scoped_process_continuation.is_none()
        {
            return Err(anyhow!(
                "approved response does not require tool continuation"
            ));
        }

        let context = resolution
            .turn_context
            .as_ref()
            .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
        let _phase = context.enter_phase(crate::session::cancellation::TurnPhase::Approval)?;
        let current = self
            .deps
            .tasks
            .get_task(&resolution.task.task_id)
            .await?
            .filter(|task| {
                task.session_id == resolution.session_id
                    && task.turn_id == resolution.task.turn_id
                    && task.lifecycle_state == TaskLifecycleState::WaitingApproval
            })
            .ok_or_else(|| anyhow!("approval.request.conflict"))?;
        self.deps
            .sessions
            .authorize_execution(
                &current,
                resolution
                    .turn_context
                    .as_ref()
                    .and_then(|context| context.actor()),
            )
            .await?;

        context.checkpoint()?;
        anyhow::ensure!(!context.has_terminal_winner(), "turn.terminal_lost");
        let mut next_sequence_no = resolution.next_sequence_no;
        let planned = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                current,
                TaskLifecycleState::Planned,
                "approval granted",
                &mut next_sequence_no,
            )
            .await?;
        context.checkpoint()?;
        let executing = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                planned,
                TaskLifecycleState::Executing,
                "resuming after approval",
                &mut next_sequence_no,
            )
            .await?;

        Ok(ApprovedToolContinuationPreparation {
            task: executing,
            next_sequence_no,
        })
    }

    async fn complete_non_tool_approval_approved(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<TaskRecord> {
        let mut next_sequence_no = resolution.next_sequence_no;
        let planned = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                resolution.task,
                TaskLifecycleState::Planned,
                "approval granted",
                &mut next_sequence_no,
            )
            .await?;
        let executing = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                planned,
                TaskLifecycleState::Executing,
                "resuming after approval",
                &mut next_sequence_no,
            )
            .await?;
        self.deps
            .journal
            .append(
                &resolution.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: executing.task_id.0.to_string(),
                    turn_id: String::new(),
                    assistant_text: format!(
                        "stub-approval-approved: {}",
                        resolution.requested_action
                    ),
                })?,
            )
            .await?;
        self.transition_record_and_runtime_event(
            &resolution.session_id,
            executing,
            TaskLifecycleState::Completed,
            "approval resolution persisted",
            &mut next_sequence_no,
        )
        .await
    }

    async fn complete_approval_denied(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<TaskRecord> {
        if matches!(
            resolution.task.lifecycle_state,
            TaskLifecycleState::Canceled
                | TaskLifecycleState::Completed
                | TaskLifecycleState::Failed
        ) {
            return Ok(resolution.task);
        }
        let turn_context = resolution.turn_context.clone();
        if let Some(context) = &turn_context {
            if !context
                .try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Refused)
            {
                return Err(anyhow!("turn.terminal_lost"));
            }
        }
        let result = self.complete_claimed_approval_denied(resolution).await;
        match result {
            Ok((task, last_sequence)) => {
                if let Some(context) = turn_context {
                    context.persist_terminal(last_sequence)?;
                }
                Ok(task)
            }
            Err(error) => {
                if let Some(context) = turn_context {
                    context.quarantine();
                }
                Err(error)
            }
        }
    }

    async fn complete_claimed_approval_denied(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<(TaskRecord, u64)> {
        let mut next_sequence_no = resolution.next_sequence_no;
        if let Some(request_id) = resolution.scoped_output_request_id.as_ref() {
            let scoped = self
                .deps
                .scoped_approvals
                .as_ref()
                .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
            let binding = scoped.get_pending_output_binding(request_id).await?;
            let call =
                fail_bound_output_process_call(self.deps.tool_calls.as_ref(), &binding).await?;
            let output_json = call
                .output_json
                .clone()
                .ok_or_else(|| anyhow!("approval.output.process_result_missing"))?;
            let already_completed = self
                .deps
                .journal
                .list(&resolution.session_id)
                .await?
                .iter()
                .any(|event| {
                    event.event_kind == RuntimeEventKind::ToolCallCompleted
                        && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                            .is_ok_and(|payload| {
                                payload.tool_call_id == call.tool_call_id.0.to_string()
                            })
                });
            if !already_completed {
                self.deps
                    .journal
                    .append(
                        &resolution.session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ToolCallCompleted,
                        serde_json::to_string(&ToolCallCompletedPayload {
                            tool_call_id: call.tool_call_id.0.to_string(),
                            task_id: resolution.task.task_id.0.to_string(),
                            turn_id: resolution.task.turn_id.clone(),
                            tool_name: call.tool_name,
                            outcome: call.lifecycle_state.as_str().to_owned(),
                            output_projection_json: Some(tool_event_output_projection(
                                &output_json,
                            )),
                            output_json,
                        })?,
                    )
                    .await?;
            }
        }
        if let Some(action) = resolution.policy_tool_action {
            let output_json = tool_runtime_contract_output_json(
                ToolRuntimeContractKind::ApprovalDenied,
                "approval denied",
                "approval denied; tool not executed",
                resolution.resolution_note.clone(),
                true,
            );
            let output_projection_json = Some(tool_event_output_projection(&output_json));
            self.deps
                .journal
                .append(
                    &resolution.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ToolCallCompleted,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: resolution.tool_call_id.clone(),
                        task_id: resolution.task.task_id.0.to_string(),
                        turn_id: resolution.task.turn_id.clone(),
                        tool_name: action.tool_name,
                        outcome: ToolRuntimeOutcome::Denied.as_str().to_owned(),
                        output_json,
                        output_projection_json,
                    })?,
                )
                .await?;
        }
        self.deps
            .journal
            .append(
                &resolution.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: resolution.task.task_id.0.to_string(),
                    turn_id: resolution.task.turn_id.clone(),
                    assistant_text: format!(
                        "stub-approval-denied: {}",
                        resolution.requested_action
                    ),
                })?,
            )
            .await?;
        let task = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                resolution.task,
                TaskLifecycleState::Canceled,
                "approval denied",
                &mut next_sequence_no,
            )
            .await?;
        Ok((task, (next_sequence_no - 1) as u64))
    }
}

#[async_trait]
impl ApprovalCommands for TaskService {
    async fn request_scoped_process_approval(
        &self,
        input: crate::app::core_types::ScopedProcessApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome> {
        let scoped = self
            .deps
            .scoped_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let projection = scoped
            .get_projection(&input.request_id)
            .await?
            .ok_or_else(|| anyhow!("approval request not found"))?;
        let event = scoped
            .approval_required_projection(&input.request_id)
            .await?
            .map(|event| {
                crate::app::scoped_approval_handoff::with_operator_shell_command(
                    event,
                    input.command.clone(),
                )
            })
            .ok_or_else(|| anyhow!("approval request not found"))?;
        anyhow::ensure!(
            projection.task_id == input.task.task_id.0.to_string()
                && event.session_id == input.session.session_id.0.to_string()
                && event.tool_call_id == input.tool_call_id,
            "approval.correlation.mismatch"
        );
        let mut next_sequence_no = input.sequence_start;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    provider_tool_call_id: None,
                    tool_call_id: input.tool_call_id,
                    task_id: input.task.task_id.0.to_string(),
                    turn_id: input.task.turn_id.clone(),
                    tool_name: input.tool_name,
                })?,
            )
            .await?;
        let _waiting = self
            .transition_record_and_runtime_event(
                &input.session.session_id,
                input.task,
                TaskLifecycleState::WaitingApproval,
                "scoped process approval requested",
                &mut next_sequence_no,
            )
            .await?;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&event)?,
            )
            .await?;
        Ok(PolicyToolApprovalOutcome::WaitingApproval(projection))
    }

    async fn request_policy_tool_approval(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome> {
        let handoff = self
            .deps
            .policy_tool_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?;
        let admission = handoff.admit(input.clone()).await?;
        let mut next_sequence_no = input.sequence_start;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    provider_tool_call_id: input.provider_tool_call_id.clone(),
                    tool_call_id: admission.record.tool_call_id.clone(),
                    task_id: input.task.task_id.0.to_string(),
                    turn_id: input.task.turn_id.clone(),
                    tool_name: input.tool_name.clone(),
                })?,
            )
            .await?;
        if !input.ingress.is_local_workbench()
            && admission
                .record
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            if let Some(binding) = handoff.reuse_workspace_session(&admission.record).await? {
                return Ok(PolicyToolApprovalOutcome::Authorized {
                    binding: Box::new(binding),
                    request_id: admission.record.request_id.to_string(),
                    tool_call_id: admission.record.tool_call_id,
                    next_sequence_no,
                });
            }
        }
        if admission
            .record
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE)
        {
            match handoff
                .consume_for_actor(
                    input.ingress.actor().cloned(),
                    &admission.record.request_id,
                    admission.record.updated_at,
                    OffsetDateTime::now_utc(),
                )
                .await?
            {
                ConsumePolicyToolOutcome::Consumed(binding) => {
                    return Ok(PolicyToolApprovalOutcome::Authorized {
                        binding: Box::new(binding),
                        request_id: admission.record.request_id.to_string(),
                        tool_call_id: admission.record.tool_call_id,
                        next_sequence_no,
                    });
                }
                ConsumePolicyToolOutcome::Rejected { reason_code }
                    if reason_code == "approval.session_program.grant_required" => {}
                ConsumePolicyToolOutcome::Rejected { reason_code } => bail!(reason_code),
                ConsumePolicyToolOutcome::AlreadyConsumed => bail!("approval.request.conflict"),
                ConsumePolicyToolOutcome::Expired => bail!("approval.request.expired"),
            }
        }
        let waiting_task = self
            .transition_record_and_runtime_event(
                &input.session.session_id,
                input.task,
                TaskLifecycleState::WaitingApproval,
                "approval requested by policy",
                &mut next_sequence_no,
            )
            .await?;
        let event = crate::app::scoped_approval_handoff::scoped_approval_required_projection(
            &admission.record,
        );
        self.deps
            .journal
            .append(
                &waiting_task.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&event)?,
            )
            .await?;
        Ok(PolicyToolApprovalOutcome::WaitingApproval(
            admission.snapshot,
        ))
    }
}
