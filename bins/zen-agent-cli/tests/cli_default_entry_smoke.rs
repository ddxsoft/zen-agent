#[test]
fn production_wrappers_are_hard_wired_to_next() {
    let main = include_str!("../src/main.rs");
    let dispatch = include_str!("../src/dispatch/mod.rs");
    let production_sources = format!("{main}\n{dispatch}");

    assert!(main.contains(
        "run_with_policy(zen_agent_cli::launch::DefaultUiPolicy::Next)"
    ));
    assert!(dispatch.contains(
        "run_cli_typed_with_policy(cli, input, DefaultUiPolicy::Next)"
    ));
    assert_eq!(production_sources.matches("DefaultUiPolicy::Next").count(), 2);
    assert!(!production_sources.contains("DefaultUiPolicy::Legacy)"));

    for forbidden in [
        "std::env::var",
        "profile.default_ui",
        "hidden_next",
        "--ui-next",
    ] {
        assert!(
            !production_sources.contains(forbidden),
            "production policy must not be selected through {forbidden}"
        );
    }
}

#[test]
fn resolver_preserves_both_policy_variants_and_explicit_legacy_override() {
    let resolver = include_str!("../src/launch/resolver.rs");

    assert!(resolver.contains("DefaultUiPolicy::Legacy => LaunchTarget::LegacyTui"));
    assert!(resolver.contains("DefaultUiPolicy::Next => LaunchTarget::NextTui"));
    assert!(resolver.contains("facts.explicit_ui == Some(ExplicitUi::Legacy)"));
    assert!(resolver.contains("Ok(LaunchTarget::LegacyTui)"));
}
