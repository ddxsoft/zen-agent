use std::io::{Read, Write};

use sha2::{Digest, Sha256};
use zen_agent_sandbox_init::{run_bridge, InitError, WorkloadBundleManifest};
use zen_agent_sandbox_protocol::{read_frame, write_frame, ActivationMode, Frame, ProtocolLimits};

fn sha(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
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
    let source = include_str!("../src/lib.rs");
    assert!(!source.contains("docker"));
    assert!(!source.contains("sh -c"));
    assert!(!source.contains("cmd /c"));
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
    let bridge =
        tokio::spawn(
            async move { run_bridge(bridge_input, bridge_output, &bundle_root, limits).await },
        );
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
    let bridge =
        tokio::spawn(
            async move { run_bridge(bridge_input, bridge_output, &bundle_root, limits).await },
        );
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
