#![cfg(feature = "web-test-fixture")]

#[path = "support/v0274_delegated_research.rs"]
mod support;

use anyhow::Result;
use support::{run_children, Scenario};

#[tokio::test]
async fn the_parent_report_can_cite_a_delivered_child_page() -> Result<()> {
    run_children(Scenario::ParentCitesChild).await
}

#[tokio::test]
async fn the_parent_cannot_cite_an_undelivered_page_from_a_report() -> Result<()> {
    run_children(Scenario::ParentMetadataOnly).await
}
