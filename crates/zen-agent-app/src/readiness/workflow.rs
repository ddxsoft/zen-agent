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

pub fn build_basic_readiness_snapshot(input: BasicReadinessInput) -> Result<ReadinessSnapshot> {
    let check = foundation_check(&input)?;
    let summary = summarize_checks(std::slice::from_ref(&check));
    let overall_state = overall_state(&summary);
    let next_actions = check.next_action.clone().into_iter().collect::<Vec<_>>();

    Ok(ReadinessSnapshot {
        snapshot_id: Uuid::new_v4().to_string(),
        generated_at: OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        workspace_id: input.workspace_id,
        session_id: input.session_id,
        overall_state: overall_state.as_str().to_owned(),
        checks: vec![check],
        summary,
        next_actions,
        side_effects: ReadinessSideEffectMode::None.as_str().to_owned(),
    })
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

    Ok(ReadinessCheckSnapshot {
        check_id: "foundation.snapshot".to_owned(),
        category: ReadinessCheckCategory::Diagnostics.as_str().to_owned(),
        state: state.as_str().to_owned(),
        reason_code: reason_code.to_owned(),
        message: message.to_owned(),
        evidence_json: serde_json::json!({
            "session_requested": input.session_id.is_some(),
            "session_found": input.session_found,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        })
        .to_string(),
        next_action,
    })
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
