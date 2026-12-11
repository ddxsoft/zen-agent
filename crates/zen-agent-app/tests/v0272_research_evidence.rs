use serde_json::json;
use zen_agent_app::retrieval_test_support::verify_research_report_for_fixture;

#[path = "support/v0221_runtime.rs"]
mod web_fixture;

#[test]
fn citations_require_exact_utf8_ranges_and_current_visible_bytes() {
    let evidence = [("source-a", "https://a.example.com/", "北京时间 08:00")];
    let draft = |start_byte, end_byte, quote| {
        json!({
            "claims":[{"claim_id":"time", "text":"The report gives a local time.", "citations":[
                {"evidence_id":"source-a","start_byte":start_byte,"end_byte":end_byte,"quote":quote}
            ]}],
            "conflicts":[],
            "gaps":[]
        })
        .to_string()
    };
    let valid = draft(0, 12, "北京时间");
    let report = verify_research_report_for_fixture(&valid, &evidence).unwrap();
    assert!(report.contains("https://a.example.com/"));
    assert!(report.contains("北京时间"));
    for invalid in [
        draft(1, 12, "北京时间"),
        draft(0, 12, "Beijing"),
        draft(12, 12, ""),
    ] {
        assert!(verify_research_report_for_fixture(&invalid, &evidence).is_err());
    }
    assert!(verify_research_report_for_fixture(&valid, &[]).is_err());
    assert!(verify_research_report_for_fixture(
        &valid,
        &[("source-b", evidence[0].1, evidence[0].2)]
    )
    .is_err());
}

#[test]
fn disagreements_preserve_both_urls_and_reject_repeated_source_aliases() {
    let draft = json!({
        "claims":[],
        "conflicts":[{"text":"The schedules disagree on the cutoff date.", "citations":[
            {"evidence_id":"early","start_byte":0,"end_byte":4,"quote":"2026"},
            {"evidence_id":"late","start_byte":0,"end_byte":4,"quote":"2027"}
        ]}],
        "gaps":[]
    })
    .to_string();
    let earlier = ("early", "https://early.example.com/", "2026");
    let later = ("late", "https://late.example.com/", "2027");
    let output = verify_research_report_for_fixture(&draft, &[earlier, later]).unwrap();
    assert!(output.contains("2026") && output.contains("2027"));
    assert!(output.contains(earlier.1) && output.contains(later.1));
    assert!(
        verify_research_report_for_fixture(&draft, &[earlier, (later.0, earlier.1, later.2)])
            .is_err()
    );
}

#[derive(Clone, Default)]
struct StreamedResearch(std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl zen_agent_ports::ChatModelPort for StreamedResearch {
    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        zen_agent_ports::ChatModelCapabilityMetadata {
            provider: "loopback".into(),
            model: "streamed-research-fixture".into(),
            streaming_state: "supported".into(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }

    async fn complete(
        &self,
        _: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        panic!("research fixture expects streaming");
    }

    async fn stream(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_ports::ChatModelStream> {
        use std::sync::atomic::Ordering;
        use zen_agent_domain::{ChatModelStreamEvent, ModelMessageRole, ModelToolCall};
        let step = self.0.fetch_add(1, Ordering::SeqCst);
        let event = match step {
            0 | 1 => {
                let (name, arguments) = if step == 0 {
                    ("native.web.search", json!({"query":"time reference"}))
                } else {
                    (
                        "native.web.fetch",
                        json!({"urls":["https://docs.rs/guide"],"focus":{"query":"What time is reported?"}}),
                    )
                };
                ChatModelStreamEvent::ToolCallsReady {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: format!("research-{step}"),
                        tool_name: name.into(),
                        arguments_json: arguments.to_string(),
                    }],
                }
            }
            2 | 3 => {
                if step == 3 {
                    assert!(
                        request.tools.is_empty(),
                        "citation repair is a no-tool step"
                    );
                }
                let output = request
                    .messages
                    .iter()
                    .filter(|message| message.role == ModelMessageRole::Tool)
                    .filter_map(|message| {
                        serde_json::from_str::<serde_json::Value>(&message.content).ok()
                    })
                    .find(|output| output["pages"][0]["evidence_id"].is_string())
                    .expect("the guarded extract must deliver its evidence with the page");
                let id = output["pages"][0]["evidence_id"].as_str().unwrap();
                let quote = if step == 2 {
                    "UNVERIFIED_DRAFT_MARKER"
                } else {
                    "北京时间"
                };
                ChatModelStreamEvent::AssistantTextDelta {
                    delta: json!({"claims":[{"claim_id":"time", "text":"来源使用北京时间。", "citations":[
                        {"evidence_id":id,"start_byte":0,"end_byte":12,"quote":quote}
                    ]}],"conflicts":[],"gaps":[]}).to_string(),
                }
            }
            _ => panic!("only one citation repair is allowed"),
        };
        Ok(Box::pin(tokio_stream::iter([
            Ok(ChatModelStreamEvent::ThinkingDelta {
                delta: "UNVERIFIED_THINKING_MARKER".into(),
            }),
            Ok(event),
        ])))
    }
}

#[tokio::test]
async fn streamed_draft_is_invisible_until_same_task_extraction_verifies() -> anyhow::Result<()> {
    use std::sync::Arc;
    use zen_agent_adapters::{
        FilesystemSkillCatalog, SqliteRuntimeStateStore, TavilyWebRetrieval, ValidatedWebConfig,
    };
    use zen_agent_app::{RuntimeBuilder, RuntimeWebRetrievalDeps};

    let directory = tempfile::tempdir()?;
    let package = directory.path().join("skills/web-research");
    std::fs::create_dir_all(&package)?;
    std::fs::write(
        package.join("SKILL.md"),
        include_str!("../../../examples/skills/web-research/SKILL.md"),
    )?;
    let catalog = FilesystemSkillCatalog::new(
        directory.path().join("profile"),
        directory.path().join("skills"),
    );
    let database = format!(
        "sqlite://{}",
        directory.path().join("runtime.sqlite3").display()
    )
    .replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect(&database).await?;
    let http = web_fixture::http::TavilyFixture::start(vec![
        web_fixture::search_response(),
        web_fixture::http::FixtureResponse::json(json!({
            "results":[{"url":"https://docs.rs/guide","raw_content":"北京时间 08:00"}],
            "failed_results": [], "usage":{"credits":1}
        })),
    ])?;
    let pool = web_fixture::RuntimePool::ready();
    let mut profile = web_fixture::http::config(2097152).profile().clone();
    profile.research_workflow_enabled = true;
    let config = ValidatedWebConfig::try_from(&profile)?;
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    let builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database)
        .with_workspace_root(directory.path().to_path_buf())
        .with_sqlite_runtime_state_store(store)
        .with_credential_pool(pool.clone())
        .with_web_retrieval_deps(RuntimeWebRetrievalDeps::new(config, port, pool));
    let (builder, _) = builder.with_in_memory_policy_approval_for_test().await?;
    let app = builder
        .build_with_chat_model_and_extension_catalog(StreamedResearch::default(), catalog)
        .await?;
    let session = app.session().start_session().await?.session_id;
    let waiting = app
        .session()
        .submit_prompt_with_skills(
            session.clone(),
            "核对来源里的时间。".into(),
            vec!["web-research".into()],
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(http.request_count(), 0);
    let search_request = waiting.approval_request_id.unwrap();
    let search = app
        .task()
        .respond_approval(search_request.clone(), "approve".into(), "fixture".into())
        .await?;
    assert_eq!(search.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(http.request_count(), 1);
    let events = app
        .session()
        .list_runtime_events_after(session.clone(), 0)
        .await?;
    let extract_request = events
        .iter()
        .filter(|event| event.event_kind == "ApprovalRequired")
        .filter_map(|event| {
            serde_json::from_str::<zen_agent_domain::ApprovalRequiredPayload>(&event.payload_json)
                .ok()
        })
        .find(|event| {
            event.task_id == search.task_id && event.approval_request_id != search_request
        })
        .expect("extract has a distinct approval")
        .approval_request_id;
    let reported = app
        .task()
        .respond_approval(extract_request, "approve".into(), "fixture".into())
        .await?;
    assert_eq!(reported.task_lifecycle_state, "COMPLETED");
    assert_eq!(http.request_count(), 2);
    let events = app.session().list_runtime_events_after(session, 0).await?;
    assert!(events
        .iter()
        .all(|event| !event.payload_json.contains("UNVERIFIED_")));
    let final_events: Vec<_> = events
        .iter()
        .filter(|event| event.event_kind == "AssistantDelta")
        .collect();
    assert_eq!(final_events.len(), 1);
    assert!(final_events[0]
        .payload_json
        .contains("https://docs.rs/guide"));
    assert!(final_events[0].payload_json.contains("SHA-256"));
    Ok(())
}
