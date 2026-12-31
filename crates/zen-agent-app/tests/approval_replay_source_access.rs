//! Real history grants and skill attachment, with a separate approval boundary.
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zen_agent_adapters::{FilesystemSkillCatalog, SqliteRuntimeStateStore};
use zen_agent_app::{
    AttachSessionSkillDirectRequest, RuntimeBuilder, RuntimeHistoryDeps,
    SessionSkillOperatorSource, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone, Default)]
struct Model(Arc<Mutex<Vec<ChatCompletionRequest>>>);

fn call(id: &str, name: &str, args: Value) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.into(),
        tool_name: name.into(),
        arguments_json: args.to_string(),
    }
}

fn result<'a>(request: &'a ChatCompletionRequest, id: &str) -> &'a str {
    &request
        .messages
        .iter()
        .find(|m| m.role == ModelMessageRole::Tool && m.tool_call_id.as_deref() == Some(id))
        .expect("paired result")
        .content
}

#[async_trait::async_trait]
impl ChatModelPort for Model {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut requests = self.0.lock().unwrap();
        let outcome = match requests.len() {
            0 => ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![
                    call(
                        "search",
                        "native.history.search",
                        json!({"query":"azalealedger", "limit":1}),
                    ),
                    call(
                        "skill",
                        "skill.read_reference",
                        json!({"skill_name":"garden","relative_path":"references/include.md"}),
                    ),
                ],
            },
            1 => {
                let search: Value = serde_json::from_str(result(&request, "search"))?;
                let handle = search["hits"][0]["reference"]
                    .as_str()
                    .expect("history grant");
                let cursor = search["next_cursor"].as_str().expect("next history page");
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![
                        call(
                            "read",
                            "native.history.read",
                            json!({"reference":handle,"before":0,"after":1}),
                        ),
                        call(
                            "mismatch",
                            "native.history.search",
                            json!({"query":"azalealedger","limit":2,"cursor":cursor}),
                        ),
                        call(
                            "absent",
                            "skill.read_reference",
                            json!({"skill_name":"garden","relative_path":"references/absent.md"}),
                        ),
                    ],
                }
            }
            2 | 4 => {
                if requests.len() == 2 {
                    assert!(result(&request, "search").contains("HISTORY_EXCERPT"));
                    assert!(result(&request, "read").contains("HISTORY_EXCERPT"));
                    assert!(result(&request, "read").contains("NEIGHBOR_EXCERPT"));
                    assert!(result(&request, "skill").contains("SKILL_EXCERPT"));
                    assert!(result(&request, "mismatch").contains("history.cursor_query_mismatch"));
                    assert!(result(&request, "absent").contains("skill.reference_not_allowed"));
                }
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![call(
                        "recall",
                        "memory.recall_on_demand",
                        json!({"query_text":"orchard","scopes":["USER"],"limit":5,"char_budget":4096}),
                    )],
                }
            }
            _ => ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("ack"),
            },
        };
        requests.push(request);
        Ok(ChatCompletionResult { outcome })
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(32000)
    }
}

fn local() -> Result<TrustedIngressContext> {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:9000".parse()?,
        Some("127.0.0.1:9001".parse()?),
    )
}

#[tokio::test]
async fn replay_requires_current_history_access_and_attached_skill() -> Result<()> {
    for revoke in [false, true] {
        exercise(revoke).await?;
    }
    Ok(())
}

async fn exercise(revoke: bool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let skills = root.path().join("skills");
    let package = skills.join("garden");
    std::fs::create_dir_all(package.join("references"))?;
    std::fs::write(package.join("SKILL.md"),
        "---\nname: garden\ndescription: Garden guide.\nversion: 1.0.0\ncategory: cli\n---\n\n# Garden\n")?;
    std::fs::write(package.join("references/include.md"), "SKILL_EXCERPT")?;
    let db = root.path().join("state.db");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &db,
        ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let history = RuntimeHistoryDeps::new(
        Arc::new(store.clone()),
        zen_agent_core::HistoryEvidenceConfig {
            enabled: true,
            reindex_nonce: 2,
        },
    );
    let model = Model::default();
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!("sqlite://{}", db.display()).replace('\\', "/"))
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(root.path().join("workspace"))
        .with_history_deps(history.clone())
        .with_skill_discovery_tools_enabled(true)
        .build_with_chat_model_and_extension_catalog(
            model.clone(),
            FilesystemSkillCatalog::new(root.path().join("profile"), skills),
        )
        .await?;
    let source = SessionId(Uuid::parse_str(
        &app.session().start_session().await?.session_id,
    )?);
    // The visible page fits in two excerpts. The original events together
    // exceed a search pass (256 KiB) but fit the read budget (512 KiB).
    // Both search candidates have an identical neighbor, irrespective of
    // tie-breaking, and provide a second page for the cursor mismatch case.
    let pair = [
        format!("azalealedger HISTORY_EXCERPT {}", "x".repeat(6 * 1024)),
        format!("NEIGHBOR_EXCERPT {}", "y".repeat(252 * 1024)),
    ];
    for text in pair.iter().chain(&pair) {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: source.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: json!({"prompt_text":text}).to_string(),
                recorded_at: time::OffsetDateTime::now_utc(),
            })
            .await?;
    }
    let session_id = app.session().start_session().await?.session_id;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session_id.clone(),
        skill_name: "garden".into(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    let stop = CancellationToken::new();
    let worker = tokio::spawn({
        let history = history.clone();
        let cancel = stop.clone();
        async move { history.run(cancel).await }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !history.is_ready() {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await?;
    for round in 0..if revoke { 1 } else { 2 } {
        let reply = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id: None,
                    skill_names: vec![],
                    prompt_text: "check garden".into(),
                },
                local()?,
            )
            .await?;
        assert_eq!(reply.task_lifecycle_state, "WAITING_APPROVAL");
        if revoke {
            store
                .restrict_session_ingress(&source, Some(ExecutionOrigin::Channel))
                .await?;
        }
        app.task()
            .respond_approval_from_ingress(
                reply.approval_request_id.unwrap(),
                "approve".into(),
                "once".into(),
                Default::default(),
                local()?,
            )
            .await?;
        assert_eq!(model.0.lock().unwrap().len(), 4 + 2 * round);
    }
    stop.cancel();
    worker.await??;
    let requests = model.0.lock().unwrap();
    let resumed = &requests[3];
    assert!(result(resumed, "skill").contains("SKILL_EXCERPT"));
    assert!(result(resumed, "mismatch").contains("history.cursor_query_mismatch"));
    assert!(result(resumed, "absent").contains("skill.reference_not_allowed"));
    assert_eq!(
        result(resumed, "read").contains("NEIGHBOR_EXCERPT"),
        !revoke
    );
    for id in ["search", "read"] {
        assert_eq!(result(resumed, id).contains("HISTORY_EXCERPT"), !revoke);
    }
    if revoke {
        assert!(!resumed.messages.iter().any(
            |m| m.content.contains("HISTORY_EXCERPT") || m.content.contains("NEIGHBOR_EXCERPT")
        ));
    }
    Ok(())
}
