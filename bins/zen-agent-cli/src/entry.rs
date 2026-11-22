use crate::args::{Cli, Command, CompletionShell};
use crate::dispatch::{RootExecution, RootOutcome};
use crate::input::InvocationInput;
use clap::Parser;
use std::io::IsTerminal;

const DEFAULT_EXPLICIT_STACK_BYTES: usize = 16 * 1024 * 1024;

#[cfg(feature = "stack-probe")]
mod stack_probe {
    use super::DEFAULT_EXPLICIT_STACK_BYTES;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum StackSizeChoice {
        Default,
        Bytes(usize),
    }

    impl StackSizeChoice {
        fn label(self) -> String {
            match self {
                Self::Default => "default".to_owned(),
                Self::Bytes(n) => n.to_string(),
            }
        }
    }

    #[derive(Debug, Clone)]
    pub(super) struct ProbeConfig {
        pub(super) path: String,
        pub(super) size: StackSizeChoice,
    }

    pub(super) fn load() -> anyhow::Result<Option<ProbeConfig>> {
        let path = std::env::var("ZEN_STACK_PROBE_PATH").ok();
        let bytes = std::env::var("ZEN_STACK_PROBE_BYTES").ok();
        match (path, bytes) {
            (None, None) => Ok(None),
            (Some(_), None) | (None, Some(_)) => {
                anyhow::bail!("ZEN_STACK_PROBE_PATH and ZEN_STACK_PROBE_BYTES must be set together")
            }
            (Some(path), Some(bytes)) => {
                match path.as_str() {
                    "cli-parser" | "cli-completions" | "cli-runtime" | "cli-tokio-blocking" => {}
                    other => anyhow::bail!("unsupported ZEN_STACK_PROBE_PATH for zen: {other}"),
                }
                let size = if bytes == "default" {
                    StackSizeChoice::Default
                } else {
                    let parsed = bytes.parse::<usize>().map_err(|_| {
                        anyhow::anyhow!("invalid ZEN_STACK_PROBE_BYTES value: {bytes}")
                    })?;
                    anyhow::ensure!(parsed > 0, "ZEN_STACK_PROBE_BYTES must be positive");
                    StackSizeChoice::Bytes(parsed)
                };
                Ok(Some(ProbeConfig { path, size }))
            }
        }
    }

    pub(super) fn apply_thread_stack(
        builder: std::thread::Builder,
        target: &str,
        probe: Option<&ProbeConfig>,
    ) -> std::thread::Builder {
        match probe {
            Some(cfg) if cfg.path == target => match cfg.size {
                StackSizeChoice::Default => builder,
                StackSizeChoice::Bytes(n) => builder.stack_size(n),
            },
            _ => builder.stack_size(DEFAULT_EXPLICIT_STACK_BYTES),
        }
    }

    pub(super) fn apply_tokio_stack<'a>(
        builder: &'a mut tokio::runtime::Builder,
        probe: Option<&ProbeConfig>,
    ) -> &'a mut tokio::runtime::Builder {
        match probe {
            Some(cfg) if cfg.path == "cli-tokio-blocking" => match cfg.size {
                StackSizeChoice::Default => builder,
                StackSizeChoice::Bytes(n) => builder.thread_stack_size(n),
            },
            _ => builder.thread_stack_size(DEFAULT_EXPLICIT_STACK_BYTES),
        }
    }

    #[cfg(windows)]
    fn current_native_stack_bytes() -> Option<usize> {
        extern "system" {
            fn GetCurrentThreadStackLimits(low_limit: *mut usize, high_limit: *mut usize);
        }
        let mut low = 0usize;
        let mut high = 0usize;
        unsafe {
            GetCurrentThreadStackLimits(&mut low, &mut high);
        }
        Some(high.saturating_sub(low))
    }

    #[cfg(not(windows))]
    fn current_native_stack_bytes() -> Option<usize> {
        None
    }

    pub(super) fn emit_handshake(target: &str, probe: Option<&ProbeConfig>, status: &str) {
        let Some(cfg) = probe.filter(|c| c.path == target) else {
            return;
        };
        let current = std::thread::current();
        let tid = format!("{:?}", current.id()).replace(' ', "");
        let tname = current.name().unwrap_or("unnamed").replace(' ', "_");
        let native = current_native_stack_bytes()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "unavailable".to_owned());
        eprintln!(
            "ZEN_STACK_PROBE path={} requested={} thread_id={} thread_name={} native_stack_bytes={} status={}",
            target,
            cfg.size.label(),
            tid,
            tname,
            native,
            status
        );
    }
}

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}

pub fn run() -> std::process::ExitCode {
    std::process::ExitCode::from(execute())
}

fn execute() -> u8 {
    #[cfg(feature = "stack-probe")]
    let probe = match stack_probe::load() {
        Ok(probe) => probe,
        Err(error) => {
            eprintln!("stack-probe error: {error}");
            return 2;
        }
    };
    let cli = match parse_cli(
        #[cfg(feature = "stack-probe")]
        probe.as_ref(),
    ) {
        Ok(cli) => cli,
        Err(error) => return write_startup_error(error),
    };
    if let Some(Command::Completions { shell }) = &cli.command {
        return match write_completions(
            *shell,
            #[cfg(feature = "stack-probe")]
            probe.as_ref(),
        ) {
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
    let cancellation = tokio_util::sync::CancellationToken::new();
    let runtime_cancellation = cancellation.clone();
    let (events_tx, mut events_rx) = tokio::sync::mpsc::channel(32);
    let runtime_builder = std::thread::Builder::new().name("zen-cli-runtime".to_owned());
    #[cfg(feature = "stack-probe")]
    let runtime_builder =
        stack_probe::apply_thread_stack(runtime_builder, "cli-runtime", probe.as_ref());
    #[cfg(not(feature = "stack-probe"))]
    let runtime_builder = runtime_builder.stack_size(DEFAULT_EXPLICIT_STACK_BYTES);
    #[cfg(feature = "stack-probe")]
    let thread_probe = probe.clone();
    let handle = runtime_builder.spawn(move || -> anyhow::Result<RootExecution> {
        #[cfg(feature = "stack-probe")]
        stack_probe::emit_handshake("cli-runtime", thread_probe.as_ref(), "entered");
        let mut rt_builder = tokio::runtime::Builder::new_current_thread();
        rt_builder.enable_all();
        #[cfg(feature = "stack-probe")]
        stack_probe::apply_tokio_stack(&mut rt_builder, thread_probe.as_ref());
        #[cfg(not(feature = "stack-probe"))]
        rt_builder.thread_stack_size(DEFAULT_EXPLICIT_STACK_BYTES);
        let runtime = rt_builder.build()?;
        let result = runtime.block_on(async move {
            #[cfg(feature = "stack-probe")]
            if thread_probe
                .as_ref()
                .is_some_and(|cfg| cfg.path == "cli-tokio-blocking")
            {
                let blocking_probe = thread_probe.clone();
                tokio::task::spawn_blocking(move || {
                    stack_probe::emit_handshake(
                        "cli-tokio-blocking",
                        blocking_probe.as_ref(),
                        "completed",
                    );
                })
                .await
                .expect("cli-tokio-blocking probe join");
            }
            let signal_cancellation = runtime_cancellation.clone();
            let signal_task = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    signal_cancellation.cancel();
                }
            });
            let result = Box::pin(crate::dispatch::run_cli_typed_with_control(
                cli,
                input,
                runtime_cancellation,
                Some(events_tx),
            ))
            .await;
            signal_task.abort();
            result
        });
        runtime.shutdown_timeout(std::time::Duration::from_millis(100));
        Ok(result)
    });
    match handle {
        Ok(handle) => {
            // Hold handles, not persistent stdout locks: an interactive TUI owns its terminal.
            let mut stdout = std::io::stdout();
            let mut stderr = std::io::stderr();
            let terminal = stdout.is_terminal();
            let mut sink =
                crate::output::OutputSink::new(&mut stdout, &mut stderr, output, color, terminal);
            let mut output_error = None;
            while let Some(event) = events_rx.blocking_recv() {
                if let Err(error) = sink.write_event(&event) {
                    cancellation.cancel();
                    events_rx.close();
                    output_error = Some(error);
                    break;
                }
            }
            drop(events_rx);
            let execution = match handle.join() {
                Ok(Ok(execution)) => execution,
                Ok(Err(error)) => RootExecution::command(
                    Err(crate::dispatch::map_anyhow_error(error)),
                    output,
                    color,
                ),
                Err(_) => RootExecution::command(
                    Err(crate::output::CliError::protocol(
                        "RUNTIME_PANIC",
                        "zen cli runtime thread panicked",
                    )),
                    output,
                    color,
                ),
            };
            if let Some(error) = output_error {
                return error.exit_code();
            }
            sink.set_mode(execution.output);
            match &execution.outcome {
                RootOutcome::Command(result) => sink.write_result(result),
                RootOutcome::Batch(batch) => sink.write_batch(batch),
            }
            .unwrap_or_else(|e| e.exit_code())
        }
        Err(error) => write_startup_error_with_modes(error.into(), output, color),
    }
}

fn parse_cli(
    #[cfg(feature = "stack-probe")] probe: Option<&stack_probe::ProbeConfig>,
) -> anyhow::Result<Cli> {
    let builder = std::thread::Builder::new().name("zen-cli-parser".to_owned());
    #[cfg(feature = "stack-probe")]
    let builder = stack_probe::apply_thread_stack(builder, "cli-parser", probe);
    #[cfg(not(feature = "stack-probe"))]
    let builder = builder.stack_size(DEFAULT_EXPLICIT_STACK_BYTES);
    #[cfg(feature = "stack-probe")]
    let thread_probe = probe.cloned();
    builder
        .spawn(move || {
            #[cfg(feature = "stack-probe")]
            stack_probe::emit_handshake("cli-parser", thread_probe.as_ref(), "entered");
            Cli::parse()
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("zen cli parser thread panicked"))
}

fn write_completions(
    shell: CompletionShell,
    #[cfg(feature = "stack-probe")] probe: Option<&stack_probe::ProbeConfig>,
) -> anyhow::Result<()> {
    let builder = std::thread::Builder::new().name("zen-cli-completions".to_owned());
    #[cfg(feature = "stack-probe")]
    let builder = stack_probe::apply_thread_stack(builder, "cli-completions", probe);
    #[cfg(not(feature = "stack-probe"))]
    let builder = builder.stack_size(DEFAULT_EXPLICIT_STACK_BYTES);
    #[cfg(feature = "stack-probe")]
    let thread_probe = probe.cloned();
    builder
        .spawn(move || {
            #[cfg(feature = "stack-probe")]
            stack_probe::emit_handshake("cli-completions", thread_probe.as_ref(), "entered");
            let stdout = std::io::stdout();
            let result = completions::write_completions(shell, &mut stdout.lock());
            #[cfg(feature = "stack-probe")]
            stack_probe::emit_handshake("cli-completions", thread_probe.as_ref(), "completed");
            result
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
