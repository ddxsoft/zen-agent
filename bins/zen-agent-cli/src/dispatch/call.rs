use anyhow::Result;

use crate::args::CallArgs;

use super::CommandContext;

pub(crate) async fn dispatch(context: &CommandContext, args: CallArgs) -> Result<()> {
    super::print_json_command_result(crate::run_call_command(
        context.client.endpoint().to_owned(),
        args.method,
        args.params,
    ))
    .await
}
