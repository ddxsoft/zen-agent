use super::composition::{RuntimeOptions, RuntimeOptionsSnapshot};

impl RuntimeOptions {
    pub(crate) fn snapshot(&self) -> RuntimeOptionsSnapshot {
        let recall_decision =
            crate::resolve_recall_runtime_decision(&self.recall_rollout_policy, "runtime-default")
                .expect("composed recall rollout policy must be valid");
        let calibration_decision = crate::resolve_calibration_runtime(
            &self.calibration_rollout_policy,
            "runtime-default",
            &zen_agent_domain::CalibrationKey {
                provider_id: "runtime-default".to_owned(),
                model_id: "runtime-default".to_owned(),
                estimator_revision: 1,
            },
            crate::CalibrationBucketStatus::Active {
                effective_ratio_millis: 1_000,
            },
        );
        RuntimeOptionsSnapshot {
            maintenance_backend_configured: self.maintenance.is_some(),
            credential_pool_configured: self.credential_pool.is_some(),
            mcp_client_configured: self.mcp_client.is_some(),
            mcp_operator_store_configured: self.mcp_operator_store.is_some(),
            hook_registry_configured: self.hook_registry.is_some(),
            remote_registry_catalog_configured: self.remote_registry_catalog.is_some(),
            llm_compaction_enabled: self.llm_compaction_policy.enabled,
            llm_compaction_deterministic_fallback_available: true,
            hybrid_recall_enabled: self.context_budget_policy.hybrid_recall_enabled,
            remote_embedding_enabled: self.context_budget_policy.remote_embedding_enabled,
            memory_deposition_enabled: self.memory_deposition_policy.enabled,
            knowledge_configured: self.knowledge.is_some(),
            skill_discovery_tools_enabled: self.skill_discovery_tools_enabled,
            skill_daily_use_ui_enabled: self.skill_daily_use_ui_enabled,
            skill_proposal_creation_enabled: self.skill_proposal_creation_enabled,
            session_skill_prompt_inheritance_enabled: self.session_skill_prompt_inheritance_enabled,
            frontier_release_default: self.frontier_release_default,
            frontier_kill_switch: self.frontier_kill_switch,
            semantic_fold_enabled: self.semantic_fold_runtime_config.enabled,
            semantic_fold_kill_switch: self.semantic_fold_runtime_config.kill_switch,
            semantic_fold_allowlisted_workspace_count: self
                .semantic_fold_runtime_config
                .workspace_allowlist
                .len(),
            semantic_fold_allowlisted_route_count: self
                .semantic_fold_runtime_config
                .route_allowlist
                .len(),
            semantic_fold_release_default_enabled: false,
            recall_rollout_configured_mode: self.recall_rollout_policy.configured_mode,
            recall_rollout_effective_default: recall_decision.effective_production,
            recall_rollout_kill_switch: self.recall_rollout_policy.kill_switch,
            recall_rollout_canary_basis_points: self.recall_rollout_policy.canary_basis_points,
            calibration_rollout_configured_mode: self.calibration_rollout_policy.configured_mode,
            calibration_rollout_effective_default: calibration_decision
                .decision
                .effective_production,
            calibration_rollout_kill_switch: self.calibration_rollout_policy.kill_switch,
            calibration_rollout_canary_basis_points: self
                .calibration_rollout_policy
                .canary_basis_points,
        }
    }
}
