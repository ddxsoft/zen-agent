use anyhow::anyhow;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_app::{
    observe_prepared_calibration, prepare_calibration_usage, CalibrationObservationOutcome,
    CalibrationUsagePreparation,
};
use zen_agent_domain::{
    CalibrationKey, CalibrationPolicyV1, CalibrationState, ChatCompletionOutcome,
    ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent, ModelMessage,
    ProviderUsageActualEvidence, ProviderUsageEstimateEvidence,
};
use zen_agent_ports::{
    CalibrationObservationDisposition, CalibrationStorePort, ChatCompletionWithUsage,
    ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream, ModelAttemptContext,
    NormalizedProviderUsage, ObserveCalibrationSampleOutcome, ObserveCalibrationSampleRequest,
};

struct FakeStore {
    outcome: Result<CalibrationObservationDisposition, &'static str>,
}

#[async_trait]
impl CalibrationStorePort for FakeStore {
    async fn get_calibration_state(
        &self,
        _key: &CalibrationKey,
        _policy_revision: u16,
    ) -> anyhow::Result<Option<CalibrationState>> {
        Ok(None)
    }

    async fn observe_valid_sample(
        &self,
        request: ObserveCalibrationSampleRequest,
    ) -> anyhow::Result<ObserveCalibrationSampleOutcome> {
        let disposition = self.outcome.map_err(|reason| anyhow!(reason))?;
        Ok(ObserveCalibrationSampleOutcome {
            disposition,
            state: CalibrationState {
                key: request.observation.key,
                policy_revision: request.policy.policy_revision,
                sample_count: 1,
                ewma_ratio_millis: 1_250,
                last_observed_ratio_millis: 1_250,
                updated_at: request.observed_at,
            },
        })
    }
}

fn evidence() -> (ProviderUsageEstimateEvidence, ProviderUsageActualEvidence) {
    (
        ProviderUsageEstimateEvidence {
            provider_id: "provider-a".to_owned(),
            model_id: "model-a".to_owned(),
            estimator_revision: 1,
            invocation_id: "attempt-a".to_owned(),
            estimated_input_units: 80,
        },
        ProviderUsageActualEvidence {
            provider_id: "provider-a".to_owned(),
            model_id: "model-a".to_owned(),
            invocation_id: "attempt-a".to_owned(),
            actual_input_tokens: 100,
        },
    )
}

#[tokio::test]
async fn valid_usage_has_stable_identity_and_maps_applied_and_duplicate() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let (estimate, actual) = evidence();
    let first = prepare_calibration_usage(&policy, &estimate, Some(actual.clone()));
    let second = prepare_calibration_usage(&policy, &estimate, Some(actual));
    assert_eq!(first, second);
    assert!(matches!(first, CalibrationUsagePreparation::Valid { .. }));

    let now = OffsetDateTime::UNIX_EPOCH;
    let applied = observe_prepared_calibration(
        &FakeStore {
            outcome: Ok(CalibrationObservationDisposition::Applied),
        },
        &policy,
        &first,
        now,
    )
    .await;
    let duplicate = observe_prepared_calibration(
        &FakeStore {
            outcome: Ok(CalibrationObservationDisposition::Duplicate),
        },
        &policy,
        &first,
        now,
    )
    .await;
    assert!(matches!(
        applied,
        CalibrationObservationOutcome::Applied { .. }
    ));
    assert!(matches!(
        duplicate,
        CalibrationObservationOutcome::Duplicate { .. }
    ));
}

#[tokio::test]
async fn missing_rejected_and_store_failure_do_not_leak_raw_errors() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let (estimate, mut actual) = evidence();
    assert_eq!(
        prepare_calibration_usage(&policy, &estimate, None),
        CalibrationUsagePreparation::MissingUsage
    );
    actual.provider_id = "wrong".to_owned();
    assert_eq!(
        prepare_calibration_usage(&policy, &estimate, Some(actual)),
        CalibrationUsagePreparation::Rejected {
            reason: zen_agent_domain::CalibrationInvalidReason::ProviderMismatch
        }
    );

    let (_, actual) = evidence();
    let prepared = prepare_calibration_usage(&policy, &estimate, Some(actual));
    let degraded = observe_prepared_calibration(
        &FakeStore {
            outcome: Err("password=secret"),
        },
        &policy,
        &prepared,
        OffsetDateTime::UNIX_EPOCH,
    )
    .await;
    assert_eq!(
        degraded,
        CalibrationObservationOutcome::Degraded {
            reason: "calibration.store_unavailable".to_owned()
        }
    );
}

#[derive(Clone)]
struct NonStreamingUsageModel;

#[async_trait]
impl ChatModelPort for NonStreamingUsageModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        Ok(completion("non-stream"))
    }

    async fn complete_attempt_with_usage(
        &self,
        _request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        Ok(ChatCompletionWithUsage {
            completion: completion("non-stream"),
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(12),
                output_tokens: Some(3),
                total_tokens: Some(15),
            }),
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        metadata("non-stream-provider", "non-stream-model", false)
    }
}

#[derive(Clone)]
struct DuplicateStreamingUsageModel;

#[async_trait]
impl ChatModelPort for DuplicateStreamingUsageModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        Ok(completion("unused"))
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> anyhow::Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "stream".to_owned(),
            }),
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: Some(10),
                output_tokens: Some(2),
                total_tokens: Some(12),
            }),
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: Some(12),
                output_tokens: Some(3),
                total_tokens: Some(15),
            }),
            Ok(ChatModelStreamEvent::MessageEnded {
                finish_reason: Some("stop".to_owned()),
            }),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        metadata("stream-provider", "stream-model", true)
    }
}

#[derive(Clone)]
struct UsageThenFailedStreamingModel;

#[async_trait]
impl ChatModelPort for UsageThenFailedStreamingModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        Ok(completion("unused"))
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> anyhow::Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: Some(9),
                output_tokens: Some(1),
                total_tokens: Some(10),
            }),
            Err(anyhow!("stream interrupted")),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        metadata("failed-stream-provider", "failed-stream-model", true)
    }
}

#[tokio::test]
async fn non_streaming_usage_records_one_truth_event_with_observation_identity(
) -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(temp_db_url("non-stream"))
        .build_app_with_chat_model(NonStreamingUsageModel)
        .await?;
    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(session.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "non-stream");
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 1)
        .await?;
    let usage = events
        .iter()
        .filter(|event| event.event_kind == "ProviderUsageRecorded")
        .collect::<Vec<_>>();
    assert_eq!(usage.len(), 1);
    let payload: zen_agent_domain::ProviderUsageRecordedPayload =
        serde_json::from_str(&usage[0].payload_json)?;
    assert_eq!(payload.provider, "non-stream-provider");
    assert_eq!(payload.model, "non-stream-model");
    assert_eq!(payload.input_tokens, Some(12));
    assert!(payload.calibration_observation_id.is_some());
    Ok(())
}

#[tokio::test]
async fn duplicate_stream_usage_records_only_final_truth_once() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(temp_db_url("duplicate-stream"))
        .build_app_with_chat_model(DuplicateStreamingUsageModel)
        .await?;
    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(session.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "stream");
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 1)
        .await?;
    let usage = events
        .iter()
        .filter(|event| event.event_kind == "ProviderUsageRecorded")
        .collect::<Vec<_>>();
    assert_eq!(usage.len(), 1);
    let payload: zen_agent_domain::ProviderUsageRecordedPayload =
        serde_json::from_str(&usage[0].payload_json)?;
    assert_eq!(payload.input_tokens, Some(12));
    assert_eq!(payload.total_tokens, Some(15));
    assert!(payload.calibration_observation_id.is_some());
    Ok(())
}

#[tokio::test]
async fn usage_truth_is_recorded_before_a_later_stream_failure_returns() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(temp_db_url("failed-stream"))
        .build_app_with_chat_model(UsageThenFailedStreamingModel)
        .await?;
    let session = service.session().start_session().await?;
    assert!(service
        .session()
        .submit_prompt(session.session_id.clone(), "hello".to_owned())
        .await
        .is_err());
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 1)
        .await?;
    let usage = events
        .iter()
        .filter(|event| event.event_kind == "ProviderUsageRecorded")
        .collect::<Vec<_>>();
    assert_eq!(usage.len(), 1);
    let payload: zen_agent_domain::ProviderUsageRecordedPayload =
        serde_json::from_str(&usage[0].payload_json)?;
    assert_eq!(payload.provider, "failed-stream-provider");
    assert_eq!(payload.input_tokens, Some(9));
    Ok(())
}

fn completion(text: &str) -> ChatCompletionResult {
    ChatCompletionResult {
        outcome: ChatCompletionOutcome::FinalAssistantMessage {
            assistant_message: ModelMessage::assistant(text),
        },
    }
}

fn metadata(provider: &str, model: &str, streaming: bool) -> ChatModelCapabilityMetadata {
    ChatModelCapabilityMetadata {
        provider: provider.to_owned(),
        model: model.to_owned(),
        streaming_state: if streaming { "supported" } else { "fallback" }.to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "supported".to_owned(),
        tool_calls_unsupported_reason: None,
        max_context_units: None,
    }
}

fn temp_db_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-m3-ingestion-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
