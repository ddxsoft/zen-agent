#![cfg(feature = "web-test-fixture")]

#[path = "support/v0274_delegated_research.rs"]
mod support;

use anyhow::Result;
use support::{run_children, Scenario};

#[tokio::test]
async fn approved_children_publish_only_verified_research() -> Result<()> {
    run_children(Scenario::Verified).await
}

#[tokio::test]
async fn invalid_repair_cannot_publish_a_child_result() -> Result<()> {
    run_children(Scenario::InvalidReport).await
}

#[tokio::test]
async fn research_children_cannot_call_hidden_tools() -> Result<()> {
    run_children(Scenario::ForbiddenTools).await
}

#[tokio::test]
async fn research_children_cannot_dispatch_an_over_budget_batch() -> Result<()> {
    run_children(Scenario::OverBudget).await
}

#[tokio::test]
async fn a_pre_tool_hook_blocks_child_web_dispatch() -> Result<()> {
    run_children(Scenario::BlockedHook).await
}

#[tokio::test]
async fn credentials_changed_during_request_preparation_block_dispatch() -> Result<()> {
    run_children(Scenario::CredentialRotation).await
}

#[tokio::test]
async fn research_children_cannot_dispatch_outside_the_approved_domains() -> Result<()> {
    run_children(Scenario::OutsideDomain).await
}

#[tokio::test]
async fn an_expired_child_does_not_invoke_the_model_or_web_provider() -> Result<()> {
    run_children(Scenario::Expired).await
}
