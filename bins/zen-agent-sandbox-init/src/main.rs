use zen_agent_sandbox_protocol::ProtocolLimits;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::args().collect::<Vec<_>>()
        != ["/usr/local/bin/zen-agent-sandbox-init", "--protocol", "v1"]
        && std::env::args().skip(1).collect::<Vec<_>>() != ["--protocol", "v1"]
    {
        eprintln!("usage: zen-agent-sandbox-init --protocol v1");
        std::process::exit(2);
    }
    let limits = ProtocolLimits::new(64 * 1024, 1024 * 1024, 1024 * 1024, 16 * 1024 * 1024)
        .expect("fixed protocol limits are valid");
    if zen_agent_sandbox_init::run_bridge(
        tokio::io::stdin(),
        tokio::io::stdout(),
        std::path::Path::new("/.zen-bundle"),
        limits,
    )
    .await
    .is_err()
    {
        std::process::exit(70);
    }
}
