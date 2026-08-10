//! Canonical configuration command surface.

use clap::Subcommand;

use super::{
    AutonomyCommand, DependencyCommand, ExternalSourceTrustCommand, ProfileCommand, RuntimeCommand,
};

#[derive(Debug, Subcommand)]
pub enum ProviderCommand {
    Status,
    Profiles,
    Check { profile_name: Option<String> },
    SwitchProfile { profile_name: String },
}

#[derive(Debug, Subcommand)]
pub enum ConfigModelCommand {
    Switch { model: String },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    Models,
    Provider {
        #[command(subcommand)]
        command: ProviderCommand,
    },
    Model {
        #[command(subcommand)]
        command: ConfigModelCommand,
    },
    Runtime {
        #[command(subcommand)]
        command: RuntimeCommand,
    },
    Dependency {
        #[command(subcommand)]
        command: DependencyCommand,
    },
    ExternalSourceTrust {
        #[command(subcommand)]
        command: ExternalSourceTrustCommand,
    },
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    Autonomy {
        #[command(subcommand)]
        command: AutonomyCommand,
    },
}
