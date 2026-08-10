//! Canonical operational command surface.

use clap::Subcommand;

use super::{DiagnosticsCommand, OperatorMemoryCommand, StewardshipCommand};

#[derive(Debug, Subcommand)]
pub enum ApprovalCommand {
    Approve {
        approval_request_id: String,
        #[arg(long, default_value = "approved from cli")]
        note: String,
        #[arg(long)]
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
}
