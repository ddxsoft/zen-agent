use std::{path::PathBuf, sync::Arc};

use agent_client_protocol::ByteStreams;
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use zen_agent_acp::{
    config::AcpBridgeConfig,
    connection::{run_connection, AcpConnectionDeps},
    error::BridgeError,
    zen_client::{ValidatedResourcePath, ZenGrpcTurnClient, ZenSessionPort},
};
use zen_agent_client::SessionSnapshot;

struct Sessions;

#[async_trait]
impl ZenSessionPort for Sessions {
    async fn start_session(
        &self,
        working_directory: PathBuf,
    ) -> Result<SessionSnapshot, BridgeError> {
        Ok(SessionSnapshot {
            session_id: "zen-secret".into(),
            lifecycle_state: "IDLE".into(),
            workspace_id: "default".into(),
            runtime_event_count: 1,
            last_event_type: "SessionStarted".into(),
            authorization_root: working_directory.clone(),
            working_directory,
        })
    }

    async fn validate_session_resource_path(
        &self,
        _: &str,
        candidate: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError> {
        Ok(ValidatedResourcePath {
            canonical_path: candidate,
        })
    }
}

async fn send(writer: &mut DuplexStream, value: Value) {
    writer
        .write_all(format!("{value}\n").as_bytes())
        .await
        .unwrap();
    writer.flush().await.unwrap();
}

async fn receive(reader: &mut BufReader<DuplexStream>) -> Value {
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    serde_json::from_str(line.trim_end()).unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn production_factory_registers_typed_prompt() {
    tokio::task::LocalSet::new().run_until(async {
        let root = std::env::current_dir().unwrap();
        let (mut input, server_reader) = tokio::io::duplex(64 * 1024);
        let (server_writer, output) = tokio::io::duplex(64 * 1024);
        let transport = ByteStreams::new(server_writer.compat_write(), server_reader.compat());
        let server = tokio::task::spawn_local(async move {
            run_connection(
                transport,
                AcpBridgeConfig {
                    endpoint: "http://127.0.0.1:1".into(),
                    prompt_timeout: std::time::Duration::from_secs(1),
                    writer_enqueue_timeout: std::time::Duration::from_secs(1),
                    shutdown_grace: std::time::Duration::from_secs(1),
                    max_sessions: 1,
                    max_in_flight_turns: 8,
                },
                AcpConnectionDeps {
                    sessions: Arc::new(Sessions),
                    turns: Arc::new(ZenGrpcTurnClient::new("http://127.0.0.1:1")),
                },
            ).await.unwrap()
        });
        let mut output = BufReader::new(output);
        send(&mut input, json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":root,"mcpServers":[]}})).await;
        let created = receive(&mut output).await;
        let acp_id = created["result"]["sessionId"].as_str().unwrap();
        send(&mut input, json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":acp_id,"prompt":[{"type":"text","text":"hi"}]}})).await;
        let response = receive(&mut output).await;
        assert_ne!(response["error"]["code"], -32601, "prompt must be registered");
        server.abort();
    }).await;
}
