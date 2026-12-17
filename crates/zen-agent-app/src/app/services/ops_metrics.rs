//! Read-only operational metrics aggregation over runtime events and the
//! managed-program ledger (v0.30.4).

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use time::{
    format_description::well_known::Rfc3339, OffsetDateTime,
};
use zen_agent_domain::{
    AutonomyMetrics, HumanInteractionMetrics, LlmUsageMetrics, ManagedProgramMetrics,
    OpsMetricsFilter, OpsMetricsReport, PauseReasonBreakdown, ProgramOutcome, ProgramRunRecord,
    ProgramSubcommandClass, ProviderModelUsageSummary, ProviderUsageRecordedPayload,
    RuntimeEventKind, RuntimeEventRecord, OPS_METRICS_SCHEMA_VERSION,
};
use zen_agent_ports::{
    ProgramRunListFilter, ProgramRunStorePort, RuntimeEventStorePort, SessionListQuery,
    SessionStorePort,
};

/// Hard cap on events scanned by one export to bound memory usage.
pub(crate) const MAX_OPS_METRICS_EVENTS: usize = 10_000;
/// Hard cap on program-run ledger rows scanned by one export.
pub(crate) const MAX_OPS_METRICS_RUNS: u32 = 200;
const EVENT_PAGE_SIZE: usize = 500;

pub(crate) struct OpsMetricsServiceDeps {
    pub sessions: std::sync::Arc<dyn SessionStorePort>,
    pub runtime_events: std::sync::Arc<dyn RuntimeEventStorePort>,
    pub program_runs: Option<std::sync::Arc<dyn ProgramRunStorePort>>,
}

#[derive(Clone)]
pub(crate) struct OpsMetricsService {
    deps: std::sync::Arc<OpsMetricsServiceDeps>,
}

impl OpsMetricsService {
    pub(crate) fn new(deps: OpsMetricsServiceDeps) -> Self {
        Self {
            deps: std::sync::Arc::new(deps),
        }
    }

    /// Exports a read-only `zen.ops.metrics/v1` report bounded by explicit
    /// scan ceilings; `truncated` reports when a ceiling was reached.
    pub(crate) async fn export_ops_metrics(
        &self,
        filter: OpsMetricsFilter,
    ) -> Result<OpsMetricsReport> {
        self.export_ops_metrics_at(filter, OffsetDateTime::now_utc())
            .await
    }

    async fn export_ops_metrics_at(
        &self,
        filter: OpsMetricsFilter,
        now: OffsetDateTime,
    ) -> Result<OpsMetricsReport> {
        let mut truncated = false;
        let runs = match self.deps.program_runs.as_ref() {
            Some(store) => {
                let runs = store
                    .list_runs(ProgramRunListFilter {
                        workspace_id: filter.workspace_id.clone(),
                        session_id: filter.session_id.clone(),
                        intent_id: filter.intent_id.clone(),
                        limit: MAX_OPS_METRICS_RUNS,
                        ..ProgramRunListFilter::default()
                    })
                    .await?;
                if runs.len() as u32 >= MAX_OPS_METRICS_RUNS {
                    truncated = true;
                }
                runs
            }
            None => Vec::new(),
        };

        let session_ids = self
            .candidate_session_ids(&filter, &runs)
            .await?;
        let mut events = Vec::new();
        for session_id in session_ids {
            let mut cursor = 0i64;
            loop {
                let remaining = (MAX_OPS_METRICS_EVENTS + 1).saturating_sub(events.len());
                if remaining == 0 {
                    break;
                }
                let page_size = remaining.min(EVENT_PAGE_SIZE);
                let page = self
                    .deps
                    .runtime_events
                    .list_session_events_after_bounded(&session_id, cursor, page_size)
                    .await?;
                if page.is_empty() {
                    break;
                }
                cursor = page
                    .last()
                    .map(|event| event.sequence_no)
                    .unwrap_or(cursor);
                let fetched = page.len();
                events.extend(page);
                if fetched < page_size {
                    break;
                }
            }
            if events.len() > MAX_OPS_METRICS_EVENTS {
                events.truncate(MAX_OPS_METRICS_EVENTS);
                truncated = true;
                break;
            }
        }

        let mut report = compute_ops_metrics(&events, &runs, filter, now);
        report.truncated = truncated;
        Ok(report)
    }

    async fn candidate_session_ids(
        &self,
        filter: &OpsMetricsFilter,
        runs: &[ProgramRunRecord],
    ) -> Result<Vec<zen_agent_domain::SessionId>> {
        let mut session_ids = Vec::new();
        let mut seen = HashSet::new();
        if let Some(session_id) = filter.session_id.as_deref() {
            let Ok(uuid) = uuid::Uuid::parse_str(session_id) else {
                return Ok(Vec::new());
            };
            let session_id = zen_agent_domain::SessionId(uuid);
            if let Some(workspace_id) = filter.workspace_id.as_deref() {
                let matches_workspace = self
                    .deps
                    .sessions
                    .get_session(&session_id)
                    .await?
                    .is_some_and(|session| session.workspace_id == workspace_id);
                if !matches_workspace {
                    return Ok(Vec::new());
                }
            }
            return Ok(vec![session_id]);
        }
        for run in runs {
            if let Ok(uuid) = uuid::Uuid::parse_str(&run.session_id) {
                let session_id = zen_agent_domain::SessionId(uuid);
                if seen.insert(session_id.0.to_string()) {
                    session_ids.push(session_id);
                }
            }
        }
        if filter.intent_id.is_none() {
            let listed = self
                .deps
                .sessions
                .list_sessions(SessionListQuery {
                    limit: 100,
                    status_filter: None,
                })
                .await?;
            for session in listed {
                if let Some(workspace_id) = filter.workspace_id.as_deref() {
                    if session.workspace_id != workspace_id {
                        continue;
                    }
                }
                if seen.insert(session.session_id.0.to_string()) {
                    session_ids.push(session.session_id);
                }
            }
        }
        Ok(session_ids)
    }
}

fn parse_rfc3339(value: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339).ok()
}

fn in_time_window(
    timestamp: OffsetDateTime,
    since: Option<OffsetDateTime>,
    until: Option<OffsetDateTime>,
) -> bool {
    since.is_none_or(|since| timestamp >= since) && until.is_none_or(|until| timestamp <= until)
}

fn event_matches_filter(
    event: &RuntimeEventRecord,
    session_filter: Option<&str>,
    since: Option<OffsetDateTime>,
    until: Option<OffsetDateTime>,
) -> bool {
    if session_filter.is_some_and(|filter| event.session_id.0.to_string() != filter) {
        return false;
    }
    in_time_window(event.recorded_at, since, until)
}

fn run_matches_filter(
    run: &ProgramRunRecord,
    filter: &OpsMetricsFilter,
    since: Option<OffsetDateTime>,
    until: Option<OffsetDateTime>,
) -> bool {
    if filter
        .workspace_id
        .as_deref()
        .is_some_and(|workspace| run.workspace_id != workspace)
    {
        return false;
    }
    if filter
        .session_id
        .as_deref()
        .is_some_and(|session| run.session_id != session)
    {
        return false;
    }
    if filter
        .intent_id
        .as_deref()
        .is_some_and(|intent| run.intent_id != intent)
    {
        return false;
    }
    if since.is_some() || until.is_some() {
        let Some(started_at) = parse_rfc3339(&run.started_at) else {
            return false;
        };
        if !in_time_window(started_at, since, until) {
            return false;
        }
    }
    true
}

fn millis_between_saturating(earlier: OffsetDateTime, later: OffsetDateTime) -> u64 {
    let delta = later - earlier;
    let millis = delta.whole_milliseconds();
    if millis <= 0 {
        0
    } else {
        u64::try_from(millis).unwrap_or(u64::MAX)
    }
}

fn median(values: &mut [u64]) -> u64 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let len = values.len();
    if len % 2 == 1 {
        values[len / 2]
    } else {
        let low = values[len / 2 - 1];
        let high = values[len / 2];
        low.saturating_add((high - low) / 2)
    }
}

fn approval_decision_bucket(decision: &str, approval_state: Option<&str>) -> &'static str {
    let decision = decision.to_ascii_lowercase();
    let state = approval_state.unwrap_or_default().to_ascii_lowercase();
    if decision.contains("deny")
        || decision.contains("denied")
        || decision.contains("reject")
        || state.contains("deny")
        || state.contains("denied")
    {
        return "denied";
    }
    if decision.contains("session") || state.contains("session") {
        return "session";
    }
    if decision.contains("once") || state.contains("once") {
        return "once";
    }
    if decision.contains("approve")
        || decision.contains("accept")
        || state.contains("approve")
        || state.contains("consumed")
    {
        return "once";
    }
    "other"
}

fn payload_value(event: &RuntimeEventRecord) -> Option<serde_json::Value> {
    serde_json::from_str(&event.payload_json).ok()
}

fn payload_u64(payload: &serde_json::Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| payload.get(*key).and_then(serde_json::Value::as_u64))
}

/// Pure read-only aggregation of runtime events and managed-program runs.
pub(crate) fn compute_ops_metrics(
    events: &[RuntimeEventRecord],
    runs: &[ProgramRunRecord],
    filter: OpsMetricsFilter,
    now: OffsetDateTime,
) -> OpsMetricsReport {
    let since = filter
        .since
        .as_deref()
        .and_then(parse_rfc3339);
    let until = filter
        .until
        .as_deref()
        .and_then(parse_rfc3339);
    let session_filter = filter.session_id.as_deref();
    let matching_events: Vec<&RuntimeEventRecord> = events
        .iter()
        .filter(|event| {
            event_matches_filter(event, session_filter, since, until)
        })
        .collect();

    let mut llm_usage = LlmUsageMetrics::default();
    let mut provider_models: BTreeMap<(String, String), (u64, u64)> = BTreeMap::new();
    let mut required_at: HashMap<String, OffsetDateTime> = HashMap::new();
    let mut resolved: HashMap<String, (OffsetDateTime, String, Option<String>)> = HashMap::new();
    let mut human = HumanInteractionMetrics::default();
    let mut autonomy = AutonomyMetrics::default();
    let mut pause_reasons = PauseReasonBreakdown::default();
    let mut managed = ManagedProgramMetrics::default();

    for event in &matching_events {
        match event.event_kind {
            RuntimeEventKind::ProviderUsageRecorded => {
                if let Ok(payload) = serde_json::from_str::<ProviderUsageRecordedPayload>(
                    &event.payload_json,
                ) {
                    llm_usage.model_calls = llm_usage.model_calls.saturating_add(1);
                    let input = u64::from(payload.input_tokens.unwrap_or(0));
                    let output = u64::from(payload.output_tokens.unwrap_or(0));
                    let total = payload
                        .total_tokens
                        .map(u64::from)
                        .unwrap_or_else(|| input.saturating_add(output));
                    llm_usage.input_tokens = llm_usage.input_tokens.saturating_add(input);
                    llm_usage.output_tokens = llm_usage.output_tokens.saturating_add(output);
                    llm_usage.total_tokens = llm_usage.total_tokens.saturating_add(total);
                    let entry = provider_models
                        .entry((payload.provider, payload.model))
                        .or_insert((0, 0));
                    entry.0 = entry.0.saturating_add(1);
                    entry.1 = entry.1.saturating_add(total);
                }
            }
            RuntimeEventKind::ApprovalRequired => {
                if let Some(payload) = payload_value(event) {
                    if let Some(id) = payload
                        .get("approval_request_id")
                        .and_then(serde_json::Value::as_str)
                    {
                        required_at
                            .entry(id.to_owned())
                            .or_insert(event.recorded_at);
                    }
                }
            }
            RuntimeEventKind::ApprovalResolved => {
                if let Some(payload) = payload_value(event) {
                    if let Some(id) = payload
                        .get("approval_request_id")
                        .and_then(serde_json::Value::as_str)
                    {
                        let decision = payload
                            .get("decision")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let approval_state = payload
                            .get("approval_state")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        resolved
                            .entry(id.to_owned())
                            .or_insert_with(|| (event.recorded_at, decision, approval_state));
                    }
                }
            }
            RuntimeEventKind::ApprovalRememberedDecisionApplied
            | RuntimeEventKind::ApprovalTrustAutoApproved => {
                human.approval_reused_or_auto =
                    human.approval_reused_or_auto.saturating_add(1);
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                autonomy.turns_completed = autonomy.turns_completed.saturating_add(1);
                if let Some(payload) = payload_value(event) {
                    if let Some(elapsed) = payload_u64(&payload, &["elapsed_ms", "duration_ms"]) {
                        autonomy.autonomous_active_ms_total =
                            autonomy.autonomous_active_ms_total.saturating_add(elapsed);
                        autonomy.max_continuous_autonomous_ms =
                            autonomy.max_continuous_autonomous_ms.max(elapsed);
                    }
                }
            }
            RuntimeEventKind::AssistantTurnInterrupted => {
                autonomy.turns_interrupted_or_cancelled =
                    autonomy.turns_interrupted_or_cancelled.saturating_add(1);
                if let Some(payload) = payload_value(event) {
                    if let Some(elapsed) = payload_u64(&payload, &["elapsed_ms", "duration_ms"]) {
                        autonomy.autonomous_active_ms_total =
                            autonomy.autonomous_active_ms_total.saturating_add(elapsed);
                        autonomy.max_continuous_autonomous_ms =
                            autonomy.max_continuous_autonomous_ms.max(elapsed);
                    }
                }
            }
            RuntimeEventKind::TurnCancelled => {
                autonomy.turns_interrupted_or_cancelled =
                    autonomy.turns_interrupted_or_cancelled.saturating_add(1);
                pause_reasons.user_cancel = pause_reasons.user_cancel.saturating_add(1);
                if let Some(payload) = payload_value(event) {
                    if let Some(elapsed) = payload_u64(&payload, &["elapsed_ms", "duration_ms"]) {
                        autonomy.autonomous_active_ms_total =
                            autonomy.autonomous_active_ms_total.saturating_add(elapsed);
                        autonomy.max_continuous_autonomous_ms =
                            autonomy.max_continuous_autonomous_ms.max(elapsed);
                    }
                }
            }
            RuntimeEventKind::AssistantTurnFailed => {
                autonomy.turns_failed = autonomy.turns_failed.saturating_add(1);
                pause_reasons.runtime_error = pause_reasons.runtime_error.saturating_add(1);
            }
            RuntimeEventKind::ProgramReconcileRequired => {
                managed.reconcile_blocked_writes =
                    managed.reconcile_blocked_writes.saturating_add(1);
            }
            RuntimeEventKind::ProgramRunFinished => {
                if let Some(payload) = payload_value(event) {
                    let outcome = payload
                        .get("outcome")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    if matches!(
                        outcome,
                        "outcome_unknown" | "approval_required" | "conflict" | "interrupted"
                    ) {
                        pause_reasons.stop_directive =
                            pause_reasons.stop_directive.saturating_add(1);
                    }
                }
            }
            _ => {}
        }
    }

    human.approval_requests_total = required_at.len() as u64;
    human.pending_approvals = required_at
        .keys()
        .filter(|id| !resolved.contains_key(*id))
        .count() as u64;
    let mut waits = Vec::new();
    for (id, (responded_at, decision, approval_state)) in resolved.iter() {
        if let Some(required) = required_at.get(id) {
            let wait_ms = millis_between_saturating(*required, *responded_at);
            human.approval_wait_ms_total =
                human.approval_wait_ms_total.saturating_add(wait_ms);
            human.approval_wait_ms_max = human.approval_wait_ms_max.max(wait_ms);
            waits.push(wait_ms);
        }
        match approval_decision_bucket(decision, approval_state.as_deref()) {
            "session" => {
                human.approval_approved_session =
                    human.approval_approved_session.saturating_add(1);
            }
            "once" => {
                human.approval_approved_once =
                    human.approval_approved_once.saturating_add(1);
            }
            "denied" => {
                human.approval_denied = human.approval_denied.saturating_add(1);
            }
            _ => {}
        }
    }
    human.approval_wait_ms_p50 = median(&mut waits);
    pause_reasons.approval_gate = human.approval_requests_total;
    autonomy.pause_reasons = pause_reasons;
    llm_usage.by_provider_model = provider_models
        .into_iter()
        .map(|((provider, model), (calls, total_tokens))| ProviderModelUsageSummary {
            provider,
            model,
            calls,
            total_tokens,
        })
        .collect();

    for run in runs.iter().filter(|run| run_matches_filter(run, &filter, since, until)) {
        managed.runs_total = managed.runs_total.saturating_add(1);
        match run.classification {
            ProgramSubcommandClass::Read => {
                managed.read_runs = managed.read_runs.saturating_add(1);
            }
            ProgramSubcommandClass::Write => {
                managed.write_runs = managed.write_runs.saturating_add(1);
            }
        }
        match run.outcome {
            Some(ProgramOutcome::Succeeded) => {
                managed.succeeded = managed.succeeded.saturating_add(1);
            }
            Some(ProgramOutcome::OutcomeUnknown) => {
                managed.outcome_unknown = managed.outcome_unknown.saturating_add(1);
            }
            _ => {}
        }
        if run.recovery_of.is_some() {
            managed.recovered = managed.recovered.saturating_add(1);
        }
        if run.handle_id.is_some() {
            managed.async_promotions = managed.async_promotions.saturating_add(1);
        }
        managed.program_elapsed_ms_total = managed
            .program_elapsed_ms_total
            .saturating_add(run.elapsed_ms.unwrap_or(0));
        autonomy.autonomous_active_ms_total = autonomy
            .autonomous_active_ms_total
            .saturating_add(run.elapsed_ms.unwrap_or(0));
        autonomy.max_continuous_autonomous_ms = autonomy
            .max_continuous_autonomous_ms
            .max(run.elapsed_ms.unwrap_or(0));
    }

    OpsMetricsReport {
        schema_version: OPS_METRICS_SCHEMA_VERSION.to_owned(),
        generated_at: now
            .format(&Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned()),
        filter,
        llm_usage,
        human_interaction: human,
        autonomy,
        managed_programs: managed,
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use uuid::Uuid;
    use zen_agent_domain::{
        ProgramRunState, RuntimeEventId, SecurityDigest, SessionId,
    };
    use zen_agent_ports::{ProgramRunStorePort, RuntimeEventStorePort, SessionStorePort};

    fn event(
        session_id: &SessionId,
        sequence_no: i64,
        kind: RuntimeEventKind,
        payload: serde_json::Value,
        offset_secs: i64,
    ) -> RuntimeEventRecord {
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no,
            event_kind: kind,
            payload_json: payload.to_string(),
            recorded_at: OffsetDateTime::from_unix_timestamp(1_800_000_000 + offset_secs)
                .expect("timestamp"),
        }
    }

    fn run_record(
        run_id: &str,
        classification: ProgramSubcommandClass,
        state: ProgramRunState,
        outcome: Option<ProgramOutcome>,
        recovery_of: Option<&str>,
        elapsed_ms: Option<u64>,
    ) -> ProgramRunRecord {
        ProgramRunRecord {
            run_id: run_id.to_owned(),
            workspace_id: "ws_01".to_owned(),
            session_id: "11111111-1111-4111-8111-111111111111".to_owned(),
            task_id: "task_01".to_owned(),
            program_id: "cli".to_owned(),
            registry_digest: SecurityDigest::parse(format!("sha256:{}", "a".repeat(64)))
                .expect("digest"),
            subcommand: "run".to_owned(),
            classification,
            argv_json: "[]".to_owned(),
            argv_digest: SecurityDigest::parse(format!("sha256:{}", "b".repeat(64)))
                .expect("digest"),
            intent_id: "intent_31".to_owned(),
            recovery_of: recovery_of.map(str::to_owned),
            state,
            outcome,
            exit_code: None,
            elapsed_ms,
            link_json: None,
            handle_id: None,
            artifact_refs_json: None,
            started_at: "2026-12-17T00:00:00Z".to_owned(),
            finished_at: Some("2026-12-17T00:00:01Z".to_owned()),
        }
    }

    #[test]
    fn aggregates_llm_tokens_approval_wait_autonomy_and_program_runs_without_leaking_text() {
        let session_id = SessionId(Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap());
        let secret_prompt = "secret prompt text zen-sentinel-prompt";
        let secret_output = "tool output zen-sentinel-output";
        let secret_credential = "sk-live-sentinel-credential";
        let events = vec![
            event(
                &session_id,
                1,
                RuntimeEventKind::ProviderUsageRecorded,
                serde_json::json!({
                    "task_id": "task_1",
                    "provider": "provider-a",
                    "model": "model-x",
                    "input_tokens": 100,
                    "output_tokens": 20,
                    "total_tokens": 120,
                    "prompt": secret_prompt
                }),
                0,
            ),
            event(
                &session_id,
                2,
                RuntimeEventKind::ProviderUsageRecorded,
                serde_json::json!({
                    "task_id": "task_2",
                    "provider": "provider-a",
                    "model": "model-x",
                    "input_tokens": 200,
                    "output_tokens": 30,
                    "total_tokens": 230,
                    "output": secret_output
                }),
                1,
            ),
            event(
                &session_id,
                3,
                RuntimeEventKind::ApprovalRequired,
                serde_json::json!({
                    "approval_request_id": "approval_1",
                    "task_id": "task_1",
                    "requested_action": secret_credential,
                    "reason": secret_prompt
                }),
                10,
            ),
            event(
                &session_id,
                4,
                RuntimeEventKind::ApprovalResolved,
                serde_json::json!({
                    "approval_request_id": "approval_1",
                    "task_id": "task_1",
                    "decision": "approve_once",
                    "note": secret_output
                }),
                20,
            ),
            event(
                &session_id,
                5,
                RuntimeEventKind::ApprovalRequired,
                serde_json::json!({
                    "approval_request_id": "approval_2",
                    "task_id": "task_2",
                    "requested_action": secret_prompt
                }),
                30,
            ),
            event(
                &session_id,
                6,
                RuntimeEventKind::ApprovalResolved,
                serde_json::json!({
                    "approval_request_id": "approval_2",
                    "task_id": "task_2",
                    "decision": "approve_session",
                    "note": secret_credential
                }),
                60,
            ),
            event(
                &session_id,
                7,
                RuntimeEventKind::ApprovalRequired,
                serde_json::json!({
                    "approval_request_id": "approval_pending",
                    "task_id": "task_3",
                    "requested_action": secret_prompt
                }),
                70,
            ),
            event(
                &session_id,
                8,
                RuntimeEventKind::ApprovalRememberedDecisionApplied,
                serde_json::json!({
                    "task_id": "task_4",
                    "pattern_key": "pattern",
                    "reason": secret_output
                }),
                80,
            ),
            event(
                &session_id,
                9,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::json!({
                    "task_id": "task_1",
                    "turn_id": "turn_1",
                    "assistant_text": secret_output,
                    "elapsed_ms": 5000
                }),
                90,
            ),
            event(
                &session_id,
                10,
                RuntimeEventKind::TurnCancelled,
                serde_json::json!({
                    "session_id": "11111111-1111-4111-8111-111111111111",
                    "task_id": "task_2",
                    "turn_id": "turn_2",
                    "reason": secret_prompt
                }),
                100,
            ),
        ];
        let runs = vec![
            run_record(
                "run_read",
                ProgramSubcommandClass::Read,
                ProgramRunState::Finished,
                Some(ProgramOutcome::Succeeded),
                None,
                Some(1000),
            ),
            run_record(
                "run_unknown",
                ProgramSubcommandClass::Write,
                ProgramRunState::Finished,
                Some(ProgramOutcome::OutcomeUnknown),
                None,
                Some(2000),
            ),
            run_record(
                "run_recovered",
                ProgramSubcommandClass::Write,
                ProgramRunState::Finished,
                Some(ProgramOutcome::Succeeded),
                Some("run_unknown"),
                Some(3000),
            ),
        ];
        let report = compute_ops_metrics(
            &events,
            &runs,
            OpsMetricsFilter::default(),
            OffsetDateTime::from_unix_timestamp(1_800_000_500).unwrap(),
        );
        assert_eq!(report.schema_version, "zen.ops.metrics/v1");
        assert_eq!(report.llm_usage.model_calls, 2);
        assert_eq!(report.llm_usage.input_tokens, 300);
        assert_eq!(report.llm_usage.output_tokens, 50);
        assert_eq!(report.llm_usage.total_tokens, 350);
        assert_eq!(report.llm_usage.by_provider_model.len(), 1);
        assert_eq!(report.llm_usage.by_provider_model[0].calls, 2);
        assert_eq!(report.llm_usage.by_provider_model[0].total_tokens, 350);
        assert_eq!(report.human_interaction.approval_requests_total, 3);
        assert_eq!(report.human_interaction.approval_approved_once, 1);
        assert_eq!(report.human_interaction.approval_approved_session, 1);
        assert_eq!(report.human_interaction.approval_reused_or_auto, 1);
        assert_eq!(report.human_interaction.approval_wait_ms_total, 40_000);
        assert_eq!(report.human_interaction.approval_wait_ms_max, 30_000);
        assert_eq!(report.human_interaction.pending_approvals, 1);
        assert_eq!(report.autonomy.turns_completed, 1);
        assert_eq!(report.autonomy.turns_interrupted_or_cancelled, 1);
        assert_eq!(report.autonomy.pause_reasons.user_cancel, 1);
        assert_eq!(report.managed_programs.runs_total, 3);
        assert_eq!(report.managed_programs.read_runs, 1);
        assert_eq!(report.managed_programs.write_runs, 2);
        assert_eq!(report.managed_programs.succeeded, 2);
        assert_eq!(report.managed_programs.outcome_unknown, 1);
        assert_eq!(report.managed_programs.recovered, 1);
        assert_eq!(report.managed_programs.program_elapsed_ms_total, 6000);

        let serialized = serde_json::to_string(&report).unwrap();
        for sentinel in [
            secret_prompt,
            secret_output,
            secret_credential,
            "tool_1",
        ] {
            assert!(
                !serialized.contains(sentinel),
                "metrics report must never leak `{sentinel}`: {serialized}"
            );
        }
    }

    #[test]
    fn approval_wait_pairing_handles_negative_and_missing_bounds_saturating() {
        let session_id = SessionId(Uuid::new_v4());
        let events = vec![
            event(
                &session_id,
                1,
                RuntimeEventKind::ApprovalResolved,
                serde_json::json!({"approval_request_id": "a1", "decision": "deny"}),
                5,
            ),
            event(
                &session_id,
                2,
                RuntimeEventKind::ApprovalRequired,
                serde_json::json!({"approval_request_id": "a1"}),
                10,
            ),
            event(
                &session_id,
                3,
                RuntimeEventKind::ApprovalRequired,
                serde_json::json!({"approval_request_id": "a2"}),
                20,
            ),
            event(
                &session_id,
                4,
                RuntimeEventKind::ApprovalResolved,
                serde_json::json!({"approval_request_id": "a2", "decision": "denied"}),
                40,
            ),
        ];
        let report = compute_ops_metrics(
            &events,
            &[],
            OpsMetricsFilter::default(),
            OffsetDateTime::from_unix_timestamp(1_800_000_100).unwrap(),
        );
        assert_eq!(report.human_interaction.approval_wait_ms_total, 20_000);
        assert_eq!(report.human_interaction.approval_wait_ms_max, 20_000);
        assert_eq!(report.human_interaction.approval_denied, 2, "{:?}", report.human_interaction);
        assert_eq!(report.human_interaction.approval_requests_total, 2);
        assert_eq!(report.human_interaction.pending_approvals, 0);
    }

    struct EmptyPorts;
    #[async_trait::async_trait]
    impl SessionStorePort for EmptyPorts {
        async fn get_session(
            &self,
            _session_id: &SessionId,
        ) -> Result<Option<zen_agent_domain::SessionRecord>> {
            Ok(None)
        }
        async fn update_session(
            &self,
            session: zen_agent_domain::SessionRecord,
        ) -> Result<zen_agent_domain::SessionRecord> {
            Ok(session)
        }
        async fn list_sessions(
            &self,
            _query: SessionListQuery,
        ) -> Result<Vec<zen_agent_domain::SessionRecord>> {
            Ok(Vec::new())
        }
        async fn session_authority_restriction(
            &self,
            _session_id: &SessionId,
        ) -> Result<zen_agent_domain::SessionAuthorityRestriction> {
            Ok(zen_agent_domain::SessionAuthorityRestriction::LocalCapable)
        }
        async fn restrict_session_ingress(
            &self,
            _session_id: &SessionId,
            _origin: Option<zen_agent_domain::ExecutionOrigin>,
        ) -> Result<zen_agent_domain::SessionAuthorityRestriction> {
            Ok(zen_agent_domain::SessionAuthorityRestriction::LocalCapable)
        }
        async fn create_session(
            &self,
            session: zen_agent_domain::SessionRecord,
        ) -> Result<zen_agent_domain::SessionRecord> {
            Ok(session)
        }
    }
    #[async_trait::async_trait]
    impl RuntimeEventStorePort for EmptyPorts {
        async fn append_event(
            &self,
            event: RuntimeEventRecord,
        ) -> Result<RuntimeEventRecord> {
            Ok(event)
        }
        async fn list_session_events(
            &self,
            _session_id: &SessionId,
        ) -> Result<Vec<RuntimeEventRecord>> {
            Ok(Vec::new())
        }
        async fn summarize_session_events(
            &self,
            _session_id: &SessionId,
        ) -> Result<zen_agent_ports::SessionRuntimeEventSummary> {
            anyhow::bail!("not used")
        }
        async fn list_session_events_after(
            &self,
            _session_id: &SessionId,
            _after_sequence_no: i64,
        ) -> Result<Vec<RuntimeEventRecord>> {
            Ok(Vec::new())
        }
        async fn list_session_events_after_bounded(
            &self,
            _session_id: &SessionId,
            _after_sequence_no: i64,
            _limit: usize,
        ) -> Result<Vec<RuntimeEventRecord>> {
            Ok(Vec::new())
        }
        async fn list_session_events_by_kinds(
            &self,
            _session_id: &SessionId,
            _event_kinds: &[&str],
        ) -> Result<Vec<RuntimeEventRecord>> {
            Ok(Vec::new())
        }
    }
    struct EmptyRunStore;
    #[async_trait::async_trait]
    impl ProgramRunStorePort for EmptyRunStore {
        async fn insert_started(&self, _record: ProgramRunRecord) -> Result<()> {
            Ok(())
        }
        async fn mark_finished(
            &self,
            _update: zen_agent_ports::MarkProgramRunFinished,
        ) -> Result<bool> {
            Ok(false)
        }
        async fn mark_running(
            &self,
            _update: zen_agent_ports::MarkProgramRunRunning,
        ) -> Result<bool> {
            Ok(false)
        }
        async fn reconcile_startup_started(
            &self,
            _finished_at: &str,
        ) -> Result<Vec<ProgramRunRecord>> {
            Ok(Vec::new())
        }
        async fn find_unresolved_unknown_run(
            &self,
            _workspace_id: &str,
            _session_id: &str,
            _program_id: &str,
        ) -> Result<Option<ProgramRunRecord>> {
            Ok(None)
        }
        async fn has_succeeded_write_for_argv(
            &self,
            _workspace_id: &str,
            _session_id: &str,
            _program_id: &str,
            _argv_digest: &str,
        ) -> Result<bool> {
            Ok(false)
        }
        async fn update_prior_link_recovery(
            &self,
            _prior_run_id: &str,
            _updated_link_json: &str,
        ) -> Result<bool> {
            Ok(false)
        }
        async fn list_runs(
            &self,
            _filter: ProgramRunListFilter,
        ) -> Result<Vec<ProgramRunRecord>> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn export_returns_empty_bounded_report_when_stores_have_no_data() -> Result<()> {
        let service = OpsMetricsService::new(OpsMetricsServiceDeps {
            sessions: Arc::new(EmptyPorts),
            runtime_events: Arc::new(EmptyPorts),
            program_runs: Some(Arc::new(EmptyRunStore)),
        });
        let report = service.export_ops_metrics(OpsMetricsFilter::default()).await?;
        assert_eq!(report.schema_version, "zen.ops.metrics/v1");
        assert!(!report.truncated);
        assert_eq!(report.managed_programs.runs_total, 0);
        Ok(())
    }
}
