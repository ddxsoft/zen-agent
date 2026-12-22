use super::docker::{workspace_fits_snapshot_limit, SNAPSHOT_BYTE_LIMIT};
use super::readonly::{cwd_shadows_executable, posix_path_is_safe};
use std::path::PathBuf;

use super::*;
use zen_agent_domain::{BackendGeneration, CapabilitySet, SandboxControl};

#[test]
fn opaque_shell_plan_is_once_only_and_command_bound() {
    let prepared = prepare_opaque_shell(
        r#"{"command":"echo hello"}"#,
        context(ExecutionOrigin::LocalInteractive),
    )
    .expect("opaque shell plan");
    let plan = prepared.plan.as_ref();
    assert_eq!(plan.tool_name(), TOOL_NAME);
    assert_eq!(plan.process().operation, ProcessOperationKind::OpaqueShell);
    assert_eq!(plan.process().mode, ExecutionMode::OneShot);
    assert_eq!(plan.approval_mode(), ApprovalMode::ApproveOnce);
    assert_eq!(
        plan.legal_approval_scopes(),
        &BTreeSet::from([ApprovalScope::Once])
    );
    assert!(plan.risk().classes().contains(&RiskClass::WorkspaceWrite));
    assert_eq!(
        prepared.exec.argv(),
        [
            "/.zen-bundle/zen-shell".to_owned(),
            "-c".to_owned(),
            "echo hello".to_owned()
        ]
    );
    let bundle = PathBuf::from(plan.authorization_root().display_path()).join(".zen-opaque-shell");
    let manifest = zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
        &bundle,
        "linux/amd64",
    )
    .expect("opaque shell bundle");
    assert_eq!(manifest.entry, "zen-shell");
    assert!(manifest.interpreter.is_none());
    assert!(manifest.dependencies.is_empty());
    assert_eq!(
        plan.executable()
            .resource_identity()
            .content_digest()
            .map(|digest| digest.as_str()),
        Some(manifest.entry_sha256.as_str())
    );
    assert_ne!(
        plan.authorization_root().display_path(),
        workspace_display(&canonical_root()).expect("display")
    );
    let other = prepare_opaque_shell(
        r#"{"command":"echo other"}"#,
        context(ExecutionOrigin::LocalInteractive),
    )
    .expect("second command");
    assert_ne!(
        plan.normalized_action_digest(),
        other.plan.normalized_action_digest()
    );
    match prepare_opaque_shell(
        r#"{"command":""}"#,
        context(ExecutionOrigin::LocalInteractive),
    ) {
        Err(error) => assert!(error.to_string().contains("opaque_shell.command_required")),
        Ok(_) => panic!("empty command"),
    }
    assert!(prepare_opaque_shell(
        r#"{"command":"echo hello","extra":1}"#,
        context(ExecutionOrigin::LocalInteractive),
    )
    .is_err());
    assert!(prepare_opaque_shell(
        r#"{"command":"echo hello"}"#,
        context(ExecutionOrigin::RemoteHttp),
    )
    .is_err());
}

#[test]
fn explicit_shell_rerun_reason_does_not_change_command_binding() {
    let command = r#"{"command":"echo hello","repeat_reason":"Check whether output changed"}"#;
    assert_eq!(parse_command(command).expect("valid rerun"), "echo hello");
    assert!(parse_command(r#"{"command":"echo hello","repeat_reason":" "}"#).is_err());
}

fn context(origin: ExecutionOrigin) -> OpaqueShellBuildContext {
    OpaqueShellBuildContext {
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        authorization_root: authorization_root(),
        origin,
        attestation: docker_attestation(),
        execpolicy: None,
        ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600).expect("ttl"),
        now: OffsetDateTime::now_utc(),
        path_probe: None,
        team_enforced: false,
    }
}

fn authorization_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let root =
            std::env::temp_dir().join(format!("zen-opaque-shell-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("opaque shell test root");
        root
    })
    .clone()
}

fn canonical_root() -> PathBuf {
    std::fs::canonicalize(authorization_root()).expect("canonical root")
}

#[test]
fn oversized_workspace_projects_only_the_referenced_file() {
    let directory = tempfile::tempdir().expect("projection root");
    let root = directory.path().to_path_buf();
    std::fs::write(root.join("guess_number.py"), b"print(1)\n").expect("script");
    std::fs::File::create(root.join("big.bin"))
        .expect("sparse padding")
        .set_len(4 * 1024 * 1024 * 1024)
        .expect("large sparse file");
    assert!(!workspace_fits_snapshot_limit(&root, 0));
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root.clone();
    let prepared = prepare_opaque_shell(
        r#"{"command":"python3 guess_number.py","workspace_files":"guess_number.py"}"#,
        fixture,
    )
    .expect("projected shell");
    let projection = PathBuf::from(prepared.plan.authorization_root().display_path());
    assert_ne!(projection, std::fs::canonicalize(&root).expect("root"));
    assert_eq!(
        std::fs::read(projection.join("guess_number.py")).expect("copied script"),
        b"print(1)\n"
    );
    assert!(!projection.join("big.bin").exists());
    zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
        &projection.join(".zen-opaque-shell"),
        "linux/amd64",
    )
    .expect("projected bundle");
}

#[test]
fn oversized_workspace_requires_an_explicit_file_set() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().to_path_buf();
    std::fs::write(root.join("script.py"), b"print(1)\n").expect("script");
    std::fs::File::create(root.join("padding.bin"))
        .expect("padding")
        .set_len(2 * SNAPSHOT_BYTE_LIMIT)
        .expect("large workspace");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let error = prepare_opaque_shell(r#"{"command":"python3 script.py"}"#, fixture)
        .err()
        .expect("implicit file set must be rejected");
    assert!(error
        .to_string()
        .contains("opaque_shell.workspace_projection_requires_files"));
}

#[test]
fn repeated_shell_admission_snapshots_the_full_workspace() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().to_path_buf();
    std::fs::write(root.join("marker.txt"), b"visible").expect("marker");
    for command in ["ls", "pwd"] {
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root.clone();
        let input = serde_json::json!({ "command": command }).to_string();
        let prepared = prepare_opaque_shell(&input, fixture).expect("shell admission");
        let snapshot = PathBuf::from(prepared.plan.authorization_root().display_path());
        assert_ne!(
            snapshot,
            std::fs::canonicalize(&root).expect("canonical workspace")
        );
        assert_eq!(
            std::fs::read(snapshot.join("marker.txt")).expect("snapshot marker"),
            b"visible"
        );
    }
}

#[test]
fn preparing_shell_approval_does_not_modify_the_workspace() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().to_path_buf();
    std::fs::write(root.join("marker.txt"), b"visible").expect("marker");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root.clone();
    let _prepared =
        prepare_opaque_shell(r#"{"command":"cat marker.txt"}"#, fixture).expect("shell admission");
    let names = std::fs::read_dir(&root)
        .expect("workspace entries")
        .map(|entry| entry.expect("entry").file_name())
        .collect::<Vec<_>>();
    assert_eq!(names, vec![std::ffi::OsString::from("marker.txt")]);
}

#[cfg(unix)]
#[test]
fn preparing_shell_approval_cannot_follow_workspace_symlink() {
    let directory = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let root = directory.path().to_path_buf();
    std::os::unix::fs::symlink(outside.path(), root.join(".zen-agent")).expect("workspace symlink");
    std::fs::write(root.join("input.txt"), b"visible").expect("input");
    std::fs::File::create(root.join("padding.bin"))
        .expect("padding")
        .set_len(2 * SNAPSHOT_BYTE_LIMIT)
        .expect("large workspace");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let _ = prepare_opaque_shell(r#"{"command":"cat input.txt"}"#, fixture);
    assert_eq!(
        std::fs::read_dir(outside.path())
            .expect("outside entries")
            .count(),
        0
    );
}

#[test]
fn quoted_filename_is_included_in_large_workspace_projection() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().to_path_buf();
    std::fs::write(root.join("my script.py"), b"print(1)\n").expect("script");
    std::fs::File::create(root.join("padding.bin"))
        .expect("padding")
        .set_len(2 * SNAPSHOT_BYTE_LIMIT)
        .expect("sparse padding");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let prepared = prepare_opaque_shell(
        &serde_json::json!({
            "command": "python3 \"my script.py\"",
            "workspace_files": "\"my script.py\""
        })
        .to_string(),
        fixture,
    )
    .expect("shell admission");
    let projection = PathBuf::from(prepared.plan.authorization_root().display_path());
    assert_eq!(
        std::fs::read(projection.join("my script.py")).expect("quoted script"),
        b"print(1)\n"
    );
}

#[test]
fn oversized_workspace_rejects_directory_listing_without_projected_files() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().to_path_buf();
    std::fs::write(root.join("important.txt"), b"visible").expect("important file");
    std::fs::File::create(root.join("padding.bin"))
        .expect("padding")
        .set_len(2 * SNAPSHOT_BYTE_LIMIT)
        .expect("large workspace");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let error = prepare_opaque_shell(r#"{"command":"ls"}"#, fixture)
        .err()
        .expect("incomplete directory view must be rejected");
    assert!(error
        .to_string()
        .contains("opaque_shell.workspace_projection_requires_files"));
}

#[test]
fn oversized_referenced_file_is_rejected_before_copy() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().to_path_buf();
    std::fs::File::create(root.join("large.bin"))
        .expect("large file")
        .set_len(2 * SNAPSHOT_BYTE_LIMIT)
        .expect("sparse large file");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root.clone();
    let error = prepare_opaque_shell(
        r#"{"command":"cat large.bin","workspace_files":"large.bin"}"#,
        fixture,
    )
    .err()
    .expect("oversized referenced file must fail");
    assert!(error
        .to_string()
        .contains("opaque_shell.workspace_too_large"));
    assert!(!root.join(".zen-agent").exists());
}

fn docker_attestation() -> SandboxAttestation {
    SandboxAttestation::new(
        BackendKind::Docker,
        "docker-28.0.4".to_owned(),
        docker_controls(),
        None,
        BackendGeneration::new(1).expect("generation"),
        Vec::new(),
    )
    .expect("attestation")
}

fn native_attestation() -> SandboxAttestation {
    let backend = zen_agent_adapters::current_host_native_backend();
    SandboxAttestation::new(
        backend,
        "native-local-v1/test".to_owned(),
        zen_agent_adapters::native_local_supported_controls(backend),
        None,
        BackendGeneration::new(1).expect("generation"),
        Vec::new(),
    )
    .expect("attestation")
}

fn native_context(root: &Path, origin: ExecutionOrigin) -> OpaqueShellBuildContext {
    OpaqueShellBuildContext {
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        authorization_root: root.to_path_buf(),
        origin,
        attestation: native_attestation(),
        execpolicy: None,
        ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600).expect("ttl"),
        now: OffsetDateTime::now_utc(),
        path_probe: None,
        team_enforced: false,
    }
}

fn expected_digest_v2(command: &str, normalized_cwd: &str) -> SecurityDigest {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/opaque-shell-action/v2");
    hasher.update([0]);
    for value in [command, normalized_cwd] {
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value.as_bytes());
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).expect("v2 digest")
}

fn expected_digest_v3(
    command: &str,
    normalized_cwd: &str,
    timeout_secs: u64,
) -> SecurityDigest {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/opaque-shell-action/v3");
    hasher.update([0]);
    for value in [command, normalized_cwd] {
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value.as_bytes());
    }
    hasher.update(timeout_secs.to_be_bytes());
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).expect("v3 digest")
}

#[test]
fn timeout_secs_validation_display_and_v1_v2_v3_digest_compat() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(root.join("sub")).expect("sub");

    for invalid in [0_u64, 601] {
        let input = serde_json::json!({ "command": "echo hello", "timeout_secs": invalid })
            .to_string();
        let error = prepare_opaque_shell(
            &input,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        )
        .err()
        .unwrap_or_else(|| panic!("timeout_secs={invalid} must be rejected"));
        assert_eq!(error.to_string(), "opaque_shell.timeout_invalid");
    }
    let wait_error = prepare_opaque_shell(
        r#"{"command":"echo hello","wait_secs":61}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .err()
    .expect("wait_secs=61 must be rejected");
    assert_eq!(wait_error.to_string(), "opaque_shell.wait_secs_invalid");
    prepare_opaque_shell(
        r#"{"command":"echo hello","wait_secs":60}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("wait_secs=60 must be accepted");

    let legacy_v1 = digest_text("zen-agent/opaque-shell-action/v1", "echo hello").expect("digest");
    let default = prepare_opaque_shell(
        r#"{"command":"echo hello"}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("default timeout");
    let dot = prepare_opaque_shell(
        r#"{"command":"echo hello","cwd_relative":"."}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("dot cwd");
    let explicit_120 = prepare_opaque_shell(
        r#"{"command":"echo hello","timeout_secs":120}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("explicit 120");
    assert_eq!(default.plan.normalized_action_digest(), &legacy_v1);
    assert_eq!(dot.plan.normalized_action_digest(), &legacy_v1);
    assert_eq!(explicit_120.plan.normalized_action_digest(), &legacy_v1);

    let expected_v2 = expected_digest_v2("echo hello", "sub");
    for input in [
        r#"{"command":"echo hello","cwd_relative":"sub"}"#,
        r#"{"command":"echo hello","cwd_relative":"sub","timeout_secs":120}"#,
    ] {
        let sub = prepare_opaque_shell(
            input,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        )
        .unwrap_or_else(|error| panic!("{input}: {error}"));
        assert_eq!(sub.plan.normalized_action_digest(), &expected_v2, "{input}");
    }

    let extended = prepare_opaque_shell(
        r#"{"command":"echo hello","timeout_secs":300}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("extended timeout");
    assert_eq!(
        extended.plan.normalized_action_digest(),
        &expected_digest_v3("echo hello", ".", 300)
    );
    assert_ne!(extended.plan.normalized_action_digest(), &legacy_v1);
    assert_eq!(extended.plan.resources().wall_clock_ms(), 300_000);
    let other_timeout = prepare_opaque_shell(
        r#"{"command":"echo hello","timeout_secs":240}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("240 second timeout");
    assert_ne!(
        extended.plan.normalized_action_digest(),
        other_timeout.plan.normalized_action_digest()
    );
    let extended_sub = prepare_opaque_shell(
        r#"{"command":"echo hello","cwd_relative":"sub","timeout_secs":300}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("extended sub cwd timeout");
    assert_eq!(
        extended_sub.plan.normalized_action_digest(),
        &expected_digest_v3("echo hello", "sub", 300)
    );
    assert_ne!(extended_sub.plan.normalized_action_digest(), &expected_v2);
    assert_ne!(
        extended_sub.plan.normalized_action_digest(),
        extended.plan.normalized_action_digest()
    );

    assert_eq!(
        opaque_shell_display_command(r#"{"command":"echo hello"}"#).as_deref(),
        Some("echo hello")
    );
    assert_eq!(
        opaque_shell_display_command(r#"{"command":"echo hello","timeout_secs":120}"#).as_deref(),
        Some("echo hello")
    );
    assert_eq!(
        opaque_shell_display_command(r#"{"command":"echo hello","timeout_secs":300}"#).as_deref(),
        Some("echo hello [timeout_secs: 300]")
    );
    assert_eq!(
        opaque_shell_display_command(
            r#"{"command":"echo hello","cwd_relative":"sub","timeout_secs":300}"#
        )
        .as_deref(),
        Some("echo hello [cwd_relative: sub] [timeout_secs: 300]")
    );
    assert_eq!(
        opaque_shell_display_command(r#"{"command":"echo hello","timeout_secs":0}"#),
        None
    );
    let card = shell_approval_display_command(
        r#"{"command":"echo hello","timeout_secs":300}"#,
        None,
        None,
    )
    .expect("approval card");
    assert!(card.contains("[timeout_secs: 300]"), "{card}");

    let options = shell_async_execution_options(
        r#"{"command":"echo hello","timeout_secs":300,"wait_secs":5}"#,
    )
    .expect("explicit options");
    assert_eq!(options.timeout_secs, 300);
    assert_eq!(options.wait_secs, Some(5));
    let defaults = shell_async_execution_options(r#"{"command":"echo hello"}"#).expect("defaults");
    assert_eq!(defaults.timeout_secs, 120);
    assert_eq!(defaults.wait_secs, None);
}

#[test]
fn shell_readonly_timeout_bounds_and_session_ceiling() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path();

    let extended = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel","timeout_secs":180}"#,
        readonly_native_context(
            root,
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        ),
    )
    .expect("extended timeout falls back to opaque shell");
    assert_eq!(
        extended.plan.process().operation,
        ProcessOperationKind::OpaqueShell
    );
    assert_eq!(extended.plan.approval_mode(), ApprovalMode::ApproveOnce);
    assert_eq!(
        extended.plan.legal_approval_scopes(),
        &BTreeSet::from([ApprovalScope::Once])
    );
    assert!(extended.execpolicy_family.is_none());
    assert!(extended.reusable_candidate.is_none());
    assert!(extended.reusable_coverage.is_none());
    assert_eq!(extended.plan.resources().wall_clock_ms(), 180_000);
    assert!(!command_classifies_read_only_locally(
        r#"{"command":"git rev-parse --show-toplevel","timeout_secs":180}"#,
        &ExecPolicy::builtin(),
        root,
    ));

    let short = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel","timeout_secs":30}"#,
        readonly_native_context(
            root,
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        ),
    )
    .expect("short timeout keeps shell read-only");
    assert_eq!(
        short.plan.process().operation,
        ProcessOperationKind::ShellReadOnly
    );
    assert_eq!(short.plan.resources().wall_clock_ms(), 30_000);
    let candidate = short.reusable_candidate.as_ref().expect("session candidate");
    let persisted: serde_json::Value =
        serde_json::from_str(&candidate.to_persistence_json().expect("persist candidate"))
            .expect("candidate json");
    assert_eq!(
        persisted["grant"]["resource_ceiling"]["wall_clock_ms"],
        serde_json::json!(120_000)
    );
    let coverage = short.reusable_coverage.as_ref().expect("coverage request");
    assert_eq!(coverage.resources.wall_clock_ms(), 30_000);

    let default = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel"}"#,
        readonly_native_context(
            root,
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        ),
    )
    .expect("default timeout keeps shell read-only");
    assert_eq!(
        default.plan.process().operation,
        ProcessOperationKind::ShellReadOnly
    );
    assert_eq!(default.plan.resources().wall_clock_ms(), 120_000);
    assert_eq!(
        default
            .reusable_coverage
            .as_ref()
            .expect("default coverage")
            .resources
            .wall_clock_ms(),
        120_000
    );
}

#[test]
fn docker_and_team_reject_wait_secs_and_extended_timeout_fail_closed() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(&root).expect("root");
    std::fs::write(root.join("marker.txt"), b"visible").expect("marker");

    for input in [
        serde_json::json!({ "command": "pwd", "wait_secs": 5 }),
        serde_json::json!({ "command": "pwd", "wait_secs": 0 }),
        serde_json::json!({ "command": "pwd", "timeout_secs": 180 }),
        serde_json::json!({ "command": "pwd", "timeout_secs": 180, "wait_secs": 5 }),
    ] {
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root.clone();
        let error = prepare_opaque_shell(&input.to_string(), fixture)
            .err()
            .unwrap_or_else(|| panic!("docker must reject {input}"));
        assert_eq!(error.to_string(), "opaque_shell.async_unsupported");
    }
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root.clone();
    let docker_short = prepare_opaque_shell(r#"{"command":"pwd","timeout_secs":30}"#, fixture)
        .expect("docker still allows sync short timeout");
    assert_eq!(
        docker_short.plan.process().operation,
        ProcessOperationKind::OpaqueShell
    );
    assert_eq!(docker_short.plan.resources().wall_clock_ms(), 30_000);

    for input in [
        serde_json::json!({ "command": "echo hello", "wait_secs": 5 }),
        serde_json::json!({ "command": "echo hello", "timeout_secs": 180 }),
    ] {
        let mut fixture = native_context(&root, ExecutionOrigin::LocalInteractive);
        fixture.team_enforced = true;
        let error = prepare_opaque_shell(&input.to_string(), fixture)
            .err()
            .unwrap_or_else(|| panic!("team must reject {input}"));
        assert_eq!(error.to_string(), "opaque_shell.async_unsupported");
    }
    let mut fixture = native_context(&root, ExecutionOrigin::LocalInteractive);
    fixture.team_enforced = true;
    let team_default =
        prepare_opaque_shell(r#"{"command":"echo hello"}"#, fixture).expect("team sync shell");
    assert_eq!(
        team_default.plan.process().operation,
        ProcessOperationKind::OpaqueShell
    );
    assert_eq!(team_default.plan.approval_mode(), ApprovalMode::ApproveOnce);

    let error = prepare_opaque_shell(
        r#"{"command":"echo hello","wait_secs":5}"#,
        native_context(&root, ExecutionOrigin::RemoteHttp),
    )
    .err()
    .expect("non-local origin must reject async shell");
    assert_eq!(error.to_string(), "opaque_shell.async_unsupported");
}

#[test]
fn shell_readonly_team_and_enabled_policy_reject_wait_secs_fail_closed() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path();
    let readonly_input = r#"{"command":"git rev-parse --show-toplevel","wait_secs":5}"#;

    // Personal + enabled execpolicy: the read-only command is admitted as ShellReadOnly.
    let personal = prepare_opaque_shell(
        readonly_input,
        readonly_native_context(
            root,
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        ),
    )
    .expect("personal read-only shell with wait_secs");
    assert_eq!(
        personal.plan.process().operation,
        ProcessOperationKind::ShellReadOnly
    );

    // Team-enforced + enabled execpolicy: wait_secs must fail closed on the
    // ShellReadOnly path instead of bypassing the async-option guard.
    let mut team = readonly_native_context(
        root,
        ExecutionOrigin::LocalInteractive,
        ExecPolicy::builtin(),
    );
    team.team_enforced = true;
    let error = prepare_opaque_shell(readonly_input, team)
        .err()
        .expect("team read-only shell with wait_secs must fail closed");
    assert_eq!(error.to_string(), "opaque_shell.async_unsupported");
    assert!(
        command_classifies_read_only_locally(
            r#"{"command":"git rev-parse --show-toplevel"}"#,
            &ExecPolicy::builtin(),
            root,
        ),
        "the read-only command must still classify locally so rejection is due to team async options"
    );

    // Team + enabled execpolicy without async options still admits a sync read-only plan.
    let mut team_sync = readonly_native_context(
        root,
        ExecutionOrigin::LocalInteractive,
        ExecPolicy::builtin(),
    );
    team_sync.team_enforced = true;
    let sync = prepare_opaque_shell(r#"{"command":"git rev-parse --show-toplevel"}"#, team_sync)
        .expect("team sync read-only shell");
    assert_eq!(
        sync.plan.process().operation,
        ProcessOperationKind::ShellReadOnly
    );

    // Non-local origin with async options is rejected on the read-only path too
    // (read-only prep only runs for LocalInteractive/Acp, and the fallback enforces it).
    let error = prepare_opaque_shell(
        readonly_input,
        readonly_native_context(root, ExecutionOrigin::RemoteHttp, ExecPolicy::builtin()),
    )
    .err()
    .expect("non-local origin read-only shell with wait_secs must fail closed");
    assert_eq!(error.to_string(), "opaque_shell.async_unsupported");
}

#[test]
fn native_shell_binds_validated_subdirectory_as_working_directory() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(root.join("sub dir").join("inner")).expect("subdirs");
    let prepared = prepare_opaque_shell(
        r#"{"command":"pwd","cwd_relative":"sub dir/inner"}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("native shell plan");
    let canonical_root = std::fs::canonicalize(&root).expect("canonical root");
    let expected_cwd =
        workspace_display(&canonical_root.join("sub dir").join("inner")).expect("cwd display");
    assert_eq!(
        prepared.plan.working_directory().display_path(),
        expected_cwd
    );
    assert_eq!(
        prepared.plan.authorization_root().display_path(),
        workspace_display(&canonical_root).expect("root display")
    );
    assert!(prepared
        .plan
        .working_directory()
        .display_path()
        .ends_with("sub dir/inner"));
}

#[test]
fn native_shell_rejects_escaping_cwd_variants() {
    let directory = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let root = directory.path().join("root");
    std::fs::create_dir_all(root.join("sub")).expect("sub");
    std::fs::write(root.join("file.txt"), b"x").expect("file");
    std::fs::create_dir_all(outside.path().join("inner")).expect("outside inner");
    create_directory_link(outside.path(), &root.join("link")).expect("outside link");
    create_directory_link(&root.join("sub"), &root.join("inside-link")).expect("inside link");

    for (cwd, expected) in [
        ("..", "opaque_shell.cwd_invalid"),
        ("/etc", "opaque_shell.cwd_invalid"),
        ("sub/../sub", "opaque_shell.cwd_invalid"),
        ("missing", "opaque_shell.cwd_escape"),
        ("file.txt", "opaque_shell.cwd_escape"),
        ("link", "opaque_shell.cwd_escape"),
        ("link/inner", "opaque_shell.cwd_escape"),
        ("inside-link", "opaque_shell.cwd_escape"),
    ] {
        let input = serde_json::json!({
            "command": "pwd",
            "cwd_relative": cwd
        })
        .to_string();
        let error = match prepare_opaque_shell(
            &input,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        ) {
            Ok(_) => panic!("cwd {cwd} must be rejected"),
            Err(error) => error,
        };
        assert_eq!(error.to_string(), expected, "cwd {cwd}");
    }
}

#[test]
fn native_shell_default_cwd_keeps_legacy_action_digest() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(root.join("sub")).expect("sub");
    let legacy = digest_text("zen-agent/opaque-shell-action/v1", "echo hello").expect("digest");
    let default = prepare_opaque_shell(
        r#"{"command":"echo hello"}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("default cwd");
    let dot = prepare_opaque_shell(
        r#"{"command":"echo hello","cwd_relative":"."}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("dot cwd");
    assert_eq!(default.plan.normalized_action_digest(), &legacy);
    assert_eq!(dot.plan.normalized_action_digest(), &legacy);
    assert_eq!(default.plan.policy_revision(), POLICY_REVISION);
    assert_eq!(dot.plan.policy_revision(), POLICY_REVISION);
    assert_eq!(
        default.plan.working_directory(),
        default.plan.authorization_root()
    );
    assert_eq!(dot.plan.working_directory(), dot.plan.authorization_root());
    let sub = prepare_opaque_shell(
        r#"{"command":"echo hello","cwd_relative":"sub"}"#,
        native_context(&root, ExecutionOrigin::LocalInteractive),
    )
    .expect("sub cwd");
    assert_ne!(sub.plan.normalized_action_digest(), &legacy);
    assert_ne!(
        sub.plan.normalized_action_digest(),
        dot.plan.normalized_action_digest()
    );
}

#[cfg(unix)]
fn create_directory_link(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

#[test]
fn docker_shell_working_directory_is_workspace_subdir_inside_staging() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(root.join("pkg").join("sub")).expect("pkg/sub");
    std::fs::write(root.join("pkg").join("sub").join("a.txt"), b"a").expect("file");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let prepared = prepare_opaque_shell(
        r#"{"command":"pwd","workspace_files":"pkg/sub/a.txt","cwd_relative":"pkg/sub"}"#,
        fixture,
    )
    .expect("docker shell with cwd");
    let root_display = prepared.plan.authorization_root().display_path();
    let working = prepared.plan.working_directory().display_path();
    assert!(working.ends_with("/pkg/sub"), "working: {working}");
    assert!(
        working.starts_with(root_display),
        "working: {working} root: {root_display}"
    );
    assert_eq!(prepared.plan.mounts().len(), 1);
    let mount = &prepared.plan.mounts()[0];
    assert_eq!(mount.target(), "/workspace");
    assert_eq!(mount.access(), MountAccess::ReadOnly);
    assert_eq!(mount.source().display_path(), root_display);
}

#[test]
fn docker_shell_default_cwd_keeps_legacy_plan_shape() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(&root).expect("root");
    std::fs::write(root.join("marker.txt"), b"visible").expect("marker");
    let legacy = digest_text("zen-agent/opaque-shell-action/v1", "pwd").expect("digest");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let prepared =
        prepare_opaque_shell(r#"{"command":"pwd"}"#, fixture).expect("docker default cwd");
    assert_eq!(prepared.plan.normalized_action_digest(), &legacy);
    assert_eq!(prepared.plan.policy_revision(), POLICY_REVISION);
    assert_eq!(
        prepared.plan.working_directory(),
        prepared.plan.authorization_root()
    );
}

#[test]
fn approval_display_includes_cwd_relative_only_when_not_dot() {
    use zen_agent_domain::ApprovalRequiredPayload;
    let event = || ApprovalRequiredPayload {
        approval_request_id: "request-1".to_owned(),
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "call-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        expires_at: None,
        requested_action: "native.shell.run".to_owned(),
        reason: "sandbox.opaque_shell".to_owned(),
        command: None,
        path: None,
        workspace_root: None,
        sandbox_profile_name: "docker".to_owned(),
        estimated_tool_units: 0,
        risk_reason: "sandbox.opaque_shell".to_owned(),
        pattern_key: String::new(),
        operator_explanation: "native.shell.run".to_owned(),
        cwd_relative: None,
        timeout_secs: None,
        classification: None,
        execpolicy_family: None,
        execpolicy_digest: None,
    };
    let display = |input: &str| {
        crate::app::scoped_approval_handoff::with_operator_shell_command(
            event(),
            opaque_shell_display_command(input),
        )
        .command
    };
    assert_eq!(
        display(r#"{"command":"pwd","cwd_relative":"pkg/sub"}"#).as_deref(),
        Some("pwd [cwd_relative: pkg/sub]")
    );
    assert_eq!(
        display(r#"{"command":"pwd","cwd_relative":"./pkg//sub/"}"#).as_deref(),
        Some("pwd [cwd_relative: pkg/sub]")
    );
    assert_eq!(
        display(r#"{"command":"pwd","cwd_relative":"."}"#).as_deref(),
        Some("pwd")
    );
    assert_eq!(display(r#"{"command":"pwd"}"#).as_deref(), Some("pwd"));
}

#[test]
fn docker_shell_rejects_cwd_outside_staged_snapshot() {
    let directory = tempfile::tempdir().expect("workspace");
    let root = directory.path().join("root");
    std::fs::create_dir_all(root.join("pkg").join("sub")).expect("pkg/sub");
    std::fs::write(root.join("pkg").join("sub").join("a.txt"), b"a").expect("file");
    std::fs::create_dir_all(root.join("other")).expect("other");
    std::fs::write(root.join("other").join("b.txt"), b"b").expect("other file");
    std::fs::File::create(root.join("padding.bin"))
        .expect("padding")
        .set_len(2 * SNAPSHOT_BYTE_LIMIT)
        .expect("sparse padding");
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.authorization_root = root;
    let error = prepare_opaque_shell(
        r#"{"command":"pwd","workspace_files":"pkg/sub/a.txt","cwd_relative":"other"}"#,
        fixture,
    )
    .err()
    .expect("unlisted snapshot directory must be rejected");
    assert_eq!(error.to_string(), "opaque_shell.cwd_escape");
}

#[cfg(windows)]
fn create_directory_link(target: &Path, link: &Path) -> Result<()> {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()?;
    ensure!(output.status.success(), "failed to create test junction");
    Ok(())
}

struct StaticPathProbe(Option<&'static str>);

impl PathProbe for StaticPathProbe {
    fn path_var(&self) -> Option<String> {
        self.0.map(str::to_owned)
    }
}

fn readonly_native_context(
    root: &Path,
    origin: ExecutionOrigin,
    policy: ExecPolicy,
) -> OpaqueShellBuildContext {
    let mut context = native_context(root, origin);
    context.execpolicy = Some(Arc::new(policy));
    context.path_probe = Some(Arc::new(StaticPathProbe(Some("/usr/bin:/bin"))));
    context
}

#[test]
fn native_read_only_command_prepares_shell_read_only_plan() {
    let directory = tempfile::tempdir().expect("workspace");
    let prepared = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel"}"#,
        readonly_native_context(
            directory.path(),
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        ),
    )
    .expect("shell read-only plan");
    let plan = prepared.plan.as_ref();
    assert_eq!(
        plan.process().operation,
        ProcessOperationKind::ShellReadOnly
    );
    assert_eq!(plan.tool_name(), "native.shell.run:git_read:read");
    assert_eq!(
        plan.risk().classes(),
        &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute])
    );
    assert_eq!(
        plan.legal_approval_scopes(),
        &BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
    );
    assert_eq!(plan.approval_mode(), ApprovalMode::Approve);
    assert_eq!(plan.process().allow_children, false);
    assert_eq!(plan.policy_revision(), SHELL_READ_ONLY_POLICY_REVISION);
    assert_eq!(plan.mounts().len(), 1);
    assert_eq!(plan.mounts()[0].access(), MountAccess::ReadWrite);
    assert_eq!(prepared.execpolicy_family.as_deref(), Some("git_read"));
    assert!(prepared.reusable_candidate.is_some());
    assert!(prepared.reusable_coverage.is_some());
}

#[test]
fn write_or_unmatched_commands_keep_opaque_once_only() {
    let directory = tempfile::tempdir().expect("workspace");
    for (command, input) in [
        ("git commit -m x", r#"{"command":"git commit -m x"}"#),
        ("cargo build", r#"{"command":"cargo build"}"#),
        ("git status; ls", r#"{"command":"git status; ls"}"#),
        ("rm -rf x", r#"{"command":"rm -rf x"}"#),
    ] {
        let prepared = prepare_opaque_shell(
            input,
            readonly_native_context(
                directory.path(),
                ExecutionOrigin::LocalInteractive,
                ExecPolicy::builtin(),
            ),
        )
        .unwrap_or_else(|error| panic!("{command}: {error}"));
        let plan = prepared.plan.as_ref();
        assert_eq!(
            plan.process().operation,
            ProcessOperationKind::OpaqueShell,
            "{command}"
        );
        assert_eq!(
            plan.legal_approval_scopes(),
            &BTreeSet::from([ApprovalScope::Once]),
            "{command}"
        );
        assert_eq!(plan.approval_mode(), ApprovalMode::ApproveOnce, "{command}");
        assert!(plan.risk().classes().contains(&RiskClass::WorkspaceWrite));
        assert!(prepared.execpolicy_family.is_none());
        assert!(prepared.reusable_candidate.is_none());
        assert!(prepared.reusable_coverage.is_none());
    }
}

#[test]
fn docker_backend_never_prepares_shell_read_only() {
    let mut fixture = context(ExecutionOrigin::LocalInteractive);
    fixture.execpolicy = Some(Arc::new(ExecPolicy::builtin()));
    let prepared = prepare_opaque_shell(r#"{"command":"git rev-parse --show-toplevel"}"#, fixture)
        .expect("docker opaque plan");
    let plan = prepared.plan.as_ref();
    assert_eq!(plan.process().operation, ProcessOperationKind::OpaqueShell);
    assert_eq!(plan.approval_mode(), ApprovalMode::ApproveOnce);
    assert_eq!(plan.policy_revision(), POLICY_REVISION);
    assert!(prepared.execpolicy_family.is_none());
}

#[test]
fn team_or_non_local_origin_never_prepares_shell_read_only() {
    let directory = tempfile::tempdir().expect("workspace");
    // Team editions inject ExecPolicy::disabled(), so the command stays opaque.
    let prepared = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel"}"#,
        readonly_native_context(
            directory.path(),
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::disabled(),
        ),
    )
    .expect("disabled policy opaque plan");
    assert_eq!(
        prepared.plan.process().operation,
        ProcessOperationKind::OpaqueShell
    );
    assert!(prepared.execpolicy_family.is_none());

    // Non-local origins fall back to the existing native admission error.
    let Err(error) = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel"}"#,
        readonly_native_context(
            directory.path(),
            ExecutionOrigin::RemoteHttp,
            ExecPolicy::builtin(),
        ),
    ) else {
        panic!("remote origin must not get a native shell plan");
    };
    assert!(
        error.to_string().contains("opaque_shell.docker_required"),
        "{error}"
    );

    // ACP may prepare ShellReadOnly but never offers a Session grant.
    let acp = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel"}"#,
        readonly_native_context(
            directory.path(),
            ExecutionOrigin::Acp,
            ExecPolicy::builtin(),
        ),
    )
    .expect("acp shell read-only plan");
    assert_eq!(
        acp.plan.process().operation,
        ProcessOperationKind::ShellReadOnly
    );
    assert_eq!(
        acp.plan.legal_approval_scopes(),
        &BTreeSet::from([ApprovalScope::Once])
    );
    assert_eq!(acp.plan.approval_mode(), ApprovalMode::ApproveOnce);
    assert!(acp.reusable_candidate.is_none());
}

#[test]
fn posix_path_with_empty_or_relative_entry_falls_back_to_opaque() {
    assert!(posix_path_is_safe("/usr/bin:/bin"));
    assert!(!posix_path_is_safe("/usr/bin::/bin"));
    assert!(!posix_path_is_safe("/usr/bin:bin"));
    assert!(!posix_path_is_safe(".:/usr/bin"));
    assert!(!posix_path_is_safe(""));

    #[cfg(unix)]
    {
        let directory = tempfile::tempdir().expect("workspace");
        let mut context = readonly_native_context(
            directory.path(),
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        );
        context.path_probe = Some(Arc::new(StaticPathProbe(Some("/usr/bin:bin"))));
        let prepared =
            prepare_opaque_shell(r#"{"command":"git rev-parse --show-toplevel"}"#, context)
                .expect("opaque fallback plan");
        assert_eq!(
            prepared.plan.process().operation,
            ProcessOperationKind::OpaqueShell
        );
        assert!(prepared.execpolicy_family.is_none());
    }
}

#[test]
fn windows_cwd_shadow_executable_falls_back_to_opaque() {
    for name in ["git.exe", "GIT.BAT", "git.cmd", "git.com"] {
        let directory = tempfile::tempdir().expect("workspace");
        std::fs::write(directory.path().join(name), b"shadow").expect("shadow file");
        assert!(
            cwd_shadows_executable(directory.path(), "git"),
            "{name} must shadow git"
        );
        assert!(!cwd_shadows_executable(directory.path(), "cargo"));
    }
    let missing = std::env::temp_dir().join(format!(
        "zen-missing-cwd-{}-does-not-exist",
        std::process::id()
    ));
    assert!(
        cwd_shadows_executable(&missing, "git"),
        "unreadable cwd must fail closed"
    );
    #[cfg(windows)]
    {
        let directory = tempfile::tempdir().expect("workspace");
        std::fs::write(directory.path().join("git.bat"), b"@echo shadow").expect("shadow");
        assert!(!command_classifies_read_only_locally(
            r#"{"command":"git rev-parse --show-toplevel"}"#,
            &ExecPolicy::builtin(),
            directory.path(),
        ));
        let prepared = prepare_opaque_shell(
            r#"{"command":"git rev-parse --show-toplevel"}"#,
            readonly_native_context(
                directory.path(),
                ExecutionOrigin::LocalInteractive,
                ExecPolicy::builtin(),
            ),
        )
        .expect("opaque fallback plan");
        assert_eq!(
            prepared.plan.process().operation,
            ProcessOperationKind::OpaqueShell
        );
        assert!(prepared.execpolicy_family.is_none());
    }
}

#[test]
fn sensitive_cwd_falls_back_to_opaque() {
    let directory = tempfile::tempdir().expect("workspace");
    std::fs::create_dir_all(directory.path().join(".ssh")).expect(".ssh");
    let prepared = prepare_opaque_shell(
        r#"{"command":"git rev-parse --show-toplevel","cwd_relative":".ssh"}"#,
        readonly_native_context(
            directory.path(),
            ExecutionOrigin::LocalInteractive,
            ExecPolicy::builtin(),
        ),
    )
    .expect("opaque fallback plan");
    assert_eq!(
        prepared.plan.process().operation,
        ProcessOperationKind::OpaqueShell
    );
    assert!(prepared.execpolicy_family.is_none());
    assert!(prepared
        .plan
        .working_directory()
        .display_path()
        .ends_with("/.ssh"));
}

fn docker_controls() -> CapabilitySet {
    CapabilitySet::new([
        SandboxControl::ReadOnlyRoot,
        SandboxControl::FilesystemPolicy,
        SandboxControl::NetworkIsolation,
        SandboxControl::EnvironmentAllowlist,
        SandboxControl::SuspendedStart,
        SandboxControl::ProcessTreeContainment,
        SandboxControl::CpuLimit,
        SandboxControl::MemoryLimit,
        SandboxControl::PidsLimit,
        SandboxControl::DiskLimit,
        SandboxControl::WritableLayerLimit,
        SandboxControl::ScratchLimit,
        SandboxControl::WallClockLimit,
        SandboxControl::InputLimit,
        SandboxControl::OutputLimit,
        SandboxControl::ResourceIdentity,
        SandboxControl::NoNewPrivileges,
        SandboxControl::RunAsNonRoot,
    ])
}
