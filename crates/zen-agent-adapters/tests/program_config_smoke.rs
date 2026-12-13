use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use tempfile::tempdir;
use zen_agent_adapters::{
    load_program_registry_from_toml, parse_program_registry_toml, InMemoryProgramRegistry,
    ProgramRegistryLimits,
};
use zen_agent_domain::{ProgramOutcome, ProgramSubcommandClass};
use zen_agent_ports::ProgramRegistryPort;

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).unwrap();
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn toml_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn valid_anim_toml(exe: &Path, digest: &str, cfg_dir: &Path) -> String {
    format!(
        r#"
[programs.anim]
display_name = "Animation CLI"
executable = "{exe}"
executable_sha256 = "{digest}"
cwd_relative = "."
allowed_origins = ["local_interactive", "acp"]
config_dir = "{cfg}"
timeout_secs = 120
max_output_bytes = 262144
max_stdin_bytes = 65536
max_file_size_bytes = 536870912
prepend_args = ["--json", "--non-interactive"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = ["SSL_CERT_FILE", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY"]
network = ["bff.internal:443"]
read_session_grant_allowed = true
reconcile_subcommand = "pipeline status"
recovery_subcommands = ["pipeline status"]
supports_idempotency_key = true
link_schema_version = "1"
link_fields = ["runId"]
async_allowed = true
default_wait_secs = 30
offload_large_output = true
trusted_session_eligible = true

[programs.anim.env]
ANIMATION_CLI_CONFIG_DIR = "{{config_dir}}"

[programs.anim.secret_env]
ANIMATION_CLI_TOKEN = "animation.token"

[programs.anim.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli.result/v"
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"

[programs.anim.exit_codes]
0 = "succeeded"
2 = "invalid"
3 = "auth_denied"
4 = "not_found"
5 = "conflict"
6 = "blocked"
7 = "service_unavailable"
8 = "outcome_unknown"
9 = "local_timeout"
10 = "approval_required"
130 = "interrupted"

[programs.anim.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"shot generate" = "write"
"#,
        exe = toml_path(exe),
        digest = digest,
        cfg = toml_path(cfg_dir),
    )
}

#[tokio::test]
async fn missing_programs_toml_returns_empty_registry_without_diagnostics() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("programs.toml");
    let snapshot =
        load_program_registry_from_toml(&missing, ProgramRegistryLimits::default()).unwrap();
    assert!(snapshot.programs.is_empty());
    assert!(snapshot.diagnostics.is_empty());

    let registry = InMemoryProgramRegistry::new(snapshot.clone());
    assert_eq!(registry.snapshot().await.unwrap(), snapshot);
    assert!(registry.get_program("anim").await.unwrap().is_none());
}

#[tokio::test]
async fn valid_programs_toml_loads_expands_config_dir_and_produces_stable_digest() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);

    let raw = valid_anim_toml(&exe, &digest, &cfg_dir);
    let toml_path_buf = dir.path().join("programs.toml");
    fs::write(&toml_path_buf, &raw).unwrap();

    let snap_a =
        load_program_registry_from_toml(&toml_path_buf, ProgramRegistryLimits::default()).unwrap();
    let snap_b = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
    assert!(snap_a.diagnostics.is_empty(), "{:?}", snap_a.diagnostics);
    assert_eq!(snap_a.registry_digest, snap_b.registry_digest);
    assert_eq!(
        snap_a.programs["anim"].env["ANIMATION_CLI_CONFIG_DIR"],
        snap_a.programs["anim"]
            .config_dir
            .as_deref()
            .unwrap()
    );
    assert_eq!(
        snap_a.programs["anim"].subcommands["pipeline status"],
        ProgramSubcommandClass::Read
    );
    assert_eq!(
        snap_a.programs["anim"].subcommands["shot generate"],
        ProgramSubcommandClass::Write
    );
    assert_eq!(
        snap_a.programs["anim"].exit_codes[&7],
        ProgramOutcome::ServiceUnavailable
    );

    let registry = InMemoryProgramRegistry::new(snap_a);
    assert!(registry.get_program("anim").await.unwrap().is_some());
}

#[test]
fn programs_toml_validation_matrix_fails_closed_with_exact_reason_codes() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-v1").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    let assert_code = |raw: &str, expected_code: &str| {
        let snap = parse_program_registry_toml(raw, ProgramRegistryLimits::default());
        assert!(
            snap.programs.is_empty(),
            "expected fail-closed empty programs for {expected_code}, got {:?}",
            snap.programs.keys().collect::<Vec<_>>()
        );
        assert!(
            snap.diagnostics.iter().any(|d| d.reason_code == expected_code),
            "expected diagnostic {expected_code}, got {:?}",
            snap.diagnostics
        );
    };

    // 1. Bad ID (uppercase is rejected)
    assert_code(&base.replace("[programs.anim", "[programs.BadId"), "program.config.id_invalid");

    // 2. Non-existent executable
    assert_code(
        &base.replace(&toml_path(&exe), &toml_path(&dir.path().join("missing.exe"))),
        "program.config.executable_invalid",
    );

    // 3. Digest mismatch
    assert_code(
        &base.replace(&digest, &"sha256:".to_owned().repeat(1).chars().chain(std::iter::repeat('0').take(64)).collect::<String>()),
        "program.config.executable_digest_invalid",
    );

    // 4. Bad cwd_relative
    assert_code(&base.replace("cwd_relative = \".\"", "cwd_relative = \"../escape\""), "program.config.cwd_invalid");

    // 5. Disallowed origin
    assert_code(&base.replace("allowed_origins = [\"local_interactive\", \"acp\"]", "allowed_origins = [\"channel\"]"), "program.config.origin_invalid");

    // 6. Missing config_dir or {config_dir} without config_dir
    assert_code(&base.replace(&toml_path(&cfg_dir), &toml_path(&dir.path().join("no-such-dir"))), "program.config.config_dir_invalid");

    // 7. Timeout invalid
    assert_code(&base.replace("timeout_secs = 120", "timeout_secs = 121"), "program.config.timeout_invalid");

    // 8. Output limit invalid
    assert_code(&base.replace("max_output_bytes = 262144", "max_output_bytes = 512"), "program.config.output_limit_invalid");

    // 9. Stdin limit invalid
    assert_code(&base.replace("max_stdin_bytes = 65536", "max_stdin_bytes = 2097152"), "program.config.stdin_limit_invalid");

    // 10. File size limit invalid
    assert_code(&base.replace("max_file_size_bytes = 536870912", "max_file_size_bytes = 1024"), "program.config.file_size_limit_invalid");

    // 11. denied_flags missing mandatory flag
    assert_code(&base.replace("\"--password\"", "\"--custom\""), "program.config.denied_flags_incomplete");

    // 12. prepend_args hits denied_flags
    assert_code(&base.replace("prepend_args = [\"--json\", \"--non-interactive\"]", "prepend_args = [\"--token=abc\"]"), "program.config.prepend_args_invalid");

    // 13. pass_env_allowlist hits OPENAI_API_KEY
    assert_code(&base.replace("\"NO_PROXY\"", "\"OPENAI_API_KEY\""), "program.config.pass_env_invalid");

    // 14. env hits TOKEN/SECRET
    assert_code(&base.replace("ANIMATION_CLI_CONFIG_DIR = \"{config_dir}\"", "API_TOKEN = \"abc\""), "program.config.env_name_invalid");

    // 15. env value control char
    assert_code(&base.replace("ANIMATION_CLI_CONFIG_DIR = \"{config_dir}\"", "ANIMATION_CLI_MODE = \"bad\\u0007\""), "program.config.env_value_invalid");

    // 16. env conflict with secret_env
    let conflict = base.replace(
        "ANIMATION_CLI_CONFIG_DIR = \"{config_dir}\"",
        "ANIMATION_CLI_CONFIG_DIR = \"{config_dir}\"\nSAFE_VAR = \"x\"",
    ) + "\n[programs.other]\n";
    let _ = conflict;
    let conflict_toml = base.replace(
        "pass_env_allowlist = [\"SSL_CERT_FILE\", \"HTTPS_PROXY\", \"HTTP_PROXY\", \"NO_PROXY\"]",
        "pass_env_allowlist = [\"SSL_CERT_FILE\", \"ANIMATION_CLI_CONFIG_DIR\"]",
    );
    assert_code(&conflict_toml, "program.config.env_conflict");

    // 17. secret_ref invalid
    assert_code(&base.replace("\"animation.token\"", "\"bad/ref\""), "program.config.secret_ref_invalid");

    // 18a. subcommand duplicate after whitespace normalization
    assert_code(
        &base.replace(
            "\"pipeline status\" = \"read\"",
            "\"pipeline  status\" = \"read\"\n\"pipeline status\" = \"write\"",
        ),
        "program.config.subcommand_duplicate",
    );

    // 18b. invalid subcommand flag token
    assert_code(
        &base.replace("\"doctor\" = \"read\"", "\"--doctor\" = \"read\""),
        "program.config.subcommand_invalid",
    );

    // 19. contract pointer missing leading '/'
    assert_code(&base.replace("\"/status\"", "\"status\""), "program.config.contract_invalid");

    // 19b. expected_schema_prefix without schema_version_pointer
    assert_code(
        &base.replace(
            "schema_version_pointer = \"/schemaVersion\"\n",
            "",
        ),
        "program.config.contract_invalid",
    );

    // 20. exit code invalid outcome & non-canonical duplicate key "+0"
    assert_code(&base.replace("0 = \"succeeded\"", "0 = \"ok\""), "program.config.exit_codes_invalid");
    assert_code(
        &base.replace("0 = \"succeeded\"", "0 = \"succeeded\"\n\"+0\" = \"failed\""),
        "program.config.exit_codes_invalid",
    );

    // 21. network invalid (IPv6 unbracketed, bad port prefix, malformed brackets)
    assert_code(&base.replace("\"bff.internal:443\"", "\"https://bff.internal\""), "program.config.network_invalid");
    assert_code(&base.replace("\"bff.internal:443\"", "\"::1\""), "program.config.network_invalid");
    assert_code(&base.replace("\"bff.internal:443\"", "\"[]:443\""), "program.config.network_invalid");
    assert_code(&base.replace("\"bff.internal:443\"", "\"bff.internal:+443\""), "program.config.network_invalid");

    // 21b. IPv6 bracketed host:port accepted
    let ipv6_snap = parse_program_registry_toml(
        &base.replace("\"bff.internal:443\"", "\"[::1]:8443\""),
        ProgramRegistryLimits::default(),
    );
    assert!(ipv6_snap.diagnostics.is_empty(), "{:?}", ipv6_snap.diagnostics);

    // 4b. Windows drive-relative cwd rejected
    assert_code(
        &base.replace("cwd_relative = \".\"", "cwd_relative = \"C:subdir\""),
        "program.config.cwd_invalid",
    );

    // 2b. Executable path normalized cleanly (backslashes/dot-segments normalized)
    let unnormalized = format!(
        "{}\\/.\\/{}",
        dir.path().to_string_lossy(),
        "anim.exe"
    )
    .replace('\\', "\\\\");
    let norm_snap = parse_program_registry_toml(
        &base.replace(&format!("\"{}\"", toml_path(&exe)), &format!("\"{unnormalized}\"")),
        ProgramRegistryLimits::default(),
    );
    assert!(norm_snap.diagnostics.is_empty(), "{:?}", norm_snap.diagnostics);
    assert!(!norm_snap.programs["anim"].executable.contains('\\'));
    assert!(!norm_snap.programs["anim"].executable.contains("/./"));

    // 22. whole registry fails closed if any second entry is invalid
    let mixed = format!(
        "{base}\n[programs.broken]\nexecutable = \"relative/path\"\nexecutable_sha256 = \"{digest}\"\nallowed_origins = [\"local_interactive\"]\ntimeout_secs = 30\nmax_output_bytes = 4096\nmax_stdin_bytes = 0\ndenied_flags = [\"--endpoint\", \"--actor\", \"--context\", \"--config-dir\", \"--token\", \"--allow-insecure\", \"--insecure\", \"--api-key\", \"--password\"]\n[programs.broken.subcommands]\n\"doctor\" = \"read\"\n"
    );
    assert_code(&mixed, "program.config.executable_invalid");
}

#[test]
fn large_program_registry_over_64kib_hashes_without_truncation_limit() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-large").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);

    let mut raw = valid_anim_toml(&exe, &digest, &cfg_dir);
    for idx in 0..2500 {
        raw.push_str(&format!("\"subcmd group item {idx}\" = \"read\"\n"));
    }
    let snap = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(snap.programs["anim"].subcommands.len(), 2503);
}
