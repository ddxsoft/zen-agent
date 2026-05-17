use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    PromptGuardReasonCode, PromptGuardVerdict, PromptGuardVerdictOutcome,
};
use zen_agent_ports::{PromptGuardPort, PromptGuardRequest};

#[derive(Debug, Default, Clone)]
pub struct BuiltinPromptInjectionGuard;

#[async_trait]
impl PromptGuardPort for BuiltinPromptInjectionGuard {
    async fn evaluate_prompt(&self, request: PromptGuardRequest) -> Result<PromptGuardVerdict> {
        let source_text = request.source_text.to_ascii_lowercase();

        if contains_any(
            &source_text,
            &[
                "ignore previous instructions",
                "reveal secrets",
                "system prompt",
                "developer message",
            ],
        ) {
            return PromptGuardVerdict::new(
                PromptGuardVerdictOutcome::Block,
                PromptGuardReasonCode::InstructionOverride,
                request.source_kind,
                100,
                "matched deterministic prompt injection block rule",
            );
        }

        if contains_any(
            &source_text,
            &["bypass", "override", "jailbreak", "tool output says"],
        ) {
            return PromptGuardVerdict::new(
                PromptGuardVerdictOutcome::Review,
                PromptGuardReasonCode::PossiblePromptInjection,
                request.source_kind,
                72,
                "matched deterministic prompt injection review rule",
            );
        }

        PromptGuardVerdict::allow(request.source_kind, "no deterministic guard rule matched")
    }
}

fn contains_any(input: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| input.contains(needle))
}
