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
        #[arg(long)]
        expected_revision: Option<u64>,
    },
    /// Stop the session attachment and explain any remaining sources.
    Remove {
        #[arg(value_parser = super::parse_non_blank)]
        skill_name: String,
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
    },
    /// Read selection, last-turn usage and source scopes (or workspace usage if session_id is omitted).
    Status {
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: Option<String>,
        #[arg(long, value_parser = super::parse_non_blank)]
        workspace_id: Option<String>,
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
    /// Run offline skill package contract evaluation with optional baseline regression gate.
    Eval {
        /// Skill package directory path (preferred) or installed skill name.
        #[arg(value_parser = super::parse_non_blank)]
        target: String,
        /// Dataset JSON file (defaults to the package examples.json).
        #[arg(long, value_parser = super::parse_non_blank)]
        dataset: Option<String>,
        /// Predictions JSON file for offline scoring.
        #[arg(long, value_parser = super::parse_non_blank, conflicts_with = "live_model")]
        predictions: Option<String>,
        /// Baseline zen.skill.eval/v1 report for drift comparison.
        #[arg(long, value_parser = super::parse_non_blank)]
        baseline: Option<String>,
        /// Opt in to a single-turn tool-free live model replay.
        #[arg(long)]
        live_model: bool,
        /// Provider id for --live-model.
        #[arg(long, value_parser = super::parse_non_blank, requires = "live_model")]
        provider: Option<String>,
        /// Model name for --live-model.
        #[arg(long, value_parser = super::parse_non_blank, requires = "live_model")]
        model: Option<String>,
        /// Maximum cases for --live-model (1..=50).
        #[arg(
            long,
            value_parser = clap::value_parser!(u32).range(1..=50),
            requires = "live_model"
        )]
        max_cases: Option<u32>,
        /// Write the sanitized report JSON atomically to this path.
        #[arg(long, value_parser = super::parse_non_blank)]
        write_report: Option<String>,
        /// Fail with exit code 6 on failing cases, baseline regressions, manifest drift, lower pass rate, or token increase.
        #[arg(long)]
        fail_on_regression: bool,
        #[arg(long)]
        json: bool,
    },
    Extensions,
}
