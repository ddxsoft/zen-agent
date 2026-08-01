use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{SessionId, SkillAttachmentProposalId, SkillAttachmentProposalStatus};
use zen_agent_ports::{
    CleanupSessionSkillProposalEvent, CleanupSessionSkillProposalsOutcome,
    CleanupSessionSkillProposalsRequest, SessionSkillMetricReasonCount, SessionSkillMetricsQuery,
    SessionSkillMetricsRollup, SessionSkillOperationsStorePort, SessionSkillStoreCounts,
    MAX_SESSION_SKILL_METRIC_EVENTS, MAX_SESSION_SKILL_REASON_BUCKETS,
};

#[derive(Clone, Default)]
struct FakeOperationsStore;

#[async_trait]
impl SessionSkillOperationsStorePort for FakeOperationsStore {
    async fn inspect_session_skill_store(
        &self,
        _now: OffsetDateTime,
    ) -> Result<SessionSkillStoreCounts> {
        Ok(empty_counts())
    }

    async fn cleanup_session_skill_proposals(
        &self,
        _request: CleanupSessionSkillProposalsRequest,
    ) -> Result<CleanupSessionSkillProposalsOutcome> {
        Ok(CleanupSessionSkillProposalsOutcome {
            expired: Vec::new(),
            deleted_terminal_count: 0,
            skipped_referenced_count: 0,
            has_more: false,
        })
    }

    async fn load_session_skill_metrics(
        &self,
        query: SessionSkillMetricsQuery,
    ) -> Result<SessionSkillMetricsRollup> {
        let mut rollup = empty_rollup(query.window_started_at, query.generated_at);
        rollup.reason_histogram = vec![SessionSkillMetricReasonCount {
            reason_code: "skill.test".to_owned(),
            count: 1,
        }];
        Ok(rollup)
    }
}

#[tokio::test]
async fn operations_port_exposes_bounded_aggregate_shapes() -> Result<()> {
    assert_eq!(MAX_SESSION_SKILL_METRIC_EVENTS, 4_096);
    assert_eq!(MAX_SESSION_SKILL_REASON_BUCKETS, 32);

    let now = OffsetDateTime::now_utc();
    let store: &dyn SessionSkillOperationsStorePort = &FakeOperationsStore;
    let counts = store.inspect_session_skill_store(now).await?;
    assert_eq!(counts, empty_counts());

    let rollup = store
        .load_session_skill_metrics(SessionSkillMetricsQuery {
            window_started_at: now - Duration::hours(24),
            generated_at: now,
            event_limit: MAX_SESSION_SKILL_METRIC_EVENTS,
        })
        .await?;
    assert_eq!(rollup.reason_histogram.len(), 1);
    assert_eq!(rollup.reason_histogram[0].reason_code, "skill.test");
    let event = CleanupSessionSkillProposalEvent {
        session_id: SessionId(Uuid::new_v4()),
        proposal_id: SkillAttachmentProposalId(Uuid::new_v4()),
        status: SkillAttachmentProposalStatus::Expired,
    };
    assert_eq!(event.status, SkillAttachmentProposalStatus::Expired);
    Ok(())
}

fn empty_counts() -> SessionSkillStoreCounts {
    SessionSkillStoreCounts {
        proposal_count: 0,
        pending_count: 0,
        expired_pending_count: 0,
        accepted_count: 0,
        rejected_count: 0,
        expired_count: 0,
        stale_count: 0,
        superseded_count: 0,
        session_state_count: 0,
        active_attachment_count: 0,
    }
}

fn empty_rollup(
    window_started_at: OffsetDateTime,
    generated_at: OffsetDateTime,
) -> SessionSkillMetricsRollup {
    SessionSkillMetricsRollup {
        window_started_at,
        generated_at,
        recommendation_viewed_count: 0,
        previewed_count: 0,
        proposed_count: 0,
        confirmed_count: 0,
        rejected_count: 0,
        expired_count: 0,
        stale_count: 0,
        direct_attach_count: 0,
        proposal_attach_count: 0,
        detach_count: 0,
        restored_active_session_count: 0,
        legacy_override_count: 0,
        stale_attachment_skip_count: 0,
        preview_output_bytes: 0,
        prompt_index_bytes: 0,
        reason_histogram: Vec::new(),
        inspected_event_count: 0,
        decode_failure_count: 0,
        truncated: false,
    }
}

#[test]
fn cleanup_request_enforces_time_and_batch_bounds() {
    let now = OffsetDateTime::now_utc();
    assert!(CleanupSessionSkillProposalsRequest::new(now, now - Duration::days(7), 1).is_ok());
    assert!(CleanupSessionSkillProposalsRequest::new(now, now - Duration::days(7), 100).is_ok());
    assert!(CleanupSessionSkillProposalsRequest::new(now, now, 0).is_err());
    assert!(CleanupSessionSkillProposalsRequest::new(now, now, 101).is_err());
    assert!(CleanupSessionSkillProposalsRequest::new(now, now + Duration::seconds(1), 1).is_err());
}
