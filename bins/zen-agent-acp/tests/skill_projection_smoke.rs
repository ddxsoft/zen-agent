use std::{sync::Arc, time::Duration};

use agent_client_protocol::ByteStreams;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream},
    net::TcpListener,
    sync::oneshot,
    time::timeout,
};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use zen_agent_acp::{
    config::AcpBridgeConfig,
    connection::{run_connection, AcpConnectionDeps},
    map::events::{map_zen_event, MappedZenEvent},
    zen_client::{ZenGrpcSessionClient, ZenGrpcTurnClient},
};
use zen_agent_client::RuntimeEventSnapshot;

#[test]
fn skill_events_redact_payload_and_validate_public_fields() {
    for (event_type, status) in [
        ("SkillContextAttached", "attached"),
        ("SkillContextSkipped", "skipped"),
        ("SkillAttachmentProposalStale", "stale"),
        ("SkillAttachmentStale", "stale"),
    ] {
        let event = RuntimeEventSnapshot {
            session_id: "backend-session".into(),
            sequence_no: 7,
            event_type: event_type.into(),
            payload_json: json!({
                "skill_name": "skill.summary",
                "stable_skill_name": "skill.summary",
                "reason_code": "context_budget",
                "reason_codes": ["skill.proposal.stale", "/private/path"],
                "reason": "secret prompt text",
                "prompt": "secret prompt text",
                "human_summary": "secret prompt text",
                "content_identity_digest": "private-digest"
            })
            .to_string(),
            recorded_at: String::new(),
            requested_after_sequence_no: 0,
            latest_sequence_no: 7,
            replay_kind: String::new(),
            stream_terminal: false,
        };
        let MappedZenEvent::Skill {
            sequence,
            projection,
        } = map_zen_event(&event, "turn-1").unwrap()
        else {
            panic!("missing skill projection: {event_type}");
        };
        assert_eq!(sequence, 7);
        let wire = serde_json::to_value(projection).unwrap();
        assert_eq!(wire["skillName"], "skill.summary");
        assert_eq!(wire["status"], status);
        assert_eq!(
            wire["reasonCodes"],
            json!(["context_budget", "skill.proposal.stale"])
        );
        assert!(wire["safeSummary"].is_string());
        assert!(!wire.to_string().contains("secret prompt text"));
        assert!(!wire.to_string().contains("/private/path"));
        assert!(!wire.to_string().contains("private-digest"));
    }
}

async fn request(
    input: &mut DuplexStream,
    output: &mut BufReader<DuplexStream>,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value> {
    send(input, id, method, params).await?;
    let response = receive(output)
        .await
        .with_context(|| format!("waiting for {method} response"))?;
    assert_eq!(response["id"], id);
    Ok(response)
}

async fn send(input: &mut DuplexStream, id: u64, method: &str, params: Value) -> Result<()> {
    input
        .write_all(
            format!(
                "{}\n",
                json!({
                    "jsonrpc":"2.0", "id":id, "method":method, "params":params
                })
            )
            .as_bytes(),
        )
        .await?;
    input.flush().await?;
    Ok(())
}

async fn receive(output: &mut BufReader<DuplexStream>) -> Result<Value> {
    let mut line = String::new();
    timeout(Duration::from_secs(10), output.read_line(&mut line)).await??;
    Ok(serde_json::from_str(&line)?)
}

#[tokio::test(flavor = "current_thread")]
async fn extensions_list_skills_and_require_bound_prepare_and_revision() -> Result<()> {
    tokio::task::LocalSet::new().run_until(async {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join(".zen-agent");
        let package = profile.join("skills/summary");
        std::fs::create_dir_all(&package)?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        std::fs::write(profile.join("service.json"), json!({
            "bind_address": address.to_string(),
            "database_url": format!("sqlite://{}", profile.join("state.sqlite3").display()),
            "auth": {"mode": "local_dev_single_user"},
            "chat_model": {"provider": "stub"}
        }).to_string())?;
        std::fs::write(package.join("SKILL.md"),
            "---\nname: skill.summary\ndescription: Summarize sources\nversion: 1.0.0\ncategory: docs\n---\nPrivate instruction body\n")?;
        let mut config = zen_agent_service::config::resolve_service_config(None, None, Some(profile))?;
        config.scheduler.enabled = false;
        config.skill_daily_use_ui_enabled = true;
        let endpoint = format!("http://{address}");
        let (shutdown, shutdown_rx) = oneshot::channel();
        let mut backend = tokio::spawn(async move {
            zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
                let _ = shutdown_rx.await;
            }).await
        });
        tokio::select! {
            result = &mut backend => {
                result??;
                anyhow::bail!("skill test service stopped before becoming ready");
            }
            result = timeout(Duration::from_secs(10), async {
                while zen_agent_client::probe_service(&endpoint, Duration::from_millis(250)).await.is_err() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }) => result.context("waiting for skill test service readiness")?,
        }

        let (mut input, reader) = tokio::io::duplex(64 * 1024);
        let (writer, output) = tokio::io::duplex(64 * 1024);
        let transport = ByteStreams::new(writer.compat_write(), reader.compat());
        let deps = AcpConnectionDeps {
            sessions: Arc::new(ZenGrpcSessionClient::new(endpoint.clone())),
            turns: Arc::new(ZenGrpcTurnClient::new(endpoint.clone())),
        };
        let bridge = tokio::task::spawn_local(run_connection(transport, AcpBridgeConfig {
            endpoint,
            prompt_timeout: Duration::from_secs(5),
            writer_enqueue_timeout: Duration::from_secs(2),
            shutdown_grace: Duration::from_secs(2),
            max_sessions: 2,
            max_in_flight_turns: 2,
        }, deps));
        let mut output = BufReader::new(output);
        let response = request(&mut input, &mut output, 1, "initialize", json!({
            "protocolVersion":1,"clientCapabilities":{}
        })).await?;
        assert_eq!(response["result"]["_meta"]["zen.skills.readonly"], true);
        let response = request(&mut input, &mut output, 2, "session/new", json!({
            "cwd":temp.path(),"mcpServers":[]
        })).await?;
        let session = response["result"]["sessionId"].as_str().expect("session id");
        let catalog = request(&mut input, &mut output, 3, "zen/skills/catalog", json!({})).await?;
        assert!(catalog["result"].to_string().contains("skill.summary"), "{catalog}");
        assert!(!catalog.to_string().contains("Private instruction body"));
        let usage = request(&mut input, &mut output, 4, "zen/skills/usage", json!({"sessionId":session})).await?;
        assert_eq!(usage["result"]["sessionId"], session);
        assert_eq!(usage["result"]["revision"], 0);

        let mutation = |proposal: &str, revision| json!({
            "sessionId":session, "skillName":"skill.summary", "proposalId":proposal,
            "expectedRevision":revision
        });
        let missing = request(&mut input, &mut output, 5, "zen/skills/confirm",
            mutation("00000000-0000-4000-8000-000000000001", 0)).await?;
        assert!(missing["error"].is_object(), "{missing}");
        let prepared = request(&mut input, &mut output, 6, "zen/skills/prepare", json!({
            "sessionId":session, "skillName":"skill.summary"
        })).await?;
        let proposal = prepared["result"]["proposalId"].as_str().expect("prepared proposal");
        let revision = prepared["result"]["expectedRevision"].as_u64().unwrap();
        let stale = request(&mut input, &mut output, 7, "zen/skills/confirm",
            mutation(proposal, revision + 1)).await?;
        assert!(stale["error"].is_object(), "{stale}");
        let confirmed = request(&mut input, &mut output, 8, "zen/skills/confirm",
            mutation(proposal, revision)).await?;
        assert_eq!(confirmed["result"]["revision"], revision + 1, "{confirmed}");
        let foreign = request(&mut input, &mut output, 9, "zen/skills/usage", json!({"sessionId":"unbound"})).await?;
        assert_eq!(foreign["error"]["message"], "acp.session.not_found");

        send(&mut input, 10, "session/prompt", json!({
            "sessionId":session, "prompt":[{"type":"text","text":"summarize this"}]
        })).await?;
        let mut projected_attachment = false;
        loop {
            let line = receive(&mut output).await.context("waiting for the skill prompt stream")?;
            assert!(!line.to_string().contains("Private instruction body"));
            if line["id"] == 10 {
                assert_eq!(line["result"]["stopReason"], "end_turn", "{line}");
                break;
            }
            let event = &line["params"]["update"]["_meta"]["zen.skills.event"];
            if event["skillName"] == "skill.summary" && event["status"] == "attached" {
                projected_attachment = true;
            }
        }
        assert!(projected_attachment, "the attached skill should be projected before the turn ends");

        bridge.abort();
        match bridge.await {
            Ok(result) => result?,
            Err(error) if error.is_cancelled() => {}
            Err(error) => return Err(error.into()),
        }
        let _ = shutdown.send(());
        backend.await??;
        Ok(())
    }).await
}
