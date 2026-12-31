use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use zen_agent_adapters::{SqliteRuntimeStateStore, StaticExtensionCatalog};
use zen_agent_app::{
    AttachmentDecisionFact, AttributedSkill, AutomaticRecordingDisposition,
    ExplicitSkillFeedbackChoice, ExplicitSkillFeedbackError, ExplicitSkillFeedbackRequest,
    GetSkillEffectivenessFeedbackRequest, OutcomeAttributionSkipReason, RecommendationEmittedFact,
    SelectionSucceededFact, SkillEffectivenessFeedbackReadError, SkillEffectivenessLearningService,
    SkillFeedbackDiagnostic, SkillFeedbackDiagnosticKind, SkillFeedbackDiagnostics,
    SkillFeedbackFailureCategory, SkillFeedbackOperation, TerminalOutcomeFact,
    SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillEffectivenessFeedbackSnapshot, SkillEffectivenessPosture,
    SkillEffectivenessSnapshotInput, SkillFeedbackSignalKind, SkillReasonCode,
    SkillTerminalOutcome, ValidatedSkillFeedbackSignal,
};
use zen_agent_ports::{
    ApplySkillFeedbackSignalResult, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus,
};

fn app_source(relative: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(relative),
    )
    .unwrap()
}

#[test]
fn owning_boundary_recommendation_and_selection_record_after_primary_success() {
    let extensions = app_source("app/services/extensions.rs");
    let learning = app_source("app/services/learning.rs");
    assert!(extensions.contains("record_recommendation"));
    assert!(
        extensions.find("evaluate_skill_recommendations").unwrap()
            < extensions.find("record_recommendation").unwrap()
    );
    assert!(learning.contains("record_selection"));
    assert!(
        learning.find("set_active_skill_version").unwrap()
            < learning.find("record_selection").unwrap()
    );
}

#[test]
fn owning_boundary_attachment_and_terminal_use_factual_context() {
    let session_skills = app_source("app/services/extensions/session_skills.rs");
    let learning = app_source("app/services/learning.rs");
    assert!(session_skills.contains("record_attachment_decision"));
    assert!(session_skills.contains("record_selection"));
    assert!(learning.contains("record_terminal_outcome"));
    assert!(learning.contains("RuntimeEventKind::SkillContextAttached"));
}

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
    assert_eq!(
        captured[0].signal_kind(),
        &SkillFeedbackSignalKind::Recommended
    );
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
    assert_eq!(
        captured[0].signal_kind(),
        &SkillFeedbackSignalKind::Selected
    );
    assert_eq!(captured[0].lifecycle_version_id(), Some("version-1"));
    assert_eq!(
        captured[1].signal_kind(),
        &SkillFeedbackSignalKind::Attached
    );
    assert_eq!(captured[2].signal_kind(), &SkillFeedbackSignalKind::Skipped);
    assert_eq!(
        captured[2].reason_code(),
        Some(&SkillReasonCode::SetupRequired)
    );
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
    assert_eq!(
        captured[0].signal_kind(),
        &SkillFeedbackSignalKind::TaskSucceeded
    );
    assert_eq!(
        captured[1].signal_kind(),
        &SkillFeedbackSignalKind::TaskFailed
    );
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

async fn explicit_service(
    feedback_store: Arc<CapturingFeedbackStore>,
) -> SkillEffectivenessLearningService {
    let registry = Arc::new(
        SqliteRuntimeStateStore::connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    SkillEffectivenessLearningService::with_skill_sources(
        feedback_store,
        Arc::new(StaticExtensionCatalog::for_p5_m1()),
        registry,
    )
}

fn explicit_request(
    request_id: &str,
    choice: ExplicitSkillFeedbackChoice,
) -> ExplicitSkillFeedbackRequest {
    ExplicitSkillFeedbackRequest {
        workspace_id: "workspace-main".into(),
        request_id: request_id.into(),
        stable_skill_name: "skill.safe-execution".into(),
        lifecycle_version_id: None,
        session_id: Some("session-1".into()),
        task_id: Some("task-1".into()),
        choice,
        occurred_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[tokio::test]
async fn explicit_three_choices_are_strict_idempotent_signals() {
    let store = CapturingFeedbackStore::working();
    let service = explicit_service(store.clone()).await;
    for (index, (choice, expected)) in [
        (
            ExplicitSkillFeedbackChoice::Helpful,
            SkillFeedbackSignalKind::OperatorHelpful,
        ),
        (
            ExplicitSkillFeedbackChoice::Unhelpful,
            SkillFeedbackSignalKind::OperatorUnhelpful,
        ),
        (
            ExplicitSkillFeedbackChoice::NeedsReview,
            SkillFeedbackSignalKind::OperatorNeedsReview,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = format!("request-{index}");
        let result = service
            .record_explicit_feedback(explicit_request(&request_id, choice))
            .await
            .unwrap();
        assert_eq!(result.status, SkillFeedbackApplyStatus::Applied);
        let signal = store.captured().last().unwrap().clone();
        assert_eq!(signal.signal_kind(), &expected);
        assert_eq!(
            signal.idempotency_key(),
            format!("feedback:explicit:{request_id}")
        );
    }
    let request = explicit_request("request-duplicate", ExplicitSkillFeedbackChoice::Helpful);
    assert_eq!(
        service
            .record_explicit_feedback(request.clone())
            .await
            .unwrap()
            .status,
        SkillFeedbackApplyStatus::Applied
    );
    assert_eq!(
        service
            .record_explicit_feedback(request)
            .await
            .unwrap()
            .status,
        SkillFeedbackApplyStatus::Duplicate
    );
}

#[tokio::test]
async fn explicit_unknown_and_invalid_requests_return_strict_errors() {
    let service = explicit_service(CapturingFeedbackStore::working()).await;
    let mut unknown = explicit_request("request-unknown", ExplicitSkillFeedbackChoice::Helpful);
    unknown.stable_skill_name = "skill.unknown".into();
    assert!(matches!(
        service.record_explicit_feedback(unknown).await,
        Err(ExplicitSkillFeedbackError::NotFound { .. })
    ));

    let mut invalid = explicit_request("invalid request", ExplicitSkillFeedbackChoice::Helpful);
    invalid.workspace_id = "invalid workspace".into();
    assert!(matches!(
        service.record_explicit_feedback(invalid).await,
        Err(ExplicitSkillFeedbackError::Validation(_))
    ));
}

#[tokio::test]
async fn explicit_store_failure_is_returned_without_automatic_diagnostic() {
    let service = explicit_service(CapturingFeedbackStore::failing()).await;
    assert!(matches!(
        service
            .record_explicit_feedback(explicit_request(
                "request-fail",
                ExplicitSkillFeedbackChoice::NeedsReview,
            ))
            .await,
        Err(ExplicitSkillFeedbackError::Storage(_))
    ));
    assert!(service.diagnostics().is_empty());
}

#[tokio::test]
async fn composition_runtime_shares_sqlite_backed_explicit_feedback_recorder() {
    let context = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build()
        .await
        .unwrap();
    let result = context
        .app
        .learning()
        .record_explicit_skill_feedback(explicit_request(
            "runtime-request-1",
            ExplicitSkillFeedbackChoice::Helpful,
        ))
        .await
        .unwrap();
    assert_eq!(result.status, SkillFeedbackApplyStatus::Applied);
    assert!(context
        .app
        .learning()
        .inspect_skill_feedback_diagnostics()
        .is_empty());
}

#[derive(Debug)]
struct QueryFeedbackStore {
    snapshot: Option<SkillEffectivenessFeedbackSnapshot>,
    fail: bool,
}

#[async_trait]
impl SkillEffectivenessFeedbackStorePort for QueryFeedbackStore {
    async fn apply_skill_feedback_signal(
        &self,
        _signal: ValidatedSkillFeedbackSignal,
    ) -> Result<ApplySkillFeedbackSignalResult> {
        Err(anyhow!("query-only feedback store"))
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        _query: SkillEffectivenessFeedbackQuery,
    ) -> Result<Option<SkillEffectivenessFeedbackSnapshot>> {
        if self.fail {
            Err(anyhow!("feedback store unavailable"))
        } else {
            Ok(self.snapshot.clone())
        }
    }
}

fn feedback_summary_request(stable_skill_name: &str) -> GetSkillEffectivenessFeedbackRequest {
    GetSkillEffectivenessFeedbackRequest {
        workspace_id: "workspace-main".into(),
        stable_skill_name: stable_skill_name.into(),
        lifecycle_version_id: None,
        generated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[tokio::test]
async fn feedback_summary_returns_store_owned_snapshot() {
    let mut snapshot = empty_snapshot("skill.safe-execution", None);
    snapshot.helpful_count = 1;
    snapshot.sample_count = 1;
    let service = SkillEffectivenessLearningService::new(Arc::new(QueryFeedbackStore {
        snapshot: Some(snapshot),
        fail: false,
    }));

    let result = service
        .get_feedback_summary(feedback_summary_request("skill.safe-execution"))
        .await
        .unwrap();

    assert_eq!(result.stable_skill_name, "skill.safe-execution");
    assert_eq!(result.helpful_count, 1);
}

#[tokio::test]
async fn feedback_summary_distinguishes_not_found_validation_and_storage() {
    let missing_service = SkillEffectivenessLearningService::new(Arc::new(QueryFeedbackStore {
        snapshot: None,
        fail: false,
    }));
    assert!(matches!(
        missing_service
            .get_feedback_summary(feedback_summary_request("skill.missing"))
            .await,
        Err(SkillEffectivenessFeedbackReadError::NotFound { .. })
    ));

    let mut invalid = feedback_summary_request("skill.safe-execution");
    invalid.workspace_id = "invalid workspace".into();
    assert!(matches!(
        missing_service.get_feedback_summary(invalid).await,
        Err(SkillEffectivenessFeedbackReadError::Validation(_))
    ));

    let failing_service = SkillEffectivenessLearningService::new(Arc::new(QueryFeedbackStore {
        snapshot: None,
        fail: true,
    }));
    assert!(matches!(
        failing_service
            .get_feedback_summary(feedback_summary_request("skill.safe-execution"))
            .await,
        Err(SkillEffectivenessFeedbackReadError::Storage(_))
    ));
}

#[tokio::test]
async fn live_runtime_records_repeated_recommendations_selection_and_turn_attachment(
) -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .build()
        .await?;
    let rec_req = zen_agent_app::RecommendSkillsRequest {
        prompt_preview: "policy approval sandbox".to_owned(),
        session_id: None,
        active_skill_names: vec![],
        limit: 5,
    };
    let _ = app.extensions().recommend_skills(rec_req.clone()).await?;
    let _ = app.extensions().recommend_skills(rec_req).await?;

    let session = app.session().start_session().await?;
    app.attach_session_skill_direct_for_test(zen_agent_app::AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.safe-execution".to_owned(),
        expected_revision: 0,
        operator_source: zen_agent_app::SessionSkillOperatorSource::Api,
    })
    .await?;
    let feedback = || async {
        app.learning()
            .get_skill_effectiveness_feedback(zen_agent_app::GetSkillEffectivenessFeedbackRequest {
                workspace_id: "default".to_owned(),
                stable_skill_name: "skill.safe-execution".to_owned(),
                lifecycle_version_id: None,
                generated_at: time::OffsetDateTime::now_utc(),
            })
            .await
            .expect("live feedback snapshot")
    };
    let probe = app
        .session()
        .admit_submit_prompt_for_test(zen_agent_app::SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(uuid::Uuid::new_v4().to_string()),
            prompt_text: "check the admission step".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    assert_eq!(
        probe.ack.last_event_type.as_deref(),
        events.last().map(|event| event.event_kind.as_str())
    );
    assert_eq!(feedback().await.attached_count, 0);

    app.session()
        .submit_prompt(session.session_id, "check policy".to_owned())
        .await?;
    let feedback = feedback().await;
    assert!(
        feedback.recommended_count >= 2,
        "repeated recommendations during cache TTL must not collide: {feedback:?}"
    );
    assert!(
        feedback.selected_count >= 1,
        "direct session attach must record selection: {feedback:?}"
    );
    assert!(
        feedback.attached_count == 1,
        "live turn execution must record attachment decision: {feedback:?}"
    );
    Ok(())
}

#[tokio::test]
async fn terminal_outcome_attributes_single_session_skill_alongside_global_lifecycle_skill() {
    let store = CapturingFeedbackStore::working();
    let service = SkillEffectivenessLearningService::new(store.clone());
    let disposition = service
        .record_terminal_outcome(TerminalOutcomeFact {
            workspace_id: "default".to_owned(),
            task_id: "task-multi-1".to_owned(),
            session_id: Some("session-1".to_owned()),
            attached_skills: vec![
                AttributedSkill {
                    stable_skill_name: "skill.global-lifecycle".to_owned(),
                    lifecycle_version_id: Some("ver-1".to_owned()),
                },
                AttributedSkill {
                    stable_skill_name: "skill.session-explicit".to_owned(),
                    lifecycle_version_id: None,
                },
            ],
            outcome: SkillTerminalOutcome::Succeeded,
            occurred_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await;
    assert_eq!(disposition, AutomaticRecordingDisposition::Applied);
    let captured = store.captured.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].stable_skill_name(), "skill.session-explicit");
}
