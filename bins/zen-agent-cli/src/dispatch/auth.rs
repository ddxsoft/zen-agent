use super::{CommandContext, CommandResult, DispatchRoute};
use crate::args::AuthCommand;

pub(crate) fn route(command: &AuthCommand) -> DispatchRoute {
    DispatchRoute::new(
        "auth",
        match command {
            AuthCommand::Login { .. } => "login",
            AuthCommand::Status => "status",
            AuthCommand::Logout => "logout",
        },
    )
}
pub(crate) async fn dispatch(context: &CommandContext, command: AuthCommand) -> anyhow::Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: AuthCommand,
) -> CommandResult {
    let value = crate::run_auth_command(
        context.client.endpoint().to_owned(),
        command,
        &context.cancellation,
    )
    .await
    .map_err(super::map_anyhow_error)?;
    let human = if let Some(user) = value.get("user_id").and_then(serde_json::Value::as_str) {
        format!(
            "Signed in as {} ({user}, {}).",
            value["display_name"].as_str().unwrap_or(""),
            value["org_role"].as_str().unwrap_or("")
        )
    } else if let Some(warning) = value.get("warning").and_then(serde_json::Value::as_str) {
        warning.to_owned()
    } else {
        "Signed out; local credential cleared and service token revoked (if present).".into()
    };
    super::snapshot_outcome(&value, human, None)
}
