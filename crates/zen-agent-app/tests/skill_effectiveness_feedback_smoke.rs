use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use zen_agent_app::{
    AttachmentDecisionFact, AttributedSkill, AutomaticRecordingDisposition,
    ExplicitSkillFeedbackChoice, OutcomeAttributionSkipReason, RecommendationEmittedFact,
    SelectionSucceededFact, SkillEffectivenessLearningService, TerminalOutcomeFact,
    SkillFeedbackDiagnostic, SkillFeedbackDiagnosticKind, SkillFeedbackDiagnostics,
    SkillFeedbackFailureCategory, SkillFeedbackOperation, SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillEffectivenessFeedbackSnapshot, SkillEffectivenessPosture,
    SkillEffectivenessSnapshotInput, SkillFeedbackSignalKind, SkillReasonCode, SkillTerminalOutcome,
    ValidatedSkillFeedbackSignal,
};
use zen_agent_ports::{
    ApplySkillFeedbackSignalResult, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus,
};

#[derive(Debug)]
struct CapturingFeedbackStore {
    captured: Mutex<Vec<ValidatedSkillFeedbackSignal>>,
    seen: Mutex<HashSet<String>>,
    fail: bool,
}

impl CapturingFeedbackStore {
    fn working() -> Arc<Self> {
        Arc::new(Self {
            captured: Mutex::new(Vec::new()),
            seen: Mutex::new(HashSet::new()),
            fail: false,
        })
    }

    fn failing() -> Arc<Self> {
        Arc::new(Self {
            captured: Mutex::new(Vec::new()),
            seen: Mutex::new(HashSet::new()),
            fail: true,
        })
    }

    fn captured(&self) -> Vec<ValidatedSkillFeedbackSignal> {
        self.captured.lock().unwrap().clone()
    }
}

#[async_trait]
impl SkillEffectivenessFeedbackStorePort for CapturingFeedbackStore {
    async fn apply_skill_feedback_signal(
        &self,
        signal: ValidatedSkillFeedbackSignal,
    ) -> Result<ApplySkillFeedbackSignalResult> {
        if self.fail {
            return Err(anyhow!("feedback store unavailable"));
        }
        let duplicate = !self
            .seen
            .lock()
            .unwrap()
            .insert(signal.idempotency_key().to_owned());
        self.captured.lock().unwrap().push(signal.clone());
        Ok(ApplySkillFeedbackSignalResult {
            status: if duplicate {
                SkillFeedbackApplyStatus::Duplicate
            } else {
                SkillFeedbackApplyStatus::Applied
            },
            stable_snapshot: empty_snapshot(signal.stable_skill_name(), None),
            version_snapshot: signal.lifecycle_version_id().map(|version| {
                empty_snapshot(signal.stable_skill_name(), Some(version.to_owned()))
            }),
        })
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        _query: SkillEffectivenessFeedbackQuery,
    ) -> Result<Option<SkillEffectivenessFeedbackSnapshot>> {
        Ok(None)
    }
}

fn empty_snapshot(
    stable_skill_name: &str,
    lifecycle_version_id: Option<String>,
) -> SkillEffectivenessFeedbackSnapshot {
    SkillEffectivenessFeedbackSnapshot::new(SkillEffectivenessSnapshotInput {
        stable_skill_name: stable_skill_name.to_owned(),
        lifecycle_version_id,
        generated_at: OffsetDateTime::UNIX_EPOCH,
        recommended_count: 0,
        selected_count: 0,
        attached_count: 0,
        skipped_reason_histogram: Vec::new(),
        succeeded_outcome_count: 0,
        failed_outcome_count: 0,
        helpful_count: 0,
        unhelpful_count: 0,
        needs_review_count: 0,
        posture: SkillEffectivenessPosture::InsufficientData,
        reason_codes: Vec::new(),
        next_action: SkillActionReasonCode::GatherEffectivenessEvidence,
        latest_positive_evidence: Vec::new(),
        latest_negative_evidence: Vec::new(),
    })
    .unwrap()
}

#[test]
fn contract_explicit_choice_is_closed_to_three_operator_values() {
    fn code(choice: ExplicitSkillFeedbackChoice) -> &'static str {
        match choice {
            ExplicitSkillFeedbackChoice::Helpful => "helpful",
            ExplicitSkillFeedbackChoice::Unhelpful => "unhelpful",
            ExplicitSkillFeedbackChoice::NeedsReview => "needs-review",
        }
    }

    assert_eq!(code(ExplicitSkillFeedbackChoice::Helpful), "helpful");
    assert_eq!(code(ExplicitSkillFeedbackChoice::Unhelpful), "unhelpful");
    assert_eq!(
        code(ExplicitSkillFeedbackChoice::NeedsReview),
        "needs-review"
    );
}

#[test]
fn diagnostics_keep_latest_128_without_raw_payload_fields() {
    let diagnostics = SkillFeedbackDiagnostics::new();
    for sequence in 0..129 {
        diagnostics.record(SkillFeedbackDiagnostic::recording_failed(
            OffsetDateTime::UNIX_EPOCH,
            SkillFeedbackOperation::Recommendation,
            "workspace-main",
            Some("skill.rust"),
            SkillFeedbackFailureCategory::StoreUnavailable,
            sequence,
        ));
    }

    let snapshot = diagnostics.snapshot();
    assert_eq!(snapshot.len(), SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY);
    assert_eq!(snapshot.first().unwrap().sequence, 1);
    assert_eq!(snapshot.last().unwrap().sequence, 128);
}

#[tokio::test]
async fn automatic_recommendation_is_deterministic_and_stable_only() {
    let store = CapturingFeedbackStore::working();
    let service = SkillEffectivenessLearningService::new(store.clone());
    let fact = RecommendationEmittedFact {
        workspace_id: "workspace-main".into(),
        recommendation_id: "recommendation-1".into(),
        stable_skill_name: "skill.rust".into(),
        occurred_at: OffsetDateTime::UNIX_EPOCH,
    };

    assert_eq!(
        service.record_recommendation(fact.clone()).await,
        AutomaticRecordingDisposition::Applied
    );
    assert_eq!(
        service.record_recommendation(fact).await,
        AutomaticRecordingDisposition::Duplicate
    );
    let captured = store.captured();
    assert_eq!(
        captured[0].idempotency_key(),
        "feedback:recommendation:recommendation-1:skill.rust"
    );
    assert_eq!(captured[0].lifecycle_version_id(), None);
    assert_eq!(captured[0].signal_kind(), &SkillFeedbackSignalKind::Recommended);
}

#[tokio::test]
async fn automatic_selection_attachment_and_skip_preserve_typed_facts() {
    let store = CapturingFeedbackStore::working();
    let service = SkillEffectivenessLearningService::new(store.clone());

    assert_eq!(
        service
            .record_selection(SelectionSucceededFact {
                workspace_id: "workspace-main".into(),
                mutation_id: "mutation-1".into(),
                stable_skill_name: "skill.rust".into(),
                lifecycle_version_id: Some("version-1".into()),
                occurred_at: OffsetDateTime::UNIX_EPOCH,
            })
            .await,
        AutomaticRecordingDisposition::Applied
    );
    assert_eq!(
        service
            .record_attachment_decision(AttachmentDecisionFact::Attached {
                workspace_id: "workspace-main".into(),
                decision_id: "decision-1".into(),
                stable_skill_name: "skill.rust".into(),
                lifecycle_version_id: Some("version-1".into()),
                session_id: "session-1".into(),
                task_id: Some("task-1".into()),
                occurred_at: OffsetDateTime::UNIX_EPOCH,
            })
            .await,
        AutomaticRecordingDisposition::Applied
    );
    assert_eq!(
        service
            .record_attachment_decision(AttachmentDecisionFact::Skipped {
                workspace_id: "workspace-main".into(),
                decision_id: "decision-2".into(),
                stable_skill_name: "skill.python".into(),
                lifecycle_version_id: None,
                session_id: "session-1".into(),
                task_id: Some("task-1".into()),
                reason_code: SkillReasonCode::SetupRequired,
                occurred_at: OffsetDateTime::UNIX_EPOCH,
            })
            .await,
        AutomaticRecordingDisposition::Applied
    );

    let captured = store.captured();
    assert_eq!(captured[0].signal_kind(), &SkillFeedbackSignalKind::Selected);
    assert_eq!(captured[0].lifecycle_version_id(), Some("version-1"));
    assert_eq!(captured[1].signal_kind(), &SkillFeedbackSignalKind::Attached);
    assert_eq!(captured[2].signal_kind(), &SkillFeedbackSignalKind::Skipped);
    assert_eq!(captured[2].reason_code(), Some(&SkillReasonCode::SetupRequired));
}

#[tokio::test]
async fn automatic_store_failure_is_diagnostic_and_non_failing() {
    let store = CapturingFeedbackStore::failing();
    let service = SkillEffectivenessLearningService::new(store);

    assert_eq!(
        service
            .record_recommendation(RecommendationEmittedFact {
                workspace_id: "workspace-main".into(),
                recommendation_id: "recommendation-1".into(),
                stable_skill_name: "skill.rust".into(),
                occurred_at: OffsetDateTime::UNIX_EPOCH,
            })
            .await,
        AutomaticRecordingDisposition::FailedDiagnostically
    );
    let diagnostics = service.diagnostics();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].kind,
        SkillFeedbackDiagnosticKind::RecordingFailed(
            SkillFeedbackFailureCategory::StoreUnavailable
        )
    );
}

#[tokio::test]
async fn attribution_single_skill_preserves_version_for_success_and_failure() {
    let store = CapturingFeedbackStore::working();
    let service = SkillEffectivenessLearningService::new(store.clone());
    for (task_id, outcome) in [
        ("task-1", SkillTerminalOutcome::Succeeded),
        ("task-2", SkillTerminalOutcome::Failed),
    ] {
        assert_eq!(
            service
                .record_terminal_outcome(TerminalOutcomeFact {
                    workspace_id: "workspace-main".into(),
                    task_id: task_id.into(),
                    session_id: Some("session-1".into()),
                    attached_skills: vec![AttributedSkill {
                        stable_skill_name: "skill.rust".into(),
                        lifecycle_version_id: Some("version-1".into()),
                    }],
                    outcome,
                    occurred_at: OffsetDateTime::UNIX_EPOCH,
                })
                .await,
            AutomaticRecordingDisposition::Applied
        );
    }
    let captured = store.captured();
    assert_eq!(captured[0].signal_kind(), &SkillFeedbackSignalKind::TaskSucceeded);
    assert_eq!(captured[1].signal_kind(), &SkillFeedbackSignalKind::TaskFailed);
    assert!(captured
        .iter()
        .all(|signal| signal.lifecycle_version_id() == Some("version-1")));
}

#[tokio::test]
async fn attribution_non_attributed_outcomes_are_typed_skips_without_store_writes() {
    let cases = [
        (
            Vec::new(),
            SkillTerminalOutcome::Succeeded,
            OutcomeAttributionSkipReason::NoAttachedSkill,
        ),
        (
            vec![
                AttributedSkill {
                    stable_skill_name: "skill.rust".into(),
                    lifecycle_version_id: None,
                },
                AttributedSkill {
                    stable_skill_name: "skill.python".into(),
                    lifecycle_version_id: None,
                },
            ],
            SkillTerminalOutcome::Succeeded,
            OutcomeAttributionSkipReason::AmbiguousMultipleSkills,
        ),
        (
            vec![AttributedSkill {
                stable_skill_name: "invalid skill".into(),
                lifecycle_version_id: None,
            }],
            SkillTerminalOutcome::Succeeded,
            OutcomeAttributionSkipReason::InvalidAttachedSkillName,
        ),
        (
            vec![AttributedSkill {
                stable_skill_name: "skill.rust".into(),
                lifecycle_version_id: None,
            }],
            SkillTerminalOutcome::Other("cancelled".into()),
            OutcomeAttributionSkipReason::UnsupportedOutcome,
        ),
    ];

    for (index, (attached_skills, outcome, expected_reason)) in cases.into_iter().enumerate() {
        let store = CapturingFeedbackStore::working();
        let service = SkillEffectivenessLearningService::new(store.clone());
        assert_eq!(
            service
                .record_terminal_outcome(TerminalOutcomeFact {
                    workspace_id: "workspace-main".into(),
                    task_id: format!("task-{index}"),
                    session_id: Some("session-1".into()),
                    attached_skills,
                    outcome,
                    occurred_at: OffsetDateTime::UNIX_EPOCH,
                })
                .await,
            AutomaticRecordingDisposition::Skipped
        );
        assert!(store.captured().is_empty());
        assert_eq!(
            service.diagnostics()[0].kind,
            SkillFeedbackDiagnosticKind::OutcomeAttributionSkipped(expected_reason)
        );
    }
}
