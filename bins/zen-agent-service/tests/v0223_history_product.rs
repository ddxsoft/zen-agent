#[path = "support/fixture_database.rs"]
mod fixture_database;
use fixture_database::fixture_database_url;
#[path = "support/v0221_product_server.rs"]
#[allow(dead_code)]
mod product_server;
use anyhow::Result;
use serde_json::json;
use std::sync::{Arc, Mutex};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone)]
struct HistoryModel(
    Arc<Mutex<Vec<ChatCompletionRequest>>>,
    bool,
    Arc<Mutex<Option<(zen_agent_adapters::SqliteRuntimeStateStore, SessionId)>>>,
);
#[async_trait::async_trait]
impl ChatModelPort for HistoryModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let phase = self.0.lock().unwrap().len();
        let tighten = if phase == 1 {
            self.2.lock().unwrap().take()
        } else {
            None
        };
        if let Some((store, target)) = tighten {
            store
                .restrict_session_ingress(&target, Some(ExecutionOrigin::Channel))
                .await?;
        }
        let mut seen = self.0.lock().unwrap();
        let output = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<serde_json::Value>(&m.content))
            .transpose()?;
        assert_eq!(
            request
                .tools
                .iter()
                .any(|t| t.name == "native.history.search"),
            self.1,
            "actual model visibility must match trusted readiness"
        );
        assert_eq!(
            request
                .tools
                .iter()
                .any(|t| t.name == "native.history.read"),
            self.1
        );
        let next = match (self.1, seen.len()) {
            (true, 0) => Some((
                "native.history.search",
                json!({"query":"decision-sentinel"}),
            )),
            (true, 1)
                if output.as_ref().unwrap()["hits"]
                    .as_array()
                    .is_some_and(|h| h.is_empty()) =>
            {
                None
            }
            (true, 1) => Some((
                "native.history.read",
                json!({"reference": output.as_ref().unwrap()["hits"][0]["reference"], "before":0,"after":0}),
            )),
            _ => None,
        };
        seen.push(request);
        Ok(ChatCompletionResult {
            outcome: match next {
                Some((name, input)) => ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: uuid::Uuid::new_v4().to_string(),
                        tool_name: name.into(),
                        arguments_json: input.to_string(),
                    }],
                },
                None => ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        if output
                            .as_ref()
                            .is_some_and(|v| v["hits"].as_array().is_some_and(|h| h.is_empty()))
                        {
                            "没有可核对的原因证据"
                        } else {
                            "已核对原文证据"
                        },
                    ),
                },
            },
        })
    }
    fn provider_label(&self) -> String {
        "owned-history-script".into()
    }
    fn model_label(&self) -> String {
        "history-product".into()
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}

#[tokio::test]
async fn history_product_real_grpc_search_read_feeds_original_evidence_to_next_model_request(
) -> Result<()> {
    exercise(
        "decision-sentinel：因为支持离线，决定采用方案A。",
        true,
        None,
        None,
    )
    .await
}

struct PagingCorrectionModel(Mutex<(usize, Option<String>)>);

#[async_trait::async_trait]
impl ChatModelPort for PagingCorrectionModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut state = self.0.lock().unwrap();
        let output = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<serde_json::Value>(&m.content))
            .transpose()?;
        let input = match state.0 {
            0 => json!({"query":"paging-sentinel", "limit":1}),
            1 => {
                state.1 = Some(
                    output.as_ref().unwrap()["next_cursor"]
                        .as_str()
                        .expect("search continuation")
                        .into(),
                );
                json!({"query":"paging-sentinel", "limit":2, "cursor":state.1})
            }
            2 => {
                let output = output.as_ref().unwrap();
                assert_eq!(output["state"], "unavailable");
                assert_eq!(output["reason_code"], "history.cursor_query_mismatch");
                assert!(output.get("hits").is_none());
                json!({"query":"paging-sentinel", "limit":1, "cursor":state.1})
            }
            3 => {
                assert_eq!(
                    output.as_ref().unwrap()["hits"].as_array().unwrap().len(),
                    1
                );
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(
                            "history-pagination-corrected-and-completed",
                        ),
                    },
                });
            }
            _ => anyhow::bail!("unexpected extra model call"),
        };
        state.0 += 1;
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: format!("paging-{}", state.0),
                    tool_name: "native.history.search".into(),
                    arguments_json: input.to_string(),
                }],
            },
        })
    }
    fn provider_label(&self) -> String {
        "local-paging-regression".into()
    }
    fn model_label(&self) -> String {
        "scripted-correction".into()
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}

#[tokio::test]
async fn history_product_model_can_correct_page_size_and_finish() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.workspace_root = dir.path().into();
    config.database_url = format!("sqlite://{}", dir.path().join("runtime.sqlite3").display());
    config.sandbox = None;
    config.approval = None;
    config.history_evidence = zen_agent_core::HistoryEvidenceConfig {
        enabled: true,
        reindex_nonce: 9,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.bind_address = listener.local_addr()?;
    let service = product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(PagingCorrectionModel(Mutex::new((0, None)))),
    )
    .await?;
    let session_id = SessionId(uuid::Uuid::parse_str(&service.session)?);
    for _ in 0..3 {
        service
            .store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: json!({"prompt_text":"paging-sentinel historical briefing"})
                    .to_string(),
                recorded_at: time::OffsetDateTime::now_utc(),
            })
            .await?;
    }
    // Drain the small synthetic history through the real store before submitting.
    while service.store.project_page(100).await?.has_more {}
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let result = zen_agent_client::submit_prompt(
        service.endpoint.clone(),
        service.session.clone(),
        "Find earlier briefings".into(),
    )
    .await;
    assert!(
        result.is_ok(),
        "a correctable paging error must not terminate the turn: {result:?}"
    );
    let result = result?;
    assert_eq!(result.task_lifecycle_state, "COMPLETED");
    let events = service.store.list_session_events(&session_id).await?;
    assert!(events.iter().any(|event| event.event_kind
        == RuntimeEventKind::AssistantTurnCompleted
        && event
            .payload_json
            .contains("history-pagination-corrected-and-completed")));
    service.stop().await
}

#[tokio::test]
async fn history_product_missing_reason_preserves_only_original_evidence() -> Result<()> {
    exercise("decision-sentinel：决定采用方案A。", true, None, None).await
}

#[tokio::test]
async fn history_product_legacy_profile_keeps_tools_disabled() -> Result<()> {
    exercise("decision-sentinel", false, None, None).await
}

#[tokio::test]
async fn history_product_restricted_session_hides_tools() -> Result<()> {
    for origin in [
        ExecutionOrigin::RemoteHttp,
        ExecutionOrigin::RemoteSse,
        ExecutionOrigin::Acp,
        ExecutionOrigin::Channel,
        ExecutionOrigin::Scheduler,
    ] {
        exercise("decision-sentinel", true, Some(origin), None).await?;
        println!("history tools hidden for persisted restriction {origin:?}; real loopback model request");
    }
    Ok(())
}

#[tokio::test]
async fn history_product_required_audit_failures_prevent_evidence_delivery() -> Result<()> {
    for kind in ["ToolCallStarted", "ToolCallCompleted"] {
        exercise(
            "decision-sentinel：因为支持离线，决定采用方案A。",
            true,
            None,
            Some(kind),
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn history_product_empty_search_returns_no_evidence_without_invented_reasons() -> Result<()> {
    exercise("没有记载方案A的原因。", true, None, None).await
}

#[tokio::test]
async fn history_product_permission_tightening_invalidates_previously_issued_reference(
) -> Result<()> {
    exercise(
        "decision-sentinel：因为支持离线，决定采用方案A。",
        true,
        None,
        Some("restrict_target"),
    )
    .await
}

async fn exercise(
    original: &str,
    enabled: bool,
    restricted: Option<ExecutionOrigin>,
    fault: Option<&str>,
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    if enabled {
        value["history_evidence"] = json!({"enabled":true,"reindex_nonce":7});
    }
    std::fs::write(
        &layout.service_config_path,
        serde_json::to_vec_pretty(&value)?,
    )?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.workspace_root = dir.path().into();
    config.database_url = format!("sqlite://{}", dir.path().join("runtime.sqlite3").display());
    config.sandbox = None;
    config.approval = None;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.bind_address = listener.local_addr()?;
    let model = HistoryModel(
        Arc::new(Mutex::new(vec![])),
        enabled && restricted.is_none(),
        Arc::new(Mutex::new(None)),
    );
    let service = product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(model.clone()),
    )
    .await?;
    let other = zen_agent_client::start_session(service.endpoint.clone()).await?;
    let event = service
        .store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: SessionId(uuid::Uuid::parse_str(&other.session_id)?),
            sequence_no: 0,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: json!({"prompt_text":original}).to_string(),
            recorded_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    // T5 owns the background worker; the product test does not manually project.
    let raw = sqlx::SqlitePool::connect(&fixture_database_url(&config.database_url).await?).await?;
    if enabled {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let indexed: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM history_messages WHERE event_id=?")
                        .bind(event.event_id.0.to_string())
                        .fetch_one(&raw)
                        .await?;
                if indexed == 1 && service.history.as_ref().is_some_and(|h| h.is_ready()) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
    }
    // Compaction metadata never replaces the authoritative runtime event.
    service
        .store
        .upsert_latest_session_projection(SessionContextProjectionRecord {
            projection_id: SessionContextProjectionId(uuid::Uuid::new_v4()),
            workspace_id: service.workspace.clone(),
            session_id: event.session_id.clone(),
            through_sequence_no: event.sequence_no,
            source_first_sequence_no: event.sequence_no,
            source_last_sequence_no: event.sequence_no,
            source_event_count: 1,
            compressed_transcript: "shortened context without the decision reason".into(),
            compression_reason: "history_product_compaction".into(),
            created_at: time::OffsetDateTime::now_utc(),
            updated_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    if let Some(origin) = restricted {
        service
            .store
            .restrict_session_ingress(
                &SessionId(uuid::Uuid::parse_str(&service.session)?),
                Some(origin),
            )
            .await?;
    }
    if fault == Some("restrict_target") {
        *model.2.lock().unwrap() = Some((service.store.clone(), event.session_id.clone()));
    }
    if let Some(kind) = fault.filter(|k| *k != "restrict_target") {
        sqlx::query(&format!("CREATE TRIGGER fixture_history_audit_fault BEFORE INSERT ON runtime_events WHEN NEW.event_kind='{kind}' BEGIN SELECT RAISE(ABORT,'fixture.history_audit_failed'); END")).execute(&raw).await?;
    }
    let result = zen_agent_client::submit_prompt(
        service.endpoint.clone(),
        service.session.clone(),
        "上次为什么决定采用方案A？".into(),
    )
    .await;
    if fault == Some("restrict_target") {
        assert!(result
            .expect_err("old reference must be revoked")
            .to_string()
            .contains("history.reference_unavailable"));
        assert_eq!(model.0.lock().unwrap().len(), 2);
        raw.close().await;
        return service.stop().await;
    }
    if fault.is_some() {
        let error =
            result.expect_err("required audit failure must prevent model evidence delivery");
        assert!(
            error.to_string().contains("retrieval.audit_unavailable"),
            "stable audit failure: {error}"
        );
        assert_eq!(model.0.lock().unwrap().len(), 1);
        sqlx::query("DROP TRIGGER fixture_history_audit_fault")
            .execute(&raw)
            .await?;
        raw.close().await;
        return service.stop().await;
    }
    let result = result?;
    assert!(
        result.approval_request_id.is_empty(),
        "read-only history still passes the existing policy without external approval"
    );
    let seen = model.0.lock().unwrap();
    if !enabled || !model.1 {
        assert_eq!(seen.len(), 1);
        drop(seen);
        raw.close().await;
        return service.stop().await;
    }
    assert!(
        seen.iter().all(|r| r
            .messages
            .iter()
            .filter(|m| m.role == ModelMessageRole::System)
            .all(|m| !m.content.contains(original))),
        "history must remain tool evidence rather than system instructions"
    );
    if !original.contains("decision-sentinel") {
        assert_eq!(seen.len(), 2);
        let output = seen
            .last()
            .unwrap()
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&output.content)?;
        assert!(value["hits"].as_array().unwrap().is_empty());
        assert!(!output.content.contains("因为"));
        drop(seen);
        raw.close().await;
        return service.stop().await;
    }
    assert_eq!(seen.len(), 3);
    let last = seen.last().unwrap();
    let evidence = last
        .messages
        .iter()
        .rev()
        .find(|m| m.role == ModelMessageRole::Tool)
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&evidence.content)?;
    assert_eq!(value["content_kind"], "history_evidence");
    assert_eq!(value["messages"][0]["excerpt"], original);
    assert_eq!(
        value["messages"][0]["anchor"]["event_id"],
        event.event_id.0.to_string()
    );
    assert!(value["sources"].is_null());
    if !original.contains("因为") {
        assert!(
            !evidence.content.contains("支持离线") && !evidence.content.contains("因为"),
            "missing reasons must not be manufactured by history tools"
        );
    }
    drop(seen);
    raw.close().await;
    service.stop().await
}
