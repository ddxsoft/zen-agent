use std::io::{Read, Write};

use sha2::{Digest, Sha256};
#[cfg(target_os = "linux")]
use zen_agent_sandbox_init::run_bridge;
use zen_agent_sandbox_init::{run_bridge_for_host_test, InitError, WorkloadBundleManifest};
use zen_agent_sandbox_protocol::{read_frame, write_frame, ActivationMode, Frame, ProtocolLimits};

fn sha(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn minimal_static_elf(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0_u8; 120];
    let file_size = bytes.len() as u64;
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[72..80].copy_from_slice(&0_u64.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&file_size.to_le_bytes());
    bytes[104..112].copy_from_slice(&file_size.to_le_bytes());
    bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes
}

fn minimal_dynamic_elf(machine: u16, interpreter: &str) -> Vec<u8> {
    let interpreter_offset = 176_usize;
    let mut bytes = vec![0_u8; interpreter_offset + interpreter.len() + 1];
    let file_size = bytes.len() as u64;
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&3_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&2_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&file_size.to_le_bytes());
    bytes[104..112].copy_from_slice(&file_size.to_le_bytes());
    bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes[120..124].copy_from_slice(&3_u32.to_le_bytes());
    bytes[128..136].copy_from_slice(&(interpreter_offset as u64).to_le_bytes());
    bytes[152..160].copy_from_slice(&((interpreter.len() + 1) as u64).to_le_bytes());
    bytes[160..168].copy_from_slice(&((interpreter.len() + 1) as u64).to_le_bytes());
    bytes[168..176].copy_from_slice(&1_u64.to_le_bytes());
    bytes[interpreter_offset..interpreter_offset + interpreter.len()]
        .copy_from_slice(interpreter.as_bytes());
    bytes
}

fn minimal_needed_elf_without_interp(machine: u16) -> Vec<u8> {
    let dynamic_offset = 176_usize;
    let mut bytes = vec![0_u8; dynamic_offset + 32];
    let file_size = bytes.len() as u64;
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&3_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&2_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&file_size.to_le_bytes());
    bytes[104..112].copy_from_slice(&file_size.to_le_bytes());
    bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes[120..124].copy_from_slice(&2_u32.to_le_bytes());
    bytes[124..128].copy_from_slice(&4_u32.to_le_bytes());
    bytes[128..136].copy_from_slice(&(dynamic_offset as u64).to_le_bytes());
    bytes[144..152].copy_from_slice(&0x40_1000_u64.to_le_bytes());
    bytes[152..160].copy_from_slice(&32_u64.to_le_bytes());
    bytes[160..168].copy_from_slice(&32_u64.to_le_bytes());
    bytes[168..176].copy_from_slice(&8_u64.to_le_bytes());
    bytes[dynamic_offset..dynamic_offset + 8].copy_from_slice(&1_i64.to_le_bytes());
    bytes[dynamic_offset + 8..dynamic_offset + 16].copy_from_slice(&1_u64.to_le_bytes());
    bytes
}

#[test]
fn linux_abi_verifier_binds_elf_architecture_to_authenticated_image_platform() {
    let root = tempfile::tempdir().unwrap();
    let write_bundle = |entry: &[u8]| {
        std::fs::write(root.path().join("tool"), entry).unwrap();
        std::fs::write(
            root.path().join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "schema_revision":"v0.20.0-workload-bundle-v1",
                "platform":"linux",
                "entry":"tool",
                "entry_sha256":sha(entry),
                "interpreter":null,
                "dependencies":[]
            }))
            .unwrap(),
        )
        .unwrap();
    };

    write_bundle(&minimal_static_elf(62));
    WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/amd64").unwrap();
    assert!(WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/arm64").is_err());
    assert!(
        WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/riscv64").is_err()
    );

    write_bundle(b"MZ\x90\0windows-pe");
    assert!(WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/amd64").is_err());
}

#[test]
fn linux_abi_verifier_rejects_elf_without_a_loadable_segment() {
    let root = tempfile::tempdir().unwrap();
    let mut entry = minimal_static_elf(62);
    entry[64..68].copy_from_slice(&0_u32.to_le_bytes());
    std::fs::write(root.path().join("tool"), &entry).unwrap();
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":"tool",
            "entry_sha256":sha(&entry),
            "interpreter":null,
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();

    assert!(WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/amd64").is_err());
}

#[test]
fn linux_abi_verifier_rejects_uncontrolled_dynamic_elf_loading() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("bin")).unwrap();
    let interpreter_path = "bin/ld-linux.so";
    let logical_interpreter = format!("/.zen-bundle/{interpreter_path}");
    let entry = minimal_dynamic_elf(62, &logical_interpreter);
    let interpreter = minimal_static_elf(62);
    std::fs::write(root.path().join("tool"), &entry).unwrap();
    std::fs::write(root.path().join(interpreter_path), &interpreter).unwrap();
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":"tool",
            "entry_sha256":sha(&entry),
            "interpreter":{"path":interpreter_path,"sha256":sha(&interpreter)},
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();

    assert!(WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/amd64").is_err());
}

#[test]
fn linux_abi_verifier_rejects_needed_library_without_pt_interp() {
    let root = tempfile::tempdir().unwrap();
    let entry = minimal_needed_elf_without_interp(62);
    std::fs::write(root.path().join("tool"), &entry).unwrap();
    std::fs::write(
        root.path().join("manifest.json"),
        format!(
            "{{\"schema_revision\":\"v0.20.0-workload-bundle-v1\",\"platform\":\"linux\",\"entry\":\"tool\",\"entry_sha256\":\"{}\",\"interpreter\":null,\"dependencies\":[]}}",
            sha(&entry)
        ),
    )
    .unwrap();

    assert!(WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/amd64").is_err());
}

#[test]
fn linux_abi_verifier_rejects_declared_but_uncontrolled_dependencies() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("lib")).unwrap();
    let entry = minimal_static_elf(62);
    let dependency = minimal_static_elf(62);
    std::fs::write(root.path().join("tool"), &entry).unwrap();
    std::fs::write(root.path().join("lib/runtime.so"), &dependency).unwrap();
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":"tool",
            "entry_sha256":sha(&entry),
            "interpreter":null,
            "dependencies":[{"path":"lib/runtime.so","sha256":sha(&dependency)}]
        }))
        .unwrap(),
    )
    .unwrap();

    assert!(WorkloadBundleManifest::load_and_verify_linux_abi(root.path(), "linux/amd64").is_err());
}

#[test]
fn bundle_manifest_binds_entry_interpreter_and_dependencies() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("bin")).unwrap();
    std::fs::create_dir_all(root.path().join("lib")).unwrap();
    std::fs::write(root.path().join("bin/tool"), b"entry").unwrap();
    std::fs::write(root.path().join("bin/interpreter"), b"interpreter").unwrap();
    std::fs::write(root.path().join("lib/runtime.so"), b"dependency").unwrap();
    let manifest = serde_json::json!({
        "schema_revision":"v0.20.0-workload-bundle-v1",
        "platform":"linux",
        "entry":"bin/tool",
        "entry_sha256":sha(b"entry"),
        "interpreter":{"path":"bin/interpreter","sha256":sha(b"interpreter")},
        "dependencies":[{"path":"lib/runtime.so","sha256":sha(b"dependency")}]
    });
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    WorkloadBundleManifest::load_and_verify(root.path()).unwrap();

    std::fs::write(root.path().join("lib/runtime.so"), b"changed").unwrap();
    assert!(WorkloadBundleManifest::load_and_verify(root.path()).is_err());
}

#[test]
fn bundle_manifest_rejects_escape_absolute_windows_and_unknown_fields() {
    let root = tempfile::tempdir().unwrap();
    for entry in ["../escape", "/host/tool", "C:/Windows/tool.exe"] {
        let manifest = serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":entry,
            "entry_sha256":sha(b"entry"),
            "interpreter":null,
            "dependencies":[]
        });
        std::fs::write(
            root.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(WorkloadBundleManifest::load_and_verify(root.path()).is_err());
    }

    let manifest = serde_json::json!({
        "schema_revision":"v0.20.0-workload-bundle-v1",
        "platform":"windows",
        "entry":"bin/tool.exe",
        "entry_sha256":sha(b"entry"),
        "interpreter":null,
        "dependencies":[],
        "unknown":true
    });
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert!(WorkloadBundleManifest::load_and_verify(root.path()).is_err());
}

#[test]
fn init_binary_accepts_only_protocol_v1() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_zen-agent-sandbox-init"))
        .arg("--protocol")
        .arg("v2")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
}

#[test]
fn init_source_contains_no_docker_or_shell_spawn() {
    let source = include_str!("../../../crates/zen-agent-sandbox-protocol/src/init_runtime.rs");
    assert!(!source.contains("docker"));
    assert!(!source.contains("sh -c"));
    assert!(!source.contains("cmd /c"));
}

#[test]
fn one_shot_quiesces_descendants_before_exit_and_keeps_export_barrier_afterward() {
    let source = include_str!("../../../crates/zen-agent-sandbox-protocol/src/init_runtime.rs");
    let one_shot = source
        .split_once("ActivationMode::OneShot => {")
        .expect("one-shot branch")
        .1
        .split_once("ActivationMode::ProcessSession => {")
        .expect("process-session branch")
        .0;
    let quiesce = one_shot
        .find("quiesce_workload_tree(")
        .expect("one-shot must quiesce the workload tree");
    let exit = one_shot
        .find("&Frame::Exit {")
        .expect("one-shot Exit frame");
    let export_barrier = one_shot
        .find("OUTPUT_EXPORT_BARRIER_TIMEOUT")
        .expect("output export barrier");
    assert!(quiesce < exit, "Exit cannot precede descendant quiescence");
    assert!(exit < export_barrier, "output export remains after Exit");
}

#[test]
fn controlled_stdio_child_for_bridge_regression() {
    if std::env::var_os("ZEN_AGENT_INIT_STDIO_FIXTURE").is_none() {
        return;
    }
    let output = vec![b'o'; 256 * 1024];
    std::io::stdout().write_all(&output).unwrap();
    std::io::stdout().flush().unwrap();
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    assert_eq!(input.len(), 256 * 1024);
    if let Some(marker) = std::env::var_os("ZEN_AGENT_INIT_COMPLETION_MARKER") {
        std::fs::write(marker, b"completed").unwrap();
    }
    std::io::stderr().write_all(b"stderr-marker").unwrap();
}

#[tokio::test]
async fn one_shot_output_limit_terminates_before_child_can_complete() {
    let bundle = tempfile::tempdir().unwrap();
    let entry_name = if cfg!(windows) {
        "fixture.exe"
    } else {
        "fixture"
    };
    let entry = bundle.path().join(entry_name);
    std::fs::copy(std::env::current_exe().unwrap(), &entry).unwrap();
    let entry_bytes = std::fs::read(&entry).unwrap();
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":entry_name,
            "entry_sha256":sha(&entry_bytes),
            "interpreter":null,
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();
    let marker = bundle.path().join("completed.marker");
    let limits = ProtocolLimits::new(4096, 16 * 1024, 512 * 1024, 512 * 1024).unwrap();
    let (mut host_input, bridge_input) = tokio::io::duplex(1024 * 1024);
    let (bridge_output, mut host_output) = tokio::io::duplex(1024 * 1024);
    let bundle_root = bundle.path().to_path_buf();
    let bridge = tokio::spawn(async move {
        run_bridge_for_host_test(bridge_input, bridge_output, &bundle_root, limits).await
    });
    write_frame(
        &mut host_input,
        &Frame::Activate {
            request_digest: format!("sha256:{}", "1".repeat(64)),
            mode: ActivationMode::OneShot,
            argv: vec![
                format!("/.zen-bundle/{entry_name}"),
                "--exact".to_owned(),
                "controlled_stdio_child_for_bridge_regression".to_owned(),
                "--nocapture".to_owned(),
                "--test-threads=1".to_owned(),
            ],
            working_directory: "/".to_owned(),
            environment: [
                ("ZEN_AGENT_INIT_STDIO_FIXTURE".to_owned(), "1".to_owned()),
                (
                    "ZEN_AGENT_INIT_COMPLETION_MARKER".to_owned(),
                    marker.to_string_lossy().into_owned(),
                ),
            ]
            .into_iter()
            .collect(),
            max_output_bytes: 32 * 1024,
            ttl_ms: None,
            stdin: vec![b'i'; 256 * 1024],
        },
        limits,
    )
    .await
    .unwrap();
    assert!(matches!(
        read_frame(&mut host_output, limits).await.unwrap(),
        Frame::Ready { .. }
    ));
    let bridge_result = tokio::time::timeout(std::time::Duration::from_secs(5), bridge)
        .await
        .expect("output limit did not terminate the bridge")
        .unwrap();
    assert!(matches!(bridge_result, Err(InitError::OutputLimit)));
    assert!(!marker.exists());
}

#[tokio::test]
async fn one_shot_streams_stdin_and_output_concurrently_in_bounded_frames() {
    let bundle = tempfile::tempdir().unwrap();
    let entry_name = if cfg!(windows) {
        "fixture.exe"
    } else {
        "fixture"
    };
    let entry = bundle.path().join(entry_name);
    std::fs::copy(std::env::current_exe().unwrap(), &entry).unwrap();
    let entry_bytes = std::fs::read(&entry).unwrap();
    let manifest = serde_json::json!({
        "schema_revision":"v0.20.0-workload-bundle-v1",
        "platform":"linux",
        "entry":entry_name,
        "entry_sha256":sha(&entry_bytes),
        "interpreter":null,
        "dependencies":[]
    });
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let limits = ProtocolLimits::new(4096, 16 * 1024, 512 * 1024, 512 * 1024).unwrap();
    let (mut host_input, bridge_input) = tokio::io::duplex(1024 * 1024);
    let (bridge_output, mut host_output) = tokio::io::duplex(1024 * 1024);
    let bundle_root = bundle.path().to_path_buf();
    let bridge = tokio::spawn(async move {
        run_bridge_for_host_test(bridge_input, bridge_output, &bundle_root, limits).await
    });
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::OneShot,
        argv: vec![
            format!("/.zen-bundle/{entry_name}"),
            "--exact".to_owned(),
            "controlled_stdio_child_for_bridge_regression".to_owned(),
            "--nocapture".to_owned(),
            "--test-threads=1".to_owned(),
        ],
        working_directory: "/".to_owned(),
        environment: [("ZEN_AGENT_INIT_STDIO_FIXTURE".to_owned(), "1".to_owned())]
            .into_iter()
            .collect(),
        max_output_bytes: 512 * 1024,
        ttl_ms: None,
        stdin: vec![b'i'; 256 * 1024],
    };
    write_frame(&mut host_input, &activation, limits)
        .await
        .unwrap();
    drop(host_input);

    let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut stdout_bytes = 0usize;
        let mut stderr_bytes = 0usize;
        let mut stderr_capture = Vec::new();
        let mut stdout_frames = 0usize;
        loop {
            let frame = match read_frame(&mut host_output, limits).await {
                Ok(frame) => frame,
                Err(error) => {
                    let bridge_result = bridge.await.unwrap();
                    panic!("bridge closed before terminal frame: {error:?}; {bridge_result:?}");
                }
            };
            match frame {
                Frame::Ready { .. } => {}
                Frame::Stdout { payload, .. } => {
                    assert!(payload.len() <= 16 * 1024);
                    stdout_bytes += payload.len();
                    stdout_frames += 1;
                }
                Frame::Stderr { payload, .. } => {
                    stderr_bytes += payload.len();
                    stderr_capture.extend_from_slice(&payload);
                }
                Frame::Exit { code } => {
                    assert_eq!(
                        code,
                        0,
                        "child stderr: {}",
                        String::from_utf8_lossy(&stderr_capture)
                    );
                    break;
                }
                other => panic!("unexpected frame: {other:?}"),
            }
        }
        bridge.await.unwrap().unwrap();
        (stdout_bytes, stderr_bytes, stdout_frames)
    })
    .await
    .expect("bridge deadlocked on bidirectional pipe backpressure");
    assert!(result.0 >= 256 * 1024);
    assert!(result.1 >= b"stderr-marker".len());
    assert!(result.2 > 1);
}

#[tokio::test]
async fn one_shot_holds_the_terminal_barrier_until_the_host_releases_it() {
    let bundle = tempfile::tempdir().unwrap();
    let entry_name = if cfg!(windows) {
        "fixture.exe"
    } else {
        "fixture"
    };
    let entry = bundle.path().join(entry_name);
    std::fs::copy(std::env::current_exe().unwrap(), &entry).unwrap();
    let entry_bytes = std::fs::read(&entry).unwrap();
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":entry_name,
            "entry_sha256":sha(&entry_bytes),
            "interpreter":null,
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();

    let limits = ProtocolLimits::new(4096, 64 * 1024, 512 * 1024, 512 * 1024).unwrap();
    let (mut host_input, bridge_input) = tokio::io::duplex(1024 * 1024);
    let (bridge_output, mut host_output) = tokio::io::duplex(1024 * 1024);
    let bundle_root = bundle.path().to_path_buf();
    let mut bridge = tokio::spawn(async move {
        run_bridge_for_host_test(bridge_input, bridge_output, &bundle_root, limits).await
    });
    write_frame(
        &mut host_input,
        &Frame::Activate {
            request_digest: format!("sha256:{}", "1".repeat(64)),
            mode: ActivationMode::OneShot,
            argv: vec![
                format!("/.zen-bundle/{entry_name}"),
                "--exact".to_owned(),
                "controlled_stdio_child_for_bridge_regression".to_owned(),
                "--nocapture".to_owned(),
                "--test-threads=1".to_owned(),
            ],
            working_directory: "/".to_owned(),
            environment: [("ZEN_AGENT_INIT_STDIO_FIXTURE".to_owned(), "1".to_owned())]
                .into_iter()
                .collect(),
            max_output_bytes: 512 * 1024,
            ttl_ms: None,
            stdin: vec![b'i'; 256 * 1024],
        },
        limits,
    )
    .await
    .unwrap();
    loop {
        if matches!(
            read_frame(&mut host_output, limits).await.unwrap(),
            Frame::Exit { code: 0 }
        ) {
            break;
        }
    }

    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), &mut bridge)
            .await
            .is_err(),
        "bridge exited before the host could export tmpfs output"
    );
    write_frame(&mut host_input, &Frame::Terminate, limits)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), bridge)
        .await
        .expect("bridge ignored terminal barrier release")
        .unwrap()
        .unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn production_run_bridge_rejects_dynamic_elf_on_linux() {
    let bundle = tempfile::tempdir().unwrap();
    let entry_bytes = minimal_dynamic_elf(62, "/lib64/ld-linux-x86-64.so.2");
    std::fs::write(bundle.path().join("dynamic-tool"), &entry_bytes).unwrap();
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":"dynamic-tool",
            "entry_sha256":sha(&entry_bytes),
            "interpreter":null,
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();
    let limits = ProtocolLimits::new(4096, 64 * 1024, 64 * 1024, 64 * 1024).unwrap();
    let (mut host_input, bridge_input) = tokio::io::duplex(64 * 1024);
    let (bridge_output, _host_output) = tokio::io::duplex(64 * 1024);
    write_frame(
        &mut host_input,
        &Frame::Activate {
            request_digest: format!("sha256:{}", "1".repeat(64)),
            mode: ActivationMode::OneShot,
            argv: vec!["/.zen-bundle/dynamic-tool".to_owned()],
            working_directory: "/".to_owned(),
            environment: std::collections::BTreeMap::new(),
            max_output_bytes: 64 * 1024,
            ttl_ms: None,
            stdin: Vec::new(),
        },
        limits,
    )
    .await
    .unwrap();
    let result = run_bridge(bridge_input, bridge_output, bundle.path(), limits).await;
    assert!(matches!(result, Err(InitError::Bundle)));
}

#[cfg(windows)]
#[tokio::test]
async fn process_session_bounds_delivery_to_a_child_that_does_not_read_stdin() {
    let bundle = tempfile::tempdir().unwrap();
    let entry_name = "fixture.exe";
    let command_interpreter = std::env::var_os("COMSPEC").expect("COMSPEC is required on Windows");
    let entry = bundle.path().join(entry_name);
    std::fs::copy(command_interpreter, &entry).unwrap();
    let entry_bytes = std::fs::read(&entry).unwrap();
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":entry_name,
            "entry_sha256":sha(&entry_bytes),
            "interpreter":null,
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();

    let limits = ProtocolLimits::new(4096, 1024 * 1024, 1024 * 1024, 1024 * 1024).unwrap();
    let (mut host_input, bridge_input) = tokio::io::duplex(2 * 1024 * 1024);
    let (bridge_output, mut host_output) = tokio::io::duplex(64 * 1024);
    let bundle_root = bundle.path().to_path_buf();
    let bridge = tokio::spawn(async move {
        run_bridge_for_host_test(bridge_input, bridge_output, &bundle_root, limits).await
    });
    let mut environment = std::collections::BTreeMap::new();
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        environment.insert(
            "SystemRoot".to_owned(),
            system_root.to_string_lossy().into_owned(),
        );
    }
    write_frame(
        &mut host_input,
        &Frame::Activate {
            request_digest: format!("sha256:{}", "1".repeat(64)),
            mode: ActivationMode::ProcessSession,
            argv: vec![
                format!("/.zen-bundle/{entry_name}"),
                "/Q".to_owned(),
                "/D".to_owned(),
                "/C".to_owned(),
                "for /L %i in (1,1,1000000000) do @rem".to_owned(),
            ],
            working_directory: "/".to_owned(),
            environment,
            max_output_bytes: 1024 * 1024,
            ttl_ms: Some(5_000),
            stdin: Vec::new(),
        },
        limits,
    )
    .await
    .unwrap();
    assert!(matches!(
        read_frame(&mut host_output, limits).await.unwrap(),
        Frame::Ready { .. }
    ));
    write_frame(
        &mut host_input,
        &Frame::Exchange {
            exchange_id: 1,
            timeout_ms: 100,
            payload: vec![b'i'; 512 * 1024],
        },
        limits,
    )
    .await
    .unwrap();

    let result = tokio::time::timeout(std::time::Duration::from_millis(500), bridge)
        .await
        .expect("bridge let a blocked child stdin write escape the exchange deadline")
        .unwrap();
    assert!(matches!(result, Err(InitError::Io)));
}

#[cfg(windows)]
#[tokio::test]
async fn process_session_emits_bounded_separate_stdout_and_stderr_frames() {
    let bundle = tempfile::tempdir().unwrap();
    let entry_name = "fixture.exe";
    let command_interpreter = std::env::var_os("COMSPEC").expect("COMSPEC is required on Windows");
    let entry = bundle.path().join(entry_name);
    std::fs::copy(command_interpreter, &entry).unwrap();
    let entry_bytes = std::fs::read(&entry).unwrap();
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":entry_name,
            "entry_sha256":sha(&entry_bytes),
            "interpreter":null,
            "dependencies":[]
        }))
        .unwrap(),
    )
    .unwrap();

    let limits = ProtocolLimits::new(4096, 64 * 1024, 64 * 1024, 64 * 1024).unwrap();
    let (mut host_input, bridge_input) = tokio::io::duplex(128 * 1024);
    let (bridge_output, mut host_output) = tokio::io::duplex(128 * 1024);
    let bundle_root = bundle.path().to_path_buf();
    let bridge = tokio::spawn(async move {
        run_bridge_for_host_test(bridge_input, bridge_output, &bundle_root, limits).await
    });
    let mut environment = std::collections::BTreeMap::new();
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        environment.insert(
            "SystemRoot".to_owned(),
            system_root.to_string_lossy().into_owned(),
        );
    }
    write_frame(
        &mut host_input,
        &Frame::Activate {
            request_digest: format!("sha256:{}", "1".repeat(64)),
            mode: ActivationMode::ProcessSession,
            argv: vec![
                format!("/.zen-bundle/{entry_name}"),
                "/Q".to_owned(),
                "/D".to_owned(),
            ],
            working_directory: "/".to_owned(),
            environment,
            max_output_bytes: 64 * 1024,
            ttl_ms: Some(5_000),
            stdin: Vec::new(),
        },
        limits,
    )
    .await
    .unwrap();
    assert!(matches!(
        read_frame(&mut host_output, limits).await.unwrap(),
        Frame::Ready { .. }
    ));
    write_frame(
        &mut host_input,
        &Frame::Exchange {
            exchange_id: 1,
            timeout_ms: 200,
            payload: b"echo reply-token & echo diagnostic-token 1>&2\r\n".to_vec(),
        },
        limits,
    )
    .await
    .unwrap();

    let (stdout, stderr) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut current_id = 1;
        loop {
            match read_frame(&mut host_output, limits).await.unwrap() {
                Frame::Stdout {
                    exchange_id: Some(id),
                    payload,
                } if id == current_id => stdout.extend(payload),
                Frame::Stderr {
                    exchange_id: Some(id),
                    payload,
                } if id == current_id => stderr.extend(payload),
                Frame::ReplyEnd {
                    exchange_id: id,
                    truncated: false,
                } if id == current_id => {
                    if String::from_utf8_lossy(&stdout).contains("reply-token")
                        && String::from_utf8_lossy(&stderr).contains("diagnostic-token")
                    {
                        break (stdout, stderr);
                    }
                    // Startup lines and diagnostics can arrive before the reply.
                    // Continue reading without sending the command again.
                    current_id += 1;
                    write_frame(
                        &mut host_input,
                        &Frame::Exchange {
                            exchange_id: current_id,
                            timeout_ms: 200,
                            payload: vec![],
                        },
                        limits,
                    )
                    .await
                    .unwrap();
                }
                other => panic!("unexpected session frame: {other:?}"),
            }
        }
    })
    .await
    .expect("bridge lost the reply or diagnostics across bounded exchanges");
    assert!(String::from_utf8_lossy(&stdout).contains("reply-token"));
    assert!(String::from_utf8_lossy(&stderr).contains("diagnostic-token"));

    write_frame(&mut host_input, &Frame::Terminate, limits)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), bridge)
        .await
        .expect("bridge did not terminate the real child session")
        .unwrap()
        .unwrap();
}
