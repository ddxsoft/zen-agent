use zen_agent_domain::ProviderProfile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderProfileSnapshot {
    pub profile_id: String,
    pub profile_name: String,
    pub provider: String,
    pub provider_family: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub endpoint_posture: String,
    pub auth_source: String,
    pub credential_ref: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub default_model: String,
    pub active_model: String,
    pub allowed_model_count: u32,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub max_context_units: u32,
    pub auto_compact_threshold: u32,
    pub readiness_state: String,
    pub trust_policy_ref: Option<String>,
    pub runtime_implementation: String,
    pub active_route_summary: String,
    pub fallback_route_count: u32,
    pub catalog_validation_state: String,
}

pub fn build_provider_profile_snapshot(profile: &ProviderProfile) -> ProviderProfileSnapshot {
    ProviderProfileSnapshot {
        profile_id: profile.profile_id.0.to_string(),
        profile_name: profile.profile_name.as_str().to_owned(),
        provider: profile.provider.clone(),
        provider_family: profile.provider_family().as_str().to_owned(),
        api_format: profile.api_format.as_str().to_owned(),
        api_version: profile.api_version.clone(),
        endpoint_posture: profile.endpoint_posture(true).as_str().to_owned(),
        auth_source: profile.auth_source.as_str().to_owned(),
        credential_ref: profile
            .credential_ref
            .as_ref()
            .map(|value| value.as_str().to_owned()),
        base_url_host_summary: profile.base_url_host_summary.clone(),
        default_model: profile.default_model.clone(),
        active_model: profile.active_model.clone(),
        allowed_model_count: profile.allowed_models.len() as u32,
        tool_calls_state: profile.tool_calls_state.clone(),
        tool_calls_unsupported_reason: profile.tool_calls_unsupported_reason.clone(),
        streaming_state: profile.streaming_state.clone(),
        streaming_unsupported_reason: profile.streaming_unsupported_reason.clone(),
        max_context_units: profile.max_context_units,
        auto_compact_threshold: profile.auto_compact_threshold,
        readiness_state: profile.readiness_state.as_str().to_owned(),
        trust_policy_ref: profile.trust_policy_ref.clone(),
        runtime_implementation: "taiyi".to_owned(),
        active_route_summary: format!("{}/{}", profile.provider, profile.active_model),
        fallback_route_count: 0,
        catalog_validation_state: "not_enforced".to_owned(),
    }
}
