#[test]
fn channeld_package_smoke_compiles() {
    assert_eq!(zen_agent_channeld::package_name(), "zen-agent-channeld");
}
