//! Read-only operational metrics aggregation over runtime events and the
//! managed-program ledger (v0.30.4).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::Result;
use time::{
    format_description::well_known::Rfc3339, OffsetDateTime,
};
use zen_agent_domain::{
    AutonomyMetrics, HumanInteractionMetrics, LlmUsageMetrics, ManagedProgramMetrics,
    OpsMetricsFilter, OpsMetricsReport, PauseReasonBreakdown, ProgramOutcome, ProgramRunRecord,
    ProgramSubcommandClass, ProviderModelUsageSummary, ProviderUsageRecordedPayload,
    RuntimeEventKind, RuntimeEventRecord, SkillContextAttachedPayload,
    SkillVersionAttributionSummary, OPS_METRICS_SCHEMA_VERSION,
};
use zen_agent_ports::{
    ProgramRunListFilter, ProgramRunStorePort, RuntimeEventStorePort, SessionStorePort,
};

/// Hard cap on events scanned by one export to bound memory usage.
pub(crate) const MAX_OPS_METRICS_EVENTS: usize = 10_000;
/// Hard cap on program-run ledger rows scanned by one export.
pub(crate) const MAX_OPS_METRICS_RUNS: u32 = 200;
/// Hard cap on sessions enumerated for an event scan.
pub(crate) const MAX_OPS_METRICS_SESSIONS: usize = 100;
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
        let since = validate_filter_timestamp("since", filter.since.as_deref())?;
        let until = validate_filter_timestamp("until", filter.until.as_deref())?;
        if let (Some(since), Some(until)) = (since, until) {
            anyhow::ensure!(since <= until, "ops_metrics.filter_invalid: since after until");
        }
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
                if runs.len() >= MAX_OPS_METRICS_RUNS as usize {
                    truncated = true;
                }
                runs
            }
            None => Vec::new(),
        };

        let (session_ids, sessions_truncated) = self.candidate_session_ids(&filter, &runs).await?;
        if sessions_truncated {
            truncated = true;
        }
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
    ) -> Result<(Vec<zen_agent_domain::SessionId>, bool)> {
        let mut session_ids = Vec::new();
        let mut seen = HashSet::new();
        if let Some(session_id) = filter.session_id.as_deref() {
            let Ok(uuid) = uuid::Uuid::parse_str(session_id) else {
                return Ok((Vec::new(), false));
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
                    return Ok((Vec::new(), false));
                }
            }
            return Ok((vec![session_id], false));
        }
        for run in runs {
            if let Ok(uuid) = uuid::Uuid::parse_str(&run.session_id) {
                let session_id = zen_agent_domain::SessionId(uuid);
                if seen.insert(session_id.0.to_string()) {
                    session_ids.push(session_id);
                }
            }
        }
        let listed = self
            .deps
            .sessions
            .list_user_sessions_for_workspace(
                filter.workspace_id.as_deref(),
                MAX_OPS_METRICS_SESSIONS + 1,
            )
            .await?;
        let listed_truncated = listed.len() > MAX_OPS_METRICS_SESSIONS;
        for session in listed.into_iter().take(MAX_OPS_METRICS_SESSIONS) {
            if seen.insert(session.session_id.0.to_string()) {
                session_ids.push(session.session_id);
            }
        }
        Ok((session_ids, listed_truncated))
    }
}

fn parse_rfc3339(value: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339).ok()
}

fn validate_filter_timestamp(label: &str, value: Option<&str>) -> Result<Option<OffsetDateTime>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let parsed = parse_rfc3339(value)
        .ok_or_else(|| anyhow::anyhow!("ops_metrics.filter_invalid: {label} is not RFC3339"))?;
    Ok(Some(parsed))
}

fn sanitize_metric_label(raw: &str) -> String {
    sanitize_metric_label_with(raw, &[])
}

fn sanitize_metric_label_with(raw: &str, extra: &[char]) -> String {
    let filtered: String = raw
        .chars()
        .filter(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '.' | '_' | ':' | '/' | '-')
                || extra.contains(ch)
        })
        .take(128)
        .collect();
    if filtered.is_empty() {
        "unknown".to_owned()
    } else {
        filtered
    }
}

fn session_matches_filter(candidate: &str, filter: &str) -> bool {
    match (uuid::Uuid::parse_str(candidate), uuid::Uuid::parse_str(filter)) {
        (Ok(candidate), Ok(filter)) => candidate == filter,
        _ => candidate == filter,
    }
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
    if session_filter.is_some_and(|filter| {
        !session_matches_filter(&event.session_id.0.to_string(), filter)
    }) {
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
        .is_some_and(|session| !session_matches_filter(&run.session_id, session))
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

fn approval_decision_bucket(
    decision: &str,
    approval_state: Option<&str>,
    effective_scope: Option<&str>,
) -> &'static str {
    let decision = decision.to_ascii_lowercase();
    let state = approval_state.unwrap_or_default().to_ascii_lowercase();
    let scope = effective_scope.unwrap_or_default().to_ascii_lowercase();
    if decision.contains("deny")
        || decision.contains("denied")
        || decision.contains("reject")
        || state.contains("deny")
        || state.contains("denied")
    {
        return "denied";
    }
    if scope.contains("session") || decision.contains("session") || state.contains("session") {
        return "session";
    }
    if scope.contains("once")
        || scope.contains("exact")
        || decision.contains("once")
        || state.contains("once")
    {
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

fn compute_turn_autonomy(events: &[&RuntimeEventRecord]) -> (u64, u64) {
    let mut by_session: BTreeMap<String, Vec<&RuntimeEventRecord>> = BTreeMap::new();
    for event in events {
        by_session
            .entry(event.session_id.0.to_string())
            .or_default()
            .push(*event);
    }
    let mut total_ms = 0u64;
    let mut max_ms = 0u64;
    for (_, mut session_events) in by_session {
        session_events.sort_by_key(|event| event.sequence_no);
        let mut active = false;
        let mut in_approval = false;
        let mut last_tick: Option<OffsetDateTime> = None;
        let mut accum_ms = 0u64;
        for event in session_events {
            let now = event.recorded_at;
            if active && !in_approval {
                if let Some(previous) = last_tick {
                    accum_ms =
                        accum_ms.saturating_add(millis_between_saturating(previous, now));
                }
            }
            match event.event_kind {
                RuntimeEventKind::UserPromptSubmitted | RuntimeEventKind::ModelCallStarted => {
                    if !active {
                        active = true;
                        in_approval = false;
                        accum_ms = 0;
                    }
                }
                RuntimeEventKind::TaskStateChanged => {
                    if !active {
                        let executing = payload_value(event)
                            .and_then(|payload| {
                                payload
                                    .get("to_state")
                                    .and_then(serde_json::Value::as_str)
                                    .map(|state| state.eq_ignore_ascii_case("EXECUTING"))
                            })
                            .unwrap_or(false);
                        if executing {
                            active = true;
                            in_approval = false;
                            accum_ms = 0;
                        }
                    }
                }
                RuntimeEventKind::ApprovalRequired => {
                    if active {
                        in_approval = true;
                    }
                }
                RuntimeEventKind::ApprovalResolved => {
                    if active && in_approval {
                        in_approval = false;
                    }
                }
                RuntimeEventKind::AssistantTurnCompleted
                | RuntimeEventKind::AssistantTurnInterrupted
                | RuntimeEventKind::AssistantTurnFailed
                | RuntimeEventKind::TurnCancelled => {
                    if active {
                        total_ms = total_ms.saturating_add(accum_ms);
                        max_ms = max_ms.max(accum_ms);
                        active = false;
                        in_approval = false;
                        accum_ms = 0;
                    }
                }
                _ => {}
            }
            last_tick = active.then_some(now);
        }
    }
    (total_ms, max_ms)
}

fn payload_value(event: &RuntimeEventRecord) -> Option<serde_json::Value> {
    serde_json::from_str(&event.payload_json).ok()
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
    let mut resolved: HashMap<String, (OffsetDateTime, String, Option<String>, Option<String>)> =
        HashMap::new();
    let mut human = HumanInteractionMetrics::default();
    let mut autonomy = AutonomyMetrics::default();
    let mut pause_reasons = PauseReasonBreakdown::default();
    let mut managed = ManagedProgramMetrics::default();
    let mut skill_tasks: BTreeMap<String, BTreeSet<(String, String, String)>> = BTreeMap::new();
    let mut task_usage: BTreeMap<String, BTreeMap<(String, String), u64>> = BTreeMap::new();

    for event in &matching_events {
        match event.event_kind {
            RuntimeEventKind::SkillContextAttached => {
                if let Ok(payload) =
                    serde_json::from_str::<SkillContextAttachedPayload>(&event.payload_json)
                {
                    if let (Some(version), Some(manifest)) =
                        (payload.package_version, payload.manifest_sha256)
                    {
                        if !version.trim().is_empty() && !manifest.trim().is_empty() {
                            skill_tasks.entry(payload.task_id).or_default().insert((
                                sanitize_metric_label(&payload.skill_name),
                                sanitize_metric_label_with(&version, &['+']),
                                sanitize_metric_label(&manifest),
                            ));
                        }
                    }
                }
            }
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
                    let provider = sanitize_metric_label(&payload.provider);
                    let model = sanitize_metric_label(&payload.model);
                    let entry = provider_models
                        .entry((provider.clone(), model.clone()))
                        .or_insert((0, 0));
                    entry.0 = entry.0.saturating_add(1);
                    entry.1 = entry.1.saturating_add(total);
                    let task_entry = task_usage
                        .entry(payload.task_id)
                        .or_default()
                        .entry((provider, model))
                        .or_insert(0);
                    *task_entry = task_entry.saturating_add(total);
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
                        let effective_scope = payload
                            .get("effective_scope")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        resolved.entry(id.to_owned()).or_insert_with(|| {
                            (event.recorded_at, decision, approval_state, effective_scope)
                        });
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
            }
            RuntimeEventKind::AssistantTurnInterrupted => {
                autonomy.turns_interrupted_or_cancelled =
                    autonomy.turns_interrupted_or_cancelled.saturating_add(1);
            }
            RuntimeEventKind::TurnCancelled => {
                autonomy.turns_interrupted_or_cancelled =
                    autonomy.turns_interrupted_or_cancelled.saturating_add(1);
                pause_reasons.user_cancel = pause_reasons.user_cancel.saturating_add(1);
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
    for (id, (responded_at, decision, approval_state, effective_scope)) in resolved.iter() {
        if let Some(required) = required_at.get(id) {
            let wait_ms = millis_between_saturating(*required, *responded_at);
            human.approval_wait_ms_total =
                human.approval_wait_ms_total.saturating_add(wait_ms);
            human.approval_wait_ms_max = human.approval_wait_ms_max.max(wait_ms);
            waits.push(wait_ms);
            match approval_decision_bucket(
                decision,
                approval_state.as_deref(),
                effective_scope.as_deref(),
            ) {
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
    }
    human.approval_wait_ms_p50 = median(&mut waits);
    let (turn_active_total_ms, turn_active_max_ms) = compute_turn_autonomy(&matching_events);
    autonomy.autonomous_active_ms_total = turn_active_total_ms;
    autonomy.max_continuous_autonomous_ms = turn_active_max_ms;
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

    let mut task_runs: BTreeMap<String, (u64, u64)> = BTreeMap::new();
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
                let entry = task_runs.entry(run.task_id.clone()).or_default();
                entry.0 = entry.0.saturating_add(1);
            }
            Some(ProgramOutcome::OutcomeUnknown) => {
                managed.outcome_unknown = managed.outcome_unknown.saturating_add(1);
                let entry = task_runs.entry(run.task_id.clone()).or_default();
                entry.1 = entry.1.saturating_add(1);
            }
            Some(_) => {
                let entry = task_runs.entry(run.task_id.clone()).or_default();
                entry.1 = entry.1.saturating_add(1);
            }
            None => {}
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
        if run.handle_id.is_some() {
            let elapsed = run.elapsed_ms.unwrap_or(0);
            autonomy.autonomous_active_ms_total = autonomy
                .autonomous_active_ms_total
                .saturating_add(elapsed);
            autonomy.max_continuous_autonomous_ms =
                autonomy.max_continuous_autonomous_ms.max(elapsed);
        }
    }

    #[derive(Default)]
    struct AttributionAccumulator {
        tasks: BTreeSet<String>,
        total_tokens: u64,
        program_runs_succeeded: u64,
        program_runs_failed_or_unknown: u64,
    }
    let mut attribution_rows: BTreeMap<
        (String, String, String, String, String),
        AttributionAccumulator,
    > = BTreeMap::new();
    for (task_id, skills) in &skill_tasks {
        let usage_entries = match task_usage.get(task_id) {
            Some(usage) if !usage.is_empty() => usage
                .iter()
                .map(|((provider, model), tokens)| {
                    (provider.clone(), model.clone(), *tokens)
                })
                .collect::<Vec<_>>(),
            _ => vec![("unknown".to_owned(), "unknown".to_owned(), 0u64)],
        };
        let (succeeded, failed_or_unknown) = task_runs.get(task_id).copied().unwrap_or((0, 0));
        for (skill_name, package_version, manifest_sha256) in skills {
            for (provider, model, tokens) in &usage_entries {
                let accumulator = attribution_rows
                    .entry((
                        skill_name.clone(),
                        package_version.clone(),
                        manifest_sha256.clone(),
                        provider.clone(),
                        model.clone(),
                    ))
                    .or_default();
                accumulator.tasks.insert(task_id.clone());
                accumulator.total_tokens = accumulator.total_tokens.saturating_add(*tokens);
                accumulator.program_runs_succeeded = accumulator
                    .program_runs_succeeded
                    .saturating_add(succeeded);
                accumulator.program_runs_failed_or_unknown = accumulator
                    .program_runs_failed_or_unknown
                    .saturating_add(failed_or_unknown);
            }
        }
    }
    let by_skill_version = attribution_rows
        .into_iter()
        .map(
            |(
                (skill_name, package_version, manifest_sha256, provider, model),
                accumulator,
            )| SkillVersionAttributionSummary {
                skill_name,
                package_version,
                manifest_sha256,
                provider,
                model,
                task_count: accumulator.tasks.len() as u64,
                total_tokens: accumulator.total_tokens,
                program_runs_succeeded: accumulator.program_runs_succeeded,
                program_runs_failed_or_unknown: accumulator.program_runs_failed_or_unknown,
            },
        )
        .collect();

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
        by_skill_version,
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

    fn resolved_payload(
        approval_request_id: &str,
        approval_state: &str,
        decision: &str,
        effective_scope: Option<&str>,
        note: &str,
    ) -> serde_json::Value {
        serde_json::to_value(zen_agent_domain::ApprovalResolvedPayload {
            approval_request_id: approval_request_id.to_owned(),
            task_id: "task_1".to_owned(),
            session_id: "11111111-1111-4111-8111-111111111111".to_owned(),
            turn_id: "turn_1".to_owned(),
            tool_call_id: "tool_1".to_owned(),
            approval_state: approval_state.to_owned(),
            expires_at: None,
            decision: decision.to_owned(),
            note: note.to_owned(),
            effective_scope: effective_scope.map(str::to_owned),
        })
        .expect("resolved payload")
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
                0,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::json!({"prompt_text": secret_prompt}),
                0,
            ),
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
                resolved_payload(
                    "approval_1",
                    "CONSUMED",
                    "CONSUMED",
                    Some("once"),
                    secret_output,
                ),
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
                resolved_payload(
                    "approval_2",
                    "CONSUMED",
                    "CONSUMED",
                    Some("session"),
                    secret_credential,
                ),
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
                    "assistant_text": secret_output
                }),
                90,
            ),
            event(
                &session_id,
                11,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::json!({"prompt_text": secret_prompt}),
                95,
            ),
            event(
                &session_id,
                12,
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
        assert_eq!(report.autonomy.autonomous_active_ms_total, 35_000);
        assert_eq!(report.autonomy.max_continuous_autonomous_ms, 30_000);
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
            _query: zen_agent_ports::SessionListQuery,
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
        let invalid = service
            .export_ops_metrics(OpsMetricsFilter {
                since: Some("not-a-timestamp".to_owned()),
                ..OpsMetricsFilter::default()
            })
            .await
            .expect_err("invalid since must fail closed");
        assert!(invalid.to_string().contains("ops_metrics.filter_invalid"));
        let reversed = service
            .export_ops_metrics(OpsMetricsFilter {
                since: Some("2026-12-17T00:00:00Z".to_owned()),
                until: Some("2026-12-01T00:00:00Z".to_owned()),
                ..OpsMetricsFilter::default()
            })
            .await
            .expect_err("since after until must fail closed");
        assert!(reversed.to_string().contains("ops_metrics.filter_invalid"));
        Ok(())
    }

    #[test]
    fn aggregates_skill_and_model_version_attribution_by_task_id() {
        let session_id = SessionId(Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap());
        let attach = |task_id: &str, version: &str, manifest: &str| {
            serde_json::json!({
                "task_id": task_id,
                "skill_name": "reviewer",
                "source": "session_confirmed",
                "package_version": version,
                "manifest_sha256": manifest,
            })
        };
        let events = vec![
            event(
                &session_id,
                0,
                RuntimeEventKind::SkillContextAttached,
                attach("task_1", "0.8.0", "sha256:aaa"),
                0,
            ),
            event(
                &session_id,
                1,
                RuntimeEventKind::ProviderUsageRecorded,
                serde_json::json!({
                    "task_id": "task_1",
                    "provider": "p1",
                    "model": "m1",
                    "input_tokens": 1000,
                    "output_tokens": 200,
                }),
                1,
            ),
            event(
                &session_id,
                2,
                RuntimeEventKind::SkillContextAttached,
                attach("task_2", "0.9.0+build.7", "sha256:bbb"),
                2,
            ),
            event(
                &session_id,
                3,
                RuntimeEventKind::ProviderUsageRecorded,
                serde_json::json!({
                    "task_id": "task_2",
                    "provider": "p1",
                    "model": "m2",
                    "total_tokens": 800,
                }),
                3,
            ),
        ];
        let mut task_1_run = run_record(
            "run_1",
            ProgramSubcommandClass::Read,
            ProgramRunState::Finished,
            Some(ProgramOutcome::Succeeded),
            None,
            Some(10),
        );
        task_1_run.task_id = "task_1".to_owned();
        let mut task_2_run = run_record(
            "run_2",
            ProgramSubcommandClass::Read,
            ProgramRunState::Finished,
            Some(ProgramOutcome::OutcomeUnknown),
            None,
            Some(20),
        );
        task_2_run.task_id = "task_2".to_owned();

        let report = compute_ops_metrics(
            &events,
            &[task_1_run, task_2_run],
            OpsMetricsFilter::default(),
            OffsetDateTime::now_utc(),
        );
        assert_eq!(report.by_skill_version.len(), 2);
        let first = &report.by_skill_version[0];
        assert_eq!(first.skill_name, "reviewer");
        assert_eq!(first.package_version, "0.8.0");
        assert_eq!(first.manifest_sha256, "sha256:aaa");
        assert_eq!(first.provider, "p1");
        assert_eq!(first.model, "m1");
        assert_eq!(first.task_count, 1);
        assert_eq!(first.total_tokens, 1200);
        assert_eq!(first.program_runs_succeeded, 1);
        assert_eq!(first.program_runs_failed_or_unknown, 0);
        let second = &report.by_skill_version[1];
        assert_eq!(second.skill_name, "reviewer");
        assert_eq!(second.package_version, "0.9.0+build.7");
        assert_eq!(second.manifest_sha256, "sha256:bbb");
        assert_eq!(second.provider, "p1");
        assert_eq!(second.model, "m2");
        assert_eq!(second.task_count, 1);
        assert_eq!(second.total_tokens, 800);
        assert_eq!(second.program_runs_succeeded, 0);
        assert_eq!(second.program_runs_failed_or_unknown, 1);

        let duplicate_events = vec![
            event(
                &session_id,
                0,
                RuntimeEventKind::SkillContextAttached,
                attach("task_1", "0.8.0", "sha256:aaa"),
                0,
            ),
            event(
                &session_id,
                1,
                RuntimeEventKind::SkillContextAttached,
                attach("task_1", "0.8.0", "sha256:aaa"),
                1,
            ),
        ];
        let deduplicated = compute_ops_metrics(
            &duplicate_events,
            &[],
            OpsMetricsFilter::default(),
            OffsetDateTime::now_utc(),
        );
        assert_eq!(deduplicated.by_skill_version.len(), 1);
        assert_eq!(deduplicated.by_skill_version[0].task_count, 1);
        assert_eq!(deduplicated.by_skill_version[0].total_tokens, 0);

        let empty = compute_ops_metrics(
            &[],
            &[],
            OpsMetricsFilter::default(),
            OffsetDateTime::now_utc(),
        );
        assert!(empty.by_skill_version.is_empty());
        let serialized = serde_json::to_string(&empty).expect("json");
        assert!(!serialized.contains("by_skill_version"), "{serialized}");
    }

    #[test]
    fn attributes_multiple_skills_and_models_and_ignores_legacy_or_unfinished_evidence() {
        let session_id = SessionId(Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap());
        let attach = |task_id: &str, skill_name: &str, version: &str, manifest: &str| {
            serde_json::json!({
                "task_id": task_id,
                "skill_name": skill_name,
                "source": "session_confirmed",
                "package_version": version,
                "manifest_sha256": manifest,
            })
        };
        let events = vec![
            event(
                &session_id,
                0,
                RuntimeEventKind::SkillContextAttached,
                attach("task_1", "skill-a", "1.0.0", "sha256:aaa"),
                0,
            ),
            event(
                &session_id,
                1,
                RuntimeEventKind::SkillContextAttached,
                attach("task_1", "skill-b", "1.0.0", "sha256:bbb"),
                1,
            ),
            event(
                &session_id,
                2,
                RuntimeEventKind::ProviderUsageRecorded,
                serde_json::json!({
                    "task_id": "task_1",
                    "provider": "p1",
                    "model": "m1",
                    "total_tokens": 100,
                }),
                2,
            ),
            event(
                &session_id,
                3,
                RuntimeEventKind::ProviderUsageRecorded,
                serde_json::json!({
                    "task_id": "task_1",
                    "provider": "p2",
                    "model": "m2",
                    "total_tokens": 200,
                }),
                3,
            ),
            event(
                &session_id,
                4,
                RuntimeEventKind::SkillContextAttached,
                serde_json::json!({
                    "task_id": "task_legacy",
                    "skill_name": "skill-legacy",
                    "source": "session_confirmed",
                }),
                4,
            ),
        ];
        let mut unfinished = run_record(
            "run_unfinished",
            ProgramSubcommandClass::Read,
            ProgramRunState::Running,
            None,
            None,
            None,
        );
        unfinished.task_id = "task_1".to_owned();
        let report = compute_ops_metrics(
            &events,
            &[unfinished],
            OpsMetricsFilter::default(),
            OffsetDateTime::now_utc(),
        );
        assert_eq!(report.by_skill_version.len(), 4);
        for row in &report.by_skill_version {
            assert_eq!(row.task_count, 1);
            assert_eq!(row.program_runs_succeeded, 0);
            assert_eq!(row.program_runs_failed_or_unknown, 0);
            match (row.skill_name.as_str(), row.provider.as_str()) {
                ("skill-a" | "skill-b", "p1") => {
                    assert_eq!(row.model, "m1");
                    assert_eq!(row.total_tokens, 100);
                }
                ("skill-a" | "skill-b", "p2") => {
                    assert_eq!(row.model, "m2");
                    assert_eq!(row.total_tokens, 200);
                }
                other => panic!("unexpected attribution row: {other:?}"),
            }
            assert_ne!(row.skill_name, "skill-legacy");
        }
    }
}
