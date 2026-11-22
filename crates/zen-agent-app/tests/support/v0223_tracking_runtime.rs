use super::*;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision, KnowledgeTrustTier,
    RuntimeBuilder, RuntimeKnowledgeDeps,
};

struct Allow;
impl KnowledgeHitPolicy for Allow {
    fn evaluate(
        &self,
        _: &KnowledgeBackendDescriptor,
        _: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Reviewed,
        }
    }
    fn authorize_reference(
        &self,
        _: &KnowledgeBackendDescriptor,
        _: &KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Reviewed,
        }
    }
}
#[derive(Clone)]
pub struct Script {
    pub paused: Arc<std::sync::atomic::AtomicBool>,
    pub entered: Arc<tokio::sync::Notify>,
    pub stream_failure: Arc<std::sync::atomic::AtomicBool>,
    pub mutations: Arc<Mutex<Vec<(std::path::PathBuf, bool)>>>,
    pub retry_once: Arc<std::sync::atomic::AtomicBool>,
    pub state: Arc<Mutex<(u8, String, Vec<ChatCompletionRequest>)>>,
    pub citation: bool,
    pub fail: bool,
    pub streaming: bool,
}
impl Script {
    pub fn new(citation: bool, fail: bool, streaming: bool) -> Self {
        Self {
            paused: Default::default(),
            entered: Default::default(),
            stream_failure: Default::default(),
            mutations: Default::default(),
            retry_once: Default::default(),
            state: Default::default(),
            citation,
            fail,
            streaming,
        }
    }
}
#[async_trait::async_trait]
impl ChatModelPort for Script {
    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        if self.paused.load(std::sync::atomic::Ordering::SeqCst)
            && request.messages.iter().any(|m| {
                m.role == ModelMessageRole::Tool
                    && m.tool_name.as_deref() == Some("knowledge.fetch")
            })
        {
            self.entered.notify_one();
            return std::future::pending().await;
        }
        let mut s = self.state.lock().unwrap();
        let last = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<serde_json::Value>(&m.content))
            .transpose()?;
        s.2.push(request);
        let outcome = match s.0 {
            0 => ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "provider-search".into(),
                    tool_name: "knowledge.search".into(),
                    arguments_json: r#"{"query":"知识库","backend_ids":["docs"],"top_k":1}"#.into(),
                }],
            },
            1 => {
                for (path, remove) in self.mutations.lock().unwrap().iter() {
                    if *remove {
                        std::fs::remove_file(path)?;
                    } else {
                        std::fs::write(path, "updated source body")?;
                    }
                }
                s.1 = last.unwrap()["hits"][0]["reference_id"]
                    .as_str()
                    .expect("actual search handle")
                    .to_owned();
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "provider-fetch".into(),
                        tool_name: "knowledge.fetch".into(),
                        arguments_json: serde_json::json!({"reference_id":s.1}).to_string(),
                    }],
                }
            }
            _ => {
                if self
                    .retry_once
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    return Err(NormalizedProviderError::http_status(503, None).into());
                }
                if self.fail {
                    anyhow::bail!("fixture provider failure after actual fetch");
                }
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(if self.citation {
                        format!("依据已读取指南 [source: {}]。", s.1)
                    } else {
                        "指南已读取。".into()
                    }),
                }
            }
        };
        s.0 += 1;
        Ok(ChatCompletionResult { outcome })
    }
    fn supports_streaming(&self) -> bool {
        self.streaming
    }
    async fn stream(&self, request: ChatCompletionRequest) -> Result<ChatModelStream> {
        let result = self.complete(request).await?;
        let mut events = vec![Ok(ChatModelStreamEvent::MessageStarted)];
        match result.outcome {
            ChatCompletionOutcome::ToolCalls { tool_calls } => {
                events.push(Ok(ChatModelStreamEvent::ToolCallsReady { tool_calls }))
            }
            ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                events.push(Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: assistant_message.content,
                }));
                if self
                    .stream_failure
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    events.push(Err(anyhow::anyhow!("fixture interrupted stream")));
                    return Ok(Box::pin(tokio_stream::iter(events)));
                }
            }
        }
        events.push(Ok(ChatModelStreamEvent::MessageEnded {
            finish_reason: None,
        }));
        Ok(Box::pin(tokio_stream::iter(events)))
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "tracking-script".into(),
            model: "causality".into(),
            streaming_state: if self.streaming {
                "supported"
            } else {
                "unsupported"
            }
            .into(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(131072),
        }
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}
pub async fn runtime(
    citation: bool,
    fail: bool,
    streaming: bool,
) -> Result<(
    support::RetrievalFixture,
    zen_agent_app::ZenAgentApp,
    SqliteRuntimeStateStore,
    Arc<zen_agent_app::KnowledgeUseTracker>,
    Script,
    PathBuf,
)> {
    let files = support::RetrievalFixture::filesystem().await?;
    let configured = files.temp.path().join("tracking.sqlite");
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let layout = zen_agent_adapters::migrate_approval_authority_v0200(&configured).await?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl).await?;
    let tracker = Arc::new(zen_agent_app::KnowledgeUseTracker::new(Arc::new(
        store.clone(),
    )));
    tracker.set_enabled(true).await;
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        files.registry.clone(),
        Arc::new(Allow),
    ));
    let knowledge = RuntimeKnowledgeDeps::new(
        files.registry.clone(),
        coordinator,
        [KnowledgeBackendId::new("docs")?],
    )?;
    let model = Script::new(citation, fail, streaming);
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!("sqlite://{}", configured.display()))
        .with_workspace_root(files.temp.path().to_path_buf())
        .with_sqlite_runtime_state_store(store.clone())
        .with_knowledge_deps(knowledge)
        .with_knowledge_use_tracker(tracker.clone())
        .build_with_chat_model(model.clone())
        .await?;
    Ok((files, app, store, tracker, model, layout.database_path))
}

pub async fn open_tracking_db(database_path: &Path) -> Result<sqlx::SqlitePool> {
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(database_path);
    Ok(sqlx::SqlitePool::connect_with(options).await?)
}
