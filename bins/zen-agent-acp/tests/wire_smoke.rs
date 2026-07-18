use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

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

#[derive(Clone)]
struct WirePort {
    calls: Arc<AtomicUsize>,
    root: PathBuf,
}

#[async_trait]
impl ZenSessionPort for WirePort {
    async fn start_session(
        &self,
        working_directory: PathBuf,
    ) -> Result<SessionSnapshot, BridgeError> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(SessionSnapshot {
            session_id: format!("zen-{index}"),
            lifecycle_state: "IDLE".to_owned(),
            workspace_id: "default".to_owned(),
            runtime_event_count: 1,
            last_event_type: "SessionStarted".to_owned(),
            authorization_root: self.root.clone(),
            working_directory,
        })
    }

    async fn validate_session_resource_path(
        &self,
        _zen_session_id: &str,
        _candidate: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError> {
        unreachable!("M4 wire tests do not submit prompt content")
    }
}

async fn send(writer: &mut DuplexStream, value: Value) {
    writer
        .write_all(format!("{value}\n").as_bytes())
        .await
        .expect("write JSON-RPC request");
    writer.flush().await.expect("flush JSON-RPC request");
}

async fn receive(reader: &mut BufReader<DuplexStream>) -> Value {
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_line(&mut line),
    )
    .await
    .expect("response timeout")
    .expect("read JSON-RPC response");
    serde_json::from_str(line.trim_end()).expect("valid JSON-RPC response")
}

#[tokio::test(flavor = "current_thread")]
async fn wire_handlers_share_state_and_fail_individual_requests_closed() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let root = std::env::current_dir().expect("absolute test cwd");
            let port = WirePort {
                calls: Arc::new(AtomicUsize::new(0)),
                root: root.clone(),
            };
            let calls = port.calls.clone();
            let (mut client_writer, server_reader) = tokio::io::duplex(64 * 1024);
            let (server_writer, client_reader) = tokio::io::duplex(64 * 1024);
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
                        sessions: Arc::new(port),
                        turns: Arc::new(ZenGrpcTurnClient::new("http://127.0.0.1:1")),
                    },
                )
                .await
                .expect("wire connection")
            });
            let mut client_reader = BufReader::new(client_reader);

            send(
                &mut client_writer,
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            )
            .await;
            let malformed = receive(&mut client_reader).await;
            assert_eq!(malformed["error"]["code"], -32602);

            send(
                &mut client_writer,
                json!({
                    "jsonrpc":"2.0",
                    "id":2,
                    "method":"initialize",
                    "params":{"protocolVersion":1,"clientCapabilities":{}}
                }),
            )
            .await;
            let initialized = receive(&mut client_reader).await;
            assert_eq!(initialized["result"]["protocolVersion"], 1);
            assert_eq!(initialized["result"]["agentInfo"]["name"], "zen-agent-acp");

            send(
                &mut client_writer,
                json!({
                    "jsonrpc":"2.0",
                    "id":3,
                    "method":"session/new",
                    "params":{"cwd":root,"mcpServers":[]}
                }),
            )
            .await;
            let created = receive(&mut client_reader).await;
            let acp_id = created["result"]["sessionId"]
                .as_str()
                .expect("mapped ACP session id");
            assert!(!acp_id.is_empty());
            assert_eq!(calls.load(Ordering::SeqCst), 1);

            send(
                &mut client_writer,
                json!({
                    "jsonrpc":"2.0",
                    "id":4,
                    "method":"session/new",
                    "params":{"cwd":root,"mcpServers":[]}
                }),
            )
            .await;
            let capacity = receive(&mut client_reader).await;
            assert_eq!(capacity["error"]["code"], -32602);
            assert_eq!(capacity["error"]["message"], "acp.session.capacity");
            assert_eq!(calls.load(Ordering::SeqCst), 1);

            send(
                &mut client_writer,
                json!({"jsonrpc":"2.0","id":"wire-unknown","method":"x.zen/unknown","params":{}}),
            )
            .await;
            let unknown = receive(&mut client_reader).await;
            assert_eq!(unknown["id"], "wire-unknown");
            assert_eq!(unknown["error"]["code"], -32601);

            server.abort();
        })
        .await;
}
