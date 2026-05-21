use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{ReadinessCheckCategory, ReadinessSideEffectMode, ReadinessState};

use super::snapshot::{ReadinessCheckSnapshot, ReadinessSnapshot, ReadinessSummarySnapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasicReadinessInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub session_found: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessBuildInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub checks: Vec<ReadinessCheckSnapshot>,
}

pub fn build_basic_readiness_snapshot(input: BasicReadinessInput) -> Result<ReadinessSnapshot> {
    let check = foundation_check(&input)?;
    build_readiness_snapshot(ReadinessBuildInput {
        workspace_id: input.workspace_id,
        session_id: input.session_id,
        checks: vec![check],
    })
}

pub fn build_readiness_snapshot(input: ReadinessBuildInput) -> Result<ReadinessSnapshot> {
    let summary = summarize_checks(&input.checks);
    let overall_state = overall_state(&summary);
    let next_actions = input
        .checks
        .iter()
        .filter_map(|check| check.next_action.clone())
        .collect::<Vec<_>>();

    Ok(ReadinessSnapshot {
        snapshot_id: Uuid::new_v4().to_string(),
        generated_at: OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        workspace_id: input.workspace_id,
        session_id: input.session_id,
        overall_state: overall_state.as_str().to_owned(),
        checks: input.checks,
        summary,
        next_actions,
        side_effects: ReadinessSideEffectMode::None.as_str().to_owned(),
    })
}

pub fn readiness_check(
    check_id: impl Into<String>,
    category: ReadinessCheckCategory,
    state: ReadinessState,
    reason_code: impl Into<String>,
    message: impl Into<String>,
    evidence: serde_json::Value,
    next_action: Option<String>,
) -> ReadinessCheckSnapshot {
    ReadinessCheckSnapshot {
        check_id: check_id.into(),
        category: category.as_str().to_owned(),
        state: state.as_str().to_owned(),
        reason_code: reason_code.into(),
        message: message.into(),
        evidence_json: evidence.to_string(),
        next_action,
    }
}

fn foundation_check(input: &BasicReadinessInput) -> Result<ReadinessCheckSnapshot> {
    let (state, reason_code, message, next_action) = match input.session_found {
        Some(false) => (
            ReadinessState::Blocked,
            "readiness.foundation.session_not_found",
            "requested session was not found",
            Some("Start a session or pass an existing session_id.".to_owned()),
        ),
        Some(true) => (
            ReadinessState::Ready,
            "readiness.foundation.session_loaded",
            "requested session was loaded without runtime side effects",
            None,
        ),
        None => (
            ReadinessState::Ready,
            "readiness.foundation.ready",
            "readiness snapshot foundation is available",
            None,
        ),
    };

    Ok(readiness_check(
        "foundation.snapshot",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        message,
        serde_json::json!({
            "session_requested": input.session_id.is_some(),
            "session_found": input.session_found,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    ))
}

fn summarize_checks(checks: &[ReadinessCheckSnapshot]) -> ReadinessSummarySnapshot {
    let mut summary = ReadinessSummarySnapshot::default();
    for check in checks {
        match check.state.as_str() {
            "ready" => summary.ready_count += 1,
            "warning" => summary.warning_count += 1,
            "blocked" => summary.blocked_count += 1,
            _ => {}
        }
    }
    summary
}

fn overall_state(summary: &ReadinessSummarySnapshot) -> ReadinessState {
    if summary.blocked_count > 0 {
        ReadinessState::Blocked
    } else if summary.warning_count > 0 {
        ReadinessState::Warning
    } else {
        ReadinessState::Ready
    }
}
