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
fn request_order_and_wire_identity_survive_catalog_restriction() -> anyhow::Result<()> {
    let policy = EffectiveToolNamePolicy::ProviderSafeV1;
    let original = "native.fs.list";
    let alias =
        ToolNameProjectionSnapshot::build(policy, &[original.into()])?.wire_for_history(original);
    // A registered tool can have the same canonical spelling as another tool's wire name.
    let catalog = ToolNameProjectionSnapshot::build(
        policy,
        &[original.into(), alias.clone(), "unavailable_tool".into()],
    )?;
    let second = catalog.wire_for_history(&alias);
    let names = vec![second.clone(), alias.clone()];
    let both = catalog.restrict_to_wire_names(&names)?;
    assert_eq!(both.callable_wire_names(), names);
    assert_eq!(both.callable_canonical_names(), [alias.as_str(), original]);
    assert_eq!(
        both.resolve_returned_name(&second).canonical_or_raw_name,
        alias
    );
    assert_eq!(
        both.resolve_returned_name(&alias).canonical_or_raw_name,
        original
    );
    assert_eq!(
        both.resolve_returned_name(original).disposition,
        ToolNameResolutionDisposition::Unresolved
    );
    assert!(both
        .restrict_to_wire_names(&[alias.clone(), alias.clone()])
        .is_err());
    assert!(both.restrict_to_wire_names(&["unknown".into()]).is_err());

    let only_second = both.restrict_to_wire_names(&[second])?;
    assert_eq!(
        only_second.resolve_returned_name(&alias).disposition,
        ToolNameResolutionDisposition::Unresolved
    );
    assert!(only_second
        .restrict_to_wire_names(&[alias.clone()])
        .is_err());
    assert_eq!(
        only_second.wire_for_history("unavailable_tool"),
        catalog.wire_for_history("unavailable_tool")
    );
    assert!(only_second.wire_for_canonical("unavailable_tool").is_none());
    let rejected = only_second.rejected_tool_label(&alias);
    assert!(catalog.wire_for_canonical(&rejected).is_none());
    let none = only_second.restrict_to_wire_names(&[])?;
    assert!(none.callable_wire_names().is_empty());
    assert_eq!(
        none.wire_for_history(&alias),
        catalog.wire_for_history(&alias)
    );
    assert_eq!(
        none.projection_digest(),
        ToolNameProjectionSnapshot::build(policy, &[])?.projection_digest()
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
