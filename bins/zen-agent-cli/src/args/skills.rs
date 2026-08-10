//! Canonical skill-domain clap surface.

use clap::Subcommand;

use super::{
    LearningIntentCommand, SkillCandidateCommand, SkillLifecycleCommand, SkillPackageCommand,
    SkillsCommand,
};

#[derive(Debug, Subcommand)]
pub enum SkillCommand {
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
