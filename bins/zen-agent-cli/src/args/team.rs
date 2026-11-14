use clap::{Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Subcommand)]
pub enum TeamCommand {
    User {
        #[command(subcommand)]
        command: TeamUserCommand,
    },
    Project {
        #[command(subcommand)]
        command: TeamProjectCommand,
    },
    Quota {
        #[command(subcommand)]
        command: TeamQuotaCommand,
    },
    Audit {
        #[command(subcommand)]
        command: TeamAuditCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum TeamUserCommand {
    Enable { user_id: String },
    Disable { user_id: String },
}
#[derive(Debug, Subcommand)]
pub enum TeamProjectCommand {
    Member {
        #[command(subcommand)]
        command: TeamProjectMemberCommand,
    },
}
#[derive(Debug, Subcommand)]
pub enum TeamProjectMemberCommand {
    Set {
        project_id: String,
        user_id: String,
        #[arg(value_parser=["maintainer", "developer"])]
        role: String,
    },
    Remove {
        project_id: String,
        user_id: String,
    },
}
#[derive(Debug, Subcommand)]
pub enum TeamAuditCommand {
    Export {
        #[arg(long, value_parser=["csv", "jsonl"], default_value="jsonl")]
        format: String,
        #[arg(id = "audit_output", long = "output")]
        output: PathBuf,
        /// UTC RFC3339; defaults to seven days before --to. Maximum window: 31 days.
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        project_id: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TeamQuotaScope {
    User,
    Project,
}
impl TeamQuotaScope {
    pub fn resource(self) -> &'static str {
        match self {
            Self::User => "users",
            Self::Project => "projects",
        }
    }
}
#[derive(Debug, Subcommand)]
pub enum TeamQuotaCommand {
    /// Show current quota and usage for a user or project.
    Show { scope: TeamQuotaScope, id: String },
    /// Update explicitly supplied quotas; requires a current Admin.
    Set {
        scope: TeamQuotaScope,
        id: String,
        #[arg(long)]
        daily_token_quota: Option<u64>,
        #[arg(long)]
        max_concurrent_sessions: Option<u64>,
        /// Total retained bytes; shrinking does not delete existing data.
        #[arg(long)]
        max_storage_bytes: Option<u64>,
    },
}
