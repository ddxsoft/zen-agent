//! Canonical skill-domain clap surface.

use clap::Subcommand;

use super::{
    LearningIntentCommand, SkillCandidateCommand, SkillLifecycleCommand, SkillPackageCommand,
    SkillsCommand,
};

#[derive(Debug, Subcommand)]
pub enum SkillCommand {
    /// Review a skill and confirm its use for this session.
    Use {
        #[arg(value_parser = super::parse_non_blank)]
        skill_name: String,
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
        #[arg(long, value_parser = super::parse_non_blank)]
        confirm: Option<String>,
    },
    /// Stop the session attachment and explain any remaining sources.
    Remove {
        #[arg(value_parser = super::parse_non_blank)]
        skill_name: String,
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
    },
    /// Read selection, last-turn usage and source scopes.
    Status {
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
        #[arg(long, default_value_t = 100)]
        page_size: u32,
        #[arg(long)]
        page_token: Option<String>,
        #[arg(long)]
        refresh: bool,
    },
    Catalog {
        #[command(subcommand)]
        command: SkillsCommand,
    },
    Packages {
        #[command(subcommand)]
        command: SkillPackageCommand,
    },
    Candidates {
        #[command(subcommand)]
        command: SkillCandidateCommand,
    },
    LearningIntents {
        #[command(subcommand)]
        command: LearningIntentCommand,
    },
    Lifecycle {
        #[command(subcommand)]
        command: SkillLifecycleCommand,
    },
    Extensions,
}
