use clap::Parser;
use std::io::IsTerminal;

pub(crate) use zen_agent_cli::args::*;

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}
fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(run())
}

fn run() -> u8 {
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
    let terminal = zen_agent_cli::launch::TerminalFacts {
        stdin_is_terminal: std::io::stdin().is_terminal(),
        stdout_is_terminal: std::io::stdout().is_terminal(),
        stdin_has_consumable_input: false,
    };
    let handle = match std::thread::Builder::new()
        .name("zen-cli-runtime".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(
            move || -> anyhow::Result<zen_agent_cli::dispatch::RootExecution> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .thread_stack_size(16 * 1024 * 1024)
                    .build()?;
                let result =
                    runtime.block_on(zen_agent_cli::dispatch::run_cli_typed(cli, terminal));
                runtime.shutdown_timeout(std::time::Duration::from_millis(100));
                Ok(result)
            },
        ) {
        Ok(handle) => handle,
        Err(error) => return write_startup_error(error.into()),
    };

    match handle.join() {
        Ok(Ok(execution)) => write_execution(execution),
        Ok(Err(error)) => write_startup_error(error),
        Err(_) => write_protocol_error("RUNTIME_PANIC", "zen cli runtime thread panicked"),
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

fn write_execution(execution: zen_agent_cli::dispatch::RootExecution) -> u8 {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let stdout_is_terminal = stdout.is_terminal();
    let mut stdout = stdout.lock();
    let mut stderr = stderr.lock();
    let mut sink = zen_agent_cli::output::OutputSink::new(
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
    sink.write_result(&execution.result)
        .unwrap_or_else(|error| error.exit_code())
}

fn write_startup_error(error: anyhow::Error) -> u8 {
    let mapped = error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(zen_agent_cli::output::CliError::from_client)
        .unwrap_or_else(|| {
            zen_agent_cli::output::CliError::protocol(
                "CLI_RUNTIME_ERROR",
                zen_agent_client::redact_sensitive(&error.to_string()),
            )
        });
    write_execution(zen_agent_cli::dispatch::RootExecution {
        result: Err(mapped),
        output: zen_agent_cli::output::OutputMode::Human,
        color: zen_agent_cli::output::ColorMode::Never,
        notice: None,
    })
}

fn write_protocol_error(code: &str, message: &str) -> u8 {
    write_execution(zen_agent_cli::dispatch::RootExecution {
        result: Err(zen_agent_cli::output::CliError::protocol(code, message)),
        output: zen_agent_cli::output::OutputMode::Human,
        color: zen_agent_cli::output::ColorMode::Never,
        notice: None,
    })
}
