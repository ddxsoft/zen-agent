//! Integrated, isolated production composition. Scripted chat proves causality,
//! never independent answer quality. Embeddings use actual locked local weights.
#[path = "support/v0223_retrieval_migration.rs"]
mod migration;
#[path = "support/v0221_product_server.rs"]
#[allow(dead_code)]
mod product_server;
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Default)]
struct State {
    phase: usize,
    search: String,
    reference: String,
    history_reference: String,
    source: String,
    version: String,
    history_delivered: bool,
    file_delivered: bool,
}
#[derive(Clone, Default)]
struct Script(Arc<Mutex<State>>);
#[async_trait::async_trait]
impl ChatModelPort for Script {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        for name in [
            "native.history.search",
            "native.history.read",
            "knowledge.search",
            "knowledge.fetch",
            "knowledge.feedback",
        ] {
            ensure!(
                request.tools.iter().any(|t| t.name == name),
                "missing enabled product tool {name}"
            );
        }
        let mut s = self.0.lock().unwrap();
        let output = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .transpose()?;
        let call = match s.phase {
            0 => Some((
                "native.history.search",
                json!({"query":"decision-sentinel"}),
            )),
            1 => {
                s.history_reference = output
                    .as_ref()
                    .and_then(|v| v["hits"][0]["reference"].as_str())
                    .ok_or_else(|| {
                        anyhow::anyhow!("history search did not deliver a reference: {output:?}")
                    })?
                    .into();
                Some((
                    "native.history.read",
                    json!({"reference":s.history_reference,"before":0,"after":0}),
                ))
            }
            2 => {
                s.history_delivered = request.messages.iter().any(|m| {
                    m.role == ModelMessageRole::Tool && m.content.contains("因为支持离线运行")
                });
                ensure!(
                    s.history_delivered,
                    "original history was not delivered to next model request"
                );
                Some((
                    "knowledge.search",
                    json!({"query":"知识库","backend_ids":["docs"],"top_k":1}),
                ))
            }
            3 => {
                let v = output.as_ref().unwrap();
                s.search = v["search_id"].as_str().unwrap().into();
                s.reference = v["hits"][0]["reference_id"].as_str().unwrap().into();
                Some(("knowledge.fetch", json!({"reference_id":s.reference})))
            }
            4 => {
                s.file_delivered = request.messages.iter().any(|m| {
                    m.role == ModelMessageRole::Tool && m.content.contains("完整资料必须回读原文")
                });
                ensure!(
                    s.file_delivered,
                    "fetched document was not delivered to next model request"
                );
                let r = &output.as_ref().unwrap()["citation"]["reference"];
                s.source = r["source_id"].as_str().unwrap().into();
                s.version = r["content_digest"].as_str().unwrap().into();
                Some((
                    "knowledge.feedback",
                    json!({"request_id":uuid::Uuid::new_v4().to_string(),"search_id":s.search,"source_id":s.source,"content_version":s.version,"label":"incorrect"}),
                ))
            }
            _ => None,
        };
        s.phase += 1;
        Ok(ChatCompletionResult {
            outcome: match call {
                Some((tool_name, arguments)) => ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: format!("integrated-{}", s.phase),
                        tool_name: tool_name.into(),
                        arguments_json: arguments.to_string(),
                    }],
                },
                None => ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(format!(
                        "已核对决策原文 {} 和完整资料 [source: {}]。",
                        s.history_reference, s.reference
                    )),
                },
            },
        })
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}

pub(crate) fn output(name: &str, value: &Value) -> Result<()> {
    if let Some(dir) = std::env::var_os("ZEN_V0223_QUALIFICATION_OUTPUT") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(name), serde_json::to_vec_pretty(value)?)?;
    }
    Ok(())
}

#[cfg(feature = "local-embeddings")]
#[tokio::test]
async fn product_all_three_features_real_local_model_and_rpc_tool_chain() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    std::fs::create_dir_all(layout.profile_dir.join("knowledge"))?;
    std::fs::create_dir_all(dir.path().join("docs"))?;
    std::fs::write(
        dir.path().join("docs/guide.md"),
        "知识库的完整资料必须回读原文。",
    )?;
    std::fs::write(layout.profile_dir.join("knowledge/docs.toml"), "backend_id = \"docs\"\ndisplay_name = \"Docs\"\nadapter_kind = \"filesystem\"\nroot = \"docs\"\nprompt_retrieval = \"disabled\"\n")?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.workspace_root = dir.path().into();
    config.database_url = format!("sqlite://{}", dir.path().join("runtime.sqlite").display());
    config.sandbox = None;
    config.approval = None;
    config.history_evidence.enabled = true;
    config.knowledge_feedback.enabled = true;
    config.semantic_memory = zen_agent_core::SemanticMemoryConfig {
        enabled: true,
        artifact_dir: std::path::PathBuf::from(std::env::var("ZEN_V0223_MODEL_DIR")?),
        identity_manifest: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/embeddings/v0.22.3/model-lock.json"),
        rebuild_nonce: 9,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.bind_address = listener.local_addr()?;
    let model = Script::default();
    let service = product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(model.clone()),
    )
    .await?;
    ensure!(
        service.semantic.is_some() && service.history.is_some(),
        "all enabled workers required"
    );
    let result = async {
        let now = OffsetDateTime::now_utc();
        let old_session = SessionId(uuid::Uuid::new_v4());
        service.store.create_session(SessionRecord {owner_id: zen_agent_domain::UserId::local_single_user(), project_id: None, repository_binding_id: None, repository_binding_version: None, base_sha: None, head_branch: None, session_id:old_session.clone(),workspace_id:service.workspace.clone(),authorization_root:dir.path().into(),working_directory:dir.path().into(),lifecycle_state:SessionLifecycleState::Idle,created_at:now,updated_at:now}).await?;
        let decision_id = RuntimeEventId(uuid::Uuid::new_v4());
        service.store.append_event(RuntimeEventRecord {event_id:decision_id.clone(),session_id:old_session.clone(),sequence_no:0,event_kind:RuntimeEventKind::UserPromptSubmitted,payload_json:json!({"prompt_text":"decision-sentinel：因为支持离线运行，决定采用方案A。"}).to_string(),recorded_at:now}).await?;
        service.store.create_memory(MemoryRecord::new_workspace(service.workspace.clone(),"偏好".into(),"优先核对原文，再给出简短回答。".into(),now)).await?;
        // Request the same normal background build path; do not bypass quality admissions.
        service.app.memory().inspect_memory_quality(&service.workspace).await?;
        let current_session = SessionId(uuid::Uuid::parse_str(&service.session)?);
        let history_scope = HistoryAccessScope {
            owner: RetrievalOwner {
        user_id: zen_agent_domain::UserId::local_single_user(), project_id: None,
                workspace_id: service.workspace.clone(),
                session_id: current_session.clone(),
                task_id: "product-fixture-readiness".into(),
                turn_id: "product-fixture-readiness".into(),
                authorization_digest: "isolated-fixture".into(),
            },
            allowed_session_ids: vec![current_session, old_session],
        };
        let history_query: HistorySearch = serde_json::from_value(json!({"query":"decision-sentinel"}))?;
        let deadline = Instant::now() + Duration::from_secs(90);
        let active = loop {
            if let Some(g) = service.store.active(&SemanticPartition::workspace(&service.workspace)?).await? {
                if g.complete && g.vector_count >= 1 && service.store.index_ready().await? {
                    // An active empty generation can precede this fixture's append.
                    // Await the real background projector, without projecting here
                    // or treating index readiness as evidence delivery.
                    let page = service.store.search(&history_scope, &history_query).await?;
                    if page.complete && page.hits.iter().any(|h| h.anchor.event_id == decision_id) {
                        break g;
                    }
                }
            }
            ensure!(Instant::now() < deadline, "actual semantic/history readiness deadline");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let submitted = zen_agent_client::submit_prompt(service.endpoint.clone(),service.session.clone(),"核对上次决策和知识库资料".into()).await?;
        ensure!(!submitted.approval_request_id.is_empty(), "feedback write must retain original approval");
        zen_agent_client::respond_approval(service.endpoint.clone(),submitted.approval_request_id,"approve".into(),"临时验收资料的观察写入".into(),false).await?;
        let input = {
            let s = model.0.lock().unwrap();
            ensure!(s.history_delivered && s.file_delivered && s.phase == 6, "incomplete model/tool chain");
            zen_agent_client::RecordKnowledgeFeedbackCommand { session_id:service.session.clone(),request_id:uuid::Uuid::new_v4().to_string(),search_id:s.search.clone(),source_id:Some(s.source.clone()),content_version:Some(s.version.clone()),label:"useful".into() }
        };
        let receipt = zen_agent_client::record_knowledge_feedback(service.endpoint.clone(),input).await?;
        ensure!(receipt.stored, "user feedback not persisted");
        let report = zen_agent_client::get_knowledge_usage(service.endpoint.clone(),service.session.clone(),7).await?;
        ensure!(report.agent_observations == 1 && report.user_useful == 1 && report.cited == 1 && report.consumed >= 1, "independent origins or consumption/citation missing: {report:?}");
        output("product.json", &json!({"passed":true,"actual_embedding":true,"semantic_vector_count":active.vector_count,"history_original_delivered":true,"file_original_delivered":true,"model_calls":6,"feedback_write_approved":true,"agent_observations":report.agent_observations,"user_useful":report.user_useful,"consumed":report.consumed,"cited":report.cited,"chat_model":"deterministic local script; causal flow only, not answer quality","semantic_admission":"unchanged production gates; index readiness does not grant semantic recall admission"}))?;
        Ok::<_,anyhow::Error>(())
    }.await;
    service.stop().await?;
    result
}
