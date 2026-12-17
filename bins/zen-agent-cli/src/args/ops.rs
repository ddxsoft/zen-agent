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
}
