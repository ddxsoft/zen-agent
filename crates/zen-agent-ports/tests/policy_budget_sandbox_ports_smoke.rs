use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    BudgetChargeRecord, BudgetUsageSnapshot, PolicyDecision, PolicyDecisionOutcome,
    PromptGuardReasonCode, PromptGuardSourceKind, PromptGuardVerdict, SandboxProfile,
    ToolPolicyRequest,
};
use zen_agent_ports::{
    BudgetLedgerPort, BudgetUsageQuery, PolicyEvaluatorPort, PromptGuardPort, PromptGuardRequest,
    SandboxProfileCatalogPort,
};

#[tokio::test]
async fn policy_evaluator_returns_allow_approval_or_deny() -> Result<()> {
    let evaluator = FakePolicyEvaluator;

    let native = evaluator
        .evaluate_tool_request(ToolPolicyRequest::test_tool("native.echo"))
        .await?;
    let legacy = evaluator
        .evaluate_tool_request(ToolPolicyRequest::test_tool("legacy.echo"))
        .await?;
    let unknown = evaluator
        .evaluate_tool_request(ToolPolicyRequest::test_tool("unknown.tool"))
        .await?;

    assert_eq!(native.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(legacy.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(unknown.outcome, PolicyDecisionOutcome::Deny);
    Ok(())
}

#[tokio::test]
async fn budget_ledger_records_session_usage() -> Result<()> {
    let ledger = FakeBudgetLedger::default();

    ledger
        .record_budget_charge(BudgetChargeRecord::test_session_tool_charge("session-1", 1))
        .await?;
    let usage = ledger
        .get_budget_usage(BudgetUsageQuery::session("session-1"))
        .await?;

    assert_eq!(usage.consumed_tool_units, 1);
    Ok(())
}

#[tokio::test]
async fn sandbox_catalog_resolves_no_external_access_profile() -> Result<()> {
    let catalog = FakeSandboxProfileCatalog;
    let profile = catalog.get_sandbox_profile("NO_EXTERNAL_ACCESS").await?;

    assert_eq!(profile.name, "NO_EXTERNAL_ACCESS");
    assert!(profile.capabilities.is_empty());
    Ok(())
}

#[tokio::test]
async fn prompt_guard_port_returns_guard_verdicts() -> Result<()> {
    let guard = NoopPromptGuard;

    let verdict = guard
        .evaluate_prompt(PromptGuardRequest {
            workspace_id: "workspace-1".to_owned(),
            session_id: Some("session-1".to_owned()),
            task_id: Some("task-1".to_owned()),
            source_kind: PromptGuardSourceKind::UserPrompt,
            source_text: "hello".to_owned(),
        })
        .await?;

    assert_eq!(verdict.outcome.as_str(), "ALLOW");
    assert_eq!(verdict.reason_code, PromptGuardReasonCode::Safe);
    Ok(())
}

struct FakePolicyEvaluator;

#[async_trait]
impl PolicyEvaluatorPort for FakePolicyEvaluator {
    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision> {
        let decision = match request.tool_name.as_str() {
            "native.echo" => PolicyDecision::allow(&request.tool_name, "allowlisted"),
            "legacy.echo" => {
                PolicyDecision::require_approval(&request.tool_name, "legacy compatibility")
            }
            _ => PolicyDecision::deny(&request.tool_name, "tool is not allowlisted"),
        };
        Ok(decision)
    }
}

#[derive(Default, Clone)]
struct FakeBudgetLedger {
    charges: Arc<Mutex<Vec<BudgetChargeRecord>>>,
}

#[async_trait]
impl BudgetLedgerPort for FakeBudgetLedger {
    async fn record_budget_charge(&self, charge: BudgetChargeRecord) -> Result<()> {
        self.charges.lock().expect("budget charges").push(charge);
        Ok(())
    }

    async fn get_budget_usage(&self, query: BudgetUsageQuery) -> Result<BudgetUsageSnapshot> {
        let consumed_tool_units = self
            .charges
            .lock()
            .expect("budget charges")
            .iter()
            .filter(|charge| charge.session_id == query.session_id)
            .map(|charge| charge.tool_units)
            .sum();
        Ok(BudgetUsageSnapshot {
            session_id: query.session_id,
            consumed_tool_units,
        })
    }
}

struct FakeSandboxProfileCatalog;

#[async_trait]
impl SandboxProfileCatalogPort for FakeSandboxProfileCatalog {
    async fn get_sandbox_profile(&self, name: &str) -> Result<SandboxProfile> {
        let mut profile = SandboxProfile::no_external_access();
        profile.name = name.to_owned();
        Ok(profile)
    }
}

struct NoopPromptGuard;

#[async_trait]
impl PromptGuardPort for NoopPromptGuard {
    async fn evaluate_prompt(
        &self,
        request: PromptGuardRequest,
    ) -> Result<PromptGuardVerdict> {
        assert_eq!(request.source_kind, PromptGuardSourceKind::UserPrompt);
        Ok(PromptGuardVerdict::allow(
            PromptGuardSourceKind::UserPrompt,
            "safe",
        )?)
    }
}
