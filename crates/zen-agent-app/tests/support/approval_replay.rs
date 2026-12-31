use anyhow::Result;
use async_trait::async_trait;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, FilesystemSkillCatalog, KnowledgeBackendRegistration,
    SqliteRuntimeStateStore, StaticKnowledgeBackendRegistry,
};
use zen_agent_app::{
    workspace::WorkspaceService, KnowledgeCoordinator, KnowledgeHitPolicy,
    KnowledgeHitPolicyDecision, KnowledgeTrustTier, RespondApprovalOptions, RuntimeBuilder,
    RuntimeKnowledgeDeps, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Resume {
    Ordinary,
    Interaction,
    Restart,
    History,
    CompressedHistory,
}

impl Resume {
    fn has_history(self) -> bool {
        matches!(self, Self::History | Self::CompressedHistory)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    None,
    SkillReplaced,
    EarlierSkillInvalid,
    CurrentSkillInvalid,
    BackendUnavailable,
    BindingReadError { required: bool },
    BindingTimeout { required: bool },
    HistoryBindingTimeout,
    ToolInspectionTimeout,
    UnboundProject,
    AnswerRetrievalUnavailable,
    AnswerCancelled,
    SourceRebound,
    AnswerRouteChanged,
    RestartAfterAnswer,
    RestrictedTools { revoked: bool },
    CopyRevokedArgument,
    CopyAuto,
    CopyCitation,
    CopyMetadata,
    RefreshHistory,
    AutoHistory { revoked: bool },
    MissingHistoryProof,
    MemoryOnlyRevoked,
    CallMismatch,
}

#[derive(Clone)]
struct Model {
    mode: Resume,
    restricted_tools: bool,
    copy_argument: Option<&'static str>,
    refresh_history: bool,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

fn call(id: &str, name: &str, args: &str) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.into(),
        tool_name: name.into(),
        arguments_json: args.into(),
    }
}

fn question() -> Vec<ModelToolCall> {
    vec![
        call(
            "question",
            "ask_user_question",
            r#"{"question":"Choose a format"}"#,
        ),
        call(
            "after-question",
            "memory.recall_on_demand",
            r#"{"query_text":"skipped","scopes":["WORKSPACE"],"limit":1}"#,
        ),
    ]
}

fn retrieval() -> Vec<ModelToolCall> {
    vec![
        call(
            "search",
            "knowledge.search",
            r#"{"query":"fixture-search"}"#,
        ),
        call(
            "recall",
            "memory.recall_on_demand",
            r#"{"query_text":"heronthesis","scopes":["WORKSPACE"],"limit":1,"min_score":1,"char_budget":4096}"#,
        ),
    ]
}

fn result_for<'a>(request: &'a ChatCompletionRequest, id: &str) -> &'a str {
    &request
        .messages
        .iter()
        .find(|message| message.tool_call_id.as_deref() == Some(id))
        .expect("missing tool result")
        .content
}

fn fetch(request: &ChatCompletionRequest) -> Result<ModelToolCall> {
    let output: serde_json::Value = serde_json::from_str(result_for(request, "search"))?;
    let id = output["hits"][0]["reference_id"]
        .as_str()
        .expect("expected authorized knowledge hit");
    let recall = result_for(request, "recall");
    let output: serde_json::Value = serde_json::from_str(recall)?;
    assert_eq!(
        output["reason"], "matched",
        "expected authorized memory hit"
    );
    assert!(recall.contains("MEMORY_EXCERPT"));
    Ok(call(
        "fetch",
        "knowledge.fetch",
        &serde_json::json!({"reference_id": id}).to_string(),
    ))
}

fn batch() -> Vec<ModelToolCall> {
    vec![
        call(
            "write",
            "native.fs.write",
            r#"{"path":"fixture.txt","content":"synthetic"}"#,
        ),
        call("approved", "native.shell.run", r#"{"command":"echo ok"}"#),
        call(
            "later",
            "native.fs.write",
            r#"{"path":"later.txt","content":"skipped"}"#,
        ),
        call(
            "after-approval",
            "knowledge.search",
            r#"{"query":"skipped"}"#,
        ),
    ]
}

#[async_trait]
impl ChatModelPort for Model {
    fn max_context_units(&self) -> Option<u32> {
        Some(100_000)
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("Team expected a bounded attempt")
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        let mut requests = self.requests.lock().unwrap();
        requests.push(request);
        let interaction = self.mode == Resume::Interaction;
        let step = requests
            .len()
            .saturating_sub(2 * usize::from(self.restricted_tools));
        let outcome = if step == 0 && requests.len() == 1 {
            ChatCompletionOutcome::ToolCalls {
                tool_calls: retrieval(),
            }
        } else if step == 0 {
            ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![fetch(&requests[1])?],
            }
        } else if self.mode.has_history() && step == 1 {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(history_reply(self.restricted_tools)),
            }
        } else if interaction && step == 1 {
            ChatCompletionOutcome::ToolCalls {
                tool_calls: question(),
            }
        } else if step == 1 + usize::from(interaction || self.mode.has_history())
            || (self.refresh_history && step == 3 + usize::from(interaction))
        {
            ChatCompletionOutcome::ToolCalls {
                tool_calls: {
                    let mut calls = batch();
                    if let Some(value) = self.copy_argument {
                        calls[1].arguments_json =
                            serde_json::json!({"command": format!("echo {value}")}).to_string();
                    }
                    calls
                },
            }
        } else {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(if self.refresh_history {
                    "Replied with KNOWLEDGE_CURRENT"
                } else {
                    "done"
                }),
            }
        };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(10),
                output_tokens: Some(2),
                total_tokens: Some(12),
            }),
        })
    }
}

#[derive(Default)]
struct Container {
    short_output: bool,
    calls: Mutex<Vec<String>>,
}

#[async_trait]
impl SessionContainerPort for Container {
    async fn measure_workspace(&self, _: &SessionContainerSpec) -> Result<u64> {
        Ok(0)
    }
    fn execution_identity(&self) -> Option<String> {
        Some("replay-fixture".into())
    }
    async fn ensure_running(&self, _: &SessionContainerSpec) -> Result<()> {
        Ok(())
    }
    async fn stop(&self, _: &SessionContainerSpec) -> Result<()> {
        Ok(())
    }
    async fn reconcile(&self, _: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        Ok(SessionContainerObservation::Stopped)
    }

    async fn exec(
        &self,
        _: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<SessionCommandOutput> {
        let request: ToolExecutionRequest = serde_json::from_slice(&command.stdin)?;
        self.calls.lock().unwrap().push(request.tool_name.clone());
        let output = match request.tool_name.as_str() {
            "native.fs.write" => {
                r#"{"path":"fixture.txt","bytes_written":9,"status":"WROTE_ONCE"}"#.to_owned()
            }
            "native.shell.run" => serde_json::json!({
                "exit_code": 0,
                "stdout": if self.short_output {
                    "APPROVED_ONCE\n".to_owned()
                } else {
                    format!("APPROVED_ONCE\n{}", "ordinary output line\n".repeat(80))
                },
                "stderr": "",
                "timed_out": false,
            })
            .to_string(),
            _ => anyhow::bail!("unexpected container operation"),
        };
        Ok(SessionCommandOutput {
            exit_code: 0,
            stderr: vec![],
            stdout: serde_json::to_vec(&ToolExecutionResult::succeeded(output))?,
        })
    }
}

#[derive(Default)]
struct Knowledge {
    queries: AtomicUsize,
    normalized_multiline_queries: AtomicUsize,
    fetches: AtomicUsize,
    unavailable: AtomicBool,
    refreshed: AtomicBool,
    stalled_inspections: AtomicUsize,
}

impl KnowledgeHitPolicy for Knowledge {
    fn authorize_reference(
        &self,
        _: &KnowledgeBackendDescriptor,
        _: &KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Trusted,
        }
    }

    fn evaluate(
        &self,
        _: &KnowledgeBackendDescriptor,
        _: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Trusted,
        }
    }
}

#[async_trait]
impl KnowledgeRetrieverPort for Knowledge {
    fn supports_source_scope(&self) -> bool {
        true
    }

    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        KnowledgeBackendCapabilities::new(
            true, false, false, true, true, true, true, 4096, 10, 10, 65536,
        )
    }

    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        assert_eq!(query.source_ids.len(), 1);
        self.queries.fetch_add(1, Ordering::SeqCst);
        if query.text.as_str() == "orchidledger 安装 中文" {
            self.normalized_multiline_queries
                .fetch_add(1, Ordering::SeqCst);
        }
        anyhow::ensure!(
            !self.unavailable.load(Ordering::SeqCst),
            "fixture retrieval failed"
        );
        let excerpt = match query.source_ids[0].as_str() {
            "guide" if query.text.as_str() == "fixture-search" => "SEARCH_EXCERPT",
            "guide" if self.refreshed.load(Ordering::SeqCst) => "KNOWLEDGE_REFRESHED",
            "guide" => "KNOWLEDGE_FIRST",
            "current" => "KNOWLEDGE_CURRENT",
            _ => anyhow::bail!("unexpected project source"),
        };
        KnowledgeSearchResult::new(
            vec![KnowledgeHit {
                citation: KnowledgeCitation {
                    reference: KnowledgeReference {
                        backend_id: KnowledgeBackendId::new("docs")?,
                        source_id: query.source_ids[0].clone(),
                        document_id: KnowledgeDocumentId::new(
                            if query.source_ids[0].as_str() == "guide" {
                                "PRIVATE_DOC_7"
                            } else {
                                "setup"
                            },
                        )?,
                        chunk_id: None,
                        uri: None,
                        content_digest: None,
                    },
                    title: KnowledgeTitle::new("Project guide")?,
                },
                excerpt: KnowledgeExcerpt::new(excerpt)?,
                relevance: KnowledgeRelevance::new(1, Some(900))?,
                freshness: KnowledgeFreshness { updated_at: None },
                metadata: KnowledgeMetadata::empty(),
            }],
            KnowledgeSearchDiagnostics {
                backend_request_id: None,
                state: KnowledgeSearchState::Ready,
                reason_code: KnowledgeReasonCode::SearchReady,
                message: None,
                candidate_count: 1,
                returned_count: 1,
                truncated: false,
            },
        )
    }
    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        Ok(Some(KnowledgeDocument {
            citation: KnowledgeCitation {
                reference,
                title: KnowledgeTitle::new("Project guide")?,
            },
            content: KnowledgeDocumentContent::new("FETCH_EXCERPT")?,
            content_type: None,
            freshness: KnowledgeFreshness { updated_at: None },
            // Short metadata must never match the "content" key of an unrelated write.
            metadata: KnowledgeMetadata::try_from_iter([
                ("case", "PRIVATE_CASE_7"),
                ("lang", "en"),
            ])?,
        }))
    }
}

// Only the binding lookup stalls. The actual session and project admission
// continue to use the isolated SQLite store.
struct PendingBindings(
    Arc<SqliteRuntimeStateStore>,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
);

#[async_trait]
impl TeamKnowledgeSourceBindingPort for PendingBindings {
    async fn list_project_knowledge_sources(
        &self,
        project: &ProjectId,
        user: &UserId,
        backend: &KnowledgeBackendId,
    ) -> Result<Vec<KnowledgeSourceId>> {
        if !self.2.load(Ordering::SeqCst) {
            return self
                .0
                .list_project_knowledge_sources(project, user, backend)
                .await;
        }
        self.1.fetch_add(1, Ordering::SeqCst);
        std::future::pending().await
    }
}

#[async_trait]
impl SessionStorePort for PendingBindings {
    async fn get_session_for_owner(
        &self,
        owner: &UserId,
        id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        self.0.get_session_for_owner(owner, id).await
    }
    async fn create_session(&self, _: SessionRecord) -> Result<SessionRecord> {
        unreachable!()
    }
    async fn update_session(&self, _: SessionRecord) -> Result<SessionRecord> {
        unreachable!()
    }
    async fn get_session(&self, _: &SessionId) -> Result<Option<SessionRecord>> {
        unreachable!()
    }
    async fn list_sessions(&self, _: SessionListQuery) -> Result<Vec<SessionRecord>> {
        unreachable!()
    }
    async fn session_authority_restriction(
        &self,
        _: &SessionId,
    ) -> Result<SessionAuthorityRestriction> {
        unreachable!()
    }
    async fn restrict_session_ingress(
        &self,
        _: &SessionId,
        _: Option<ExecutionOrigin>,
    ) -> Result<SessionAuthorityRestriction> {
        unreachable!()
    }
}

// Only tool grant inspection stalls on resume. Automatic prompt retrieval
// must remain available, so it can neither hide nor cause this failure.
struct StalledInspection {
    registry: Arc<StaticKnowledgeBackendRegistry>,
    knowledge: Arc<Knowledge>,
}

#[async_trait]
impl KnowledgeBackendRegistryPort for StalledInspection {
    async fn list_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        self.registry.list_descriptors(scope).await
    }

    async fn inspect_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        if self.knowledge.refreshed.load(Ordering::SeqCst) {
            self.knowledge
                .stalled_inspections
                .fetch_add(1, Ordering::SeqCst);
            std::future::pending().await
        } else {
            self.registry.inspect_descriptor(scope, id).await
        }
    }

    async fn resolve_workspace_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        self.registry.resolve_workspace_descriptors(scope).await
    }

    async fn resolve_retriever(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        self.registry.resolve_retriever(scope, id).await
    }

    async fn static_validation_errors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        self.registry.static_validation_errors(scope).await
    }
}

async fn knowledge_deps(
    knowledge: Arc<Knowledge>,
    root: &Path,
    required: bool,
    pending: Option<PendingBindings>,
    stall_inspection: bool,
) -> Result<RuntimeKnowledgeDeps> {
    let id = KnowledgeBackendId::new("docs")?;
    let descriptor = KnowledgeBackendDescriptor::new(
        id.clone(),
        KnowledgeTitle::new("Documents")?,
        KnowledgeAdapterKind::new("filesystem")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Automatic,
        },
        KnowledgeBackendLocation::FilesystemRoot(root.to_path_buf()),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        knowledge.capabilities().await?,
    )?;
    let registry = Arc::new(StaticKnowledgeBackendRegistry::new(
        vec![KnowledgeBackendRegistration {
            descriptor,
            retriever: knowledge.clone(),
        }],
        Vec::new(),
    ));
    let registry: Arc<dyn KnowledgeBackendRegistryPort> = match pending {
        None if stall_inspection => Arc::new(StalledInspection {
            registry,
            knowledge: knowledge.clone(),
        }),
        None => registry,
        Some(pending) => Arc::new(zen_agent_adapters::TeamKnowledgeRegistry::new(
            registry,
            Arc::new(pending),
        )),
    };
    let coordinator = Arc::new(KnowledgeCoordinator::new(registry.clone(), knowledge));
    RuntimeKnowledgeDeps::new(registry, coordinator, vec![id])
}

async fn seed_policy(store: &SqliteRuntimeStateStore, session: &SessionRecord) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let rule = store
        .create_memory_for_owner(
            &session.owner_id,
            MemoryRecord::new_workspace(
                session.workspace_id.clone(),
                "routing".into(),
                "RULE_A".into(),
                now,
            ),
        )
        .await?;
    let mut candidate = MemoryDepositionCandidate::new(
        session.workspace_id.clone(),
        MemoryScope::Workspace,
        MemoryDepositionKind::ToolRule,
        MemoryDepositionSource::ToolOutcome,
        format!("tool:native.fs.write:{}", rule.memory_id.0),
        rule.content,
        "repeated use".into(),
        "high".into(),
        now,
    )?;
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(rule.memory_id);
    assert_eq!(
        store
            .persist_memory_deposition_candidate(candidate)
            .await?
            .state,
        MemoryDepositionState::Accepted
    );
    Ok(())
}

fn check_policy(request: &ChatCompletionRequest, knowledge: &str) {
    let contains = |marker: &str| request.messages.iter().any(|m| m.content.contains(marker));
    assert!(
        contains("WORKSPACE TOOL RULES") && contains("RULE_A"),
        "missing accepted rule"
    );
    assert!(
        contains("SKILL_A\n- build\n- never publish"),
        "missing or incomplete approved skill"
    );
    assert!(contains(knowledge), "missing required knowledge");
    assert_eq!(
        request
            .messages
            .iter()
            .filter(|m| m.role == ModelMessageRole::User && m.content.contains("orchidledger"))
            .count(),
        1
    );
}

fn check_pairs(
    request: &ChatCompletionRequest,
    interaction: bool,
    fetched: Option<ModelToolCall>,
    revoked: bool,
    stalled: bool,
) {
    let mut expected = if interaction {
        vec![question(), batch()]
    } else {
        vec![batch()]
    };
    if let Some(fetch) = fetched {
        expected.insert(0, vec![fetch]);
        expected.insert(0, retrieval());
    }
    let mut messages = request
        .messages
        .iter()
        .filter(|m| !m.tool_calls.is_empty() || m.role == ModelMessageRole::Tool);
    for batch in expected {
        let assistant = messages.next().expect("missing provider batch");
        assert_eq!(assistant.role, ModelMessageRole::Assistant);
        assert_eq!(assistant.tool_calls.len(), batch.len());
        for (call, expected) in assistant.tool_calls.iter().zip(&batch) {
            assert_eq!(call.tool_call_id, expected.tool_call_id);
            assert_eq!(call.tool_name, expected.tool_name);
            assert!(
                serde_json::from_str::<serde_json::Value>(&call.arguments_json).unwrap()
                    == serde_json::from_str::<serde_json::Value>(&expected.arguments_json).unwrap(),
                "tool arguments changed"
            );
            let result = messages.next().expect("missing result");
            assert_eq!(result.role, ModelMessageRole::Tool);
            assert_eq!(
                result.tool_call_id.as_deref(),
                Some(call.tool_call_id.as_str())
            );
            let marker = match call.tool_call_id.as_str() {
                "search" | "fetch" if stalled => "replay.source_denied",
                "search" | "recall" | "fetch" if revoked => "replay.source_denied",
                "search" => "SEARCH_EXCERPT",
                "recall" => "MEMORY_EXCERPT",
                "fetch" => "FETCH_EXCERPT",
                "question" => "Markdown",
                "after-question" => {
                    r#"{"status":"skipped","reason_code":"interaction.batch_skipped"}"#
                }
                "after-approval" => {
                    r#"{"status":"skipped","reason_code":"approval.batch_skipped"}"#
                }
                "write" => "WROTE_ONCE",
                "approved" => "APPROVED_ONCE",
                "later" => "approval.batch_skipped",
                _ => unreachable!(),
            };
            assert!(
                if matches!(
                    call.tool_call_id.as_str(),
                    "after-question" | "after-approval"
                ) {
                    result.content == marker
                } else {
                    result.content.contains(marker)
                },
                "wrong result for {}",
                call.tool_call_id
            );
        }
    }
    assert!(
        messages.next().is_none(),
        "duplicate or unmatched provider message"
    );
}

pub async fn exercise(mode: Resume) -> Result<()> {
    exercise_changed(mode, Change::None).await
}

pub async fn check_retrieved_access(mode: Resume) -> Result<()> {
    for revoked in [false, true] {
        exercise_changed(mode, Change::RestrictedTools { revoked }).await?;
    }
    Ok(())
}

fn assert_no_excerpts(request: &ChatCompletionRequest) {
    let messages = serde_json::to_string(&(&request.messages, &request.tools)).unwrap();
    for marker in ["SEARCH_EXCERPT", "MEMORY_EXCERPT", "FETCH_EXCERPT"] {
        assert!(!messages.contains(marker), "replayed a revoked excerpt");
    }
}

fn history_reply(restricted_tools: bool) -> &'static str {
    if restricted_tools {
        "Previously read FETCH_EXCERPT"
    } else {
        "Previously read KNOWLEDGE_FIRST"
    }
}

#[tokio::test]
async fn revoked_copy_in_tool_arguments_blocks_approval() -> Result<()> {
    exercise_changed(Resume::Ordinary, Change::CopyRevokedArgument).await?;
    exercise_changed(Resume::Restart, Change::CopyRevokedArgument).await
}

#[tokio::test]
async fn refreshed_citation_id_blocks_the_side_effect() -> Result<()> {
    exercise_changed(Resume::Restart, Change::CopyCitation).await
}

#[tokio::test]
async fn refreshed_auto_copy_blocks_the_side_effect() -> Result<()> {
    for mode in [Resume::Ordinary, Resume::Restart, Resume::Interaction] {
        exercise_changed(mode, Change::CopyAuto).await?;
    }
    Ok(())
}

#[tokio::test]
async fn refreshed_metadata_copy_blocks_the_side_effect() -> Result<()> {
    exercise_changed(Resume::Restart, Change::CopyMetadata).await
}

#[tokio::test]
async fn refreshed_sources_must_be_rechecked_next_turn() -> Result<()> {
    for mode in [Resume::Ordinary, Resume::Interaction] {
        exercise_changed(mode, Change::RefreshHistory).await?;
    }
    Ok(())
}

#[tokio::test]
async fn revoked_auto_only_history_blocks_approval() -> Result<()> {
    for mode in [Resume::History, Resume::CompressedHistory] {
        for revoked in [true, false] {
            exercise_changed(mode, Change::AutoHistory { revoked }).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn revoked_memory_only_history_blocks_approval() -> Result<()> {
    exercise_changed(Resume::History, Change::MemoryOnlyRevoked).await
}

#[tokio::test]
async fn revoked_legacy_history_cannot_prove_auto_sources() -> Result<()> {
    exercise_changed(Resume::CompressedHistory, Change::MissingHistoryProof).await
}

const MULTILINE: &str = "orchidledger\r\n\t安装\t   中文";

#[tokio::test]
async fn multiline_required_retrieval_survives_approval_and_answer() -> Result<()> {
    for mode in [Resume::Ordinary, Resume::Interaction, Resume::Restart] {
        for change in [Change::None, Change::BackendUnavailable] {
            exercise_with_prompt(mode, change, MULTILINE).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn project_binding_read_error_cannot_look_unbound() -> Result<()> {
    for change in [
        Change::UnboundProject,
        Change::BindingReadError { required: false },
        Change::BindingReadError { required: true },
    ] {
        exercise_with_prompt(Resume::Ordinary, change, MULTILINE).await?;
    }
    Ok(())
}

#[tokio::test]
async fn team_binding_timeout_stops_only_required_prompt() -> Result<()> {
    for required in [false, true] {
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            exercise_with_prompt(
                Resume::Ordinary,
                Change::BindingTimeout { required },
                MULTILINE,
            ),
        )
        .await
        .expect("a stalled binding cannot hang tool discovery or prompt selection")?;
    }
    Ok(())
}

#[tokio::test]
async fn stalled_tool_grants_preserve_only_authorized_results() -> Result<()> {
    tokio::time::timeout(
        std::time::Duration::from_secs(12),
        exercise_changed(Resume::Ordinary, Change::ToolInspectionTimeout),
    )
    .await
    .expect("revalidating tool grants must not hang replay")
}

#[tokio::test]
async fn history_binding_timeout_does_not_dispatch_approval() -> Result<()> {
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        exercise_changed(Resume::History, Change::HistoryBindingTimeout),
    )
    .await
    .expect("a stalled binding must not hang replay after approval")
}

#[tokio::test]
async fn answer_retrieval_failure_or_cancel_stops_before_dispatch() -> Result<()> {
    for change in [Change::AnswerCancelled, Change::AnswerRetrievalUnavailable] {
        exercise_with_prompt(Resume::Interaction, change, MULTILINE).await?;
    }
    Ok(())
}

pub fn exercise_changed(
    mode: Resume,
    change: Change,
) -> impl std::future::Future<Output = Result<()>> {
    Box::pin(exercise_with_prompt(mode, change, "orchidledger"))
}

async fn exercise_with_prompt(mode: Resume, change: Change, prompt: &str) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("runtime.db");
    let migrated = migrate_approval_authority_v0200(&db).await?;
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&db, super::ttl()).await?);
    let a = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&a).await?;
    let actor = ActorContext::from_verified(&a, ExecutionOrigin::RemoteHttp);
    let project = TeamProject {
        project_id: ProjectId(Uuid::new_v4()),
        name: "project".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    store
        .set_project_member(&project.project_id, &a.user_id, ProjectRole::Developer)
        .await?;
    let workspace = Workspace {
        workspace_id: WorkspaceId(Uuid::new_v4().to_string()),
        owner_id: a.user_id,
        project_id: Some(project.project_id),
        name: "workspace".into(),
        container_image: "default".into(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&workspace).await?;
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(&migrated.database_path),
    )
    .await?;
    sqlx::query("INSERT INTO team_knowledge_sources(project_id,backend_id,source_id) VALUES(?,'docs','guide')")
        .bind(project.project_id.0.to_string()).execute(&pool).await?;
    let container = Arc::new(Container {
        short_output: mode == Resume::Interaction,
        ..Container::default()
    });
    let users = temp.path().join("users");
    let workspace_service = Arc::new(
        WorkspaceService::new(store.clone(), users.clone())?
            .with_session_containers(container.clone()),
    );
    let session = workspace_service
        .create_session(&actor, Some(&workspace.workspace_id), None)
        .await?;
    seed_policy(&store, &session).await?;
    let restricted_tools = matches!(
        change,
        Change::RestrictedTools { .. }
            | Change::ToolInspectionTimeout
            | Change::CopyRevokedArgument
            | Change::MemoryOnlyRevoked
            | Change::CopyMetadata
    );
    let revoked = matches!(
        change,
        Change::RestrictedTools { revoked: true }
            | Change::CopyRevokedArgument
            | Change::CopyMetadata
            | Change::MemoryOnlyRevoked
            | Change::AutoHistory { revoked: true }
            | Change::MissingHistoryProof
    );
    let memory = if restricted_tools {
        Some(
            store
                .create_memory_for_owner(
                    &session.owner_id,
                    MemoryRecord::new_workspace(
                        session.workspace_id.clone(),
                        "heronthesis".into(),
                        "heronthesis MEMORY_EXCERPT".into(),
                        OffsetDateTime::now_utc(),
                    ),
                )
                .await?,
        )
    } else {
        None
    };
    let skills = temp.path().join("skills");
    let skill = skills.join("policy");
    std::fs::create_dir_all(&skill)?;
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: skill.policy\ndescription: Review instructions.\nversion: 1.0.0\ncategory: test\n---\nSKILL_A\n- build\n- never publish\n",
    )?;
    let model = Model {
        mode,
        restricted_tools,
        copy_argument: match change {
            Change::CopyRevokedArgument => Some("SEARCH_EXCERPT"),
            Change::CopyAuto => Some("KNOWLEDGE_FIRST"),
            Change::CopyCitation => Some("PRIVATE_DOC_7"),
            Change::CopyMetadata => Some("PRIVATE_CASE_7"),
            _ => None,
        },
        refresh_history: change == Change::RefreshHistory,
        requests: Arc::default(),
    };
    let knowledge = Arc::new(Knowledge::default());
    let pending_checks = Arc::new(AtomicUsize::new(0));
    let stall = Arc::new(AtomicBool::new(matches!(
        change,
        Change::BindingTimeout { .. }
    )));
    let build_runtime = || async {
        let mut builder = RuntimeBuilder::sqlite_defaults();
        if restricted_tools {
            // Team model recall needs the session service's identity store.
            builder = builder.with_team_feishu(serde_json::from_value(serde_json::json!({
                "app_id":"cli_fixture", "tenant_key":"fixture",
                "app_secret_ref":"env:FIXTURE_APP_SECRET",
                "verification_token_ref":"env:FIXTURE_VERIFICATION",
                "callback_public_url":"https://example.test/webhook/feishu"
            }))?);
        }
        builder
            .with_team_enforced(true)
            .with_team_model_max_output_tokens(32)
            .with_team_risk_policy_path(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../packaging/policies/team-risk-policy.toml"),
            )
            .with_database_url(format!("sqlite://{}", db.display()))
            .with_sqlite_runtime_state_store((*store).clone())
            .with_workspace_root(users.clone())
            .with_session_workspace(workspace_service.clone())
            .with_knowledge_deps(
                knowledge_deps(
                    knowledge.clone(),
                    &session.authorization_root,
                    !matches!(
                        change,
                        Change::BindingReadError { required: false }
                            | Change::BindingTimeout { required: false }
                    ),
                    matches!(
                        change,
                        Change::BindingTimeout { .. } | Change::HistoryBindingTimeout
                    )
                    .then(|| PendingBindings(store.clone(), pending_checks.clone(), stall.clone())),
                    change == Change::ToolInspectionTimeout,
                )
                .await?,
            )
            .build_with_chat_model_and_extension_catalog(
                model.clone(),
                FilesystemSkillCatalog::new(temp.path().join("profile"), skills.clone()),
            )
            .await
    };
    // Keep both startup futures out of the replay frame. On Windows the
    // fixture otherwise reserves their stack space during tool admission.
    let open = || Box::pin(build_runtime());
    let ingress = || -> Result<_> {
        TrustedIngressContext::remote_http()
            .with_interaction_capabilities(vec![InteractionKind::Question])
            .with_actor(actor.clone())
    };
    let mut app = open().await?;
    if mode.has_history() {
        let prior = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id.0.to_string(),
                    turn_id: None,
                    skill_names: vec![],
                    prompt_text: "Prior lookup".into(),
                },
                ingress()?,
            )
            .await?;
        assert_eq!(prior.task_lifecycle_state, "COMPLETED");
        if change == (Change::AutoHistory { revoked: false }) {
            let private = store
                .list_session_events_by_kinds(&session.session_id, &["KnowledgeRetrievalCompleted"])
                .await?;
            let receipt: serde_json::Value = serde_json::from_str(&private[0].payload_json)?;
            assert_eq!(receipt["replay_sources"].as_array().map(Vec::len), Some(1));
            assert!(!private[0].payload_json.contains("guide"));
            assert!(!private[0].payload_json.contains("KNOWLEDGE_FIRST"));
            let public = zen_agent_app::team_resources::TeamResourceService::new(store.clone())
                .events(&actor, &session.session_id, private[0].sequence_no - 1, 1)
                .await?;
            assert_eq!(public[0].sequence_no, private[0].sequence_no);
            assert!(!public[0].payload_json.contains("replay_sources"));
        }
        if change == Change::MissingHistoryProof {
            let changed = sqlx::query("UPDATE runtime_events SET payload_json=json_remove(payload_json,'$.replay_sources') WHERE session_id=? AND event_kind='KnowledgeRetrievalCompleted'")
                .bind(session.session_id.0.to_string()).execute(&pool).await?;
            assert_eq!(changed.rows_affected(), 1);
        }
        if mode == Resume::CompressedHistory {
            let summary = store.summarize_session_events(&session.session_id).await?;
            store
                .upsert_latest_session_projection(
                    SessionContextProjectionRecord::new_for_compression(
                        session.session_id.clone(),
                        session.workspace_id.clone(),
                        1,
                        summary.last_sequence_no.unwrap(),
                        summary.event_count,
                        "threshold_exceeded".into(),
                        history_reply(restricted_tools).into(),
                        OffsetDateTime::now_utc(),
                    ),
                )
                .await?;
        }
    }
    if change == Change::EarlierSkillInvalid {
        let sequence_no = store
            .summarize_session_events(&session.session_id)
            .await?
            .last_sequence_no
            .unwrap_or(0)
            + 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::SkillContextAttached,
                payload_json: serde_json::json!({"task_id": Uuid::new_v4()}).to_string(),
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }
    if matches!(
        change,
        Change::BindingReadError { .. } | Change::UnboundProject
    ) {
        // Keep the actor, session and workspace authorized. Only the project
        // binding is absent or present but impossible to decode.
        let sql = if change == Change::UnboundProject {
            "UPDATE team_knowledge_sources SET backend_id='other' WHERE project_id=?"
        } else {
            "UPDATE team_knowledge_sources SET source_id='invalid source' WHERE project_id=?"
        };
        assert_eq!(
            sqlx::query(sql)
                .bind(project.project_id.0.to_string())
                .execute(&pool)
                .await?
                .rows_affected(),
            1
        );
    }
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.0.to_string(),
                turn_id: None,
                skill_names: vec!["skill.policy".into()],
                prompt_text: prompt.into(),
            },
            ingress()?,
        )
        .await?;
    let interaction = mode == Resume::Interaction;
    if matches!(change, Change::BindingTimeout { .. }) {
        assert!(pending_checks.load(Ordering::SeqCst) > 0);
    }
    if matches!(
        change,
        Change::BindingReadError { .. } | Change::UnboundProject | Change::BindingTimeout { .. }
    ) {
        let required_error = matches!(
            change,
            Change::BindingReadError { required: true } | Change::BindingTimeout { required: true }
        );
        assert_eq!(knowledge.queries.load(Ordering::SeqCst), 0);
        assert_eq!(
            model.requests.lock().unwrap().len(),
            usize::from(!required_error)
        );
        assert_eq!(
            container.calls.lock().unwrap().len(),
            usize::from(!required_error)
        );
        assert_eq!(
            reply.task_lifecycle_state,
            if required_error {
                "FAILED"
            } else {
                "WAITING_APPROVAL"
            }
        );
        let events = store
            .list_session_events_by_kinds(&session.session_id, &["KnowledgeRetrievalCompleted"])
            .await?;
        assert!(events.is_empty(), "no retrieval was performed");
        return Ok(());
    }
    if prompt == MULTILINE {
        assert_eq!(
            knowledge
                .normalized_multiline_queries
                .load(Ordering::SeqCst),
            1,
            "first dispatch omitted the normalized query"
        );
    }
    assert_eq!(
        reply.task_lifecycle_state,
        if interaction {
            "WAITING_INTERACTION"
        } else {
            "WAITING_APPROVAL"
        }
    );
    {
        let requests = model.requests.lock().unwrap();
        let current = &requests[if mode.has_history() {
            1 + 2 * usize::from(restricted_tools)
        } else {
            0
        }];
        check_policy(current, "KNOWLEDGE_FIRST");
        if change == Change::CopyCitation {
            assert!(current
                .messages
                .iter()
                .any(|m| m.content.contains("knowledge://docs/guide/PRIVATE_DOC_7")));
        }
        if mode.has_history() {
            assert!(current
                .messages
                .iter()
                .any(|m| m.content.contains(history_reply(restricted_tools))));
        }
    }
    if restricted_tools {
        assert_eq!(knowledge.fetches.load(Ordering::SeqCst), 1);
        assert!(result_for(&model.requests.lock().unwrap()[1], "search").contains("SEARCH_EXCERPT"));
    }
    if revoked
        && !matches!(
            change,
            Change::MemoryOnlyRevoked | Change::MissingHistoryProof
        )
    {
        let changed = sqlx::query("UPDATE team_knowledge_sources SET source_id='current' WHERE project_id=? AND backend_id='docs' AND source_id='guide'")
            .bind(project.project_id.0.to_string()).execute(&pool).await?;
        assert_eq!(changed.rows_affected(), 1);
    }
    if revoked
        && restricted_tools
        && !matches!(change, Change::CopyRevokedArgument | Change::CopyMetadata)
    {
        let removed = sqlx::query("DELETE FROM memories WHERE memory_id=?")
            .bind(memory.unwrap().memory_id.0.to_string())
            .execute(&pool)
            .await?;
        assert_eq!(removed.rows_affected(), 1);
    }
    if change == Change::CopyMetadata {
        assert!(result_for(&model.requests.lock().unwrap()[2], "fetch").contains("PRIVATE_CASE_7"));
    }
    let persisted = store
        .list_session_events_by_kinds(&session.session_id, &["ModelCallCompleted"])
        .await?;
    let private = persisted
        .iter()
        .find(|record| record.payload_json.contains("approval_resume"))
        .expect("tool dispatch carries recovery metadata");
    let public = zen_agent_app::team_resources::TeamResourceService::new(store.clone())
        .events(&actor, &session.session_id, private.sequence_no - 1, 1)
        .await?;
    assert_eq!(public.len(), 1);
    assert_eq!(public[0].sequence_no, private.sequence_no);
    let public_batch: serde_json::Value = serde_json::from_str(&public[0].payload_json)?;
    assert_eq!(public_batch["outcome"], "TOOL_CALLS");
    assert!(public_batch.get("approval_resume").is_none());
    let approval_id = if interaction {
        let pending = app
            .pending_turn_interaction(&session.session_id, a.user_id)
            .await?
            .expect("question");
        drop(app);
        app = open().await?;
        let before_answer = knowledge.queries.load(Ordering::SeqCst);
        if change == Change::None {
            knowledge.refreshed.store(true, Ordering::SeqCst);
        }
        app.resolve_turn_interaction(
            &session.session_id,
            a.user_id,
            &pending.interaction_id,
            pending.revision,
            InteractionDecision::AnswerText {
                text: "Markdown".into(),
            },
        )
        .await?;
        if matches!(
            change,
            Change::AnswerCancelled | Change::AnswerRetrievalUnavailable
        ) {
            if change == Change::AnswerCancelled {
                store
                    .cancel_interaction_turn(
                        &session.session_id,
                        a.user_id,
                        &pending.binding.turn_id,
                        "answer-cancel",
                        "cancel synthetic turn",
                        OffsetDateTime::now_utc(),
                    )
                    .await?
                    .expect("cancel answered turn");
                assert!(!app.resume_one_turn_interaction().await?);
                assert_eq!(knowledge.queries.load(Ordering::SeqCst), before_answer);
            } else {
                knowledge.unavailable.store(true, Ordering::SeqCst);
                let error = app
                    .resume_one_turn_interaction()
                    .await
                    .expect_err("missing required answer evidence");
                assert!(error.chain().any(|cause| cause
                    .to_string()
                    .contains("knowledge.required_backend_unavailable")));
                assert_eq!(knowledge.queries.load(Ordering::SeqCst), before_answer + 1);
            }
            assert_eq!(model.requests.lock().unwrap().len(), 1);
            assert!(container.calls.lock().unwrap().is_empty());
            assert!(app
                .task()
                .list_session_approvals(session.session_id.0.to_string(), true)
                .await?
                .is_empty());
            return Ok(());
        }
        if change == Change::AnswerRouteChanged {
            let changed = sqlx::query(
                "UPDATE runtime_events
                 SET payload_json=json_set(payload_json,'$.approval_resume.route_fingerprint','replacement')
                 WHERE session_id=? AND event_kind='ModelCallCompleted'
                   AND json_extract(payload_json,'$.outcome')='TOOL_CALLS'",
            )
            .bind(session.session_id.0.to_string())
            .execute(&pool)
            .await?;
            assert_eq!(changed.rows_affected(), 1);
            let error = app
                .resume_one_turn_interaction()
                .await
                .expect_err("the saved endpoint no longer matches");
            assert!(error
                .chain()
                .any(|cause| cause.to_string() == "approval.model_route_unavailable"));
            assert_eq!(model.requests.lock().unwrap().len(), 1);
            assert!(container.calls.lock().unwrap().is_empty());
            return Ok(());
        }
        assert!(app.resume_one_turn_interaction().await?);
        assert!(
            result_for(
                model.requests.lock().unwrap().last().unwrap(),
                "after-question"
            ) == r#"{"status":"skipped","reason_code":"interaction.batch_skipped"}"#,
            "answer changed a skipped memory call"
        );
        if change == Change::None {
            assert!(
                knowledge.queries.load(Ordering::SeqCst) > before_answer,
                "answer replay did not refresh knowledge"
            );
            let requests = model.requests.lock().unwrap();
            let resumed = requests.last().expect("resumed model request");
            check_policy(resumed, "KNOWLEDGE_REFRESHED");
            assert!(!resumed
                .messages
                .iter()
                .any(|m| m.content.contains("KNOWLEDGE_FIRST")));
        }
        if revoked {
            assert_no_excerpts(model.requests.lock().unwrap().last().unwrap());
        }
        let approvals = app
            .task()
            .list_session_approvals(session.session_id.0.to_string(), true)
            .await?;
        assert_eq!(approvals.len(), 1);
        approvals[0].approval_request_id.clone()
    } else {
        reply.approval_request_id.expect("pending approval")
    };
    assert_eq!(*container.calls.lock().unwrap(), ["native.fs.write"]);
    if mode == Resume::Restart || change == Change::RestartAfterAnswer {
        drop(app);
        app = open().await?;
    }
    let prior_searches = knowledge.queries.load(Ordering::SeqCst);
    assert!(prior_searches > 0);
    knowledge.refreshed.store(true, Ordering::SeqCst);
    match change {
        Change::SkillReplaced => {
            let path = skill.join("SKILL.md");
            let saved = std::fs::read_to_string(&path)?;
            std::fs::write(path, saved.replace("SKILL_A", "UNAPPROVED_REPLACEMENT"))?;
        }
        Change::BackendUnavailable => knowledge.unavailable.store(true, Ordering::SeqCst),
        Change::HistoryBindingTimeout => stall.store(true, Ordering::SeqCst),
        Change::SourceRebound
        | Change::CopyAuto
        | Change::CopyCitation
        | Change::RefreshHistory => {
            let changed = sqlx::query("UPDATE team_knowledge_sources SET source_id='current' WHERE project_id=? AND backend_id='docs' AND source_id='guide'")
                .bind(project.project_id.0.to_string()).execute(&pool).await?;
            assert_eq!(changed.rows_affected(), 1);
        }
        Change::CallMismatch => {
            let changed = sqlx::query("UPDATE runtime_events SET payload_json=json_set(payload_json,'$.provider_tool_call_id','mismatched')
                WHERE session_id=? AND event_kind='ToolCallRequested' AND json_extract(payload_json, '$.provider_tool_call_id')='approved'")
                .bind(session.session_id.0.to_string()).execute(&pool).await?;
            assert_eq!(changed.rows_affected(), 1);
        }
        Change::CurrentSkillInvalid => {
            let changed = sqlx::query("UPDATE runtime_events SET payload_json='{}' WHERE session_id=? AND event_kind='SkillContextAttached'")
                .bind(session.session_id.0.to_string()).execute(&pool).await?;
            assert_eq!(changed.rows_affected(), 1);
        }
        Change::None
        | Change::BindingReadError { .. }
        | Change::BindingTimeout { .. }
        | Change::UnboundProject
        | Change::AnswerRetrievalUnavailable
        | Change::AnswerCancelled
        | Change::AnswerRouteChanged
        | Change::RestartAfterAnswer
        | Change::EarlierSkillInvalid
        | Change::CopyRevokedArgument
        | Change::CopyMetadata
        | Change::AutoHistory { .. }
        | Change::MemoryOnlyRevoked
        | Change::MissingHistoryProof
        | Change::ToolInspectionTimeout
        | Change::RestrictedTools { .. } => {}
    }
    let approved = app
        .task()
        .respond_approval_from_ingress(
            approval_id,
            "approve".into(),
            "fixture".into(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..Default::default()
            },
            ingress()?,
        )
        .await;
    if prompt == MULTILINE {
        let passes = 2 + usize::from(interaction);
        assert_eq!(
            knowledge
                .normalized_multiline_queries
                .load(Ordering::SeqCst),
            passes
        );
        assert_eq!(knowledge.queries.load(Ordering::SeqCst), passes);
        let requests = model.requests.lock().unwrap();
        assert_eq!(
            requests.len(),
            passes - usize::from(change == Change::BackendUnavailable)
        );
        for request in requests.iter() {
            assert_eq!(
                request
                    .messages
                    .iter()
                    .filter(|message| message.role == ModelMessageRole::User
                        && message.content.as_bytes() == MULTILINE.as_bytes())
                    .count(),
                1,
                "the query copy replaced or duplicated user input"
            );
        }
    }
    if change == Change::RestartAfterAnswer {
        // The answered interaction's checkpoint was erased on close. A digest
        // cannot prove the missing exchange. Never resend the earlier write.
        let error = approved
            .err()
            .expect("a missing interaction result must stop the batch");
        assert!(error
            .chain()
            .any(|cause| cause.to_string() == "approval.batch_mismatch"));
        assert_eq!(model.requests.lock().unwrap().len(), 2);
        assert_eq!(*container.calls.lock().unwrap(), ["native.fs.write"]);
        return Ok(());
    }
    if matches!(
        change,
        Change::CopyRevokedArgument
            | Change::CopyMetadata
            | Change::CopyAuto
            | Change::CopyCitation
    ) {
        let requests = model.requests.lock().unwrap();
        let prior = 1 + usize::from(interaction) + 2 * usize::from(restricted_tools);
        if requests.len() > prior {
            let last = requests.last().unwrap();
            let all = serde_json::to_string(&(&last.messages, &last.tools))?;
            let leaked = model.copy_argument.unwrap();
            assert!(!all.contains(leaked), "copied a revoked argument");
        }
        assert_eq!(requests.len(), prior);
        assert!(approved
            .err()
            .expect("unsafe call must not resume")
            .chain()
            .any(|e| e.to_string().contains("replay.source_denied")));
        assert_eq!(*container.calls.lock().unwrap(), ["native.fs.write"]);
        return Ok(());
    }
    if change == Change::HistoryBindingTimeout {
        assert!(pending_checks.load(Ordering::SeqCst) > 0);
        assert_eq!(knowledge.queries.load(Ordering::SeqCst), prior_searches);
    }
    if mode.has_history() && (revoked || change == Change::HistoryBindingTimeout) {
        assert_eq!(
            model.requests.lock().unwrap().len(),
            2 + 2 * usize::from(restricted_tools),
            "replayed revoked history"
        );
        let error = approved
            .err()
            .expect("unverified history must not be replayed");
        assert!(error
            .chain()
            .any(|e| e.to_string().contains("replay.source_denied")));
        assert_eq!(
            knowledge.fetches.load(Ordering::SeqCst),
            usize::from(restricted_tools)
        );
        assert_eq!(*container.calls.lock().unwrap(), ["native.fs.write"]);
        return Ok(());
    }
    if matches!(
        change,
        Change::SkillReplaced
            | Change::CurrentSkillInvalid
            | Change::BackendUnavailable
            | Change::CallMismatch
    ) {
        assert_eq!(
            model.requests.lock().unwrap().len(),
            1 + usize::from(interaction),
            "replay dispatched stale policy"
        );
        let error = approved
            .err()
            .expect("missing policy must stop continuation");
        let calls = container.calls.lock().unwrap();
        if change == Change::CallMismatch {
            assert_eq!(*calls, ["native.fs.write"], "mismatched approval executed");
        } else {
            let expected = if change == Change::SkillReplaced {
                "approval.skill_binding_changed"
            } else if change == Change::CurrentSkillInvalid {
                "approval.skill_binding_invalid"
            } else {
                assert!(knowledge.queries.load(Ordering::SeqCst) > prior_searches);
                "knowledge.required_backend_unavailable"
            };
            assert!(
                error
                    .chain()
                    .any(|cause| cause.to_string().contains(expected)),
                "expected {expected}"
            );
            assert!(
                *calls == ["native.fs.write"] || *calls == ["native.fs.write", "native.shell.run"]
            );
        }
        return Ok(());
    }
    assert_eq!(approved?.task_lifecycle_state, "COMPLETED");
    if change == Change::RefreshHistory {
        {
            let requests = model.requests.lock().unwrap();
            check_policy(requests.last().unwrap(), "KNOWLEDGE_CURRENT");
        }
        let next = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id.0.to_string(),
                    turn_id: None,
                    skill_names: vec![],
                    prompt_text: "rotated source".into(),
                },
                ingress()?,
            )
            .await?;
        assert_eq!(next.task_lifecycle_state, "WAITING_APPROVAL");
        // Restore the original grant. Only the source fetched during resume is now revoked.
        let changed = sqlx::query("UPDATE team_knowledge_sources SET source_id='guide' WHERE project_id=? AND backend_id='docs' AND source_id='current'")
            .bind(project.project_id.0.to_string()).execute(&pool).await?;
        assert_eq!(changed.rows_affected(), 1);
        let prior = model.requests.lock().unwrap().len();
        let decision = app
            .task()
            .respond_approval_from_ingress(
                next.approval_request_id.expect("second approval"),
                "approve".into(),
                "fixture".into(),
                RespondApprovalOptions {
                    requested_scope: Some(ApprovalScope::Once),
                    ..Default::default()
                },
                ingress()?,
            )
            .await;
        assert_eq!(
            model.requests.lock().unwrap().len(),
            prior,
            "replayed an answer from a revoked refresh"
        );
        assert!(decision
            .err()
            .expect("unverified refresh must stop")
            .chain()
            .any(|e| e.to_string().contains("replay.source_denied")));
        assert_eq!(
            *container.calls.lock().unwrap(),
            ["native.fs.write", "native.shell.run", "native.fs.write"]
        );
        return Ok(());
    }
    assert_eq!(
        *container.calls.lock().unwrap(),
        ["native.fs.write", "native.shell.run"]
    );
    for kind in ["UserPromptSubmitted", "SkillContextAttached"] {
        assert_eq!(
            store
                .list_session_events_by_kinds(&session.session_id, &[kind])
                .await?
                .len(),
            1 + usize::from(
                (kind == "SkillContextAttached" && change == Change::EarlierSkillInvalid)
                    || (kind == "UserPromptSubmitted" && mode.has_history())
            ),
            "{kind}"
        );
    }
    let requests = model.requests.lock().unwrap();
    assert_eq!(
        requests.len(),
        2 + usize::from(interaction || mode.has_history()) + 2 * usize::from(restricted_tools)
    );
    let latest = requests.last().unwrap();
    if revoked {
        assert_no_excerpts(latest);
    }
    if mode.has_history() {
        assert!(latest
            .messages
            .iter()
            .any(|m| m.content.contains(history_reply(restricted_tools))));
    }
    let fetched = if restricted_tools && mode != Resume::CompressedHistory {
        assert_eq!(knowledge.fetches.load(Ordering::SeqCst), 1);
        Some(fetch(&requests[1])?)
    } else {
        None
    };
    let stalled = change == Change::ToolInspectionTimeout;
    if stalled {
        assert!(knowledge.stalled_inspections.load(Ordering::SeqCst) >= 2);
        let wire = serde_json::to_string(&(&latest.messages, &latest.tools))?;
        for excerpt in ["SEARCH_EXCERPT", "FETCH_EXCERPT"] {
            assert!(!wire.contains(excerpt), "replayed unverified knowledge");
        }
    }
    check_pairs(latest, interaction, fetched, revoked, stalled);
    assert!(knowledge.queries.load(Ordering::SeqCst) > prior_searches);
    if !mode.has_history() || restricted_tools {
        assert!(!latest
            .messages
            .iter()
            .any(|m| m.content.contains("KNOWLEDGE_FIRST")));
    }
    if change == Change::SourceRebound || revoked {
        check_policy(latest, "KNOWLEDGE_CURRENT");
        assert!(!latest
            .messages
            .iter()
            .any(|m| m.content.contains("KNOWLEDGE_REFRESHED")));
    } else {
        check_policy(latest, "KNOWLEDGE_REFRESHED");
    }
    Ok(())
}
