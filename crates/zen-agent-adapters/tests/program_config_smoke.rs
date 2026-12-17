use std::collections::HashSet;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use tempfile::tempdir;
use zen_agent_adapters::{
    load_program_registry_from_toml, parse_program_registry_toml, InMemoryProgramRegistry,
    ProgramRegistryLimits,
};
use zen_agent_domain::{
    ProgramAsyncWakeupMode, ProgramOutcome, ProgramSubcommandClass, ProgramWriteLockScope,
};
use zen_agent_ports::ProgramRegistryPort;

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).unwrap();
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn toml_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn assert_registry_fails_closed(raw: &str, expected_code: &str) {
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
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline reconcile", "pipeline resume"]
supports_idempotency_key = false
link_schema_version = "animation.zen.link/v1"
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

[programs.anim.link_fields]
pipelineId = "/data/pipelineId"

[programs.anim.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"shot generate" = "write"
"pipeline reconcile" = "read"
"pipeline resume" = "write"
"#,
        exe = toml_path(exe),
        digest = digest,
        cfg = toml_path(cfg_dir),
    )
}

#[test]
fn legacy_v0300_placeholder_link_fields_list_fails_closed_with_parse_error() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-legacy-link").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    // v0.30.0 placeholder list form. v0.30.1 requires a map of
    // `link_fields = { name = "/json/pointer" }`, so the list shape must fail
    // the whole registry closed rather than silently accept placeholders.
    let legacy = base
        .replace(
            "[programs.anim.link_fields]\npipelineId = \"/data/pipelineId\"\n",
            "",
        )
        .replace(
            "supports_idempotency_key = false",
            "supports_idempotency_key = false\nlink_fields = [\"runId\"]",
        );
    assert!(!legacy.contains("[programs.anim.link_fields]"));
    assert!(legacy.contains("link_fields = [\"runId\"]"));

    assert_registry_fails_closed(&legacy, "program.config.parse_error");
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
        assert_registry_fails_closed(raw, expected_code);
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

    // Canonicalize dot segments using the host's native separators.
    #[cfg(windows)]
    let unnormalized = dir.path().join(r".\anim.exe");
    #[cfg(not(windows))]
    let unnormalized = dir.path().join("./anim.exe");
    let unnormalized = serde_json::to_string(unnormalized.to_str().unwrap()).unwrap();
    let norm_snap = parse_program_registry_toml(
        &base.replace(&format!("\"{}\"", toml_path(&exe)), &unnormalized),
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

#[cfg(not(windows))]
#[test]
fn linux_registration_rejects_paths_that_would_change_file_identity() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim");
    let cfg_dir = dir.path().join("config");
    fs::write(&exe, b"valid-anim-fixture").unwrap();
    fs::create_dir(&cfg_dir).unwrap();
    let base = valid_anim_toml(&exe, &sha256_file(&exe), &cfg_dir);

    let aliased_exe = dir.path().join(r"工具\anim");
    fs::copy(&exe, &aliased_exe).unwrap();
    let aliased_exe_toml = serde_json::to_string(aliased_exe.to_str().unwrap()).unwrap();
    assert_registry_fails_closed(
        &base.replace(&format!("\"{}\"", toml_path(&exe)), &aliased_exe_toml),
        "program.config.executable_invalid",
    );

    let aliased_config = dir.path().join(r"设置\绑定");
    fs::create_dir(&aliased_config).unwrap();
    let aliased_config_toml = serde_json::to_string(aliased_config.to_str().unwrap()).unwrap();
    assert_registry_fails_closed(
        &base.replace(&format!("\"{}\"", toml_path(&cfg_dir)), &aliased_config_toml),
        "program.config.config_dir_invalid",
    );
}

#[test]
fn v0302_async_offload_and_trust_fields_activate_and_change_registry_digest() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-async").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    let baseline = parse_program_registry_toml(&base, ProgramRegistryLimits::default());
    assert!(baseline.diagnostics.is_empty(), "{:?}", baseline.diagnostics);
    let registration = &baseline.programs["anim"];
    assert!(registration.async_allowed);
    assert_eq!(registration.default_wait_secs, Some(30));
    assert!(registration.offload_large_output);
    assert!(registration.trusted_session_eligible);
    assert_eq!(registration.output_inline_budget_bytes, 32 * 1024);
    assert_eq!(
        registration.program_output_offload_max_bytes,
        16 * 1024 * 1024
    );

    // Explicit values are honored instead of the defaults.
    let explicit = parse_program_registry_toml(
        &base.replace(
            "offload_large_output = true",
            "offload_large_output = true\noutput_inline_budget_bytes = 4096\nprogram_output_offload_max_bytes = 4194304",
        ),
        ProgramRegistryLimits::default(),
    );
    assert!(explicit.diagnostics.is_empty(), "{:?}", explicit.diagnostics);
    assert_eq!(explicit.programs["anim"].output_inline_budget_bytes, 4096);
    assert_eq!(
        explicit.programs["anim"].program_output_offload_max_bytes,
        4 * 1024 * 1024
    );

    let variants = [
        (
            "async_allowed",
            base.replace("async_allowed = true\n", "")
                .replace("default_wait_secs = 30\n", ""),
        ),
        (
            "default_wait_secs",
            base.replace("default_wait_secs = 30", "default_wait_secs = 60"),
        ),
        (
            "offload_large_output",
            base.replace("offload_large_output = true", "offload_large_output = false"),
        ),
        (
            "trusted_session_eligible",
            base.replace(
                "trusted_session_eligible = true",
                "trusted_session_eligible = false",
            ),
        ),
        (
            "output_inline_budget_bytes",
            base.replace(
                "offload_large_output = true",
                "offload_large_output = true\noutput_inline_budget_bytes = 4096",
            ),
        ),
        (
            "program_output_offload_max_bytes",
            base.replace(
                "offload_large_output = true",
                "offload_large_output = true\nprogram_output_offload_max_bytes = 4194304",
            ),
        ),
    ];

    let mut digests = HashSet::from([baseline.registry_digest.clone()]);
    for (field, raw) in variants {
        let snap = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
        assert!(
            snap.diagnostics.is_empty(),
            "variant {field} should load: {:?}",
            snap.diagnostics
        );
        assert_ne!(
            snap.registry_digest, baseline.registry_digest,
            "changing {field} must change registry_digest"
        );
        assert!(
            digests.insert(snap.registry_digest),
            "variant {field} must not collide with another registry_digest"
        );
    }
}

#[test]
fn v0302_async_wait_and_offload_limits_fail_closed() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-async-limits").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    // default_wait_secs must be non-zero and no greater than timeout_secs.
    assert_registry_fails_closed(
        &base.replace("default_wait_secs = 30", "default_wait_secs = 121"),
        "program.config.async_wait_invalid",
    );
    assert_registry_fails_closed(
        &base.replace("default_wait_secs = 30", "default_wait_secs = 0"),
        "program.config.async_wait_invalid",
    );

    // A wait budget is meaningless without async_allowed.
    assert_registry_fails_closed(
        &base.replace("async_allowed = true\n", ""),
        "program.config.async_wait_invalid",
    );

    // Declaring async_allowed without a default wait budget is allowed and
    // defaults to no explicit wait (blocking run semantics).
    let blocked_only = parse_program_registry_toml(
        &base.replace("default_wait_secs = 30\n", ""),
        ProgramRegistryLimits::default(),
    );
    assert!(
        blocked_only.diagnostics.is_empty(),
        "{:?}",
        blocked_only.diagnostics
    );
    assert!(blocked_only.programs["anim"].async_allowed);
    assert_eq!(blocked_only.programs["anim"].default_wait_secs, None);

    // default_wait_secs == timeout_secs is accepted.
    let equal_wait = parse_program_registry_toml(
        &base.replace("default_wait_secs = 30", "default_wait_secs = 120"),
        ProgramRegistryLimits::default(),
    );
    assert!(equal_wait.diagnostics.is_empty(), "{:?}", equal_wait.diagnostics);

    // timeout_secs keeps the hard 1800s ceiling even when the host allows more.
    let permissive_limits = ProgramRegistryLimits {
        max_timeout_secs: 7200,
        ..ProgramRegistryLimits::default()
    };
    let over_ceiling = parse_program_registry_toml(
        &base.replace("timeout_secs = 120", "timeout_secs = 1801"),
        permissive_limits,
    );
    assert!(over_ceiling.programs.is_empty());
    assert!(over_ceiling
        .diagnostics
        .iter()
        .any(|d| d.reason_code == "program.config.timeout_invalid"));
    let at_ceiling = parse_program_registry_toml(
        &base.replace("timeout_secs = 120", "timeout_secs = 1800"),
        permissive_limits,
    );
    assert!(at_ceiling.diagnostics.is_empty(), "{:?}", at_ceiling.diagnostics);

    // Offload budgets stay inside the 16 MiB artifact ceiling.
    assert_registry_fails_closed(
        &base.replace(
            "offload_large_output = true",
            "offload_large_output = true\nprogram_output_offload_max_bytes = 16777217",
        ),
        "program.config.output_offload_invalid",
    );
    assert_registry_fails_closed(
        &base.replace(
            "offload_large_output = true",
            "offload_large_output = true\nprogram_output_offload_max_bytes = 1024",
        ),
        "program.config.output_offload_invalid",
    );
    assert_registry_fails_closed(
        &base.replace(
            "offload_large_output = true",
            "offload_large_output = true\noutput_inline_budget_bytes = 0",
        ),
        "program.config.output_offload_invalid",
    );
    assert_registry_fails_closed(
        &base.replace(
            "offload_large_output = true",
            "offload_large_output = true\noutput_inline_budget_bytes = 2097152",
        ),
        "program.config.output_offload_invalid",
    );

    // Inline budget must not exceed the offload ceiling.
    let inline_over_offload = base
        .replace("max_output_bytes = 262144", "max_output_bytes = 1024")
        .replace(
            "offload_large_output = true",
            "offload_large_output = true\noutput_inline_budget_bytes = 4096\nprogram_output_offload_max_bytes = 2048",
        );
    assert!(inline_over_offload.contains("output_inline_budget_bytes = 4096"));
    assert_registry_fails_closed(&inline_over_offload, "program.config.output_offload_invalid");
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
    assert_eq!(snap.programs["anim"].subcommands.len(), 2505);
}

#[test]
fn recovery_subcommands_must_reference_registered_subcommands_and_fail_closed() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-recovery").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    // reconcile_subcommand must not point at a 'write' subcommand
    assert_registry_fails_closed(
        &base.replace(
            "reconcile_subcommand = \"pipeline reconcile\"",
            "reconcile_subcommand = \"pipeline resume\"",
        ),
        "program.config.recovery_subcommand_invalid",
    );

    // reconcile_subcommand must be registered
    assert_registry_fails_closed(
        &base.replace(
            "reconcile_subcommand = \"pipeline reconcile\"",
            "reconcile_subcommand = \"pipeline missing\"",
        ),
        "program.config.recovery_subcommand_invalid",
    );

    // recovery_subcommands entries must be registered (reads and writes are allowed)
    assert_registry_fails_closed(
        &base.replace(
            "recovery_subcommands = [\"pipeline reconcile\", \"pipeline resume\"]",
            "recovery_subcommands = [\"pipeline reconcile\", \"pipeline missing\"]",
        ),
        "program.config.recovery_subcommand_invalid",
    );

    // whitespace inside the declared subcommand is normalized before lookup
    let normalized = base.replace(
        "reconcile_subcommand = \"pipeline reconcile\"",
        "reconcile_subcommand = \"  pipeline   reconcile \"",
    );
    let snap = parse_program_registry_toml(&normalized, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(
        snap.programs["anim"].reconcile_subcommand.as_deref(),
        Some("pipeline reconcile")
    );

    // duplicates are dropped while preserving declaration order
    let deduped = base.replace(
        "recovery_subcommands = [\"pipeline reconcile\", \"pipeline resume\"]",
        "recovery_subcommands = [\"pipeline resume\", \" pipeline  reconcile\", \"pipeline resume\"]",
    );
    let snap = parse_program_registry_toml(&deduped, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(
        snap.programs["anim"].recovery_subcommands,
        vec!["pipeline resume".to_owned(), "pipeline reconcile".to_owned()]
    );

    // more than 16 raw declarations fails closed even when they collapse to one key
    let many_recovery = format!(
        "recovery_subcommands = [{}]",
        vec!["\"pipeline reconcile\""; 17].join(", ")
    );
    assert_registry_fails_closed(
        &base.replace(
            "recovery_subcommands = [\"pipeline reconcile\", \"pipeline resume\"]",
            &many_recovery,
        ),
        "program.config.recovery_subcommand_invalid",
    );

    // exactly 16 distinct recovery subcommands (after dedupe) is accepted
    let mut exactly_sixteen = base.clone();
    let recovery_names: Vec<String> = (0..16).map(|idx| format!("recovery {idx}")).collect();
    for name in &recovery_names {
        exactly_sixteen.push_str(&format!("\"{name}\" = \"read\"\n"));
    }
    let recovery_list = format!(
        "recovery_subcommands = [{}]",
        recovery_names
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let exactly_sixteen = exactly_sixteen.replace(
        "recovery_subcommands = [\"pipeline reconcile\", \"pipeline resume\"]",
        &recovery_list,
    );
    let snap = parse_program_registry_toml(&exactly_sixteen, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(snap.programs["anim"].recovery_subcommands.len(), 16);
}

#[test]
fn link_fields_require_schema_version_valid_keys_and_rfc6901_pointers() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-link").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    // pointer must start with '/'
    assert_registry_fails_closed(
        &base.replace(
            "pipelineId = \"/data/pipelineId\"",
            "pipelineId = \"data/pipelineId\"",
        ),
        "program.config.link_fields_invalid",
    );

    // link_fields requires a declared link_schema_version
    assert_registry_fails_closed(
        &base.replace("link_schema_version = \"animation.zen.link/v1\"\n", ""),
        "program.config.link_fields_invalid",
    );

    // empty link_schema_version is rejected
    assert_registry_fails_closed(
        &base.replace(
            "link_schema_version = \"animation.zen.link/v1\"",
            "link_schema_version = \"\"",
        ),
        "program.config.link_fields_invalid",
    );

    // link_schema_version is capped at 128 bytes
    let oversized_version = format!("link_schema_version = \"{}\"", "v".repeat(129));
    assert_registry_fails_closed(
        &base.replace(
            "link_schema_version = \"animation.zen.link/v1\"",
            &oversized_version,
        ),
        "program.config.link_fields_invalid",
    );

    // exactly 128 bytes is accepted
    let version_128 = "v".repeat(128);
    let snap = parse_program_registry_toml(
        &base.replace(
            "link_schema_version = \"animation.zen.link/v1\"",
            &format!("link_schema_version = \"{version_128}\""),
        ),
        ProgramRegistryLimits::default(),
    );
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(
        snap.programs["anim"].link_schema_version.as_deref(),
        Some(version_128.as_str())
    );

    // whitespace-only link_schema_version is rejected (trimmed like display_name)
    assert_registry_fails_closed(
        &base.replace(
            "link_schema_version = \"animation.zen.link/v1\"",
            "link_schema_version = \"   \"",
        ),
        "program.config.link_fields_invalid",
    );

    // link_schema_version forbids control characters
    assert_registry_fails_closed(
        &base.replace(
            "link_schema_version = \"animation.zen.link/v1\"",
            "link_schema_version = \"animation\\u0007link\"",
        ),
        "program.config.link_fields_invalid",
    );

    // link field names allow only ASCII [A-Za-z0-9_]
    assert_registry_fails_closed(
        &base.replace("pipelineId = ", "pipeline-id = "),
        "program.config.link_fields_invalid",
    );

    // invalid RFC 6901 '~' escape
    assert_registry_fails_closed(
        &base.replace(
            "pipelineId = \"/data/pipelineId\"",
            "pipelineId = \"/data/~2pipelineId\"",
        ),
        "program.config.link_fields_invalid",
    );

    // dangling '~' at end of pointer
    assert_registry_fails_closed(
        &base.replace(
            "pipelineId = \"/data/pipelineId\"",
            "pipelineId = \"/data/pipelineId~\"",
        ),
        "program.config.link_fields_invalid",
    );

    // pointer is capped at 256 bytes
    let oversized_pointer = format!("pipelineId = \"/{}\"", "a".repeat(256));
    assert_registry_fails_closed(
        &base.replace("pipelineId = \"/data/pipelineId\"", &oversized_pointer),
        "program.config.link_fields_invalid",
    );

    // at most 32 link fields
    let mut many_fields = String::from("[programs.anim.link_fields]\npipelineId = \"/data/pipelineId\"\n");
    for idx in 0..32 {
        many_fields.push_str(&format!("field_{idx} = \"/data/field{idx}\"\n"));
    }
    assert_registry_fails_closed(
        &base.replace(
            "[programs.anim.link_fields]\npipelineId = \"/data/pipelineId\"\n",
            &many_fields,
        ),
        "program.config.link_fields_invalid",
    );

    // exactly 32 link fields is accepted
    let mut exactly_thirty_two = String::from("[programs.anim.link_fields]\npipelineId = \"/data/pipelineId\"\n");
    for idx in 0..31 {
        exactly_thirty_two.push_str(&format!("field_{idx} = \"/data/field{idx}\"\n"));
    }
    let snap = parse_program_registry_toml(
        &base.replace(
            "[programs.anim.link_fields]\npipelineId = \"/data/pipelineId\"\n",
            &exactly_thirty_two,
        ),
        ProgramRegistryLimits::default(),
    );
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(snap.programs["anim"].link_fields.len(), 32);

    // RFC 6901 escapes '~0' and '~1' remain valid
    let escaped = base.replace(
        "pipelineId = \"/data/pipelineId\"",
        "pipelineId = \"/data/~1pipeline~0Id\"",
    );
    let snap = parse_program_registry_toml(&escaped, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    assert_eq!(
        snap.programs["anim"].link_fields["pipelineId"],
        "/data/~1pipeline~0Id"
    );
}

#[test]
fn valid_recovery_and_link_fields_load_and_each_field_changes_registry_digest() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-digest").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    let baseline = parse_program_registry_toml(&base, ProgramRegistryLimits::default());
    assert!(baseline.diagnostics.is_empty(), "{:?}", baseline.diagnostics);
    let registration = &baseline.programs["anim"];
    assert_eq!(
        registration.reconcile_subcommand.as_deref(),
        Some("pipeline reconcile")
    );
    assert_eq!(
        registration.subcommands["pipeline reconcile"],
        ProgramSubcommandClass::Read
    );
    assert_eq!(
        registration.subcommands["pipeline resume"],
        ProgramSubcommandClass::Write
    );
    assert_eq!(
        registration.recovery_subcommands,
        vec!["pipeline reconcile".to_owned(), "pipeline resume".to_owned()]
    );
    assert!(!registration.supports_idempotency_key);
    assert_eq!(
        registration.link_schema_version.as_deref(),
        Some("animation.zen.link/v1")
    );
    assert_eq!(
        registration.link_fields.get("pipelineId").map(String::as_str),
        Some("/data/pipelineId")
    );

    let variants = [
        (
            "reconcile_subcommand",
            base.replace(
                "reconcile_subcommand = \"pipeline reconcile\"",
                "reconcile_subcommand = \"pipeline status\"",
            ),
        ),
        (
            "recovery_subcommands",
            base.replace(
                "recovery_subcommands = [\"pipeline reconcile\", \"pipeline resume\"]",
                "recovery_subcommands = [\"pipeline reconcile\", \"pipeline resume\", \"shot generate\"]",
            ),
        ),
        (
            "supports_idempotency_key",
            base.replace(
                "supports_idempotency_key = false",
                "supports_idempotency_key = true",
            ),
        ),
        (
            "link_schema_version",
            base.replace(
                "link_schema_version = \"animation.zen.link/v1\"",
                "link_schema_version = \"animation.zen.link/v2\"",
            ),
        ),
        (
            "link_fields",
            base.replace(
                "pipelineId = \"/data/pipelineId\"",
                "pipelineId = \"/data/otherPipelineId\"",
            ),
        ),
    ];

    let mut digests = HashSet::from([baseline.registry_digest.clone()]);
    for (field, raw) in variants {
        let snap = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
        assert!(
            snap.diagnostics.is_empty(),
            "variant {field} should load: {:?}",
            snap.diagnostics
        );
        assert_ne!(
            snap.registry_digest, baseline.registry_digest,
            "changing {field} must change registry_digest"
        );
        assert!(
            digests.insert(snap.registry_digest),
            "variant {field} must not collide with another registry_digest"
        );
    }
}


#[test]
fn program_config_defaults_wakeup_to_notify_only_and_write_lock_to_program() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-wakeup-defaults").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    let snap = parse_program_registry_toml(&base, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    let registration = &snap.programs["anim"];
    assert_eq!(registration.async_wakeup, ProgramAsyncWakeupMode::NotifyOnly);
    assert_eq!(registration.max_auto_resume_per_session, 4);
    assert_eq!(registration.write_lock_scope, ProgramWriteLockScope::Program);
    assert!(registration.write_lock_arg_flags.is_empty());
    assert_eq!(registration.max_concurrent_writes, 1);
}

#[test]
fn program_config_validates_arg_key_write_lock_and_wakeup_bounds() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-wakeup-bounds").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    let anchor = "async_allowed = true\n";
    let with_extra = |extra: &str| base.replace(anchor, &format!("{anchor}{extra}"));

    // arg_key without declared resource flags fails closed.
    assert_registry_fails_closed(
        &with_extra("write_lock_scope = \"arg_key\"\n"),
        "program.config.write_lock_invalid",
    );

    // program scope cannot allow concurrent writes.
    assert_registry_fails_closed(
        &with_extra("write_lock_scope = \"program\"\nmax_concurrent_writes = 2\n"),
        "program.config.write_lock_invalid",
    );

    // max_concurrent_writes bounds: 1..=4 in arg_key mode.
    assert_registry_fails_closed(
        &with_extra(
            "write_lock_scope = \"arg_key\"\nwrite_lock_arg_flags = [\"--item-id\"]\nmax_concurrent_writes = 5\n",
        ),
        "program.config.write_lock_invalid",
    );
    assert_registry_fails_closed(
        &with_extra(
            "write_lock_scope = \"arg_key\"\nwrite_lock_arg_flags = [\"--item-id\"]\nmax_concurrent_writes = 0\n",
        ),
        "program.config.write_lock_invalid",
    );

    // write_lock_arg_flags must be safe flags and never hit denied flags.
    assert_registry_fails_closed(
        &with_extra(
            "write_lock_scope = \"arg_key\"\nwrite_lock_arg_flags = [\"item-id\"]\n",
        ),
        "program.config.write_lock_invalid",
    );
    assert_registry_fails_closed(
        &with_extra(
            "write_lock_scope = \"arg_key\"\nwrite_lock_arg_flags = [\"--token\"]\n",
        ),
        "program.config.write_lock_invalid",
    );

    // Unknown scope / wakeup mode values fail closed.
    assert_registry_fails_closed(
        &with_extra("write_lock_scope = \"global\"\n"),
        "program.config.write_lock_invalid",
    );
    assert_registry_fails_closed(
        &with_extra("async_wakeup = \"always\"\n"),
        "program.config.wakeup_invalid",
    );

    // max_auto_resume_per_session bounds: 1..=16.
    assert_registry_fails_closed(
        &with_extra("max_auto_resume_per_session = 17\n"),
        "program.config.wakeup_invalid",
    );
    assert_registry_fails_closed(
        &with_extra("max_auto_resume_per_session = 0\n"),
        "program.config.wakeup_invalid",
    );

    // auto_resume requires async_allowed = true.
    let auto_resume_without_async = base
        .replace("async_allowed = true\ndefault_wait_secs = 30\n", "")
        .replace(
            "offload_large_output = true",
            "offload_large_output = true\nasync_wakeup = \"auto_resume\"",
        );
    assert!(!auto_resume_without_async.contains("async_allowed = true"));
    assert_registry_fails_closed(
        &auto_resume_without_async,
        "program.config.wakeup_invalid",
    );

    // Valid arg_key + auto_resume config passes and binds every field into the digest.
    let valid = with_extra(
        "write_lock_scope = \"arg_key\"\nwrite_lock_arg_flags = [\"--item-id\"]\nmax_concurrent_writes = 1\nasync_wakeup = \"auto_resume\"\n",
    );
    let baseline = parse_program_registry_toml(&valid, ProgramRegistryLimits::default());
    assert!(baseline.diagnostics.is_empty(), "{:?}", baseline.diagnostics);
    let registration = &baseline.programs["anim"];
    assert_eq!(registration.write_lock_scope, ProgramWriteLockScope::ArgKey);
    assert_eq!(
        registration.write_lock_arg_flags,
        vec!["--item-id".to_owned()]
    );
    assert_eq!(registration.max_concurrent_writes, 1);
    assert_eq!(registration.async_wakeup, ProgramAsyncWakeupMode::AutoResume);
    assert_eq!(registration.max_auto_resume_per_session, 4);

    let variants = [
        (
            "write_lock_scope",
            valid.replace("write_lock_scope = \"arg_key\"", "write_lock_scope = \"program\""),
        ),
        (
            "write_lock_arg_flags",
            valid.replace("[\"--item-id\"]", "[\"--shot-id\"]"),
        ),
        (
            "max_concurrent_writes",
            valid.replace("max_concurrent_writes = 1", "max_concurrent_writes = 2"),
        ),
        (
            "async_wakeup",
            valid.replace("async_wakeup = \"auto_resume\"", "async_wakeup = \"notify_only\""),
        ),
        (
            "max_auto_resume_per_session",
            valid.replace(
                "async_wakeup = \"auto_resume\"\n",
                "async_wakeup = \"auto_resume\"\nmax_auto_resume_per_session = 8\n",
            ),
        ),
    ];

    let mut digests = HashSet::from([baseline.registry_digest.clone()]);
    for (field, raw) in variants {
        let snap = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
        assert!(
            snap.diagnostics.is_empty(),
            "variant {field} should load: {:?}",
            snap.diagnostics
        );
        assert_ne!(
            snap.registry_digest, baseline.registry_digest,
            "changing {field} must change registry_digest"
        );
        assert!(
            digests.insert(snap.registry_digest),
            "variant {field} must not collide with another registry_digest"
        );
    }
}


#[test]
fn contract_stop_directive_fields_validate_and_change_registry_digest() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim");
    fs::write(&exe, b"anim-binary").unwrap();
    let cfg = dir.path().join("cfg");
    fs::create_dir_all(&cfg).unwrap();
    let sha = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &sha, &cfg);
    let with_fields = base.replace(
        "next_actions_pointer = \"/nextActions\"",
        "next_actions_pointer = \"/nextActions\"\nunresolved_count_pointer = \"/data/unresolved\"\nblocker_code_pointer = \"/firstBlocker/code\"\nstop_blocker_codes = [\"execution_paused\", \"budget_overrun_frozen\"]",
    );
    let snap = parse_program_registry_toml(&with_fields, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    let contract = &snap.programs["anim"].contract;
    assert_eq!(
        contract.unresolved_count_pointer.as_deref(),
        Some("/data/unresolved")
    );
    assert_eq!(
        contract.blocker_code_pointer.as_deref(),
        Some("/firstBlocker/code")
    );
    assert_eq!(
        contract.stop_blocker_codes,
        vec!["execution_paused", "budget_overrun_frozen"]
    );
    let base_snap = parse_program_registry_toml(&base, ProgramRegistryLimits::default());
    assert!(base_snap.diagnostics.is_empty(), "{:?}", base_snap.diagnostics);
    assert_ne!(snap.registry_digest, base_snap.registry_digest);

    for (raw, label) in [
        (
            with_fields.replace("\"/data/unresolved\"", "\"data/unresolved\""),
            "pointer",
        ),
        (
            with_fields.replace("\"/firstBlocker/code\"", "\"firstBlocker/code\""),
            "blocker pointer",
        ),
        (
            with_fields.replace(
                "[\"execution_paused\", \"budget_overrun_frozen\"]",
                "[\"\"]",
            ),
            "empty blocker code",
        ),
    ] {
        let failed = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
        assert!(
            failed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.reason_code == "program.config.contract_invalid"),
            "expected contract_invalid for {label}: {:?}",
            failed.diagnostics
        );
    }
}

fn v0304_trace_and_pre_confirm_link_toml(base: &str) -> String {
    format!(
        r#"{base}
[programs.anim.trace_env]
intent_id = "ZEN_INTENT_ID"
action_id = "ZEN_ACTION_ID"
run_id = "ZEN_RUN_ID"
session_id = "ZEN_SESSION_ID"
recovery_of = "ZEN_RECOVERY_OF"

[programs.anim.pre_confirm_link]
enabled = true
schema_version = "mycli.zen.link/v1"
run_selector_env = "MYCLI_ACTION_RUN_ID"
pending_dir = "pending-links"
active_dir = "active-links"
action_id_domain = "zen-agent/custom-action/v1"
context_file = "contexts.json"

[programs.anim.pre_confirm_link.string_env_fields]
contextId = "context_active"
actorRef = "env:MYCLI_ACTOR_ID|context_field:actorRef"
projectId = "env:MYCLI_PROJECT"

[programs.anim.pre_confirm_link.u64_env_fields]
expectedVersion = "MYCLI_EXPECTED_VERSION"
executionGeneration = "MYCLI_EXECUTION_GENERATION"
"#
    )
}

#[test]
fn program_config_parses_and_validates_trace_env_and_pre_confirm_link() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-v0304-link").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);
    let valid = v0304_trace_and_pre_confirm_link_toml(&base);

    let snap = parse_program_registry_toml(&valid, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    let registration = &snap.programs["anim"];
    assert_eq!(registration.trace_env.intent_id.as_deref(), Some("ZEN_INTENT_ID"));
    assert_eq!(registration.trace_env.action_id.as_deref(), Some("ZEN_ACTION_ID"));
    assert_eq!(registration.trace_env.run_id.as_deref(), Some("ZEN_RUN_ID"));
    assert_eq!(registration.trace_env.session_id.as_deref(), Some("ZEN_SESSION_ID"));
    assert_eq!(registration.trace_env.recovery_of.as_deref(), Some("ZEN_RECOVERY_OF"));
    let spec = registration
        .effective_pre_confirm_link()
        .expect("explicit pre_confirm_link must be effective");
    assert!(spec.enabled);
    assert_eq!(spec.schema_version.as_deref(), Some("mycli.zen.link/v1"));
    assert_eq!(spec.run_selector_env.as_deref(), Some("MYCLI_ACTION_RUN_ID"));
    assert_eq!(spec.pending_dir, "pending-links");
    assert_eq!(spec.active_dir, "active-links");
    assert_eq!(spec.action_id_domain, "zen-agent/custom-action/v1");
    assert_eq!(spec.context_file.as_deref(), Some("contexts.json"));
    assert_eq!(
        spec.string_env_fields.get("contextId").map(String::as_str),
        Some("context_active")
    );
    assert_eq!(
        spec.string_env_fields.get("actorRef").map(String::as_str),
        Some("env:MYCLI_ACTOR_ID|context_field:actorRef")
    );
    assert_eq!(
        spec.u64_env_fields.get("expectedVersion").map(String::as_str),
        Some("MYCLI_EXPECTED_VERSION")
    );

    // Both new sections participate in registry_digest.
    let variants = [
        (
            "trace_env",
            valid.replace("ZEN_RUN_ID", "ZEN_RUN_ID_2"),
        ),
        (
            "trace_env_action",
            valid.replace("ZEN_ACTION_ID", "ZEN_ACTION_ID_2"),
        ),
        (
            "pre_confirm_link_schema_version",
            valid.replace("mycli.zen.link/v1", "mycli.zen.link/v2"),
        ),
        (
            "pre_confirm_link_run_selector_env",
            valid.replace("MYCLI_ACTION_RUN_ID", "MYCLI_ACTION_RUN_ID_2"),
        ),
        (
            "pre_confirm_link_pending_dir",
            valid.replace("pending_dir = \"pending-links\"", "pending_dir = \"pending-links-2\""),
        ),
        (
            "pre_confirm_link_active_dir",
            valid.replace("active_dir = \"active-links\"", "active_dir = \"active-links-2\""),
        ),
        (
            "pre_confirm_link_action_id_domain",
            valid.replace("zen-agent/custom-action/v1", "zen-agent/custom-action/v2"),
        ),
        (
            "pre_confirm_link_string_env_fields",
            valid.replace("env:MYCLI_PROJECT", "env:MYCLI_PROJECT_2"),
        ),
        (
            "pre_confirm_link_u64_env_fields",
            valid.replace("MYCLI_EXPECTED_VERSION", "MYCLI_EXPECTED_VERSION_2"),
        ),
    ];
    for (label, raw) in variants {
        let changed = parse_program_registry_toml(&raw, ProgramRegistryLimits::default());
        assert!(changed.diagnostics.is_empty(), "variant {label}: {:?}", changed.diagnostics);
        assert_ne!(
            changed.registry_digest, snap.registry_digest,
            "changing {label} must change registry_digest"
        );
    }

    // Illegal trace_env source key.
    assert_registry_fails_closed(
        &valid.replace(
            "intent_id = \"ZEN_INTENT_ID\"",
            "intent_id = \"ZEN_INTENT_ID\"\nunknown_source = \"ZEN_OTHER\"",
        ),
        "program.config.trace_env_invalid",
    );
    // Sensitive target name.
    assert_registry_fails_closed(
        &valid.replace("intent_id = \"ZEN_INTENT_ID\"", "intent_id = \"API_KEY\""),
        "program.config.trace_env_invalid",
    );
    // Conflict with env / secret_env / pass_env_allowlist.
    for conflicting in ["ANIMATION_CLI_CONFIG_DIR", "ANIMATION_CLI_TOKEN", "HTTPS_PROXY"] {
        assert_registry_fails_closed(
            &valid.replace(
                "intent_id = \"ZEN_INTENT_ID\"",
                &format!("intent_id = \"{conflicting}\""),
            ),
            "program.config.env_conflict",
        );
    }

    // Unsafe pre_confirm_link paths.
    assert_registry_fails_closed(
        &valid.replace("pending_dir = \"pending-links\"", "pending_dir = \"../escape\""),
        "program.config.pre_confirm_link_invalid",
    );
    assert_registry_fails_closed(
        &valid.replace("active_dir = \"active-links\"", "active_dir = \"/abs/active\""),
        "program.config.pre_confirm_link_invalid",
    );
    assert_registry_fails_closed(
        &valid.replace("context_file = \"contexts.json\"", "context_file = \"../contexts.json\""),
        "program.config.pre_confirm_link_invalid",
    );
    // Missing config_dir for an enabled pre_confirm_link.
    let no_config_dir = valid
        .replace(&format!("config_dir = \"{}\"\n", toml_path(&cfg_dir)), "")
        .replace(
            "ANIMATION_CLI_CONFIG_DIR = \"{config_dir}\"",
            "ANIMATION_CLI_CONFIG_DIR = \"/fixed/cfg\"",
        );
    assert!(!no_config_dir.contains("config_dir = \""), "fixture must drop config_dir");
    assert_registry_fails_closed(&no_config_dir, "program.config.pre_confirm_link_invalid");
    // string_env_fields must never reference secret_env or unknown sources.
    assert_registry_fails_closed(
        &valid.replace(
            "contextId = \"context_active\"",
            "contextId = \"env:ANIMATION_CLI_TOKEN\"",
        ),
        "program.config.pre_confirm_link_invalid",
    );
    assert_registry_fails_closed(
        &valid.replace("contextId = \"context_active\"", "contextId = \"literal:foo\""),
        "program.config.pre_confirm_link_invalid",
    );
    // run_selector_env conflicts with an existing env var.
    assert_registry_fails_closed(
        &valid.replace("run_selector_env = \"MYCLI_ACTION_RUN_ID\"", "run_selector_env = \"HTTPS_PROXY\""),
        "program.config.env_conflict",
    );
    // run_selector_env conflicts with a trace_env target.
    assert_registry_fails_closed(
        &valid.replace(
            "run_selector_env = \"MYCLI_ACTION_RUN_ID\"",
            "run_selector_env = \"ZEN_RUN_ID\"",
        ),
        "program.config.env_conflict",
    );
    // Sensitive env references are rejected in string_env_fields.
    assert_registry_fails_closed(
        &valid.replace(
            "actorRef = \"env:MYCLI_ACTOR_ID|context_field:actorRef\"",
            "actorRef = \"env:OPENAI_API_KEY\"",
        ),
        "program.config.pre_confirm_link_invalid",
    );
    // Windows trailing-dot/space path segments are rejected.
    assert_registry_fails_closed(
        &valid.replace("pending_dir = \"pending-links\"", "pending_dir = \"pending-links.\""),
        "program.config.pre_confirm_link_invalid",
    );
    assert_registry_fails_closed(
        &valid.replace("active_dir = \"active-links\"", "active_dir = \"active-links \""),
        "program.config.pre_confirm_link_invalid",
    );

    // Omitted pre_confirm_link defaults materialize real default values.
    let with_defaults = valid
        .replace("pending_dir = \"pending-links\"\n", "")
        .replace("active_dir = \"active-links\"\n", "")
        .replace("action_id_domain = \"zen-agent/custom-action/v1\"\n", "");
    let defaulted = parse_program_registry_toml(&with_defaults, ProgramRegistryLimits::default());
    assert!(defaulted.diagnostics.is_empty(), "{:?}", defaulted.diagnostics);
    let spec = defaulted.programs["anim"]
        .effective_pre_confirm_link()
        .expect("defaulted pre_confirm_link");
    assert_eq!(spec.pending_dir, "pending-action-links");
    assert_eq!(spec.active_dir, "action-links");
    assert_eq!(spec.action_id_domain, "zen-agent/pre-confirm-action/v1");
}

#[test]
fn program_config_preserves_legacy_link_schema_compatibility() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("anim.exe");
    fs::write(&exe, b"fake-anim-binary-legacy-preset").unwrap();
    let cfg_dir = dir.path().join("anim-cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    let digest = sha256_file(&exe);
    let base = valid_anim_toml(&exe, &digest, &cfg_dir);

    let snap = parse_program_registry_toml(&base, ProgramRegistryLimits::default());
    assert!(snap.diagnostics.is_empty(), "{:?}", snap.diagnostics);
    let spec = snap.programs["anim"]
        .effective_pre_confirm_link()
        .expect("legacy config_dir + link_schema_version must expand to an effective spec");
    assert!(spec.enabled);
    assert_eq!(spec.schema_version.as_deref(), Some("animation.zen.link/v1"));
    assert_eq!(
        spec.run_selector_env.as_deref(),
        Some("ANIMATION_CLI_ACTION_RUN_ID")
    );
    assert_eq!(spec.pending_dir, "pending-action-links");
    assert_eq!(spec.active_dir, "action-links");
    assert_eq!(spec.action_id_domain, "zen-agent/animation-action/v1");
    assert_eq!(spec.context_file.as_deref(), Some("contexts.json"));
    assert_eq!(
        spec.string_env_fields,
        std::collections::BTreeMap::from([
            ("contextId".to_owned(), "context_active".to_owned()),
            (
                "actorRef".to_owned(),
                "env:ANIMATION_CLI_ACTOR_ID|context_field:actorRef".to_owned(),
            ),
            ("projectId".to_owned(), "env:ANIMATION_CLI_PROJECT".to_owned()),
        ])
    );
    assert_eq!(
        spec.u64_env_fields,
        std::collections::BTreeMap::from([
            (
                "expectedVersion".to_owned(),
                "ANIMATION_ACTION_EXPECTED_VERSION".to_owned()
            ),
            (
                "executionGeneration".to_owned(),
                "ANIMATION_ACTION_EXECUTION_GENERATION".to_owned()
            ),
        ])
    );

    // A different legacy schema version is not expanded by the preset.
    let other_schema = base.replace(
        "link_schema_version = \"animation.zen.link/v1\"",
        "link_schema_version = \"other.zen.link/v1\"",
    );
    let snap_other = parse_program_registry_toml(&other_schema, ProgramRegistryLimits::default());
    assert!(snap_other.diagnostics.is_empty(), "{:?}", snap_other.diagnostics);
    assert!(
        snap_other.programs["anim"].effective_pre_confirm_link().is_none(),
        "only the legacy schema version may expand through the compatibility preset"
    );
}
