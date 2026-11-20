use zen_agent_app::{compose_prompt_sections_contract_for_test, compose_prompt_sections_for_test};

#[test]
fn shared_section_normalization_preserves_legacy_render_and_metadata_contracts() {
    let fixture = vec![
        ("recovery", "recovery"),
        ("memory", "memory"),
        ("workspace", "workspace"),
        ("profile", "profile"),
        ("knowledge", ""),
    ];
    let legacy_system = compose_prompt_sections_for_test(fixture.clone());
    let (system_message, snapshots, dropped_sections) =
        compose_prompt_sections_contract_for_test(fixture);

    assert_eq!(system_message.as_bytes(), legacy_system.as_bytes());
    assert_eq!(
        snapshots
            .iter()
            .map(|snapshot| snapshot.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["workspace", "memory", "profile", "recovery"]
    );
    assert!(snapshots
        .iter()
        .all(|snapshot| snapshot.state == "selected"));
    assert!(dropped_sections.is_empty());
}
