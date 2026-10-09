fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2
        || args[0] != "--protocol"
        || args[1] != zen_agent_domain::READONLY_GIT_QUERY_REVISION
    {
        eprintln!("git.worker.invalid_arguments");
        std::process::exit(2);
    }
    use std::io::Read;
    let mut input = Vec::new();
    let result = (|| -> anyhow::Result<Vec<u8>> {
        std::io::stdin()
            .lock()
            .take(65_537)
            .read_to_end(&mut input)?;
        let query = zen_agent_domain::decode_readonly_git_query(&input)?;
        let limit = query.max_output_bytes as usize;
        let report = zen_agent_git_query::query_at(std::path::Path::new("/workspace"), query)?;
        zen_agent_git_query::encode_reply(&report, limit)
    })();
    match result {
        Ok(bytes) if bytes.len() <= 65_536 => {
            use std::io::Write;
            if std::io::stdout().lock().write_all(&bytes).is_err() {
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("git.worker.query_failed");
            std::process::exit(1);
        }
    }
}
