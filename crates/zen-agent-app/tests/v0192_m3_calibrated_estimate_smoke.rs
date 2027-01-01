use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_app::{
    calibrate_optional_candidate_units, CalibratedContextUnitEstimator, ContextUnitEstimator,
};
use zen_agent_domain::{
    CalibrationKey, CalibrationObservation, CalibrationPolicyV1, CalibrationRolloutPolicy,
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelCallStartedPayload,
    ModelMessage, ProviderUsageRecordedPayload,
};
use zen_agent_ports::{
    CalibrationStorePort, ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelPort,
    ModelAttemptContext, NormalizedProviderUsage, ObserveCalibrationSampleRequest,
};

#[test]
fn calibrated_request_scales_content_but_adds_protocol_overhead_once() {
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::user("calibration request payload")],
        tools: Vec::new(),
    };
    let raw = zen_agent_app::estimate_request_units_for_test(&request, 128);
    let calibrated =
        CalibratedContextUnitEstimator::new(TestEstimator, 1_250).estimate_request(&request, 128);

    assert_eq!(calibrated.estimator_revision, raw.estimator_revision);
    assert!(calibrated.message_units >= raw.message_units);
    assert!(calibrated.tool_schema_units >= raw.tool_schema_units);
    assert_eq!(calibrated.protocol_overhead_units, 128);
    assert_eq!(
        calibrated.total_input_units,
        calibrated
            .message_units
            .saturating_add(calibrated.tool_schema_units)
            .saturating_add(128)
    );
}

#[test]
fn candidate_overlay_never_changes_required_raw_cost_and_never_decreases_optional() {
    assert_eq!(calibrate_optional_candidate_units(80, true, 1_250), 80);
    assert_eq!(calibrate_optional_candidate_units(80, false, 1_250), 100);
    assert_eq!(
        calibrate_optional_candidate_units(u32::MAX, false, 4_000),
        u32::MAX
    );
}

#[derive(Clone)]
struct UsageModel;

#[async_trait]
impl ChatModelPort for UsageModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        Ok(completion())
    }

    async fn complete_attempt_with_usage(
        &self,
        _request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        Ok(ChatCompletionWithUsage {
            completion: completion(),
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(100),
                output_tokens: Some(1),
                total_tokens: Some(101),
            }),
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "calibration-provider".to_owned(),
            model: "calibration-model".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[tokio::test]
async fn threshold_observation_affects_only_the_next_provider_call() -> anyhow::Result<()> {
    let database_url = temp_db_url("next-call-only");
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let key = CalibrationKey {
        provider_id: "calibration-provider".to_owned(),
        model_id: "calibration-model".to_owned(),
        estimator_revision: 1,
    };
    for ordinal in 0..policy.active_sample_floor - 1 {
        store
            .observe_valid_sample(ObserveCalibrationSampleRequest {
                observation_id: format!("warm-{ordinal}"),
                observation: CalibrationObservation {
                    key: key.clone(),
                    invocation_id: format!("warm-invocation-{ordinal}"),
                    estimated_input_units: 80,
                    actual_input_tokens: 100,
                    observed_ratio_millis: 1_250,
                },
                policy: policy.clone(),
                observed_at: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(ordinal as i64),
            })
            .await?;
    }
    drop(store);

    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_calibration_rollout_policy(CalibrationRolloutPolicy::release_default())
        .build_app_with_chat_model(UsageModel)
        .await?;
    let session = app.session().start_session().await?;
    app.session()
        .submit_prompt(session.session_id.clone(), "first".to_owned())
        .await?;
    app.session()
        .submit_prompt(session.session_id.clone(), "second".to_owned())
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 1)
        .await?;
    let calls = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(calls.len(), 2);
    let samples = events
        .iter()
        .filter(|event| event.event_kind == "ProviderUsageRecorded")
        .map(|event| serde_json::from_str::<ProviderUsageRecordedPayload>(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(samples.len(), 2);
    for (sample, call) in samples.iter().zip(&calls) {
        assert_eq!(
            sample.invocation_id.as_deref(),
            Some(call.attempt_id.as_str())
        );
        assert_eq!(sample.estimator_revision, Some(key.estimator_revision));
        assert_eq!(
            sample.estimated_input_units.unwrap() + 128,
            call.calibration_raw_estimated_input_units.unwrap()
        );
    }
    assert_eq!(
        calls[0].calibration_reason.as_deref(),
        Some("under_sample_floor")
    );
    assert_eq!(
        calls[0].calibration_effective_estimated_input_units,
        calls[0].calibration_raw_estimated_input_units
    );
    assert_eq!(
        calls[1].calibration_production_path.as_deref(),
        Some("calibrated")
    );
    assert!(
        calls[1].calibration_effective_estimated_input_units
            > calls[1].calibration_raw_estimated_input_units
    );
    Ok(())
}

fn completion() -> ChatCompletionResult {
    ChatCompletionResult {
        outcome: ChatCompletionOutcome::FinalAssistantMessage {
            assistant_message: ModelMessage::assistant("ok"),
        },
    }
}

fn temp_db_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-m3-estimate-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[derive(Debug, Clone, Copy)]
struct TestEstimator;

impl ContextUnitEstimator for TestEstimator {
    fn revision(&self) -> u16 {
        1
    }

    fn estimate_text(&self, text: &str) -> u32 {
        u32::try_from(text.len()).unwrap_or(u32::MAX).div_ceil(4)
    }

    fn upper_bound_for_bytes(&self, utf8_bytes: usize) -> u32 {
        u32::try_from(utf8_bytes).unwrap_or(u32::MAX).div_ceil(4)
    }

    fn estimate_request(
        &self,
        request: &ChatCompletionRequest,
        protocol_overhead_units: u32,
    ) -> zen_agent_app::ContextUnitEstimate {
        let message_units = request.messages.iter().fold(0_u32, |total, message| {
            total.saturating_add(self.estimate_text(&message.content))
        });
        let tool_schema_units = self.estimate_text(&serde_json::to_string(&request.tools).unwrap());
        zen_agent_app::ContextUnitEstimate {
            estimator_revision: 1,
            message_units,
            tool_schema_units,
            protocol_overhead_units,
            total_input_units: message_units
                .saturating_add(tool_schema_units)
                .saturating_add(protocol_overhead_units),
        }
    }
}
