use std::{collections::BTreeMap, time::Duration};

use anyhow::{anyhow, Result};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

use crate::mcp_protocol::{
    build_mcp_json_rpc_notification, build_mcp_json_rpc_request, decode_mcp_stdio_message,
    encode_mcp_stdio_message,
};

#[derive(Debug)]
pub struct McpStdioSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    timeout: Duration,
}

impl McpStdioSession {
    pub async fn spawn(
        command: &str,
        args: &[String],
        working_dir: Option<&std::path::Path>,
        timeout_secs: u64,
        env: &BTreeMap<String, String>,
    ) -> Result<Self> {
        let mut process = Command::new(command);
        process
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .envs(env);
        if let Some(dir) = working_dir {
            process.current_dir(dir);
        }
        let mut child = process.spawn()?;
        Ok(Self {
            stdin: child
                .stdin
                .take()
                .ok_or_else(|| anyhow!("MCP stdio stdin unavailable"))?,
            stdout: BufReader::new(
                child
                    .stdout
                    .take()
                    .ok_or_else(|| anyhow!("MCP stdio stdout unavailable"))?,
            ),
            child,
            next_id: 1,
            timeout: Duration::from_secs(timeout_secs.max(1)),
        })
    }

    async fn write(&mut self, value: serde_json::Value) -> Result<()> {
        let message = encode_mcp_stdio_message(&value)?;
        self.stdin.write_all(&message).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    pub async fn initialize(&mut self) -> Result<()> {
        self.request("initialize", serde_json::json!({"protocolVersion":"2024-11-05","clientInfo":{"name":"zen-agent","version":"0.9.0"},"capabilities":{}})).await?;
        self.write(build_mcp_json_rpc_notification(
            "notifications/initialized",
            serde_json::json!({}),
        ))
        .await
    }

    pub async fn request(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(build_mcp_json_rpc_request(id, method, params))
            .await?;
        let mut line = Vec::new();
        tokio::time::timeout(self.timeout, self.stdout.read_until(b'\n', &mut line))
            .await
            .map_err(|_| anyhow!("mcp.operator.transport.timeout"))??;
        let response = decode_mcp_stdio_message(&line)
            .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?;
        if response.get("id") != Some(&serde_json::json!(id)) {
            return Err(anyhow!("mcp.operator.transport.protocol_invalid"));
        }
        if let Some(error) = response.get("error") {
            if error.get("code").and_then(|value| value.as_i64()) == Some(-32601) {
                return Err(anyhow!("mcp.operator.transport.method_not_found"));
            }
            return Err(anyhow!("mcp.operator.transport.protocol_invalid"));
        }
        response
            .get("result")
            .cloned()
            .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))
    }

    pub async fn close(&mut self) {
        let _ = self.child.kill().await;
    }
}
