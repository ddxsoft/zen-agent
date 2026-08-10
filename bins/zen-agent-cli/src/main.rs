fn main() -> std::process::ExitCode {
    zen_agent_cli::entry::run_with_policy(zen_agent_cli::launch::DefaultUiPolicy::Legacy)
}
