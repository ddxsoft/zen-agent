use std::time::Duration;

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_domain::{
    CalibrationKey, CalibrationObservation, CalibrationPolicyV1, CalibrationProductionPath,
    CalibrationRolloutMode, CalibrationRolloutPolicy, ContextPlanningRuntimeMode,
    EffectiveToolNamePolicy, FrontierRuntimeMode, ModelCallStartedPayload, ModelMessage,
    ToolInputSchema, ToolSpec,
};
use zen_agent_ports::{
    CalibrationStorePort, ModelRouteDescriptor, ObserveCalibrationSampleRequest,
};

fn cold_input() -> zen_agent_app::ProviderAttemptPreparationTestInput {
    zen_agent_app::ProviderAttemptPreparationTestInput {
        messages: vec![ModelMessage::system("system"), ModelMessage::user("hello")],
        tools: vec![ToolSpec::native(
            "native.echo",
            "echo",
            ToolInputSchema::object(Vec::new()),
        )],
        route: ModelRouteDescriptor::from_provider_status(
            "primary",
            "test-provider",
            "test-model",
            true,
            false,
            Some(8_000),
            Duration::from_secs(1),
            Duration::from_secs(1),
        ),
        tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
        mode: ContextPlanningRuntimeMode::Planned,
        pipeline_enabled: true,
        policy_max_context_units: None,
    }
}

#[tokio::test]
async fn cold_path_preserves_current_request_and_final_guard_inputs() {
    let first = zen_agent_app::prepare_provider_attempt_for_test(cold_input())
        .await
        .expect("first cold preparation");
    let second = zen_agent_app::prepare_provider_attempt_for_test(cold_input())
        .await
        .expect("second cold preparation");

    assert_eq!(first.request, second.request);
    assert_eq!(first.estimated_input_units, second.estimated_input_units);
    assert_eq!(first.hard_input_limit_units, second.hard_input_limit_units);
    assert_eq!(first.guard_state, "safe");
    assert_eq!(first.guard_state, second.guard_state);

    let request_bytes = format!("{:?}", first.request).into_bytes();
    println!("cold_request_bytes={}", request_bytes.len());
    println!("cold_request_sha256={:x}", Sha256::digest(&request_bytes));
    println!("cold_estimated_input_units={}", first.estimated_input_units);
    println!(
        "cold_hard_input_limit_units={}",
        first.hard_input_limit_units
    );
}

async fn guard_with_active_prior(
    rollout: CalibrationRolloutPolicy,
) -> anyhow::Result<(
    ModelCallStartedPayload,
    zen_agent_domain::ContextFinalGuardEvaluatedPayload,
)> {
    let database_url = temp_db_url("active-prior");
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let key = CalibrationKey {
        provider_id: "configured".to_owned(),
        model_id: "configured".to_owned(),
        estimator_revision: 1,
    };
    for ordinal in 0..policy.active_sample_floor {
        store
            .observe_valid_sample(ObserveCalibrationSampleRequest {
                observation_id: format!("prior-{ordinal}"),
                observation: CalibrationObservation {
                    key: key.clone(),
                    invocation_id: format!("prior-invocation-{ordinal}"),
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
        .with_calibration_rollout_policy(rollout)
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let reply = app
        .session()
        .submit_prompt(session.session_id.clone(), "later attempt".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "stub-echo: later attempt");
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 1)
        .await?;
    let started = events
        .iter()
        .find(|event| event.event_kind == "ModelCallStarted")
        .expect("model call started");
    let guard = events
        .iter()
        .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .expect("final guard");
    Ok((
        serde_json::from_str(&started.payload_json)?,
        serde_json::from_str(&guard.payload_json)?,
    ))
}

#[tokio::test]
async fn shadow_budget_matches_guard_while_calibration_retains_comparison() -> anyhow::Result<()> {
    let (started, guard) = guard_with_active_prior(CalibrationRolloutPolicy {
        configured_mode: CalibrationRolloutMode::Shadow,
        ..Default::default()
    })
    .await?;
    assert_eq!(guard.attempt_id, started.attempt_id);
    let wire = guard.context_control_evidence_v2.expect("guard evidence");
    let applied = Some(guard.estimated_input_units);
    assert_eq!(started.calibration_raw_estimated_input_units, applied);
    let calibration = wire.calibration.unwrap();
    let comparison = calibration.effective_estimated_input_units;
    assert!(comparison > applied);
    assert_eq!(
        comparison,
        started.calibration_effective_estimated_input_units
    );
    assert_eq!(wire.reduction.unwrap().final_estimated_input_units, applied);
    assert_eq!(
        wire.budget.unwrap().effective_estimated_input_units,
        applied
    );
    assert_eq!(calibration.configured_mode.as_deref(), Some("shadow"));
    Ok(())
}

#[tokio::test]
async fn active_prior_bucket_increases_later_attempt_estimate() -> anyhow::Result<()> {
    let (payload, guard) =
        guard_with_active_prior(CalibrationRolloutPolicy::release_default()).await?;
    assert_eq!(
        payload.calibration_effective_estimated_input_units,
        Some(guard.estimated_input_units)
    );
    assert_eq!(
        payload.calibration_production_path.as_deref(),
        Some("calibrated")
    );
    assert_eq!(
        payload.calibration_reason.as_deref(),
        Some("release_default")
    );
    assert!(payload.calibration_raw_estimated_input_units.is_some());
    assert!(
        payload.calibration_effective_estimated_input_units
            > payload.calibration_raw_estimated_input_units
    );
    Ok(())
}

#[tokio::test]
async fn calibration_release_default_is_product_effective() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(temp_db_url("release-default"))
        .build_app()
        .await?;
    let options = app.runtime_options_for_test();

    assert_eq!(
        options.calibration_rollout_configured_mode,
        CalibrationRolloutMode::ReleaseDefault
    );
    assert_eq!(
        options.calibration_rollout_effective_default,
        CalibrationProductionPath::Calibrated
    );
    assert_eq!(
        options.recall_rollout_effective_default,
        zen_agent_app::RecallProductionPath::Normalized
    );
    assert_eq!(
        options.frontier_release_default,
        FrontierRuntimeMode::Bounded
    );
    Ok(())
}

fn temp_db_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-m3-characterization-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
