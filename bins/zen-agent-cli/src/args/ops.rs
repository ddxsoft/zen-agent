//! Canonical operational command surface.

use clap::Subcommand;

use super::{parse_non_blank, DiagnosticsCommand, OperatorMemoryCommand, StewardshipCommand};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum ApprovalScopeArg {
    #[default]
    Once,
    Session,
    #[value(name = "exact-rule")]
    ExactRule,
}

impl From<ApprovalScopeArg> for zen_agent_client::ApprovalScopeSnapshot {
    fn from(value: ApprovalScopeArg) -> Self {
        match value {
            ApprovalScopeArg::Once => Self::Once,
            ApprovalScopeArg::Session => Self::Session,
            ApprovalScopeArg::ExactRule => Self::ExactRule,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum ApprovalCommand {
    /// Read the redacted decision summary using the current team identity.
    Inspect {
        approval_request_id: String,
    },
    Approve {
        approval_request_id: String,
        #[arg(long, default_value = "approved from cli")]
        note: String,
        #[arg(long, value_enum, default_value_t, conflicts_with = "remember")]
        scope: ApprovalScopeArg,
        #[arg(long, help = "Deprecated: use --scope exact-rule instead")]
        remember: bool,
    },
    Deny {
        approval_request_id: String,
        #[arg(long, default_value = "denied from cli")]
        note: String,
    },
    Remembered,
    RevokeRemembered {
        remembered_approval_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum OpsMetricsCommand {
    /// Export the read-only zen.ops.metrics/v1 telemetry report.
    Export {
        #[arg(long, value_parser = parse_non_blank)]
        workspace: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        session: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        intent: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        since: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        until: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum OpsExecpolicyCommand {
    /// Inspect `<profile>/execpolicy.toml` and the effective read-only command families locally.
    Inspect {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum OpsWorkbenchCommand {
    /// Inspect the local workbench configuration and runtime discovery file without disclosing tokens.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Open the local static workbench UI in the default browser using a zero-query #fragment handoff.
    Open {
        /// Print the redacted workbench UI URL without launching a browser.
        #[arg(long)]
        no_browser: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum OpsCommand {
    Status {
        #[arg(long)]
        json: bool,
    },
    Doctor {
        #[arg(long)]
        json: bool,
        #[arg(long = "continue")]
        continue_on_failure: bool,
    },
    Compatibility,
    /// Emit a redacted compatibility snapshot with versions, digests, and counts only.
    CompatBundle {
        #[arg(long, value_parser = parse_non_blank)]
        program: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        skill: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Readiness {
        #[arg(long = "session")]
        session_id: Option<String>,
        #[arg(long = "prompt")]
        prompt_text: Option<String>,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
        #[arg(long = "shell-command")]
        shell_command: Option<String>,
        #[arg(long = "path")]
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Diagnostics {
        #[command(subcommand)]
        command: DiagnosticsCommand,
    },
    Approval {
        #[command(subcommand)]
        command: ApprovalCommand,
    },
    /// Inspect or clear the web result cache for the owner and workspace of a session.
    WebResultCache {
        session_id: String,
        #[arg(long)]
        clear: bool,
    },
    Stewardship {
        #[command(subcommand)]
        command: StewardshipCommand,
    },
    MemoryEvidence {
        workspace_id: String,
        #[arg(long)]
        goal_id: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long, default_value = "SESSION")]
        scope: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Memory {
        #[command(subcommand)]
        command: OperatorMemoryCommand,
    },
    /// Read-only operational metrics export (tokens, approval wait, autonomy, managed programs).
    Metrics {
        #[command(subcommand)]
        command: OpsMetricsCommand,
    },
    /// Inspect the local read-only shell execpolicy configuration.
    Execpolicy {
        #[command(subcommand)]
        command: OpsExecpolicyCommand,
    },
    /// Inspect the local embedded workbench configuration and runtime discovery status.
    Workbench {
        #[command(subcommand)]
        command: OpsWorkbenchCommand,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use crate::args::{Cli, Command};

    #[test]
    fn cli_parses_ops_metrics_export_flags() {
        let cli = Cli::try_parse_from([
            "zen",
            "ops",
            "metrics",
            "export",
            "--workspace",
            "ws1",
            "--intent",
            "intent_1",
            "--since",
            "2026-12-01T00:00:00Z",
            "--until",
            "2026-12-17T00:00:00Z",
            "--json",
        ])
        .expect("ops metrics export flags must parse");
        let Some(Command::Ops {
            command:
                OpsCommand::Metrics {
                    command:
                        OpsMetricsCommand::Export {
                            workspace,
                            session,
                            intent,
                            since,
                            until,
                            json,
                        },
                },
        }) = cli.command
        else {
            panic!("expected ops metrics export command");
        };
        assert_eq!(workspace.as_deref(), Some("ws1"));
        assert_eq!(session, None);
        assert_eq!(intent.as_deref(), Some("intent_1"));
        assert_eq!(since.as_deref(), Some("2026-12-01T00:00:00Z"));
        assert_eq!(until.as_deref(), Some("2026-12-17T00:00:00Z"));
        assert!(json);
    }

    #[test]
    fn cli_parses_ops_execpolicy_inspect() {
        let cli = Cli::try_parse_from(["zen", "ops", "execpolicy", "inspect", "--json"])
            .expect("ops execpolicy inspect must parse");
        let Some(Command::Ops {
            command:
                OpsCommand::Execpolicy {
                    command: OpsExecpolicyCommand::Inspect { json },
                },
        }) = cli.command
        else {
            panic!("expected ops execpolicy inspect command");
        };
        assert!(json);
    }
}

#[cfg(test)]
mod workbench_status_parse_tests {
    use super::*;
    use crate::args::{Cli, Command};
    use clap::Parser;

    #[test]
    fn cli_parses_ops_workbench_status() {
        let cli = Cli::try_parse_from(["zen", "ops", "workbench", "status", "--json"])
            .expect("ops workbench status must parse");
        let Some(Command::Ops {
            command:
                OpsCommand::Workbench {
                    command: OpsWorkbenchCommand::Status { json },
                },
        }) = cli.command
        else {
            panic!("expected ops workbench status command");
        };
        assert!(json);

        let cli = Cli::try_parse_from(["zen", "ops", "workbench", "status"])
            .expect("ops workbench status without json must parse");
        let Some(Command::Ops {
            command:
                OpsCommand::Workbench {
                    command: OpsWorkbenchCommand::Status { json },
                },
        }) = cli.command
        else {
            panic!("expected ops workbench status command");
        };
        assert!(!json);
    }
}
