use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Sign in once for CLI, TUI and ACP at this service address.
    Login {
        #[arg(long, default_value = "Zen CLI")]
        label: String,
    },
    /// Verify the current credential with the service.
    Status,
    /// Clear the local credential and revoke it at the service.
    Logout,
}
