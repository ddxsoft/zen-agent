use anyhow::Result;

use crate::args::CallArgs;

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult};

pub(crate) async fn dispatch(context: &CommandContext, args: CallArgs) -> Result<()> {
    let _ = crate::run_call_command(
        context.client.endpoint().to_owned(),
        args.method,
        args.params,
    )
    .await?;
    Ok(())
}

pub(crate) async fn dispatch_typed(context: &CommandContext, args: CallArgs) -> CommandResult {
    let data = crate::call::run_call_typed(
        context.client.endpoint().to_owned(),
        args.method,
        args.params,
    )
    .await
    .map_err(super::map_anyhow_error)?;
    let rendered = serde_json::to_string_pretty(&data)
        .map_err(|_| crate::output::CliError::output_write_failed())?;
    Ok(CommandOutcome::success(CommandPayload::text(
        data,
        format!("{rendered}\n"),
    )))
}
