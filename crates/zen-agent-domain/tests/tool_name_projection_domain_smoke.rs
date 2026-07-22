use zen_agent_domain::{
    EffectiveToolNamePolicy, ProviderApiFormat, ToolNamePolicy, ToolNameProjectionSnapshot,
    ToolNameResolutionDisposition,
};

#[test]
fn provider_safe_v1_is_deterministic_and_bijective() -> anyhow::Result<()> {
    let names = vec!["native.fs.list".to_owned(), "native_fs.list".to_owned()];
    let snapshot =
        ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::ProviderSafeV1, &names)?;

    let first = snapshot.wire_for_canonical("native.fs.list").unwrap();
    let second = snapshot.wire_for_canonical("native_fs.list").unwrap();
    assert_eq!(first, "native_fs_list__bc4e68764d85");
    assert_eq!(second, "native_fs_list__c2e98a38725b");
    assert_ne!(first, second);
    assert!(first.len() <= 64);
    assert!(first
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    assert_eq!(
        snapshot.resolve_returned_name(first).disposition,
        ToolNameResolutionDisposition::WireExact,
    );
    assert_eq!(
        snapshot.resolve_returned_name("native.fs.list").disposition,
        ToolNameResolutionDisposition::CanonicalExact,
    );
    assert_eq!(
        snapshot
            .resolve_returned_name("native_fs_list__000000000000")
            .disposition,
        ToolNameResolutionDisposition::Unresolved,
    );
    assert_eq!(
        ToolNamePolicy::Auto.resolve(ProviderApiFormat::OpenAiCompatible),
        EffectiveToolNamePolicy::ProviderSafeV1,
    );
    assert_eq!(
        ToolNamePolicy::Auto.resolve(ProviderApiFormat::AnthropicCompatible),
        EffectiveToolNamePolicy::ProviderSafeV1,
    );
    assert_eq!(
        ToolNamePolicy::Auto.resolve(ProviderApiFormat::Stub),
        EffectiveToolNamePolicy::Passthrough,
    );
    Ok(())
}

#[test]
fn provider_safe_v1_bounds_long_and_non_ascii_names() -> anyhow::Result<()> {
    let long_name = "a".repeat(256);
    let non_ascii_name = "工具.列表".to_owned();
    let snapshot = ToolNameProjectionSnapshot::build(
        EffectiveToolNamePolicy::ProviderSafeV1,
        &[long_name.clone(), non_ascii_name.clone()],
    )?;

    let long_wire = snapshot.wire_for_canonical(&long_name).unwrap();
    assert_eq!(long_wire.len(), 64);
    assert!(long_wire.starts_with(&"a".repeat(50)));
    assert!(snapshot
        .wire_for_canonical(&non_ascii_name)
        .unwrap()
        .starts_with("tool__"));
    assert_eq!(snapshot.callable_wire_names().len(), 2);
    assert_eq!(snapshot.algorithm_version(), "provider_safe_v1");
    assert_eq!(snapshot.projection_digest().len(), 64);
    Ok(())
}

#[test]
fn projection_rejects_bad_inputs_and_policy_parse_is_strict() {
    let duplicate = vec!["native.fs.list".to_owned(), "native.fs.list".to_owned()];
    assert!(
        ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::ProviderSafeV1, &duplicate)
            .unwrap_err()
            .to_string()
            .contains("provider_tool_name_projection_failed")
    );
    assert!(ToolNameProjectionSnapshot::build(
        EffectiveToolNamePolicy::ProviderSafeV1,
        &[String::new()]
    )
    .unwrap_err()
    .to_string()
    .contains("provider_tool_name_projection_failed"));
    assert!(ToolNamePolicy::parse("invalid")
        .unwrap_err()
        .to_string()
        .contains("unknown tool_name_policy"));
}

#[test]
fn passthrough_preserves_canonical_names_and_order() -> anyhow::Result<()> {
    let names = vec!["native.fs.list".to_owned(), "native.shell.run".to_owned()];
    let snapshot = ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::Passthrough, &names)?;

    assert_eq!(snapshot.callable_wire_names(), names);
    assert_eq!(snapshot.algorithm_version(), "passthrough");
    assert_eq!(
        snapshot.resolve_returned_name("native.fs.list").disposition,
        ToolNameResolutionDisposition::WireExact,
    );
    Ok(())
}
