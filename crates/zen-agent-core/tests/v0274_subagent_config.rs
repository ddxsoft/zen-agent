use zen_agent_core::SubagentProfileConfig;

#[test]
fn old_profile_remains_default_off() {
    let old: SubagentProfileConfig = serde_json::from_str(r#"{"enabled":true,"max_children":4,"max_running":2}"#).unwrap();
    assert!(!old.research_enabled);
    assert_eq!(old.child_model_steps, 4);
    assert!(old.validate_research(false).is_ok());
}

#[test]
fn research_requires_all_three_switches_and_parallel_capacity() {
    let mut profile = SubagentProfileConfig { research_enabled: true, ..Default::default() };
    assert!(profile.validate_research(true).is_err());
    profile.enabled = true;
    assert!(profile.validate_research(false).is_err());
    profile.max_children = 1;
    assert!(profile.validate_research(true).is_err());
    profile.max_children = 2;
    profile.max_running = 1;
    assert!(profile.validate_research(true).is_err());
    profile.max_running = 2;
    assert!(profile.validate_research(true).is_ok());
    profile.child_model_steps = 6;
    assert!(profile.validate_research(true).is_err(), "readonly limit must remain 4");
}
