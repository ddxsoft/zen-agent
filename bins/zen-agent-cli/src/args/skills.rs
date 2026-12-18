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
        /// Baseline report with case digests for the same skill and mode.
        /// Missing baseline cases fail the evaluation.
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
    /// Manage the active workflow stage for a session.
    Stage {
        #[command(subcommand)]
        command: SkillStageCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum SkillStageCommand {
    /// Set the active workflow stage for a session.
    Set {
        #[arg(value_parser = super::parse_non_blank)]
        stage: String,
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
        #[arg(long)]
        expected_revision: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Clear the active workflow stage for a session.
    Clear {
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
        #[arg(long)]
        expected_revision: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Show session skill state including the active workflow stage.
    Status {
        #[arg(long, value_parser = super::parse_non_blank)]
        session_id: String,
        #[arg(long)]
        json: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::Cli;
    use clap::Parser;

    fn parse_eval(args: &[&str]) -> Result<SkillCommand, clap::Error> {
        let cli = Cli::try_parse_from(args)?;
        match cli.command {
            Some(crate::args::Command::Skill { command }) => Ok(command),
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn cli_skill_eval_rejects_live_model_combined_with_predictions() {
        let error = parse_eval(&[
            "zen",
            "skill",
            "eval",
            "./pkg",
            "--live-model",
            "--predictions",
            "p.json",
        ])
        .expect_err("live model and predictions must conflict");
        assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn cli_skill_eval_parses_live_model_options_and_bounds_max_cases() {
        let command = parse_eval(&[
            "zen",
            "skill",
            "eval",
            "./pkg",
            "--live-model",
            "--provider",
            "demo",
            "--model",
            "m1",
            "--max-cases",
            "5",
        ])
        .expect("valid live model options");
        match command {
            SkillCommand::Eval {
                live_model,
                provider,
                model,
                max_cases,
                ..
            } => {
                assert!(live_model);
                assert_eq!(provider.as_deref(), Some("demo"));
                assert_eq!(model.as_deref(), Some("m1"));
                assert_eq!(max_cases, Some(5));
            }
            other => panic!("unexpected command: {other:?}"),
        }
        for bad in ["51", "0"] {
            let error = parse_eval(&[
                "zen",
                "skill",
                "eval",
                "./pkg",
                "--live-model",
                "--max-cases",
                bad,
            ])
            .expect_err("out-of-range max cases must be rejected");
            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
        }
    }

    #[test]
    fn cli_skill_stage_parses_set_clear_and_status() {
        match parse_eval(&[
            "zen",
            "skill",
            "stage",
            "set",
            "review",
            "--session-id",
            "sid-1",
        ])
        .expect("stage set")
        {
            SkillCommand::Stage {
                command:
                    SkillStageCommand::Set {
                        stage,
                        session_id,
                        expected_revision,
                        ..
                    },
            } => {
                assert_eq!(stage, "review");
                assert_eq!(session_id, "sid-1");
                assert_eq!(expected_revision, None);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        match parse_eval(&["zen", "skill", "stage", "clear", "--session-id", "sid-2"])
            .expect("stage clear")
        {
            SkillCommand::Stage {
                command: SkillStageCommand::Clear { session_id, .. },
            } => assert_eq!(session_id, "sid-2"),
            other => panic!("unexpected command: {other:?}"),
        }
        match parse_eval(&["zen", "skill", "stage", "status", "--session-id", "sid-3"])
            .expect("stage status")
        {
            SkillCommand::Stage {
                command: SkillStageCommand::Status { session_id, .. },
            } => assert_eq!(session_id, "sid-3"),
            other => panic!("unexpected command: {other:?}"),
        }
    }
}
