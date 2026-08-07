use anyhow::Result;
use clap::Parser;

pub(crate) use zen_agent_cli::args::*;

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Command::Completions { shell } = &cli.command {
        let stdout = std::io::stdout();
        completions::write_completions(*shell, &mut stdout.lock())?;
        return Ok(());
    }
    let handle = std::thread::Builder::new()
        .name("zen-cli-runtime".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?;
            let result = runtime.block_on(zen_agent_cli::dispatch::run_cli(cli));
            runtime.shutdown_timeout(std::time::Duration::from_millis(100));
            result
        })?;

    match handle.join() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            eprint!("{}", format_cli_error(&error));
            std::process::exit(1);
        }
        Err(_) => {
            eprint!("category: runtime\nerror: zen cli runtime thread panicked\n");
            std::process::exit(1);
        }
    }
}

fn format_cli_error(error: &anyhow::Error) -> String {
    let message = error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(zen_agent_client::format_client_error)
        .unwrap_or_else(|| format!("{error:?}"));
    zen_agent_cli::format_operator_error(&message)
}

