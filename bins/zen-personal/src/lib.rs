//! Assembly library for the `zen-personal` single-user local edition.

use anyhow::{ensure, Result};
use zen_agent_service::config::ResolvedServiceConfig;

/// Fail-closed edition guard for `zen-personal serve`.
///
/// The personal single-user daemon must never run multi-user team deployments
/// (`team_enforced`) or Feishu team channel configurations.
pub fn validate_personal_serve_config(config: &ResolvedServiceConfig) -> Result<()> {
    ensure!(
        config.feishu.is_none(),
        "zen-personal does not support Feishu team channel integration; use zen-team"
    );
    let is_team = zen_agent_service::team_auth::team_mode(config)?;
    ensure!(
        !is_team,
        "zen-personal only supports auth.mode = local_dev_single_user; use zen-team for team_enforced server mode"
    );
    Ok(())
}
