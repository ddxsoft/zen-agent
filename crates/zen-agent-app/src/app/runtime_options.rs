use super::composition::{RuntimeOptions, RuntimeOptionsSnapshot};

impl RuntimeOptions {
    pub(crate) fn snapshot(&self) -> RuntimeOptionsSnapshot {
        RuntimeOptionsSnapshot {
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
            skill_proposal_creation_enabled: self.skill_proposal_creation_enabled,
            session_skill_prompt_inheritance_enabled: self.session_skill_prompt_inheritance_enabled,
            frontier_release_default: self.frontier_release_default,
            frontier_kill_switch: self.frontier_kill_switch,
        }
    }
}
