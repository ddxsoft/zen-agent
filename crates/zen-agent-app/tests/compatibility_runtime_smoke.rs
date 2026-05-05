use anyhow::Result;

#[tokio::test]
async fn compatibility_snapshot_lists_retained_replaced_and_retired_surfaces() -> Result<()> {
    let snapshot = zen_agent_app::build_compatibility_snapshot_for_p5_m4().await?;

    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "tool.echo_alias"
            && entry.status == "RETIRED"
            && entry.operator_action.contains("tool:native.echo")
    }));
    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "tool.legacy.echo"
            && entry.status == "RETAINED_COMPAT"
            && entry.operator_action.contains("approval")
    }));
    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "module.tui_gateway"
            && entry.status == "REPLACED"
            && entry.replacement_surface.contains("zen-agent-service")
    }));
    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "module.hermes_state"
            && entry.status == "REPLACED"
            && entry.replacement_surface.contains("sqlite")
    }));
    Ok(())
}
