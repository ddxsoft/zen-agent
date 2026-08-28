use anyhow::Result;
use zen_agent_app::ensure_tool_loop_active_chain_for_test;
use zen_agent_domain::ModelMessage;

#[test]
fn active_tool_batch_remains_contiguous_ordered_and_complete() -> Result<()> {
    let active = vec![
        ModelMessage::assistant("tool-call-a"),
        ModelMessage::tool("call-a", Some("tool-a".to_owned()), "result-a"),
        ModelMessage::assistant("tool-call-b"),
        ModelMessage::tool("call-b", Some("tool-b".to_owned()), "result-b"),
    ];
    let selected = vec![
        ModelMessage::system("frontier"),
        ModelMessage::user("durable-user"),
        active[0].clone(),
        active[1].clone(),
        active[2].clone(),
        active[3].clone(),
    ];
    ensure_tool_loop_active_chain_for_test(&selected, &active)?;
    assert_eq!(
        &selected[selected.len() - active.len()..],
        active.as_slice()
    );

    let mut reordered = selected;
    reordered.swap(2, 3);
    assert!(ensure_tool_loop_active_chain_for_test(&reordered, &active).is_err());
    Ok(())
}

#[test]
fn bounded_adapter_is_shared_and_legacy_history_read_is_explicit() {
    let source = include_str!("../src/app/services/model_loop_context.rs");
    assert!(source.contains("run_bounded_frontier("));
    assert!(source.contains("load_legacy_model_loop_events"));
    assert!(!source.contains("load_model_loop_events("));
}
