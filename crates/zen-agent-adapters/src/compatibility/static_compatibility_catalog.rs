use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{CompatibilityEntry, CompatibilityStatus};
use zen_agent_ports::CompatibilityCatalogPort;

#[derive(Debug, Clone)]
pub struct StaticCompatibilityCatalog {
    entries: Vec<CompatibilityEntry>,
}

impl StaticCompatibilityCatalog {
    pub fn for_p5_m4() -> Self {
        Self {
            entries: vec![
                CompatibilityEntry {
                    entry_id: "tool.echo_alias".to_owned(),
                    legacy_surface: "tool:echo".to_owned(),
                    replacement_surface: "tool:native.echo or tool:legacy.echo".to_owned(),
                    status: CompatibilityStatus::Retired,
                    operator_action: "Use tool:native.echo {\"text\":\"...\"} for the preferred path, or tool:legacy.echo only when an approval-gated compatibility bridge is still required.".to_owned(),
                    evidence_ref: "crates/zen-agent-adapters/src/tools/registry.rs".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "tool.legacy.echo".to_owned(),
                    legacy_surface: "tool:legacy.echo".to_owned(),
                    replacement_surface: "explicit approval-gated compatibility bridge".to_owned(),
                    status: CompatibilityStatus::RetainedCompat,
                    operator_action: "Keep usage narrow and approval-gated; prefer tool:native.echo for steady-state v0.1 paths.".to_owned(),
                    evidence_ref: "crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "tool.native.fs.read".to_owned(),
                    legacy_surface: "workspace file read".to_owned(),
                    replacement_surface: "native.fs.read".to_owned(),
                    status: CompatibilityStatus::SupportedBaseline,
                    operator_action: "Approval-free read-only workspace access; boundary checked.".to_owned(),
                    evidence_ref: "crates/zen-agent-adapters/src/tools/native_tool_executor.rs".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "tool.native.fs.write".to_owned(),
                    legacy_surface: "workspace file write".to_owned(),
                    replacement_surface: "native.fs.write".to_owned(),
                    status: CompatibilityStatus::SupportedBaseline,
                    operator_action: "Approval required; workspace boundary checked.".to_owned(),
                    evidence_ref: "crates/zen-agent-adapters/src/tools/native_tool_executor.rs".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "tool.native.shell.run".to_owned(),
                    legacy_surface: "terminal command".to_owned(),
                    replacement_surface: "native.shell.run".to_owned(),
                    status: CompatibilityStatus::SupportedBaseline,
                    operator_action: "Approval required; bounded non-interactive shell from workspace root.".to_owned(),
                    evidence_ref: "crates/zen-agent-adapters/src/tools/native_tool_executor.rs".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "module.cli_py".to_owned(),
                    legacy_surface: "cli.py".to_owned(),
                    replacement_surface: "zen-agent-cli".to_owned(),
                    status: CompatibilityStatus::Replaced,
                    operator_action: "Use profile-aware zen-agent-cli commands against the Rust control-plane.".to_owned(),
                    evidence_ref: "docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "module.ui_tui".to_owned(),
                    legacy_surface: "ui-tui/".to_owned(),
                    replacement_surface: "zen-agent-tui".to_owned(),
                    status: CompatibilityStatus::Replaced,
                    operator_action: "Use the Rust TUI against zen-agent-service rather than the old Node/Ink surface.".to_owned(),
                    evidence_ref: "docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "module.tui_gateway".to_owned(),
                    legacy_surface: "tui_gateway/".to_owned(),
                    replacement_surface: "zen-agent-service + gRPC".to_owned(),
                    status: CompatibilityStatus::Replaced,
                    operator_action: "Route TUI traffic through the Rust control-plane only; do not restore a Python bridge.".to_owned(),
                    evidence_ref: "docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "module.hermes_state".to_owned(),
                    legacy_surface: "hermes_state.py".to_owned(),
                    replacement_surface: "zen-agent-adapters/sqlite runtime stores".to_owned(),
                    status: CompatibilityStatus::Replaced,
                    operator_action: "Treat the Rust SQLite-backed stores as the source of truth for local runtime state.".to_owned(),
                    evidence_ref: "docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "module.gateway".to_owned(),
                    legacy_surface: "gateway/".to_owned(),
                    replacement_surface: "gateway.loopback + SubmitGatewayPrompt".to_owned(),
                    status: CompatibilityStatus::SupportedBaseline,
                    operator_action: "External adapters must submit through the published control-plane ingress path.".to_owned(),
                    evidence_ref: "docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md".to_owned(),
                },
                CompatibilityEntry {
                    entry_id: "module.plugins".to_owned(),
                    legacy_surface: "plugins/".to_owned(),
                    replacement_surface: "extension catalog + plugin control-plane consumption".to_owned(),
                    status: CompatibilityStatus::SupportedBaseline,
                    operator_action: "Consume only supported RPCs and keep plugin access inside the control-plane boundary.".to_owned(),
                    evidence_ref: "docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md".to_owned(),
                },
            ],
        }
    }
}

#[async_trait]
impl CompatibilityCatalogPort for StaticCompatibilityCatalog {
    async fn list_entries(&self) -> Result<Vec<CompatibilityEntry>> {
        Ok(self.entries.clone())
    }
}
