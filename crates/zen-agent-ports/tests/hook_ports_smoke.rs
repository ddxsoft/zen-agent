use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    HookActionKind, HookDefinition, HookDryRunMode, HookId, HookLifecycleEvent, HookName,
    HookSourceKind, HookState, HookTrustState,
};
use zen_agent_ports::{
    HookEligibilityRequest, HookEligibilitySnapshot, HookLifecycleReadinessQuery,
    HookLifecycleReadinessSnapshot, HookRegistryPort,
};

#[derive(Clone, Default)]
struct InMemoryHookRegistry {
    hooks: Arc<Mutex<Vec<HookDefinition>>>,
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
            .map(HookEligibilitySnapshot::from_definition)
            .collect())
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
