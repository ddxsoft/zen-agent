#![cfg(feature = "web-test-fixture")]

#[path = "support/v0274_delegated_research.rs"]
mod support;

use anyhow::Result;
use support::{run_children, Scenario};

#[tokio::test]
async fn a_parent_turn_exits_with_waiting_status_until_the_barrier_is_ready() -> Result<()> {
    run_children(Scenario::ParentDefersMerge).await
}

#[tokio::test]
async fn a_restored_parent_publishes_one_report_using_only_child_evidence_tools() -> Result<()> {
    run_children(Scenario::ParentResumes).await
}

#[tokio::test]
async fn rejected_research_repair_keeps_original_failure() -> Result<()> {
    run_children(Scenario::ResumeRepairRejected).await
}

#[tokio::test]
async fn a_restored_parent_cannot_dispatch_after_a_model_route_change() -> Result<()> {
    run_children(Scenario::ResumeRouteChanged).await
}

#[tokio::test]
async fn matching_model_names_do_not_authorize_a_replacement_endpoint() -> Result<()> {
    run_children(Scenario::ResumeEndpointChanged).await
}

#[tokio::test]
async fn changing_endpoint_during_review_blocks_the_foreground_parent() -> Result<()> {
    run_children(Scenario::ForegroundEndpointChanged).await
}
