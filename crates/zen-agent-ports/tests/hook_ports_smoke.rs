use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    HookActionKind, HookAuditEvent, HookDefinition, HookDryRunMode, HookId, HookLifecycleEvent,
    HookName, HookSourceKind, HookState, HookTrustState,
};
use zen_agent_ports::{
    HookAuditEventQuery, HookAuditEventSnapshot, HookAuditPort, HookDryRunProjectionSnapshot,
    HookEligibilityRequest, HookEligibilitySnapshot, HookLifecycleObservationSnapshot,
    HookLifecycleReadinessQuery, HookLifecycleReadinessSnapshot, HookRegistryPort,
    SetHookStateRequest,
};

#[derive(Clone, Default)]
struct InMemoryHookRegistry {
    hooks: Arc<Mutex<Vec<HookDefinition>>>,
    audit_events: Arc<Mutex<Vec<HookAuditEvent>>>,
}

#[async_trait]
impl HookRegistryPort for InMemoryHookRegistry {
    async fn list_hook_definitions(&self) -> Result<Vec<HookDefinition>> {
        Ok(self
            .hooks
            .lock()
            .expect("hook registry lock poisoned")
            .clone())
    }

    async fn get_hook_definition(&self, name: &HookName) -> Result<Option<HookDefinition>> {
        Ok(self
            .hooks
            .lock()
            .expect("hook registry lock poisoned")
            .iter()
            .find(|hook| &hook.hook_name == name)
            .cloned())
    }

    async fn upsert_hook_definition(&self, definition: HookDefinition) -> Result<HookDefinition> {
        let mut hooks = self.hooks.lock().expect("hook registry lock poisoned");
        if let Some(existing) = hooks
            .iter_mut()
            .find(|hook| hook.hook_name == definition.hook_name)
        {
            *existing = definition.clone();
        } else {
            hooks.push(definition.clone());
        }
        Ok(definition)
    }

    async fn set_hook_state(&self, request: SetHookStateRequest) -> Result<Option<HookDefinition>> {
        let mut hooks = self.hooks.lock().expect("hook registry lock poisoned");
        let Some(hook) = hooks
            .iter_mut()
            .find(|hook| hook.hook_name == request.hook_name)
        else {
            return Ok(None);
        };
        hook.state = request.state;
        hook.blocked_reason = match request.state {
            HookState::Disabled => Some(
                request
                    .reason_code
                    .unwrap_or_else(|| "hook.disabled_by_operator".to_owned()),
            ),
            HookState::Enabled if !hook.action_kind.is_allowed_in_v0_6_4() => {
                Some("hook.action.execution_deferred".to_owned())
            }
            HookState::Enabled => None,
            HookState::Blocked | HookState::SetupNeeded => request.reason_code,
        };
        Ok(Some(hook.clone()))
    }

    async fn lifecycle_readiness(
        &self,
        _query: HookLifecycleReadinessQuery,
    ) -> Result<HookLifecycleReadinessSnapshot> {
        let hooks = self.list_hook_definitions().await?;
        Ok(HookLifecycleReadinessSnapshot::from_definitions(hooks))
    }

    async fn evaluate_eligibility(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<Vec<HookEligibilitySnapshot>> {
        Ok(self
            .list_hook_definitions()
            .await?
            .into_iter()
            .filter(|hook| hook.lifecycle_events.contains(&request.lifecycle_event))
            .map(|hook| {
                HookEligibilitySnapshot::from_definition_for_event(hook, request.lifecycle_event)
            })
            .collect())
    }

    async fn dry_run_lifecycle(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<HookDryRunProjectionSnapshot> {
        let total_hooks = self.list_hook_definitions().await?.len();
        let eligibility = self.evaluate_eligibility(request).await?;
        Ok(HookDryRunProjectionSnapshot::from_eligibility(
            request.lifecycle_event,
            request.dry_run_mode,
            eligibility,
            total_hooks,
        ))
    }
}

#[async_trait]
impl HookAuditPort for InMemoryHookRegistry {
    async fn record_hook_audit_event(&self, event: HookAuditEvent) -> Result<()> {
        self.audit_events
            .lock()
            .expect("hook audit lock poisoned")
            .push(event);
        Ok(())
    }

    async fn list_hook_audit_events(
        &self,
        query: HookAuditEventQuery,
    ) -> Result<Vec<HookAuditEvent>> {
        let mut events = self
            .audit_events
            .lock()
            .expect("hook audit lock poisoned")
            .clone()
            .into_iter()
            .filter(|event| {
                query
                    .hook_name
                    .as_ref()
                    .is_none_or(|name| &event.hook_name == name)
            })
            .filter(|event| {
                query
                    .lifecycle_event
                    .is_none_or(|kind| event.lifecycle_event == kind)
            })
            .collect::<Vec<_>>();
        events.truncate(query.limit);
        Ok(events)
    }
}

#[tokio::test]
async fn hook_registry_port_returns_readiness_without_execution() -> Result<()> {
    let registry = InMemoryHookRegistry::default();
    registry
        .hooks
        .lock()
        .expect("hook registry lock poisoned")
        .push(HookDefinition::new(
            HookId::new_for_test("00000000-0000-0000-0000-000000000644")?,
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
        )?);

    let readiness = registry
        .lifecycle_readiness(HookLifecycleReadinessQuery {
            dry_run_mode: HookDryRunMode::InspectOnly,
        })
        .await?;
    assert_eq!(readiness.total_count, 1);
    assert_eq!(readiness.enabled_count, 1);
    assert_eq!(readiness.blocked_count, 0);
    assert_eq!(readiness.side_effects, "none");

    let eligible = registry
        .evaluate_eligibility(HookEligibilityRequest {
            lifecycle_event: HookLifecycleEvent::UserPromptSubmitted,
            dry_run_mode: HookDryRunMode::InspectOnly,
        })
        .await?;
    assert_eq!(eligible.len(), 1);
    assert_eq!(eligible[0].matched, true);
    assert!(!serde_json::to_string(&eligible)?.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn hook_audit_port_records_lifecycle_observation_snapshots() -> Result<()> {
    let registry = InMemoryHookRegistry::default();
    let event = HookAuditEvent::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000656")?,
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
        vec![],
        "default-redaction".to_owned(),
        vec!["none".to_owned()],
        64,
    )?;

    registry.record_hook_audit_event(event).await?;
    let query = HookAuditEventQuery::new(
        Some(HookName::new("audit-user-prompt")?),
        Some(HookLifecycleEvent::UserPromptSubmitted),
        10,
    )?;
    let listed = registry.list_hook_audit_events(query).await?;
    assert_eq!(listed.len(), 1);

    let snapshot = HookAuditEventSnapshot::from_event(&listed[0]);
    assert_eq!(snapshot.hook_name, "audit-user-prompt");
    assert_eq!(snapshot.source_kind, "service");
    assert_eq!(snapshot.redaction_marker, "default-redaction");
    assert_eq!(snapshot.evidence_bytes, 64);

    let lifecycle = HookLifecycleObservationSnapshot::from_audit_events(
        HookLifecycleEvent::UserPromptSubmitted,
        vec![snapshot],
        2,
    );
    assert_eq!(lifecycle.observed_count, 1);
    assert_eq!(lifecycle.matched_count, 1);
    assert_eq!(lifecycle.blocked_count, 0);
    assert_eq!(lifecycle.skipped_count, 1);
    assert_eq!(lifecycle.side_effects, vec!["none"]);
    Ok(())
}

#[test]
fn hook_audit_query_rejects_unbounded_limits() -> Result<()> {
    assert!(HookAuditEventQuery::new(None, None, 0).is_err());
    assert!(HookAuditEventQuery::new(None, None, 501).is_err());
    assert!(HookAuditEventQuery::new(None, None, 500).is_ok());
    Ok(())
}

#[tokio::test]
async fn hook_registry_port_updates_state_and_projects_dry_run() -> Result<()> {
    let registry = InMemoryHookRegistry::default();
    let audit = HookDefinition::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000645")?,
        HookName::new("audit-pre-tool")?,
        HookSourceKind::Service,
        "service.default".to_owned(),
        vec![HookLifecycleEvent::PreToolUse],
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        vec![],
        None,
    )?;
    let external = HookDefinition::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000646")?,
        HookName::new("external-pre-tool")?,
        HookSourceKind::Plugin,
        "plugin.external".to_owned(),
        vec![HookLifecycleEvent::PreToolUse],
        HookActionKind::ExternalCommand,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        vec![],
        None,
    )?;
    let skipped = HookDefinition::new(
        HookId::new_for_test("00000000-0000-0000-0000-000000000647")?,
        HookName::new("audit-post-tool")?,
        HookSourceKind::Service,
        "service.default".to_owned(),
        vec![HookLifecycleEvent::PostToolUse],
        HookActionKind::AuditOnly,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        vec![],
        None,
    )?;
    registry.upsert_hook_definition(audit).await?;
    registry.upsert_hook_definition(external).await?;
    registry.upsert_hook_definition(skipped).await?;

    let disabled = registry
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

    let enabled = registry
        .set_hook_state(SetHookStateRequest {
            hook_name: HookName::new("audit-pre-tool")?,
            state: HookState::Enabled,
            reason_code: None,
        })
        .await?
        .expect("enabled hook");
    assert_eq!(enabled.state, HookState::Enabled);
    assert_eq!(enabled.blocked_reason, None);

    let external_enabled = registry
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

    let projection = registry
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
    assert_eq!(projection.eligible_hook_names, vec!["audit-pre-tool"]);
    assert!(projection
        .blocked_reasons
        .contains(&"hook.action.execution_deferred".to_owned()));
    Ok(())
}
