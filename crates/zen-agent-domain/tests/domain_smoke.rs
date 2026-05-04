use zen_agent_domain::WorkspaceId;

#[test]
fn workspace_id_holds_value() {
    assert_eq!(WorkspaceId("zen".to_owned()).0, "zen");
}
