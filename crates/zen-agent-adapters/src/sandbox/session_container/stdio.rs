//! The existing bounded protocol over `docker exec`, into a pinned image bundle.
use super::super::docker::DockerAttachedProcess;
use super::*;
use zen_agent_ports::SessionProcessPort;
use zen_agent_sandbox_protocol::{ActivationMode, Frame, ProtocolLimits};

struct Process {
    child: Box<dyn DockerAttachedProcess>,
    limits: ProtocolLimits,
    next: u64,
    max: usize,
}
pub(super) async fn open<T: DockerCliTransport>(
    control: &DockerControlPlane<T>,
    name: &str,
    command: SessionCommand,
) -> Result<Box<dyn SessionProcessPort>> {
    ensure!(
        !command.argv.is_empty()
            && command.cwd == "/workspace"
            && command.stdin.is_empty()
            && (1..=1048576).contains(&command.max_output_bytes),
        "session.invalid_command"
    );
    let executable = std::path::Path::new(&command.argv[0]);
    ensure!(
        executable.starts_with("/opt/zen-agent/mcp")
            && executable.components().all(|c| matches!(
                c,
                std::path::Component::RootDir | std::path::Component::Normal(_)
            )),
        "session.invalid_program_path"
    );
    let bundle = executable
        .parent()
        .ok_or_else(|| anyhow::anyhow!("session.invalid_program_path"))?;
    let mut argv = vec![format!(
        "/.zen-bundle/{}",
        executable.file_name().unwrap().to_string_lossy()
    )];
    argv.extend_from_slice(&command.argv[1..]);
    let limits = ProtocolLimits::new(65536, 1048576, 1048576, 16777216).unwrap();
    let args = vec![
        "exec".into(),
        "--interactive".into(),
        "--user=65532:65532".into(),
        "--workdir=/workspace".into(),
        name.into(),
        "/usr/bin/env".into(),
        "-i".into(),
        "/opt/zen-agent/session-worker".into(),
        "--stdio-bridge".into(),
        bundle.to_string_lossy().into_owned(),
    ];
    let mut child = control
        .spawn_session(args, command.max_output_bytes)
        .await?;
    let startup = async {
        child
            .write_frame(
                &Frame::Activate {
                    request_digest: format!(
                        "sha256:{:x}",
                        Sha256::digest(serde_json::to_vec(&argv)?)
                    ),
                    mode: ActivationMode::ProcessSession,
                    argv,
                    working_directory: "/workspace".into(),
                    environment: std::collections::BTreeMap::from([
                        ("PATH".into(), "/usr/local/bin:/usr/bin:/bin".into()),
                        ("HOME".into(), "/tmp".into()),
                        ("LANG".into(), "C.UTF-8".into()),
                    ]),
                    max_output_bytes: command.max_output_bytes as u64,
                    ttl_ms: Some(1800000),
                    stdin: Vec::new(),
                },
                limits,
            )
            .await?;
        ensure!(
            matches!(child.read_frame(limits).await?, Frame::Ready { .. }),
            "session.stdio_unavailable"
        );
        Ok::<_, anyhow::Error>(())
    };
    match tokio::time::timeout(Duration::from_secs(15), startup).await {
        Ok(Ok(())) => Ok(Box::new(Process {
            child,
            limits,
            next: 1,
            max: command.max_output_bytes,
        })),
        _ => {
            let _ = child.kill().await;
            anyhow::bail!("session.stdio_unavailable")
        }
    }
}

#[async_trait]
impl SessionProcessPort for Process {
    async fn exchange(
        &mut self,
        payload: Vec<u8>,
        timeout_secs: u64,
        max_output_bytes: usize,
    ) -> Result<Vec<u8>> {
        ensure!(
            payload.len() <= 1048576
                && (1..=60).contains(&timeout_secs)
                && (1..=self.max).contains(&max_output_bytes),
            "session.invalid_exchange"
        );
        let id = self.next;
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("session.invalid_exchange"))?;
        let operation = async {
            self.child
                .write_frame(
                    &Frame::Exchange {
                        exchange_id: id,
                        timeout_ms: timeout_secs * 1000,
                        payload,
                    },
                    self.limits,
                )
                .await?;
            let mut output = Vec::new();
            let mut total = 0usize;
            loop {
                match self.child.read_frame(self.limits).await? {
                    Frame::Stdout {
                        exchange_id: Some(frame_id),
                        payload,
                    } if frame_id == id => {
                        total += payload.len();
                        ensure!(total <= max_output_bytes, "session.output_limit");
                        output.extend(payload);
                    }
                    Frame::Stderr {
                        exchange_id: Some(frame_id),
                        payload,
                    } if frame_id == id => {
                        total += payload.len();
                        ensure!(total <= max_output_bytes, "session.output_limit");
                    }
                    Frame::ReplyEnd {
                        exchange_id: frame_id,
                        truncated: false,
                    } if frame_id == id => return Ok(output),
                    _ => anyhow::bail!("session.stdio_protocol_invalid"),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(timeout_secs + 1), operation)
            .await
            .map_err(|_| anyhow::anyhow!("session.command_timeout"))?
    }
    async fn close(&mut self) -> Result<()> {
        let operation = async {
            self.child
                .write_frame(&Frame::Terminate, self.limits)
                .await?;
            ensure!(
                matches!(
                    self.child.read_frame(self.limits).await?,
                    Frame::Exit { .. }
                ),
                "session.stdio_close_failed"
            );
            self.child.wait().await?;
            Ok::<_, anyhow::Error>(())
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(5), operation).await,
            Ok(Ok(()))
        ) {
            let _ = self.child.kill().await;
            anyhow::bail!("session.stdio_close_failed");
        }
        Ok(())
    }
}
