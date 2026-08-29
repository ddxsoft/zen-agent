#[path = "v0191_m5_support/frontier_endurance.rs"]
mod frontier_endurance;

use anyhow::Result;

#[tokio::test]
async fn truth_digest_and_event_inventory_are_immutable_across_fold() -> Result<()> {
    frontier_endurance::assert_truth_immutable().await
}

#[tokio::test]
async fn committed_frontier_sequence_is_strictly_monotonic() -> Result<()> {
    frontier_endurance::assert_monotonic_product_frontier().await
}

#[tokio::test]
async fn warm_steady_state_projection_stays_within_budget() -> Result<()> {
    frontier_endurance::assert_warm_projection_budget().await
}

#[tokio::test]
async fn all_reads_and_two_recomputes_share_one_invocation_ledger() -> Result<()> {
    frontier_endurance::assert_one_ledger_across_recomputes().await
}

#[tokio::test]
async fn oversized_event_never_materializes_or_crosses_hard_limits() -> Result<()> {
    frontier_endurance::assert_oversized_rejected_before_materialization().await
}

#[tokio::test]
async fn successful_advance_never_reloads_covered_prefix() -> Result<()> {
    frontier_endurance::assert_covered_prefix_zero_reload().await
}

#[test]
fn active_chain_is_reported_separately_and_final_guarded() -> Result<()> {
    frontier_endurance::assert_active_chain_and_final_guard()
}

#[tokio::test]
async fn provider_window_changes_do_not_remove_structural_replay_bound() -> Result<()> {
    frontier_endurance::assert_provider_window_independent_bound().await
}
