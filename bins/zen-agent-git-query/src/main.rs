fn main() {
    // This candidate entry is only for M3-T1 synthetic fixture validation.
    // M3-T4 replaces it with the bounded production protocol before registration.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 1 || args[0] != "--feasibility-v1" {
        eprintln!("git.worker.invalid_arguments");
        std::process::exit(2);
    }
    let result = zen_agent_git_query::probe_fixture_primitives(std::path::Path::new("/workspace"))
        .and_then(|report| Ok(serde_json::to_vec(&report)?));
    match result {
        Ok(bytes) if bytes.len() <= 65_536 => {
            use std::io::Write;
            if std::io::stdout().lock().write_all(&bytes).is_err() {
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("git.worker.probe_failed");
            std::process::exit(1);
        }
    }
}
