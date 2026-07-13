use std::process::{Command as ProcessCommand, Output};

fn zen_command() -> ProcessCommand {
    ProcessCommand::new(env!("CARGO_BIN_EXE_zen"))
}

fn generate(shell: &str) -> Output {
    zen_command()
        .args(["completions", shell])
        .output()
        .expect("run zen completions")
}

fn successful_stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "completion command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "successful generation must be quiet"
    );
    String::from_utf8(output.stdout).expect("completion output must be UTF-8")
}

#[test]
fn bash_completion_is_non_empty() {
    let script = successful_stdout(generate("bash"));
    assert!(!script.trim().is_empty());
    assert!(script.contains("_zen"));
    assert!(script.contains("doctor"));
    assert!(script.contains("completions"));
}

#[test]
fn completion_generation_bypasses_endpoint_and_profile_resolution() -> anyhow::Result<()> {
    let invalid_endpoint = zen_command()
        .args(["--endpoint", "://invalid", "completions", "bash"])
        .output()?;
    assert!(
        invalid_endpoint.status.success(),
        "endpoint must not be parsed: {}",
        String::from_utf8_lossy(&invalid_endpoint.stderr)
    );

    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    std::fs::write(profile.join("client_config.json"), "{not json")?;
    let invalid_profile = zen_command()
        .arg("--profile-dir")
        .arg(&profile)
        .args(["completions", "bash"])
        .output()?;
    assert!(
        invalid_profile.status.success(),
        "profile must not be read: {}",
        String::from_utf8_lossy(&invalid_profile.stderr)
    );
    Ok(())
}
