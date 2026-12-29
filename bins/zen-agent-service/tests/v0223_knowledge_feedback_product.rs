#[path = "support/fixture_database.rs"]
mod fixture_database;
use fixture_database::fixture_database_url;
#[path = "support/v0221_product_server.rs"]
#[allow(dead_code)]
mod product_server;
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Default)]
struct State {
    phase: usize,
    search: String,
    reference: String,
    source: String,
    version: String,
    outputs: Vec<Value>,
}
#[derive(Clone)]
struct Script {
    state: Arc<Mutex<State>>,
    enabled: bool,
    forged: bool,
    observe: bool,
}
#[async_trait::async_trait]
impl ChatModelPort for Script {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        assert_eq!(
            request.tools.iter().any(|t| t.name == "knowledge.feedback"),
            self.enabled
        );
        assert_eq!(
            request
                .tools
                .iter()
                .any(|t| t.name == "knowledge.usage_report"),
            self.enabled
        );
        let mut state = self.state.lock().unwrap();
        let output = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .transpose()?;
        if let Some(v) = output.as_ref() {
            state.outputs.push(v.clone());
        }
        let cycle = if self.enabled && self.observe { 5 } else { 3 };
        let phase = state.phase % cycle;
        let call = match phase {
            0 => Some((
                "knowledge.search",
                json!({"query":"知识库","backend_ids":["docs"],"top_k":1}),
            )),
            1 => {
                let v = output.as_ref().unwrap();
                state.search = v["search_id"].as_str().unwrap_or_default().into();
                state.reference = v["hits"][0]["reference_id"].as_str().unwrap().into();
                Some(("knowledge.fetch", json!({"reference_id":state.reference})))
            }
            2 if self.enabled && self.observe => {
                let r = &output.as_ref().unwrap()["citation"]["reference"];
                state.source = r["source_id"].as_str().unwrap().into();
                state.version = r["content_digest"].as_str().unwrap().into();
                let mut v = json!({"request_id":uuid::Uuid::new_v4().to_string(),"search_id":state.search,"source_id":state.source,"content_version":state.version,"label":"incorrect"});
                if self.forged {
                    v["origin"] = json!("UserFeedback");
                }
                Some(("knowledge.feedback", v))
            }
            3 => Some(("knowledge.usage_report", json!({"days":7}))),
            _ => None,
        };
        state.phase += 1;
        Ok(ChatCompletionResult {
            outcome: match call {
                Some((tool_name, input)) => ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: format!("feedback-call-{}", state.phase),
                        tool_name: tool_name.into(),
                        arguments_json: input.to_string(),
                    }],
                },
                None => ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(format!(
                        "已读取资料 [source: {}]。",
                        state.reference
                    )),
                },
            },
        })
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}
struct Fixture {
    _dir: tempfile::TempDir,
    service: product_server::OwnedProductService,
    model: Script,
    url: String,
}
impl Fixture {
    async fn start(enabled: bool, forged: bool) -> Result<Self> {
        Self::start_mode(enabled, forged, true).await
    }
    async fn start_mode(enabled: bool, forged: bool, observe: bool) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
        std::fs::create_dir_all(layout.profile_dir.join("knowledge"))?;
        std::fs::create_dir_all(dir.path().join("docs"))?;
        std::fs::write(
            dir.path().join("docs/guide.md"),
            "知识库的真实中文来源，第一版指南。",
        )?;
        std::fs::write(layout.profile_dir.join("knowledge/docs.toml"),"backend_id = \"docs\"\ndisplay_name = \"Docs\"\nadapter_kind = \"filesystem\"\nroot = \"docs\"\nprompt_retrieval = \"disabled\"\n")?;
        let mut value: Value =
            serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
        value["knowledge_feedback"] = json!({"enabled":enabled,"retention_days":30});
        std::fs::write(&layout.service_config_path, serde_json::to_vec(&value)?)?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        config.workspace_root = dir.path().into();
        config.database_url = format!("sqlite://{}", dir.path().join("runtime.sqlite3").display());
        config.sandbox = None;
        config.approval = None;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        config.bind_address = listener.local_addr()?;
        let model = Script {
            state: Default::default(),
            enabled,
            forged,
            observe,
        };
        let service = product_server::OwnedProductService::start(
            &config,
            listener,
            None,
            Arc::new(model.clone()),
        )
        .await?;
        Ok(Self {
            _dir: dir,
            service,
            model,
            url: config.database_url,
        })
    }
    async fn submit(&self) -> Result<()> {
        let result = zen_agent_client::submit_prompt(
            self.service.endpoint.clone(),
            self.service.session.clone(),
            "核对知识库".into(),
        )
        .await?;
        if !result.approval_request_id.is_empty() {
            zen_agent_client::respond_approval(
                self.service.endpoint.clone(),
                result.approval_request_id,
                "approve".into(),
                "批准本次观察写入".into(),
                false,
            )
            .await?;
        }
        Ok(())
    }
    fn input(&self, label: &str) -> zen_agent_client::RecordKnowledgeFeedbackCommand {
        let s = self.model.state.lock().unwrap();
        zen_agent_client::RecordKnowledgeFeedbackCommand {
            session_id: self.service.session.clone(),
            request_id: uuid::Uuid::new_v4().to_string(),
            search_id: s.search.clone(),
            source_id: Some(s.source.clone()),
            content_version: Some(s.version.clone()),
            label: label.into(),
        }
    }
    async fn report(&self) -> Result<zen_agent_client::KnowledgeUsageSnapshot> {
        Ok(zen_agent_client::get_knowledge_usage(
            self.service.endpoint.clone(),
            self.service.session.clone(),
            7,
        )
        .await?)
    }
}

#[tokio::test]
async fn actual_model_observation_and_local_user_feedback_remain_separate_across_versions(
) -> Result<()> {
    let f = Fixture::start(true, false).await?;
    f.submit().await?;
    let initial = f.report().await?;
    assert!(initial.consumed >= 1);
    assert_eq!(initial.cited, 1);
    assert_eq!((initial.agent_observations, initial.user_incorrect), (1, 0));
    let input = f.input("incorrect");
    let old_version = input.content_version.clone();
    let receipt =
        zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(), input.clone())
            .await?;
    assert!(receipt.stored);
    assert_eq!(
        receipt,
        zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(), input).await?
    );
    assert_eq!(f.report().await?.user_incorrect, 1);
    std::fs::write(
        f._dir.path().join("docs/guide.md"),
        "知识库的真实中文来源，第二版更新指南。",
    )?;
    f.submit().await?;
    let newer = f.report().await?;
    assert_ne!(f.input("outdated").content_version, old_version);
    let current = f.input("outdated").content_version;
    assert_eq!(
        newer
            .sources
            .iter()
            .find(|s| s.content_version == current)
            .unwrap()
            .user_incorrect,
        0
    );
    assert_eq!(
        newer
            .sources
            .iter()
            .find(|s| s.content_version == old_version)
            .unwrap()
            .user_incorrect,
        1
    );
    assert!(!serde_json::to_string(&newer)?.contains("第一版指南"));
    f.service.stop().await
}

#[tokio::test]
async fn model_cannot_forge_user_origin_and_cross_session_user_feedback_is_rejected() -> Result<()>
{
    let f = Fixture::start(true, true).await?;
    assert!(f.submit().await.is_err());
    assert_eq!(
        (
            f.report().await?.agent_observations,
            f.report().await?.user_incorrect
        ),
        (0, 0)
    );
    let other = zen_agent_client::start_session(f.service.endpoint.clone()).await?;
    let mut input = f.input("incorrect");
    input.session_id = other.session_id;
    let error = zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(), input)
        .await
        .unwrap_err();
    assert!(
        matches!(error,zen_agent_client::ClientError::RpcFailed {code,..} if code=="NOT_FOUND")
    );
    f.service.stop().await
}

#[tokio::test]
async fn disabled_feedback_collects_nothing_and_explicit_entries_return_error() -> Result<()> {
    let f = Fixture::start(false, false).await?;
    f.submit().await?;
    assert!(
        matches!(f.report().await.unwrap_err().downcast_ref::<zen_agent_client::ClientError>(),Some(zen_agent_client::ClientError::RpcFailed {code,..}) if code=="FAILED_PRECONDITION")
    );
    let r = f
        .service
        .store
        .usage(&KnowledgeUsageQuery {
            workspace_id: f.service.workspace.clone(),
            days: 7,
        })
        .await?;
    assert_eq!(
        (r.searches, r.agent_observations, r.user_incorrect),
        (0, 0, 0)
    );
    let mut input = f.input("useful");
    input.search_id = "missing".into();
    input.source_id = None;
    input.content_version = None;
    assert!(
        zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(), input)
            .await
            .is_err()
    );
    f.service.stop().await
}

#[tokio::test]
async fn failed_diagnostics_preserve_retrieval_and_final_answer_with_visible_drops() -> Result<()> {
    let f = Fixture::start_mode(true, false, false).await?;
    let raw = sqlx::SqlitePool::connect(&fixture_database_url(&f.url).await?).await?;
    sqlx::query("CREATE TRIGGER fixture_diagnostic_failure BEFORE INSERT ON knowledge_use_events BEGIN SELECT RAISE(ABORT,'fixture full disk'); END").execute(&raw).await?;
    f.submit().await?;
    let report = f.report().await?;
    assert_eq!(report.searches, 0);
    assert!(report.dropped_count > 0);
    assert!(f
        .model
        .state
        .lock()
        .unwrap()
        .outputs
        .iter()
        .any(|v| v["content"]
            .as_str()
            .is_some_and(|s| s.contains("第一版指南"))));
    let mut input = f.input("useful");
    input.source_id = None;
    input.content_version = None;
    assert!(
        zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(), input)
            .await
            .is_err()
    );
    f.service.stop().await
}

#[tokio::test]
async fn user_rpc_checks_version_idempotency_and_current_session_authority() -> Result<()> {
    let f = Fixture::start(true, false).await?;
    f.submit().await?;
    let input = f.input("incorrect");
    let mut wrong = input.clone();
    wrong.content_version = Some("different-version".into());
    assert!(
        matches!(zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(),wrong).await.unwrap_err(),zen_agent_client::ClientError::RpcFailed{code,..} if code=="NOT_FOUND")
    );
    zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(), input.clone()).await?;
    let mut conflict = input;
    conflict.label = "outdated".into();
    assert!(
        matches!(zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(),conflict).await.unwrap_err(),zen_agent_client::ClientError::RpcFailed{code,..} if code=="ALREADY_EXISTS")
    );
    let id = SessionId(uuid::Uuid::parse_str(&f.service.session)?);
    let original = f.service.store.get_session(&id).await?.unwrap();
    let raw = sqlx::SqlitePool::connect(&fixture_database_url(&f.url).await?).await?;
    for change_root in [true, false] {
        let mut changed = original.clone();
        if change_root {
            changed.authorization_root = f._dir.path().join("different-authorization-root");
            f.service.store.update_session(changed).await?;
        } else {
            changed.workspace_id = "different-workspace".into();
            let error = f.service.store.update_session(changed).await.unwrap_err();
            assert_eq!(error.to_string(), "session.ownership_immutable_or_not_found");
            // Simulate out-of-band drift to exercise the RPC's independent authority check.
            let result = sqlx::query("UPDATE sessions SET workspace_id=? WHERE session_id=?")
                .bind("different-workspace")
                .bind(&f.service.session)
                .execute(&raw)
                .await?;
            assert_eq!(result.rows_affected(), 1);
        }
        assert!(matches!(
            zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(),f.input("useful")).await.unwrap_err(),
            zen_agent_client::ClientError::RpcFailed{code,..} if code=="PERMISSION_DENIED"
        ));
        if !change_root {
            sqlx::query("UPDATE sessions SET workspace_id=? WHERE session_id=?")
                .bind(&original.workspace_id)
                .bind(&f.service.session)
                .execute(&raw)
                .await?;
        }
        f.service.store.update_session(original.clone()).await?;
    }
    f.service
        .store
        .restrict_session_ingress(&id, Some(ExecutionOrigin::RemoteHttp))
        .await?;
    assert!(
        matches!(zen_agent_client::record_knowledge_feedback(f.service.endpoint.clone(),f.input("useful")).await.unwrap_err(),zen_agent_client::ClientError::RpcFailed{code,..} if code=="PERMISSION_DENIED")
    );
    assert!(f.report().await.is_err());
    f.service.stop().await
}

#[tokio::test]
async fn explicit_write_failure_returns_error_without_adding_feedback_rows() -> Result<()> {
    let f = Fixture::start(true, false).await?;
    f.submit().await?;
    let raw = sqlx::SqlitePool::connect(&fixture_database_url(&f.url).await?).await?;
    sqlx::query("CREATE TRIGGER fixture_feedback_write_failure BEFORE INSERT ON knowledge_feedback BEGIN SELECT RAISE(ABORT,'fixture full disk'); END").execute(&raw).await?;
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_feedback")
        .fetch_one(&raw)
        .await?;
    assert!(zen_agent_client::record_knowledge_feedback(
        f.service.endpoint.clone(),
        f.input("incorrect")
    )
    .await
    .is_err());
    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_feedback")
        .fetch_one(&raw)
        .await?;
    assert_eq!(before, after);
    assert!(f.submit().await.is_err()); // retrieval succeeds; explicit agent feedback fails
    assert!(f.report().await?.fetched >= 2);
    f.service.stop().await
}
