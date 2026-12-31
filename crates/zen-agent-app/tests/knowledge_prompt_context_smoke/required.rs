use super::*;
use std::sync::Mutex;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ContextBudgetPolicy,
    ContextSectionBudget, ContextSectionPriority, ModelMessage, ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::ChatModelPort;

const TIGHT_WINDOW: u32 = 3_200;
const LARGE_WINDOW: u32 = 100_000;

fn registration(id: &str, required: bool, excerpt: Option<&str>) -> KnowledgeBackendRegistration {
    let mut backend = descriptor(KnowledgePromptRetrievalPolicy::Automatic);
    backend.backend_id = KnowledgeBackendId::new(id).unwrap();
    backend.policy.required = required;
    let mut result = result_with_excerpt(excerpt.unwrap_or("unused"));
    if excerpt.is_some() {
        let reference = &mut result.hits[0].citation.reference;
        reference.backend_id = backend.backend_id.clone();
        reference.uri = None;
    } else {
        result.hits.clear();
        result.diagnostics.candidate_count = 0;
        result.diagnostics.returned_count = 0;
        result.diagnostics.state = KnowledgeSearchState::ZeroMatch;
        result.diagnostics.reason_code = KnowledgeReasonCode::SearchZeroMatch;
    }
    KnowledgeBackendRegistration {
        descriptor: backend,
        retriever: Arc::new(FixedRetriever {
            calls: Arc::default(),
            result,
        }),
    }
}

fn dependencies(required: Option<&str>, optional: Option<&str>) -> RuntimeKnowledgeDeps {
    let registrations = vec![
        registration("a-optional", false, optional),
        registration("z-required", true, required),
    ];
    let ids = registrations
        .iter()
        .map(|r| r.descriptor.backend_id.clone())
        .collect::<Vec<_>>();
    let registry = Arc::new(StaticKnowledgeBackendRegistry::new(
        registrations,
        Vec::new(),
    ));
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowTrusted),
    ));
    RuntimeKnowledgeDeps::new(registry, coordinator, ids).unwrap()
}

#[derive(Default)]
struct Observation {
    required_complete: bool,
    optional_complete: bool,
    approved_result: bool,
}

#[derive(Clone)]
struct BudgetModel {
    window: u32,
    required: Option<String>,
    optional: Option<String>,
    requests: Arc<Mutex<Vec<Observation>>>,
}

#[async_trait]
impl ChatModelPort for BudgetModel {
    fn max_context_units(&self) -> Option<u32> {
        Some(self.window)
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let complete = |excerpt: Option<&str>, backend: &str| {
            let Some(excerpt) = excerpt else { return false };
            let quoted = format!("  > {excerpt}\n  [source: knowledge://{backend}/guide/setup]\n");
            request
                .messages
                .iter()
                .filter(|message| message.role == ModelMessageRole::System)
                .map(|message| message.content.matches(&quoted).count())
                .sum::<usize>()
                == 1
        };
        let approval_result = request
            .messages
            .iter()
            .any(|message| message.tool_call_id.as_deref() == Some("echo-approval"));
        let mut requests = self.requests.lock().unwrap();
        requests.push(Observation {
            required_complete: complete(self.required.as_deref(), "z-required"),
            optional_complete: complete(self.optional.as_deref(), "a-optional"),
            approved_result: approval_result,
        });
        let outcome = if requests.len() == 1 {
            ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "echo-approval".into(),
                    tool_name: "legacy.echo".into(),
                    arguments_json: serde_json::json!({"text": "result ".repeat(200)}).to_string(),
                }],
            }
        } else {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("done"),
            }
        };
        Ok(ChatCompletionResult { outcome })
    }
}

async fn approve(
    window: u32,
    required_size: usize,
    optional_size: usize,
    blocked: bool,
) -> Result<()> {
    let required = (required_size > 0)
        .then(|| format!("REQUIRED_BEGIN {} REQUIRED_END", "a".repeat(required_size)));
    let optional = (optional_size > 0).then(|| {
        format!(
            "knowledge:required {} OPTIONAL_END",
            "b".repeat(optional_size)
        )
    });
    let model = BudgetModel {
        window,
        required: required.clone(),
        optional: optional.clone(),
        requests: Arc::default(),
    };
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(dependencies(required.as_deref(), optional.as_deref()))
        .build_app_with_chat_model(model.clone())
        .await?;
    let session = app.session().start_session().await?;
    let pending = app
        .session()
        .submit_prompt(session.session_id.clone(), "Approve the echo".into())
        .await?;
    let id = pending
        .approval_request_id
        .expect("initial request reached approval");
    let response = app
        .task()
        .respond_approval(id, "approve".into(), "once".into())
        .await;
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ToolCallStarted")
            .count(),
        1
    );
    let requests = model.requests.lock().unwrap();
    if blocked {
        assert_eq!(
            requests.len(),
            1,
            "required evidence was lost before provider dispatch"
        );
        assert!(response
            .unwrap_err()
            .chain()
            .any(|cause| cause.to_string().contains("critical_input_exceeds_budget")));
    } else {
        response?;
        assert_eq!(requests.len(), 2);
        assert!(requests[1].approved_result);
        assert_eq!(requests[1].required_complete, required_size > 0);
        if optional_size > 0 {
            assert_eq!(requests[1].optional_complete, window == LARGE_WINDOW);
        }
    }
    assert_eq!(
        requests[0].required_complete,
        required_size > 0,
        "required hit missing from initial request"
    );
    Ok(())
}

#[tokio::test]
async fn protected_knowledge_overflow_blocks_approval_dispatch() -> Result<()> {
    approve(TIGHT_WINDOW, 2_600, 0, true).await
}

#[tokio::test]
async fn ample_budget_keeps_required_and_optional_knowledge() -> Result<()> {
    approve(LARGE_WINDOW, 1_200, 1_200, false).await
}

#[tokio::test]
async fn pressure_removes_optional_hits_without_clipping_required_knowledge() -> Result<()> {
    approve(TIGHT_WINDOW, 500, 0, false).await?;
    approve(TIGHT_WINDOW, 500, 2_200, false).await
}

#[tokio::test]
async fn required_zero_match_does_not_promote_optional_hits() -> Result<()> {
    approve(TIGHT_WINDOW, 0, 2_600, false).await?;
    approve(TIGHT_WINDOW, 0, 0, false).await
}

#[tokio::test]
async fn required_quote_exceeding_projection_cap_blocks_before_dispatch() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(dependencies(Some(&"知".repeat(1_550)), None))
        .build_memory_aware_with_max_context_units(Some(LARGE_WINDOW))
        .await?;
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(session.session_id.clone(), "setup".into())
        .await?;
    assert!(app.captured_requests_for_test().is_empty());
    assert_eq!(result.task_lifecycle_state, "FAILED");
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    assert!(events
        .iter()
        .any(|event| event.event_kind == "KnowledgeRetrievalCompleted"
            && event
                .payload_json
                .contains("knowledge.backend.response_limit_exceeded")));
    Ok(())
}

async fn selection(
    registrations: Vec<KnowledgeBackendRegistration>,
    top_k: Option<usize>,
    score_threshold: Option<f64>,
    expected: &[&str],
) -> Result<()> {
    let mut deps = query::deps(registrations)?;
    if top_k.is_some() || score_threshold.is_some() {
        deps = deps.with_prompt_retrieval_overrides(
            zen_agent_app::KnowledgePromptRetrievalOverrides {
                top_k,
                timeout_ms: None,
                score_threshold,
                include_citations: None,
            },
        );
    }
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_memory_aware_with_max_context_units(Some(LARGE_WINDOW))
        .await?;
    let payload = query::submit(&app, "setup", expected.is_empty()).await?;
    assert!(payload.truncated);
    assert_eq!(payload.selected_hit_count as usize, expected.len());
    assert_eq!(payload.zero_match_backend_count, 0);
    if expected.is_empty() {
        assert_eq!(payload.state, "degraded");
        assert_eq!(payload.degraded_backend_count, 1);
        assert!(payload.backend_diagnostics.iter().any(|d| {
            d.backend_id.as_str() == "z-required"
                && d.state == KnowledgeSearchState::Degraded
                && d.reason_code == KnowledgeReasonCode::BackendResponseLimitExceeded
        }));
    } else {
        let requests = app.captured_requests_for_test();
        for excerpt in expected {
            let quoted = format!("  > {excerpt}\n");
            assert!(
                requests[0].messages.iter().any(|message| {
                    message.role == ModelMessageRole::System && message.content.contains(&quoted)
                }),
                "expected excerpt lost before dispatch"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn selection_blocks_if_required_source_exceeds_retrieval_budget() -> Result<()> {
    selection(
        vec![registration("z-required", true, Some(&"r".repeat(5000)))],
        None,
        None,
        &[],
    )
    .await
}

async fn competing_sources(len: usize, top_k: Option<usize>) -> Result<()> {
    let required = "r".repeat(len);
    selection(
        vec![
            registration("a-optional", false, Some(&"o".repeat(len))),
            registration("z-required", true, Some(&required)),
        ],
        top_k,
        None,
        &[&required],
    )
    .await
}

#[tokio::test]
async fn selection_reserves_tokens_for_required_before_equal_optional() -> Result<()> {
    competing_sources(2200, None).await
}

#[tokio::test]
async fn selection_reserves_top_k_for_required_before_equal_optional() -> Result<()> {
    competing_sources(40, Some(1)).await
}

fn scored_required(id: &str, entries: &[(&str, u16)]) -> Result<KnowledgeBackendRegistration> {
    let mut backend = registration(id, true, None);
    let mut result = result_with_excerpt("unused");
    result.hits.clear();
    for (index, &(excerpt, score)) in entries.iter().enumerate() {
        let mut hit = result_with_excerpt(excerpt).hits.remove(0);
        hit.citation.reference.backend_id = backend.descriptor.backend_id.clone();
        hit.citation.reference.uri = None;
        hit.citation.reference.document_id = KnowledgeDocumentId::new(format!("doc-{index}"))?;
        hit.relevance = KnowledgeRelevance::new(index as u32 + 1, Some(score))?;
        result.hits.push(hit);
    }
    result.diagnostics.returned_count = entries.len();
    result.diagnostics.candidate_count = entries.len();
    backend.retriever = Arc::new(FixedRetriever {
        calls: Arc::default(),
        result,
    });
    Ok(backend)
}

#[tokio::test]
async fn selection_denied_eligible_hit_cannot_be_replaced_by_an_allowed_low_score() -> Result<()> {
    let payload = policy_selection(&[("deny", 900), ("ignored", 100)], true).await?;
    let backend = &payload.backend_diagnostics[0];
    assert_eq!(backend.state, KnowledgeSearchState::Blocked);
    assert_eq!(
        backend.reason_code,
        KnowledgeReasonCode::BackendTrustBlocked
    );
    assert_eq!(payload.candidate_count, 2);
    assert_eq!(payload.selected_hit_count, 0);
    assert_eq!(payload.zero_match_backend_count, 0);
    Ok(())
}

#[tokio::test]
async fn selection_denied_hit_allows_other_eligible_hits_and_low_only_uses_threshold() -> Result<()>
{
    let low_only = policy_selection(&[("ignored", 100)], false).await?;
    assert_eq!(low_only.selected_hit_count, 0);
    assert_eq!(low_only.ready_backend_count, 1);
    for entries in [
        [("deny", 900), ("keep", 600)],
        [("keep", 600), ("deny", 900)],
    ] {
        let payload = policy_selection(&entries, false).await?;
        assert_eq!(payload.selected_hit_count, 1);
        assert_eq!(payload.ready_backend_count, 1);
    }
    Ok(())
}

async fn policy_selection(
    entries: &[(&str, u16)],
    blocked: bool,
) -> Result<zen_agent_app::KnowledgeRetrievalCompletedPayload> {
    struct DenyHighScore;
    impl KnowledgeHitPolicy for DenyHighScore {
        fn evaluate(
            &self,
            _: &KnowledgeBackendDescriptor,
            hit: &KnowledgeHit,
        ) -> KnowledgeHitPolicyDecision {
            if hit.relevance.score_millis == Some(900) {
                KnowledgeHitPolicyDecision::Block {
                    reason_code: KnowledgeReasonCode::BackendTrustBlocked,
                }
            } else {
                KnowledgeHitPolicyDecision::Allow {
                    trust_tier: KnowledgeTrustTier::Trusted,
                }
            }
        }
    }
    let deps = query::deps_with_policy(
        vec![scored_required("z-required", entries)?],
        Arc::new(DenyHighScore),
    )?
    .with_prompt_retrieval_overrides(zen_agent_app::KnowledgePromptRetrievalOverrides {
        top_k: None,
        timeout_ms: None,
        score_threshold: Some(0.5),
        include_citations: None,
    });
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_memory_aware_with_max_context_units(Some(LARGE_WINDOW))
        .await?;
    query::submit(&app, "setup", blocked).await
}

#[tokio::test]
async fn selection_does_not_reserve_a_slot_for_a_below_threshold_hit() -> Result<()> {
    selection(
        vec![
            scored_required("z-required", &[("below threshold", 100)])?,
            registration("a-optional", false, Some("above threshold")),
        ],
        Some(1),
        Some(0.5),
        &["above threshold"],
    )
    .await
}

#[tokio::test]
async fn selection_keeps_required_at_the_threshold_ahead_of_a_higher_score() -> Result<()> {
    selection(
        vec![
            scored_required("z-required", &[("at threshold", 100)])?,
            registration("a-optional", false, Some("above threshold")),
        ],
        Some(1),
        Some(0.1),
        &["at threshold"],
    )
    .await
}

#[tokio::test]
async fn selection_filtered_hit_cannot_replace_an_oversized_eligible_hit() -> Result<()> {
    selection(
        vec![scored_required(
            "z-required",
            &[(&"r".repeat(5000), 900), ("below threshold", 100)],
        )?],
        None,
        Some(0.5),
        &[],
    )
    .await
}

#[tokio::test]
async fn selection_blocks_if_top_k_cannot_cover_each_required_source() -> Result<()> {
    selection(
        vec![
            registration("a-required", true, Some("first")),
            registration("z-required", true, Some("other")),
        ],
        Some(1),
        None,
        &[],
    )
    .await
}

#[tokio::test]
async fn selection_reserves_one_hit_per_required_source_before_second_hits() -> Result<()> {
    let first = "f".repeat(1500);
    let other = "z".repeat(1500);
    let a = scored_required("a-required", &[(&first, 950), (&"x".repeat(1500), 950)])?;
    selection(
        vec![a, registration("z-required", true, Some(&other))],
        None,
        None,
        &[&first, &other],
    )
    .await
}

#[tokio::test]
async fn selection_keeps_required_representative_for_a_shared_uri() -> Result<()> {
    let backend = |id: &str, required, excerpt: &str| {
        let mut entry = registration(id, required, None);
        let mut result = result_with_excerpt(excerpt);
        result.hits[0].citation.reference.backend_id = entry.descriptor.backend_id.clone();
        entry.retriever = Arc::new(FixedRetriever {
            calls: Arc::default(),
            result,
        });
        entry
    };
    selection(
        vec![
            backend("a-optional", false, "optional alias"),
            backend("z-required", true, "required alias"),
        ],
        None,
        None,
        &["required alias"],
    )
    .await
}

fn section_policy(bytes: Option<usize>, units: Option<u32>) -> ContextBudgetPolicy {
    let mut policy = ContextBudgetPolicy::legacy_default();
    policy.section_budgets = vec![ContextSectionBudget {
        kind: "knowledge".into(),
        priority: ContextSectionPriority::Low,
        max_rendered_bytes: bytes,
        max_context_units: units,
    }];
    policy
}

#[tokio::test]
async fn explicit_caps_are_shared_by_required_and_optional_hits() -> Result<()> {
    let required = "required".repeat(35);
    let optional = "optional".repeat(35);
    for policy in [
        section_policy(Some(500), None),
        section_policy(None, Some(125)),
    ] {
        let app = RuntimeTestBuilder::sqlite()
            .with_context_budget_policy(policy)
            .with_knowledge_deps(dependencies(Some(&required), Some(&optional)))
            .build_memory_aware_with_max_context_units(Some(LARGE_WINDOW))
            .await?;
        let session = app.session().start_session().await?;
        app.session()
            .submit_prompt(session.session_id, "setup".into())
            .await?;
        let requests = app.captured_requests_for_test();
        assert_eq!(requests.len(), 1);
        let system = requests[0]
            .messages
            .iter()
            .find(|message| {
                message.role == ModelMessageRole::System
                    && message.content.contains("[Retrieved Knowledge]")
            })
            .expect("protected knowledge section");
        assert!(system.content.contains(&required));
        assert!(!system.content.contains("knowledge://a-optional/"));
        assert!(!system.content.contains("optionaloptional"));
    }
    Ok(())
}

#[tokio::test]
async fn explicit_section_cap_cannot_silently_clip_required_knowledge() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(section_policy(Some(200), None))
        .with_knowledge_deps(dependencies(Some(&"a".repeat(500)), None))
        .build_memory_aware_with_max_context_units(Some(LARGE_WINDOW))
        .await?;
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(session.session_id, "setup".into())
        .await;
    assert!(app.captured_requests_for_test().is_empty());
    assert!(result.unwrap_err().chain().any(|cause| cause
        .to_string()
        .contains("knowledge.required_context_exceeds_budget")));
    Ok(())
}
