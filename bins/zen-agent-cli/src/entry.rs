use crate::args::{Cli, Command, CompletionShell};
use crate::dispatch::{RootExecution, RootOutcome};
use crate::input::InvocationInput;
use crate::launch::DefaultUiPolicy;
use clap::Parser;
use std::io::IsTerminal;

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}

pub fn run_with_policy(policy: DefaultUiPolicy) -> std::process::ExitCode {
    std::process::ExitCode::from(run(policy))
}

fn run(policy: DefaultUiPolicy) -> u8 {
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
    let input = match InvocationInput::capture(&cli) {
        Ok(input) => input,
        Err(error) => return write_cli_error(error),
    };
    let handle = std::thread::Builder::new()
        .name("zen-cli-runtime".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> anyhow::Result<RootExecution> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?;
            let result = runtime.block_on(crate::dispatch::run_cli_typed_with_policy(
                cli, input, policy,
            ));
            runtime.shutdown_timeout(std::time::Duration::from_millis(100));
            Ok(result)
        });
    match handle {
        Ok(handle) => match handle.join() {
            Ok(Ok(execution)) => write_execution(execution),
            Ok(Err(error)) => write_startup_error(error),
            Err(_) => write_protocol_error("RUNTIME_PANIC", "zen cli runtime thread panicked"),
        },
        Err(error) => write_startup_error(error.into()),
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
    if let Some(notice) = execution.notice {
        if let Err(error) = sink.write_notice(notice) {
            return error.exit_code();
        }
    }
    match &execution.outcome {
        RootOutcome::Command(result) => sink.write_result(result),
        RootOutcome::Batch(batch) => sink.write_batch(batch),
    }
    .unwrap_or_else(|error| error.exit_code())
}

fn write_startup_error(error: anyhow::Error) -> u8 {
    let mapped = error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(crate::output::CliError::from_client)
        .unwrap_or_else(|| {
            crate::output::CliError::protocol(
                "CLI_RUNTIME_ERROR",
                zen_agent_client::redact_sensitive(&error.to_string()),
            )
        });
    write_execution(RootExecution::command(
        Err(mapped),
        crate::output::OutputMode::Human,
        crate::output::ColorMode::Never,
        None,
    ))
}

fn write_cli_error(error: crate::output::CliError) -> u8 {
    write_execution(RootExecution::command(
        Err(error),
        crate::output::OutputMode::Human,
        crate::output::ColorMode::Never,
        None,
    ))
}

fn write_protocol_error(code: &str, message: &str) -> u8 {
    write_execution(RootExecution::command(
        Err(crate::output::CliError::protocol(code, message)),
        crate::output::OutputMode::Human,
        crate::output::ColorMode::Never,
        None,
    ))
}
