#[test]
fn core_bootstrap_creates_workspace_id() {
    let workspace = zen_agent_core::bootstrap_workspace("zen");
    assert_eq!(workspace.0, "zen");
}
