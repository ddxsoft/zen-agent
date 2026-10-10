use serde_json::json;
use zen_agent_core::{
    initialize_workspace_local_profile, load_service_profile_config, ServiceProfileConfig,
    WebRetrievalProfileConfig,
};

fn valid(value: serde_json::Value) -> bool {
    serde_json::from_value::<WebRetrievalProfileConfig>(value).is_ok_and(|c| c.validate().is_ok())
}
#[test]
fn omitted_config_and_new_defaults_are_disabled() {
    let temp = tempfile::tempdir().unwrap();
    let layout = initialize_workspace_local_profile(temp.path()).unwrap();
    let profile = load_service_profile_config(&layout.service_config_path)
        .unwrap()
        .unwrap();
    assert!(profile.web_retrieval.is_none());
    let config: WebRetrievalProfileConfig = serde_json::from_value(json!({})).unwrap();
    assert!(!config.enabled);
    assert!(!config.allow_advanced);
    assert_eq!(
        (config.session_credit_limit, config.runtime_credit_limit),
        (20, 200)
    );
    assert_eq!(
        (
            config.request_timeout_secs,
            config.connect_timeout_secs,
            config.max_response_bytes
        ),
        (30, 5, 2097152)
    );
}
#[test]
fn unsafe_configuration_is_rejected() {
    for (field, value) in [
        ("provider", json!("other")),
        ("credential_ref", json!("")),
        ("credential_ref", json!("bad ref")),
        ("session_credit_limit", json!(0)),
        ("session_credit_limit", json!(21)),
        ("runtime_credit_limit", json!(0)),
        ("runtime_credit_limit", json!(201)),
        ("request_timeout_secs", json!(0)),
        ("request_timeout_secs", json!(31)),
        ("connect_timeout_secs", json!(0)),
        ("connect_timeout_secs", json!(6)),
        ("max_response_bytes", json!(0)),
        ("max_response_bytes", json!(2097153)),
        ("endpoint", json!("http://localhost/")),
        ("headers", json!({})),
        ("retry", json!(1)),
    ] {
        let mut input = json!({"enabled":true,"credential_ref":"tavily-main"});
        input[field] = value;
        assert!(!valid(input.clone()), "accepted {input}");
    }
}
#[test]
fn valid_configuration_roundtrips_and_security_validation_rejects_invalid_web() {
    let temp = tempfile::tempdir().unwrap();
    let layout = initialize_workspace_local_profile(temp.path()).unwrap();
    let mut profile = load_service_profile_config(&layout.service_config_path)
        .unwrap()
        .unwrap();
    let config:WebRetrievalProfileConfig=serde_json::from_value(json!({"enabled":true,"credential_ref":"tavily-main","session_credit_limit":1,"runtime_credit_limit":2})).unwrap();
    profile.web_retrieval = Some(config);
    let encoded = serde_json::to_vec(&profile).unwrap();
    assert_eq!(
        serde_json::from_slice::<ServiceProfileConfig>(&encoded).unwrap(),
        profile
    );
    profile.web_retrieval.as_mut().unwrap().request_timeout_secs = 0;
    assert!(profile.validate_security().is_err());
}
