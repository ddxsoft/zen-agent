use anyhow::Result;
use std::path::PathBuf;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    CredentialReference, HookActionKind, HookAuditEvent, HookDefinition, HookDryRunMode, HookId,
    HookLifecycleEvent, HookName, HookSourceKind, HookState, HookTrustState,
};
use zen_agent_ports::{
    HookAuditEventQuery, HookAuditPort, HookEligibilityRequest, HookRegistryPort,
    SetHookStateRequest,
};

#[tokio::test]
async fn sqlite_hook_registry_persists_state_and_projects_dry_run() -> Result<()> {
    let db_url = temp_sqlite_database_url("hook-registry");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let audit = hook(
        "00000000-0000-0000-0000-000000000648",
        "audit-pre-tool",
        HookSourceKind::Service,
        "service.default",
        vec![HookLifecycleEvent::PreToolUse],
        HookActionKind::AuditOnly,
        vec![CredentialReference::new("workspace.hook.default")?],
    )?;
    let external = hook(
        "00000000-0000-0000-0000-000000000649",
        "external-pre-tool",
        HookSourceKind::Plugin,
        "plugin.external",
        vec![HookLifecycleEvent::PreToolUse],
        HookActionKind::ExternalCommand,
        vec![],
    )?;
    let skipped = hook(
        "00000000-0000-0000-0000-000000000650",
        "audit-post-tool",
        HookSourceKind::Service,
        "service.default",
        vec![HookLifecycleEvent::PostToolUse],
        HookActionKind::AuditOnly,
        vec![],
    )?;

    store.upsert_hook_definition(external).await?;
    store.upsert_hook_definition(audit).await?;
    store.upsert_hook_definition(skipped).await?;

    let listed = store.list_hook_definitions().await?;
    assert_eq!(
        listed
            .iter()
            .map(|hook| hook.hook_name.as_str())
            .collect::<Vec<_>>(),
        vec!["audit-post-tool", "audit-pre-tool", "external-pre-tool"]
    );
    assert!(store
        .get_hook_definition(&HookName::new("audit-pre-tool")?)
        .await?
        .is_some());

    let disabled = store
        .set_hook_state(SetHookStateRequest {
            hook_name: HookName::new("audit-pre-tool")?,
            state: HookState::Disabled,
            reason_code: None,
        })
        .await?
        .expect("disabled hook");
    assert_eq!(disabled.state, HookState::Disabled);
    assert_eq!(
        disabled.blocked_reason.as_deref(),
        Some("hook.disabled_by_operator")
    );

    let enabled = store
        .set_hook_state(SetHookStateRequest {
            hook_name: HookName::new("audit-pre-tool")?,
            state: HookState::Enabled,
            reason_code: None,
        })
        .await?
        .expect("enabled hook");
    assert_eq!(enabled.state, HookState::Enabled);
    assert_eq!(enabled.blocked_reason, None);

    let external_enabled = store
        .set_hook_state(SetHookStateRequest {
            hook_name: HookName::new("external-pre-tool")?,
            state: HookState::Enabled,
            reason_code: None,
        })
        .await?
        .expect("external hook");
    assert_eq!(
        external_enabled.blocked_reason.as_deref(),
        Some("hook.action.execution_deferred")
    );

    let projection = store
        .dry_run_lifecycle(HookEligibilityRequest {
            lifecycle_event: HookLifecycleEvent::PreToolUse,
            dry_run_mode: HookDryRunMode::InspectOnly,
        })
        .await?;
    assert_eq!(projection.matched_count, 2);
    assert_eq!(projection.eligible_count, 1);
    assert_eq!(projection.blocked_count, 1);
    assert_eq!(projection.skipped_count, 1);
    assert_eq!(projection.side_effects, "none");
    assert!(projection
        .blocked_reasons
        .contains(&"hook.action.execution_deferred".to_owned()));

    let serialized = serde_json::to_string(&store.list_hook_definitions().await?)?;
    assert!(serialized.contains("workspace.hook.default"));
    assert!(!serialized.contains("sk-live-secret"));
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let persisted = reopened
        .get_hook_definition(&HookName::new("external-pre-tool")?)
        .await?
        .expect("persisted external hook");
    assert_eq!(
        persisted.blocked_reason.as_deref(),
        Some("hook.action.execution_deferred")
    );
    assert_eq!(reopened.list_hook_definitions().await?.len(), 3);
    Ok(())
}

#[tokio::test]
async fn sqlite_hook_audit_events_are_append_only_and_queryable() -> Result<()> {
    let db_url = temp_sqlite_database_url("hook-audit");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let definition = hook(
        "00000000-0000-0000-0000-000000000651",
        "audit-user-prompt",
        HookSourceKind::Service,
        "service.default",
        vec![HookLifecycleEvent::UserPromptSubmitted],
        HookActionKind::AuditOnly,
        vec![CredentialReference::new("workspace.hook.default")?],
    )?;
    store.upsert_hook_definition(definition).await?;

    let matched = HookAuditEvent::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000651")?,
        HookName::new("audit-user-prompt")?,
        HookLifecycleEvent::UserPromptSubmitted,
        HookSourceKind::Service,
        "service.default".to_owned(),
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Trusted,
        Some("policy.default".to_owned()),
        true,
        None,
        vec![CredentialReference::new("workspace.hook.default")?.redacted()],
        "default-redaction".to_owned(),
        vec!["none".to_owned()],
        64,
    )?;
    let blocked = HookAuditEvent::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000651")?,
        HookName::new("audit-user-prompt")?,
        HookLifecycleEvent::UserPromptSubmitted,
        HookSourceKind::Service,
        "service.default".to_owned(),
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Blocked,
        None,
        true,
        Some("hook.trust_policy.missing".to_owned()),
        vec![CredentialReference::new("workspace.hook.default")?.redacted()],
        "default-redaction".to_owned(),
        vec!["none".to_owned()],
        96,
    )?;

    store.record_hook_audit_event(matched).await?;
    store.record_hook_audit_event(blocked).await?;

    let by_event = store
        .list_hook_audit_events(HookAuditEventQuery::new(
            None,
            Some(HookLifecycleEvent::UserPromptSubmitted),
            10,
        )?)
        .await?;
    assert_eq!(by_event.len(), 2);
    assert!(by_event
        .iter()
        .any(|event| event.blocked_reason.as_deref() == Some("hook.trust_policy.missing")));
    assert!(by_event.iter().all(|event| event
        .credential_ref_summaries
        .contains(&"credential:workspace.hook.default".to_owned())));

    store
        .set_hook_state(SetHookStateRequest {
            hook_name: HookName::new("audit-user-prompt")?,
            state: HookState::Disabled,
            reason_code: None,
        })
        .await?;
    assert_eq!(store.list_hook_definitions().await?.len(), 1);
    assert_eq!(
        store
            .list_hook_audit_events(HookAuditEventQuery::new(
                Some(HookName::new("audit-user-prompt")?),
                None,
                10,
            )?)
            .await?
            .len(),
        2
    );

    let serialized = serde_json::to_string(&by_event)?;
    assert!(serialized.contains("default-redaction"));
    assert!(!serialized.contains("sk-live-secret"));
    Ok(())
}

fn hook(
    id: &str,
    name: &str,
    source_kind: HookSourceKind,
    source_id: &str,
    lifecycle_events: Vec<HookLifecycleEvent>,
    action_kind: HookActionKind,
    credential_refs: Vec<CredentialReference>,
) -> Result<HookDefinition> {
    HookDefinition::new(
        HookId::new_for_test(id)?,
        HookName::new(name)?,
        source_kind,
        source_id.to_owned(),
        lifecycle_events,
        action_kind,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        credential_refs,
        None,
    )
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
