//! Provider-check dispatch must follow the profile's `api_format`.
//!
//! Regression guard for a check that reported `provider.anthropic.check.failed`
//! with "unsupported provider api_format openai_compatible" for perfectly
//! supported OpenAI-compatible profiles.

use super::*;

fn run_input(api_format: &str, credential_ref: Option<&str>) -> ProviderCheckRunInput {
    ProviderCheckRunInput {
        provider: "openai-compatible".to_owned(),
        provider_family: "openai_compatible".to_owned(),
        profile_name: "default".to_owned(),
        profile_id: "00000000-0000-0000-0000-000000000001".to_owned(),
        active_model: "test-model".to_owned(),
        api_format: api_format.to_owned(),
        api_version: None,
        base_url: Some("https://provider.invalid/v1".to_owned()),
        base_url_host_summary: Some("provider.invalid".to_owned()),
        credential_ref: credential_ref.map(str::to_owned),
        trust_state: "trusted".to_owned(),
        endpoint_posture: "custom_host".to_owned(),
    }
}

fn runner() -> ProviderCheckRunnerImpl {
    ProviderCheckRunnerImpl::new(BTreeMap::new())
}

#[tokio::test]
async fn openai_compatible_check_never_reports_unsupported_anthropic_format() {
    let output = runner()
        .check(run_input(
            "openai_compatible",
            Some("ZEN_PROVIDER_CHECK_MISSING_TEST_KEY"),
        ))
        .await
        .expect("check output");

    assert!(
        !output.message.contains("unsupported provider api_format"),
        "openai_compatible is a supported format, got: {}",
        output.message
    );
    assert!(
        output
            .reason_code
            .starts_with("provider.openai_compatible.check."),
        "reason code must be scoped to the checked format, got: {}",
        output.reason_code
    );
    assert_eq!(output.status, "failed");
}

#[tokio::test]
async fn stub_profile_check_is_ready_without_network_or_credentials() {
    let output = runner()
        .check(run_input("stub", None))
        .await
        .expect("check output");

    assert_eq!(output.status, "ready");
    assert_eq!(output.reason_code, "provider.stub.check.ready");
}

#[tokio::test]
async fn unknown_api_format_fails_with_its_own_reason_code() {
    let output = runner()
        .check(run_input("brand_new_format", Some("ZEN_UNUSED_KEY")))
        .await
        .expect("check output");

    assert_eq!(output.status, "failed");
    assert_eq!(output.reason_code, "provider.brand_new_format.check.failed");
    assert!(
        output
            .message
            .contains("unsupported provider api_format brand_new_format"),
        "message must name the actual format, got: {}",
        output.message
    );
}

#[tokio::test]
async fn credential_ref_resolves_through_the_configured_provider_env_map() {
    std::env::set_var("ZEN_PROVIDER_CHECK_MAPPED_KEY", "mapped-secret-value");
    let mut map = BTreeMap::new();
    map.insert(
        "provider.openai-compatible.default".to_owned(),
        "ZEN_PROVIDER_CHECK_MAPPED_KEY".to_owned(),
    );
    let runner = ProviderCheckRunnerImpl::new(map);

    assert_eq!(
        runner.credential_env_key("provider.openai-compatible.default"),
        "ZEN_PROVIDER_CHECK_MAPPED_KEY"
    );
    assert_eq!(
        runner
            .resolve_api_key("provider.openai-compatible.default")
            .expect("mapped credential"),
        "mapped-secret-value"
    );
    std::env::remove_var("ZEN_PROVIDER_CHECK_MAPPED_KEY");
}

#[tokio::test]
async fn unmapped_credential_ref_still_resolves_as_an_env_var_name() {
    std::env::set_var("ZEN_PROVIDER_CHECK_DIRECT_KEY", "direct-secret-value");
    assert_eq!(
        runner()
            .resolve_api_key("ZEN_PROVIDER_CHECK_DIRECT_KEY")
            .expect("direct credential"),
        "direct-secret-value"
    );
    std::env::remove_var("ZEN_PROVIDER_CHECK_DIRECT_KEY");
}

#[tokio::test]
async fn missing_credential_reports_the_env_key_that_is_missing() {
    let error = runner()
        .resolve_api_key("ZEN_PROVIDER_CHECK_ABSENT_KEY")
        .expect_err("absent credential must fail");
    assert!(
        error.contains("ZEN_PROVIDER_CHECK_ABSENT_KEY"),
        "error must name the missing env key, got: {error}"
    );
}
