use zen_agent_domain::{ReadinessCheckCategory, ReadinessSideEffectMode, ReadinessState};

#[test]
fn readiness_state_string_values_are_stable() {
    assert_eq!(ReadinessState::Ready.as_str(), "ready");
    assert_eq!(ReadinessState::Warning.as_str(), "warning");
    assert_eq!(ReadinessState::Blocked.as_str(), "blocked");
}

#[test]
fn readiness_check_category_string_values_are_stable() {
    assert_eq!(ReadinessCheckCategory::Profile.as_str(), "profile");
    assert_eq!(ReadinessCheckCategory::Provider.as_str(), "provider");
    assert_eq!(ReadinessCheckCategory::Credential.as_str(), "credential");
    assert_eq!(ReadinessCheckCategory::Hook.as_str(), "hook");
    assert_eq!(ReadinessCheckCategory::Prompt.as_str(), "prompt");
    assert_eq!(ReadinessCheckCategory::Tools.as_str(), "tools");
    assert_eq!(ReadinessCheckCategory::Skills.as_str(), "skills");
    assert_eq!(ReadinessCheckCategory::Policy.as_str(), "policy");
    assert_eq!(ReadinessCheckCategory::Sandbox.as_str(), "sandbox");
    assert_eq!(ReadinessCheckCategory::Budget.as_str(), "budget");
    assert_eq!(ReadinessCheckCategory::Shell.as_str(), "shell");
    assert_eq!(ReadinessCheckCategory::Path.as_str(), "path");
    assert_eq!(ReadinessCheckCategory::Diagnostics.as_str(), "diagnostics");
}

#[test]
fn readiness_side_effect_string_values_are_stable() {
    assert_eq!(ReadinessSideEffectMode::None.as_str(), "none");
}

#[test]
fn readiness_credential_category_string_is_stable() {
    assert_eq!(ReadinessCheckCategory::Credential.as_str(), "credential");
}

#[test]
fn readiness_hook_category_string_is_stable() {
    assert_eq!(ReadinessCheckCategory::Hook.as_str(), "hook");
}
