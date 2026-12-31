use super::*;
use std::sync::Mutex;
use tokio::sync::Notify;
use zen_agent_app::{KnowledgeRetrievalCompletedPayload, MemoryAwareZenAgentApp};
use zen_agent_domain::ModelMessageRole;

#[path = "deadline.rs"]
mod deadline;

#[derive(Default)]
struct Queries {
    inputs: Mutex<Vec<String>>,
    fail: std::sync::atomic::AtomicBool,
}

struct Recorder {
    seen: Arc<Queries>,
    inner: Arc<dyn KnowledgeRetrieverPort>,
}

#[async_trait]
impl KnowledgeRetrieverPort for Recorder {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        self.inner.capabilities().await
    }

    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.seen
            .inputs
            .lock()
            .unwrap()
            .push(query.text.as_str().into());
        if self.seen.fail.load(Ordering::SeqCst) {
            return FailingRetriever.search(query).await;
        }
        self.inner.search(query).await
    }

    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        self.inner.fetch(reference).await
    }
}

fn registration(
    required: bool,
    limit: usize,
    retriever: Arc<dyn KnowledgeRetrieverPort>,
    seen: &Arc<Queries>,
) -> KnowledgeBackendRegistration {
    let mut descriptor = descriptor(KnowledgePromptRetrievalPolicy::Automatic);
    descriptor.policy.required = required;
    descriptor.capabilities.max_query_bytes = limit;
    if !required {
        descriptor.backend_id = KnowledgeBackendId::new("optional-docs").unwrap();
    }
    KnowledgeBackendRegistration {
        descriptor,
        retriever: Arc::new(Recorder {
            seen: seen.clone(),
            inner: retriever,
        }),
    }
}

fn ready(limit: usize, seen: &Arc<Queries>) -> KnowledgeBackendRegistration {
    registration(
        true,
        limit,
        Arc::new(FixedRetriever {
            calls: Arc::default(),
            result: result_with_excerpt("REQUIRED_FIXTURE"),
        }),
        seen,
    )
}

pub(super) fn deps(backends: Vec<KnowledgeBackendRegistration>) -> Result<RuntimeKnowledgeDeps> {
    deps_with_policy(backends, Arc::new(AllowTrusted))
}

pub(super) fn deps_with_policy(
    backends: Vec<KnowledgeBackendRegistration>,
    policy: Arc<dyn KnowledgeHitPolicy>,
) -> Result<RuntimeKnowledgeDeps> {
    let ids = backends
        .iter()
        .map(|r| r.descriptor.backend_id.clone())
        .collect::<Vec<_>>();
    let registry = Arc::new(StaticKnowledgeBackendRegistry::new(backends, vec![]));
    let coordinator = Arc::new(KnowledgeCoordinator::new(registry.clone(), policy));
    RuntimeKnowledgeDeps::new(registry, coordinator, ids)
}

async fn app(backends: Vec<KnowledgeBackendRegistration>) -> Result<MemoryAwareZenAgentApp> {
    RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps(backends)?)
        .build_memory_aware_with_max_context_units(Some(100_000))
        .await
}

pub(super) async fn submit(
    app: &MemoryAwareZenAgentApp,
    prompt: &str,
    blocked: bool,
) -> Result<KnowledgeRetrievalCompletedPayload> {
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(session.session_id.clone(), prompt.to_owned())
        .await?;
    let requests = app.captured_requests_for_test();
    assert_eq!(requests.len(), usize::from(!blocked), "model calls");
    if blocked {
        assert_eq!(result.task_lifecycle_state, "FAILED");
    } else {
        assert_eq!(result.task_lifecycle_state, "COMPLETED");
        let user = requests[0]
            .messages
            .iter()
            .rfind(|message| message.role == ModelMessageRole::User)
            .expect("user message");
        assert!(
            user.content.as_bytes() == prompt.as_bytes(),
            "input changed"
        );
    }
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|e| e.event_kind == "ModelCallStarted")
            .count(),
        usize::from(!blocked)
    );
    let event = events
        .iter()
        .find(|e| e.event_kind == "KnowledgeRetrievalCompleted")
        .expect("retrieval event after source selection");
    assert!(!event.payload_json.contains("REQUIRED_FIXTURE"));
    assert!(!event.payload_json.contains("setup"));
    Ok(serde_json::from_str(&event.payload_json)?)
}

pub(super) async fn check_boundaries() -> Result<()> {
    for (index, (input, limit, expected, truncated)) in [
        (
            "setup evidence".into(),
            4096,
            "setup evidence".into(),
            false,
        ),
        (
            "setup\nevidence".into(),
            4096,
            "setup evidence".into(),
            false,
        ),
        (
            " \u{2002}setup\t \r\n\u{2003}evidence \t\n".into(),
            4096,
            "setup evidence".into(),
            false,
        ),
        (
            "setup\0\u{001f}evidence".into(),
            4096,
            "setup evidence".into(),
            false,
        ),
        ("x".repeat(4096), 4096, "x".repeat(4096), false),
        ("x".repeat(4097), 4096, "x".repeat(4096), true),
        (
            format!("{}甲", "x".repeat(4094)),
            4096,
            "x".repeat(4094),
            true,
        ),
        ("甲乙".into(), 5, "甲".into(), true),
        ("甲 乙".into(), 4, "甲".into(), true),
        ("甲\n乙".into(), 7, "甲 乙".into(), false),
    ]
    .into_iter()
    .enumerate()
    {
        let seen = Arc::default();
        let app = app(vec![ready(limit, &seen)]).await?;
        let payload = submit(&app, &input, false).await?;
        let queries = seen.inputs.lock().unwrap();
        assert_eq!(queries.len(), 1, "retrieval calls for case {index}");
        assert!(queries[0] == expected, "wrong prefix for case {index}");
        assert_eq!(payload.truncated, truncated, "case {index}");
        assert_eq!(payload.selected_hit_count, 1);
    }
    let seen = Arc::default();
    let app = app(vec![registration(
        true,
        4096,
        Arc::new(FailingRetriever),
        &seen,
    )])
    .await?;
    let payload = submit(&app, "setup\nevidence", true).await?;
    assert_eq!(seen.inputs.lock().unwrap().len(), 1);
    assert_eq!(payload.degraded_backend_count, 1);
    Ok(())
}

#[tokio::test]
async fn empty_or_unrepresentable_query_respects_requiredness() -> Result<()> {
    for (input, truncated) in [("\0\u{001f}", false), ("甲乙", true)] {
        for required in [true, false] {
            let seen = Arc::default();
            let app = app(vec![registration(
                required,
                2,
                Arc::new(FailingRetriever),
                &seen,
            )])
            .await?;
            let payload = submit(&app, input, required).await?;
            assert!(seen.inputs.lock().unwrap().is_empty());
            assert_eq!(payload.truncated, truncated);
            assert_eq!(payload.state, "degraded");
            assert!(payload.backend_diagnostics.is_empty());
        }
    }
    Ok(())
}

struct Interrupted {
    started: Arc<Notify>,
    panic: bool,
}

#[async_trait]
impl KnowledgeRetrieverPort for Interrupted {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, _: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.started.notify_one();
        assert!(!self.panic, "synthetic missing response");
        std::future::pending().await
    }

    async fn fetch(&self, _: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}

#[tokio::test]
async fn missing_required_response_cannot_count_as_zero_match() -> Result<()> {
    let seen = Arc::default();
    let app = app(vec![registration(
        true,
        4096,
        Arc::new(Interrupted {
            started: Arc::default(),
            panic: true,
        }),
        &seen,
    )])
    .await?;
    let payload = submit(&app, "setup", true).await?;
    assert_eq!(seen.inputs.lock().unwrap().len(), 1);
    assert_eq!(payload.zero_match_backend_count, 0);
    assert_eq!(payload.degraded_backend_count, 1);
    Ok(())
}

async fn optional_failure(retriever: Arc<dyn KnowledgeRetrieverPort>, timeout: bool) -> Result<()> {
    let required = Arc::default();
    let optional = Arc::default();
    let app = app(vec![
        ready(4096, &required),
        registration(false, 5, retriever, &optional),
    ])
    .await?;
    let payload = submit(&app, "甲乙", false).await?;
    for seen in [required, optional] {
        let queries = seen.inputs.lock().unwrap();
        assert_eq!(queries.len(), 1);
        assert!(queries[0] == "甲", "minimum selected limit was ignored");
    }
    assert_eq!(payload.ready_backend_count, 1);
    assert_eq!(payload.timeout_backend_count, u32::from(timeout));
    assert_eq!(payload.state, "degraded");
    assert_eq!(payload.selected_hit_count, 1);
    assert!(payload.truncated);
    assert!(app.captured_requests_for_test()[0]
        .messages
        .iter()
        .any(|message| message.role == ModelMessageRole::System
            && message.content.contains("> REQUIRED_FIXTURE\n")));
    Ok(())
}

#[tokio::test]
async fn optional_failure_keeps_required_hits() -> Result<()> {
    optional_failure(Arc::new(FailingRetriever), false).await
}

#[tokio::test]
async fn optional_timeout_keeps_required_hits() -> Result<()> {
    optional_failure(
        Arc::new(Interrupted {
            started: Arc::default(),
            panic: false,
        }),
        true,
    )
    .await
}

#[tokio::test]
async fn policy_denial_of_all_required_hits_blocks_model() -> Result<()> {
    struct Deny;
    impl KnowledgeHitPolicy for Deny {
        fn evaluate(
            &self,
            _: &KnowledgeBackendDescriptor,
            _: &KnowledgeHit,
        ) -> KnowledgeHitPolicyDecision {
            KnowledgeHitPolicyDecision::Block {
                reason_code: KnowledgeReasonCode::BackendTrustBlocked,
            }
        }
    }
    let seen = Arc::default();
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps_with_policy(vec![ready(4096, &seen)], Arc::new(Deny))?)
        .build_memory_aware_with_max_context_units(Some(100_000))
        .await?;
    let payload = submit(&app, "setup", true).await?;
    assert_eq!(seen.inputs.lock().unwrap().len(), 1);
    assert!(payload
        .reason_codes
        .iter()
        .any(|code| code == "knowledge.backend.trust_blocked"));
    Ok(())
}

#[tokio::test]
async fn rejected_optional_subquery_does_not_hide_required_response() -> Result<()> {
    let seen = Arc::default();
    let mut optional = registration(false, 4096, Arc::new(FailingRetriever), &seen);
    // Simulate a broken registry returning an unusable top-k capability.
    optional.descriptor.capabilities.max_top_k = 0;
    let app = app(vec![optional, ready(4096, &seen)]).await?;
    let payload = submit(&app, "setup", false).await?;
    assert_eq!(seen.inputs.lock().unwrap().len(), 1);
    assert_eq!(payload.ready_backend_count, 1);
    assert_eq!(payload.selected_hit_count, 1);
    assert_eq!(payload.degraded_backend_count, 1);
    Ok(())
}

#[tokio::test]
async fn oversized_batch_fails_before_any_backend_call() -> Result<()> {
    let seen = Arc::default();
    let backends = (0..=zen_agent_domain::MAX_KNOWLEDGE_BACKEND_FILTERS)
        .map(|i| {
            let mut backend = registration(i == 0, 4096, Arc::new(FailingRetriever), &seen);
            backend.descriptor.backend_id = KnowledgeBackendId::new(format!("docs-{i}")).unwrap();
            backend
        })
        .collect();
    let app = app(backends).await?;
    let payload = submit(&app, "setup", true).await?;
    assert!(seen.inputs.lock().unwrap().is_empty());
    assert_eq!(payload.state, "degraded");
    assert_eq!(
        payload.degraded_backend_count as usize,
        payload.selected_backend_ids.len()
    );
    assert!(payload.backend_diagnostics.is_empty());
    Ok(())
}

#[tokio::test]
async fn required_failure_precedes_auxiliary_compaction_calls() -> Result<()> {
    use zen_agent_domain::{FrontierRuntimeMode, LlmCompactionMode, LlmCompactionPolicy};
    let seen = Arc::default();
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .with_knowledge_deps(deps(vec![ready(4096, &seen)])?)
        .build_memory_aware()
        .await?
        .with_llm_compaction_policy_for_test(LlmCompactionPolicy {
            enabled: true,
            mode: LlmCompactionMode::LlmAssisted,
            min_pressure_state: "OK".into(),
            ..Default::default()
        });
    let session = app.session().start_session().await?;
    for i in 0..7 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &app,
            session.session_id.clone(),
            format!("turn-{i}"),
        )
        .await?;
    }
    let before = app.captured_requests_for_test();
    assert!(
        before.iter().any(|request| request
            .messages
            .iter()
            .any(|message| message.content.contains("COMPACTION SUMMARIZER REQUEST"))),
        "compaction was never active"
    );
    seen.fail.store(true, Ordering::SeqCst);
    let result = app
        .session()
        .submit_prompt(session.session_id, "blocked".into())
        .await?;
    assert_eq!(result.task_lifecycle_state, "FAILED");
    assert_eq!(app.captured_requests_for_test().len(), before.len());
    Ok(())
}

#[tokio::test]
async fn cancelled_automatic_lookup_never_calls_model_or_retries() -> Result<()> {
    let seen = Arc::default();
    let started = Arc::new(Notify::new());
    let app = app(vec![registration(
        true,
        4096,
        Arc::new(Interrupted {
            started: started.clone(),
            panic: false,
        }),
        &seen,
    )])
    .await?;
    let session = app.session().start_session().await?;
    let turn = uuid::Uuid::new_v4().to_string();
    let sessions = app.session();
    let run = sessions.submit_prompt_with_input(zen_agent_app::SubmitPromptInput {
        session_id: session.session_id.clone(),
        turn_id: Some(turn.clone()),
        prompt_text: "setup\nevidence".into(),
        skill_names: vec![],
    });
    let cancel = async {
        tokio::time::timeout(std::time::Duration::from_secs(2), started.notified()).await?;
        app.session()
            .cancel_turn(zen_agent_app::CancelTurnInput {
                session_id: session.session_id,
                turn_id: turn,
                reason: "cancel retrieval fixture".into(),
                request_id: uuid::Uuid::new_v4().to_string(),
            })
            .await?;
        Ok::<_, anyhow::Error>(())
    };
    let (result, cancelled) = tokio::join!(run, cancel);
    assert_eq!(seen.inputs.lock().unwrap().len(), 1);
    cancelled?;
    assert!(result.is_err());
    assert!(app.captured_requests_for_test().is_empty());
    Ok(())
}
