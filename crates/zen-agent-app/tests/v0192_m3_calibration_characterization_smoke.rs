use std::time::Duration;

use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ContextPlanningRuntimeMode, EffectiveToolNamePolicy, ModelMessage, ToolInputSchema, ToolSpec,
};
use zen_agent_ports::ModelRouteDescriptor;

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

#[test]
#[ignore = "M3 Task 6 applies only a prior active calibration bucket"]
fn active_prior_bucket_increases_later_attempt_estimate() {
    panic!("M3 Task 6 product behavior is not implemented");
}

#[test]
#[ignore = "M3 Task 9 promotes calibration release default after live canary"]
fn calibration_release_default_is_product_effective() {
    panic!("M3 Task 9 product behavior is not implemented");
}
