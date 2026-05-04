#[test]
fn app_bootstrap_stays_above_core() {
    let workspace = zen_agent_app::build_bootstrap_workspace();
    assert_eq!(workspace.0, "default");
}
