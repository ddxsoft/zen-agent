use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use zen_agent_adapters::{
    build_docker_start_invocation, drive_one_shot_attached, DockerAttachedProcess,
    DockerAttachedSession, DockerOneShotProtocol, DockerProcessSessionProtocol,
    DockerTransportError,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
    DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{BoundedStdioExchange, SandboxErrorCode};
use zen_agent_sandbox_protocol::{ActivationMode, Frame, ProtocolLimits};

fn profile(cli: &std::path::Path, metadata: &std::path::Path) -> DockerSandboxProfileConfig {
    DockerSandboxProfileConfig {
        enabled: true,
        image: format!("agentos/runner@sha256:{}", "a".repeat(64)),
        pull_policy: DockerPullPolicyProfile::Never,
        daemon: DockerDaemonProfile::LocalOnly,
        workspace_mount: WorkspaceMountProfile::Policy,
        read_only_rootfs: true,
        network: NetworkProfile::None,
        memory_mb: 512,
        cpu_millis: 1000,
        pids_limit: 32,
        tmpfs_mb: 64,
        writable_layer_mb: 64,
        scratch_mb: 8,
        output_mb: 4,
        timeout_seconds: 120,
        max_input_bytes: 1_048_576,
        max_output_bytes: 65_536,
        cap_drop_all: true,
        no_new_privileges: true,
        run_as_non_root: true,
        control: DockerControlProfileConfig {
            cli_path: cli.to_string_lossy().into_owned(),
            allowed_cli_versions: BTreeSet::from(["27.3.1".to_owned()]),
            cli_sha256: None,
            endpoint: "unix:///var/run/docker.sock".to_owned(),
            allowed_endpoint_owners: BTreeSet::from(["0:0:0660".to_owned()]),
            windows_pipe_servers: Vec::new(),
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform: "linux/amd64".to_owned(),
            index_digest: None,
            manifest_digest: format!("sha256:{}", "a".repeat(64)),
            config_digest: format!("sha256:{}", "c".repeat(64)),
            metadata_path: metadata.to_string_lossy().into_owned(),
            metadata_sha256: "d".repeat(64),
        },
        container_identity: DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        },
        inode_limits: DockerInodeLimitProfileConfig {
            tmpfs: 4096,
            scratch: 2048,
            output: 1024,
        },
        snapshot_max_entries: 10_000,
    }
}

#[test]
fn attached_start_invocation_is_exact_and_has_no_retry_or_shell_surface() {
    let root = tempfile::tempdir().unwrap();
    let profile = profile(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let id = "e".repeat(64);
    let invocation =
        build_docker_start_invocation(&profile, &root.path().join("docker-config"), &id).unwrap();

    assert_eq!(
        invocation.argv(),
        [
            "--host",
            "unix:///var/run/docker.sock",
            "--config",
            root.path().join("docker-config").to_string_lossy().as_ref(),
            "start",
            "--attach",
            "--interactive",
            id.as_str(),
        ]
    );
    assert!(invocation.stdin().is_empty());
    assert!(invocation.env_clear());
    assert_eq!(
        invocation
            .argv()
            .iter()
            .filter(|arg| arg.as_str() == "start")
            .count(),
        1
    );
}

#[test]
fn one_shot_protocol_requires_one_ordered_ready_and_separates_output() {
    let mut protocol = DockerOneShotProtocol::new(16).unwrap();
    assert!(protocol
        .accept(Frame::Ready {
            pid: 42,
            executable_identity: format!("sha256:{}", "a".repeat(64)),
        })
        .unwrap()
        .is_none());
    assert!(protocol
        .accept(Frame::Stdout {
            exchange_id: None,
            payload: b"out".to_vec(),
        })
        .unwrap()
        .is_none());
    assert!(protocol
        .accept(Frame::Stderr {
            exchange_id: None,
            payload: b"err".to_vec(),
        })
        .unwrap()
        .is_none());
    let result = protocol.accept(Frame::Exit { code: 7 }).unwrap().unwrap();
    assert_eq!(result.exit_code(), 7);
    assert_eq!(result.stdout(), b"out");
    assert_eq!(result.stderr(), b"err");

    let missing_ready = DockerOneShotProtocol::new(16)
        .unwrap()
        .accept(Frame::Exit { code: 0 })
        .unwrap_err();
    assert_eq!(missing_ready.code(), SandboxErrorCode::StartAmbiguous);

    let mut duplicate_ready = DockerOneShotProtocol::new(16).unwrap();
    duplicate_ready
        .accept(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    let error = duplicate_ready
        .accept(Frame::Ready {
            pid: 43,
            executable_identity: "other-entry".to_owned(),
        })
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
}

#[test]
fn one_shot_protocol_rejects_aggregate_output_overflow() {
    let mut protocol = DockerOneShotProtocol::new(4).unwrap();
    protocol
        .accept(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    let error = protocol
        .accept(Frame::Stdout {
            exchange_id: None,
            payload: b"12345".to_vec(),
        })
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::OutputLimitExceeded);
}

#[test]
fn process_session_serializes_monotonic_exchanges_until_matching_reply_end() {
    let mut protocol = DockerProcessSessionProtocol::new(16).unwrap();
    protocol
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    protocol
        .accept_reply(Frame::Stdout {
            exchange_id: None,
            payload: b"pre".to_vec(),
        })
        .unwrap();
    let request = BoundedStdioExchange::new(b"one".to_vec(), 100, 16).unwrap();
    assert_eq!(
        protocol.begin_exchange(&request).unwrap(),
        Frame::Exchange {
            exchange_id: 1,
            timeout_ms: 100,
            payload: b"one".to_vec(),
        }
    );
    assert!(protocol
        .accept_reply(Frame::Stdout {
            exchange_id: Some(1),
            payload: b"reply".to_vec(),
        })
        .unwrap()
        .is_none());
    let reply = protocol
        .accept_reply(Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        })
        .unwrap()
        .unwrap();
    assert_eq!(reply.payload(), b"prereply");
    assert!(!reply.truncated());

    let second = BoundedStdioExchange::new(b"two".to_vec(), 100, 16).unwrap();
    assert_eq!(
        protocol.begin_exchange(&second).unwrap(),
        Frame::Exchange {
            exchange_id: 2,
            timeout_ms: 100,
            payload: b"two".to_vec(),
        }
    );
    let replay = protocol
        .accept_reply(Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        })
        .unwrap_err();
    assert_eq!(replay.code(), SandboxErrorCode::LeaseStateInvalid);
}

#[test]
fn process_session_rejects_exchange_before_ready_and_reply_overflow() {
    let request = BoundedStdioExchange::new(Vec::new(), 100, 4).unwrap();
    let mut not_ready = DockerProcessSessionProtocol::new(4).unwrap();
    assert_eq!(
        not_ready.begin_exchange(&request).unwrap_err().code(),
        SandboxErrorCode::LeaseStateInvalid
    );

    let mut overflow = DockerProcessSessionProtocol::new(4).unwrap();
    overflow
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    overflow.begin_exchange(&request).unwrap();
    assert_eq!(
        overflow
            .accept_reply(Frame::Stdout {
                exchange_id: Some(1),
                payload: b"12345".to_vec(),
            })
            .unwrap_err()
            .code(),
        SandboxErrorCode::OutputLimitExceeded
    );
}

struct ScriptedAttached {
    writes: Vec<Frame>,
    reads: VecDeque<Result<Frame, DockerTransportError>>,
    killed: bool,
}

#[async_trait]
impl DockerAttachedProcess for ScriptedAttached {
    async fn write_frame(
        &mut self,
        frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        self.writes.push(frame.clone());
        Ok(())
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        self.reads
            .pop_front()
            .unwrap_or(Err(DockerTransportError::ProtocolFailure))
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        Ok(0)
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        self.killed = true;
        Ok(())
    }
}

#[tokio::test]
async fn attached_one_shot_writes_one_activation_and_waits_for_ready_before_exit() {
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::OneShot,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: None,
        stdin: Vec::new(),
    };
    let mut attached = ScriptedAttached {
        writes: Vec::new(),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Ok(Frame::Stdout {
                exchange_id: None,
                payload: b"ok".to_vec(),
            }),
            Ok(Frame::Exit { code: 0 }),
        ]),
        killed: false,
    };
    let result = drive_one_shot_attached(
        &mut attached,
        activation.clone(),
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(attached.writes, [activation]);
    assert_eq!(result.stdout(), b"ok");
    assert!(!attached.killed);
}

#[tokio::test]
async fn attached_one_shot_stream_loss_after_activation_is_ambiguous_and_killed() {
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::OneShot,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: None,
        stdin: Vec::new(),
    };
    let mut attached = ScriptedAttached {
        writes: Vec::new(),
        reads: VecDeque::from([Err(DockerTransportError::ProtocolFailure)]),
        killed: false,
    };
    let error = drive_one_shot_attached(
        &mut attached,
        activation,
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
    assert!(attached.killed);
}

struct SharedAttached {
    writes: Arc<Mutex<Vec<Frame>>>,
    reads: VecDeque<Result<Frame, DockerTransportError>>,
    killed: Arc<Mutex<bool>>,
}

#[async_trait]
impl DockerAttachedProcess for SharedAttached {
    async fn write_frame(
        &mut self,
        frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        self.writes.lock().unwrap().push(frame.clone());
        Ok(())
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        self.reads
            .pop_front()
            .unwrap_or(Err(DockerTransportError::ProtocolFailure))
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        Ok(0)
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        *self.killed.lock().unwrap() = true;
        Ok(())
    }
}

#[tokio::test]
async fn attached_process_session_uses_one_start_stream_and_monotonic_exchanges() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        writes: Arc::clone(&writes),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Ok(Frame::Stdout {
                exchange_id: Some(1),
                payload: b"one".to_vec(),
            }),
            Ok(Frame::ReplyEnd {
                exchange_id: 1,
                truncated: false,
            }),
            Ok(Frame::Stdout {
                exchange_id: Some(2),
                payload: b"two".to_vec(),
            }),
            Ok(Frame::ReplyEnd {
                exchange_id: 2,
                truncated: false,
            }),
        ]),
        killed: Arc::clone(&killed),
    };
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::ProcessSession,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: Some(1000),
        stdin: Vec::new(),
    };
    let limits = ProtocolLimits::new(4096, 4096, 4096, 16).unwrap();
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation.clone(),
        limits,
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    let first = session
        .exchange(BoundedStdioExchange::new(b"a".to_vec(), 100, 16).unwrap())
        .await
        .unwrap();
    let second = session
        .exchange(BoundedStdioExchange::new(b"b".to_vec(), 100, 16).unwrap())
        .await
        .unwrap();
    assert_eq!(first.payload(), b"one");
    assert_eq!(second.payload(), b"two");
    let written = writes.lock().unwrap();
    assert_eq!(written[0], activation);
    assert!(matches!(written[1], Frame::Exchange { exchange_id: 1, .. }));
    assert!(matches!(written[2], Frame::Exchange { exchange_id: 2, .. }));
    assert!(!*killed.lock().unwrap());
}

#[tokio::test]
async fn attached_process_session_stream_loss_terminates_instead_of_synthesizing_input() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        writes: Arc::clone(&writes),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Err(DockerTransportError::ProtocolFailure),
        ]),
        killed: Arc::clone(&killed),
    };
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::ProcessSession,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: Some(1000),
        stdin: Vec::new(),
    };
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation,
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    let error = session
        .exchange(BoundedStdioExchange::new(Vec::new(), 100, 16).unwrap())
        .await
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
    assert!(*killed.lock().unwrap());
    assert_eq!(writes.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn attached_process_session_rejects_mismatched_ready_executable_identity() {
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        reads: VecDeque::from([Ok(Frame::Ready {
            pid: 7,
            executable_identity: "sha256:wrong".to_owned(),
        })]),
        writes: Arc::new(Mutex::new(Vec::new())),
        killed: Arc::clone(&killed),
    };
    let error = DockerAttachedSession::start_with_expected_identity(
        Box::new(attached),
        Frame::Activate {
            request_digest: format!("sha256:{}", "a".repeat(64)),
            mode: ActivationMode::ProcessSession,
            argv: vec!["/.zen-bundle/tool".to_owned()],
            working_directory: "/workspace".to_owned(),
            environment: Default::default(),
            max_output_bytes: 1024,
            ttl_ms: Some(1_000),
            stdin: Vec::new(),
        },
        ProtocolLimits::new(4096, 4096, 4096, 1024).unwrap(),
        1024,
        Duration::from_secs(1),
        "sha256:expected",
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
    assert!(*killed.lock().unwrap());
}
