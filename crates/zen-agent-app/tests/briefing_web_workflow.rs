#[path = "support/v0221_runtime.rs"]
mod web_fixture;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use zen_agent_adapters::{FilesystemSkillCatalog, SqliteRuntimeStateStore, TavilyWebRetrieval};
use zen_agent_app::{RuntimeBuilder, RuntimeWebRetrievalDeps};
use zen_agent_domain::*;
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelPort};

const DIGEST: &str = "# 科技简报（近24小时）\n\n1. [测试科技新闻](https://example.com/tech) — 本地测试来源摘要；来源未提供发布日期，不能确认今天发布。";

fn recipe() -> serde_json::Value {
    json!({"query":"过去24小时 科技新闻 AI 软件 开源", "topic":"news", "time_range":"day", "search_depth":"basic", "max_results":10, "max_output_bytes":16384})
}

#[derive(Clone, Default)]
struct BriefingModel(Arc<AtomicUsize>);

#[async_trait]
impl ChatModelPort for BriefingModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        assert!(request
            .tools
            .iter()
            .any(|tool| tool.name == "native.web.search"));
        assert!(
            !request
                .tools
                .iter()
                .any(|tool| tool.name == "native.shell.run"),
            "unavailable shell must not be advertised"
        );
        let outcome = match self.0.fetch_add(1, Ordering::SeqCst) {
            0 => {
                assert!(request
                    .messages
                    .iter()
                    .any(|message| message.content.contains("请给我今天的科技简报")));
                assert!(request
                    .messages
                    .iter()
                    .any(|message| message.content.contains("tech-briefing-lite")
                        && message.content.contains("native.web.search")));
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "briefing-search".into(),
                        tool_name: "native.web.search".into(),
                        arguments_json: recipe().to_string(),
                    }],
                }
            }
            1 => {
                assert!(request
                    .messages
                    .iter()
                    .any(|message| message.role == ModelMessageRole::Tool
                        && message.content.contains("https://example.com/tech")));
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(DIGEST),
                }
            }
            _ => panic!("briefing must not retry or discover tools"),
        };
        Ok(ChatCompletionResult { outcome })
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "local-script".into(),
            model: "briefing-regression".into(),
            max_context_units: Some(32_000),
            streaming_state: "unsupported".into(),
            streaming_unsupported_reason: Some("scripted".into()),
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
        }
    }
}

#[tokio::test]
async fn chinese_briefing_waits_for_approval_then_searches_once_and_persists_final() -> Result<()> {
    let input: WebSearchInput = serde_json::from_value(recipe())?;
    input.validate()?;
    let http = web_fixture::http::TavilyFixture::start(vec![
        web_fixture::http::FixtureResponse::json(
            json!({"results":[{"url":"https://example.com/tech","title":"测试科技新闻","content":"本地测试来源摘要","score":0.9}],"usage":{"credits":1}}),
        ),
    ])?;
    let pool = web_fixture::RuntimePool::ready();
    let config = web_fixture::http::config(2097152);
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    let temp = tempfile::TempDir::new()?;
    // The deployed personal skill is intentionally untracked. Exercise it when present,
    // and retain a portable, equivalent recipe for clean repository checkouts.
    let deployed = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.zen-agent/skills/tech-briefing-lite/SKILL.md");
    let skill = std::fs::read_to_string(deployed).unwrap_or_else(|_| format!("---\nname: tech-briefing-lite\ndescription: Chinese technology briefing.\nversion: 1.2.0\ncategory: content\n---\n# tech-briefing-lite\nUse native.web.search once after paid-operation approval. Without a reliable date, use 过去24小时 and heading 科技简报（近24小时）.\n```json\n{}\n```\n", recipe()));
    let skill = skill.replace("\r\n", "\n");
    let recipe_text = skill
        .split("```json\n")
        .nth(1)
        .expect("skill provides a JSON recipe")
        .split("```")
        .next()
        .unwrap();
    assert!(skill.contains("过去24小时"));
    assert!(skill.contains("科技简报（近24小时）"));
    let skill_input: WebSearchInput =
        serde_json::from_str(&recipe_text.replace("{CURRENT_LOCAL_DATE}", "过去24小时"))?;
    skill_input.validate()?;
    assert_eq!(
        serde_json::to_value(skill_input)?,
        serde_json::to_value(input)?
    );
    let package = temp.path().join("skills/tech-briefing-lite");
    std::fs::create_dir_all(&package)?;
    std::fs::write(package.join("SKILL.md"), skill)?;
    let catalog =
        FilesystemSkillCatalog::new(temp.path().join("profile"), temp.path().join("skills"));
    let database_url = format!(
        "sqlite://{}",
        temp.path()
            .join("briefing.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let model = BriefingModel::default();
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(temp.path().to_path_buf())
        .with_sqlite_runtime_state_store(store)
        .with_credential_pool(pool.clone())
        .with_web_retrieval_deps(RuntimeWebRetrievalDeps::new(config, port, pool.clone()))
        .build_with_chat_model_and_extension_catalog(model.clone(), catalog)
        .await?;
    let session = app.session().start_session().await?.session_id;
    app.attach_session_skill_direct_for_test(zen_agent_app::AttachSessionSkillDirectRequest {
        session_id: session.clone(),
        skill_name: "tech-briefing-lite".into(),
        expected_revision: 0,
        operator_source: zen_agent_app::SessionSkillOperatorSource::Api,
    })
    .await?;
    let waiting = app
        .session()
        .submit_prompt(
            session.clone(),
            "请给我今天的科技简报，简短中文并附来源链接".into(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(http.request_count(), 0);
    assert_eq!(pool.secrets.load(Ordering::SeqCst), 0);
    let approved = app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "同意本次可能收费的新闻搜索".into(),
        )
        .await?;
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(http.request_count(), 1);
    let body = &http.requests()[0].body;
    assert_eq!(body["topic"], "news");
    assert_eq!(body["time_range"], "day");
    assert_eq!(body["search_depth"], "basic");
    assert_eq!(body["max_results"], 10);
    assert_eq!(model.0.load(Ordering::SeqCst), 2);
    let calls = app.task().list_task_tool_calls(approved.task_id).await?;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].lifecycle_state, "SUCCEEDED");
    let events = app.session().list_runtime_events_after(session, 0).await?;
    assert!(events
        .iter()
        .any(|event| event.event_kind == "AssistantTurnCompleted"
            && event.payload_json.contains("科技简报")
            && event.payload_json.contains("https://example.com/tech")));
    Ok(())
}
