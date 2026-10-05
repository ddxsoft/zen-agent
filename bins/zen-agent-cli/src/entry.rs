use crate::args::{Cli, Command, CompletionShell};
use crate::dispatch::{RootExecution, RootOutcome};
use crate::input::InvocationInput;
use clap::Parser;
use std::io::IsTerminal;

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}

pub fn run() -> std::process::ExitCode {
    std::process::ExitCode::from(execute())
}

fn execute() -> u8 {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(error) => return write_startup_error(error),
    };
    if let Some(Command::Completions { shell }) = &cli.command {
        return match write_completions(*shell) {
            Ok(()) => 0,
            Err(error) => write_startup_error(error),
        };
    }
    let color = cli.color;
    let output = match crate::output::resolve_output_mode(cli.output, cli.json) {
        Ok(output) => output,
        Err(error) => {
            return write_cli_error(
                error,
                cli.output.unwrap_or(crate::output::OutputMode::Human),
                color,
            )
        }
    };
    let input = match InvocationInput::capture(&cli) {
        Ok(input) => input,
        Err(error) => return write_cli_error(error, output, color),
    };
    let handle = std::thread::Builder::new()
        .name("zen-cli-runtime".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> anyhow::Result<RootExecution> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?;
            let result = runtime.block_on(crate::dispatch::run_cli_typed(cli, input));
            runtime.shutdown_timeout(std::time::Duration::from_millis(100));
            Ok(result)
        });
    match handle {
        Ok(handle) => match handle.join() {
            Ok(Ok(execution)) => write_execution(execution),
            Ok(Err(error)) => write_startup_error_with_modes(error, output, color),
            Err(_) => write_protocol_error(
                "RUNTIME_PANIC",
                "zen cli runtime thread panicked",
                output,
                color,
            ),
        },
        Err(error) => write_startup_error_with_modes(error.into(), output, color),
    }
}

fn parse_cli() -> anyhow::Result<Cli> {
    std::thread::Builder::new()
        .name("zen-cli-parser".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(Cli::parse)?
        .join()
        .map_err(|_| anyhow::anyhow!("zen cli parser thread panicked"))
}

fn write_completions(shell: CompletionShell) -> anyhow::Result<()> {
    std::thread::Builder::new()
        .name("zen-cli-completions".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let stdout = std::io::stdout();
            completions::write_completions(shell, &mut stdout.lock())
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("zen cli completions thread panicked"))??;
    Ok(())
}

fn write_execution(execution: RootExecution) -> u8 {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let stdout_is_terminal = stdout.is_terminal();
    let mut stdout = stdout.lock();
    let mut stderr = stderr.lock();
    let mut sink = crate::output::OutputSink::new(
        &mut stdout,
        &mut stderr,
        execution.output,
        execution.color,
        stdout_is_terminal,
    );
    match &execution.outcome {
        RootOutcome::Command(result) => sink.write_result(result),
        RootOutcome::Batch(batch) => sink.write_batch(batch),
    }
    .unwrap_or_else(|error| error.exit_code())
}

fn write_startup_error(error: anyhow::Error) -> u8 {
    write_startup_error_with_modes(
        error,
        crate::output::OutputMode::Human,
        crate::output::ColorMode::Never,
    )
}

fn write_startup_error_with_modes(
    error: anyhow::Error,
    output: crate::output::OutputMode,
    color: crate::output::ColorMode,
) -> u8 {
    let mapped = error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(crate::output::CliError::from_client)
        .unwrap_or_else(|| {
            crate::output::CliError::protocol(
                "CLI_RUNTIME_ERROR",
                zen_agent_client::redact_sensitive(&error.to_string()),
            )
        });
    write_execution(RootExecution::command(Err(mapped), output, color))
}

fn write_cli_error(
    error: crate::output::CliError,
    output: crate::output::OutputMode,
    color: crate::output::ColorMode,
) -> u8 {
    write_execution(RootExecution::command(Err(error), output, color))
}

fn write_protocol_error(
    code: &str,
    message: &str,
    output: crate::output::OutputMode,
    color: crate::output::ColorMode,
) -> u8 {
    write_execution(RootExecution::command(
        Err(crate::output::CliError::protocol(code, message)),
        output,
        color,
    ))
}
