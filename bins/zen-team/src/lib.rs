//! Assembly library for the `zen-team` Linux small-team server edition.

use anyhow::{ensure, Result};
use zen_agent_service::config::ResolvedServiceConfig;

/// Fail-closed edition guard for `zen-team serve`.
///
/// The team server binary must never silently fall back to single-user local
/// development mode (`local_dev_single_user`).
pub fn validate_team_serve_config(config: &ResolvedServiceConfig) -> Result<()> {
    let is_team = zen_agent_service::team_auth::team_mode(config)?;
    ensure!(
        is_team,
        "zen-team requires auth.mode = team_enforced; use zen-personal for local_dev_single_user mode"
    );
    Ok(())
}
