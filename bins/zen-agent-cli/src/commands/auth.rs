use crate::args::AuthCommand;
use anyhow::Result;
use tokio_util::sync::CancellationToken;
use zen_agent_client::auth::TeamAuthClient;

pub async fn run_auth_command(
    endpoint: String,
    command: AuthCommand,
    cancellation: &CancellationToken,
) -> Result<serde_json::Value> {
    let auth = TeamAuthClient::new(endpoint)?;
    Ok(match command {
        AuthCommand::Login { label } => serde_json::to_value(
            auth.login("cli", &label, cancellation, |info| {
                eprintln!(
                    "Open {}\nConfirmation code: {}\nExpires in {} seconds; Ctrl-C cancels.",
                    info.verification_uri, info.user_code, info.expires_in
                );
            })
            .await?,
        )?,
        AuthCommand::Status => serde_json::to_value(auth.status().await?)?,
        AuthCommand::Logout => serde_json::to_value(auth.logout().await?)?,
    })
}
