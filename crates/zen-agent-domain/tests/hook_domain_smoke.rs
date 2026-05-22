use anyhow::Result;
use zen_agent_domain::{
    CredentialReference, HookActionKind, HookAuditEvent, HookDefinition, HookDryRunMode, HookId,
    HookLifecycleEvent, HookName, HookSourceKind, HookState, HookTrustState,
    HOOK_AUDIT_EVIDENCE_BYTES_LIMIT,
};

#[test]
fn hook_vocabulary_string_values_are_stable() {
    assert_eq!(HookSourceKind::Service.as_str(), "service");
    assert_eq!(HookSourceKind::Config.as_str(), "config");
    assert_eq!(HookSourceKind::Plugin.as_str(), "plugin");
    assert_eq!(HookSourceKind::SkillPackage.as_str(), "skill_package");
    assert_eq!(HookSourceKind::Mcp.as_str(), "mcp");
    assert_eq!(HookSourceKind::External.as_str(), "external");

    assert_eq!(
        HookLifecycleEvent::UserPromptSubmitted.as_str(),
        "user_prompt_submitted"
    );
    assert_eq!(HookLifecycleEvent::PreToolUse.as_str(), "pre_tool_use");
    assert_eq!(HookLifecycleEvent::PostToolUse.as_str(), "post_tool_use");
    assert_eq!(
        HookLifecycleEvent::AssistantTurnCompleted.as_str(),
        "assistant_turn_completed"
    );
    assert_eq!(
        HookLifecycleEvent::CompactionCheckpoint.as_str(),
        "compaction_checkpoint"
    );

    assert_eq!(HookActionKind::AuditOnly.as_str(), "audit_only");
    assert_eq!(HookActionKind::PromptContext.as_str(), "prompt_context");
    assert_eq!(HookActionKind::ExternalCommand.as_str(), "external_command");
    assert_eq!(HookActionKind::HttpRequest.as_str(), "http_request");
    assert_eq!(HookActionKind::PluginCallback.as_str(), "plugin_callback");

    assert_eq!(HookState::Enabled.as_str(), "enabled");
    assert_eq!(HookState::Disabled.as_str(), "disabled");
    assert_eq!(HookState::Blocked.as_str(), "blocked");
    assert_eq!(HookState::SetupNeeded.as_str(), "setup_needed");

    assert_eq!(HookTrustState::Trusted.as_str(), "trusted");
    assert_eq!(HookTrustState::NeedsReview.as_str(), "needs_review");
    assert_eq!(HookTrustState::Blocked.as_str(), "blocked");
    assert_eq!(HookTrustState::Unknown.as_str(), "unknown");

    assert_eq!(HookDryRunMode::InspectOnly.as_str(), "inspect_only");
}

#[test]
fn hook_name_rejects_empty_or_unsafe_values() -> Result<()> {
    let name = HookName::new("audit-user-prompt")?;
    assert_eq!(name.as_str(), "audit-user-prompt");

    assert!(HookName::new("").is_err());
    assert!(HookName::new("../hook").is_err());
    assert!(HookName::new("hook name").is_err());
    assert!(HookName::new("hook/name").is_err());
    Ok(())
}

#[test]
fn hook_definition_blocks_external_execution_kinds_in_v0_6_4() -> Result<()> {
    let audit = HookDefinition::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000641")?,
        HookName::new("audit-user-prompt")?,
        HookSourceKind::Service,
        "service.default".to_owned(),
        vec![HookLifecycleEvent::UserPromptSubmitted],
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        vec![],
        None,
    )?;
    assert!(audit.action_kind.is_allowed_in_v0_6_4());
    assert_eq!(audit.blocked_reason.as_deref(), None);

    let command = HookDefinition::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000642")?,
        HookName::new("external-command")?,
        HookSourceKind::External,
        "external.local".to_owned(),
        vec![HookLifecycleEvent::PreToolUse],
        HookActionKind::ExternalCommand,
        HookState::Enabled,
        HookTrustState::NeedsReview,
        None,
        vec![CredentialReference::new("workspace.hook.default")?],
        None,
    )?;
    assert!(!command.action_kind.is_allowed_in_v0_6_4());
    assert_eq!(
        command.blocked_reason.as_deref(),
        Some("hook.action.execution_deferred")
    );
    Ok(())
}

#[test]
fn hook_audit_event_is_redaction_safe() -> Result<()> {
    let event = HookAuditEvent::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000643")?,
        HookName::new("audit-compaction")?,
        HookLifecycleEvent::CompactionCheckpoint,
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
        128,
    )?;

    assert_eq!(event.source_kind, HookSourceKind::Service);
    assert_eq!(event.source_id, "service.default");
    assert_eq!(event.evidence_bytes, 128);
    assert_eq!(
        event.credential_ref_summaries,
        vec!["credential:workspace.hook.default".to_owned()]
    );
    let serialized = serde_json::to_string(&event)?;
    assert!(serialized.contains("audit-compaction"));
    assert!(serialized.contains("audit_only"));
    assert!(serialized.contains("default-redaction"));
    assert!(!serialized.contains("sk-live-secret"));
    Ok(())
}

#[test]
fn hook_audit_event_requires_blocked_reason_for_blocked_projection() -> Result<()> {
    let missing_reason = HookAuditEvent::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000654")?,
        HookName::new("blocked-hook")?,
        HookLifecycleEvent::UserPromptSubmitted,
        HookSourceKind::External,
        "external.untrusted".to_owned(),
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Blocked,
        None,
        true,
        None,
        vec![],
        "default-redaction".to_owned(),
        vec!["none".to_owned()],
        0,
    );
    assert!(missing_reason.is_err());

    let bounded = HookAuditEvent::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000655")?,
        HookName::new("oversized-hook")?,
        HookLifecycleEvent::UserPromptSubmitted,
        HookSourceKind::External,
        "external.untrusted".to_owned(),
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        true,
        None,
        vec![],
        "default-redaction".to_owned(),
        vec!["none".to_owned()],
        HOOK_AUDIT_EVIDENCE_BYTES_LIMIT + 1,
    );
    assert!(bounded.is_err());
    Ok(())
}
