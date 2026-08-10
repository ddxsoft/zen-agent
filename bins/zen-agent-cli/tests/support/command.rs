pub fn zen_command(endpoint: &str) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_zen"));
    command.args(["--endpoint", endpoint]);
    command
}
