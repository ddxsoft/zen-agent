use anyhow::Result;
use async_trait::async_trait;
use std::time::Duration;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextFinalGuardEvaluatedPayload, ContextSignalEmittedPayload, ModelCallStartedPayload,
    ModelMessage, ModelReliabilityPolicy, NormalizedProviderError,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ChatModelPort, ModelAttemptContext, ModelRouteDescriptor,
};

#[derive(Clone)]
struct FallbackEvidenceModel;

#[derive(Clone)]
struct ProjectionFaultModel;

#[async_trait]
impl ChatModelPort for ProjectionFaultModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("projection fault is noninterfering"),
            },
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "p".repeat(zen_agent_domain::CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES + 1),
            model: "projection-fault-model".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[async_trait]
impl ChatModelPort for FallbackEvidenceModel {
    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<zen_agent_ports::ChatCompletionWithUsage> {
        Ok(zen_agent_ports::ChatCompletionWithUsage {
            completion: self.complete_attempt(request, attempt).await?,
            usage: Some(zen_agent_ports::NormalizedProviderUsage {
                input_tokens: Some(0),
                output_tokens: None,
                total_tokens: None,
            }),
        })
    }
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("attempt-aware completion is required")
    }

    async fn complete_attempt(
        &self,
        _request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        if attempt.fallback_route_index.is_some() {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("fallback evidence ok"),
                },
            });
        }
        Err(NormalizedProviderError::timeout("force fallback evidence").into())
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "primary-evidence".to_owned(),
            model: "primary-evidence-model".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }

    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        Ok(match fallback {
            None => requested,
            Some(_) => Some(requested.unwrap_or(1_024).min(1_024)),
        })
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 1,
            max_total_attempts: 2,
            base_delay_ms: 0,
            max_delay_ms: 0,
            client_rebuild_after_failures: None,
            fallback_enabled: true,
        }
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        vec![ModelRouteDescriptor::from_provider_status(
            "fallback-evidence-route",
            "fallback-evidence-provider",
            "fallback-evidence-model",
            true,
            false,
            None,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )]
    }
}

#[tokio::test]
async fn runtime_events_dual_write_one_route_specific_v2_projection_per_attempt() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(FallbackEvidenceModel)
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "typed evidence fallback prompt".to_owned(),
        )
        .await?;
    assert_eq!(reply.assistant_text, "fallback evidence ok");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let signal: ContextSignalEmittedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ContextSignalEmitted")
            .expect("context signal")
            .payload_json,
    )?;
    let signal_v2 = signal
        .context_control_evidence_v2
        .expect("context signal V2");
    assert_eq!(signal_v2.schema_revision, 2);
    assert_eq!(
        signal_v2
            .budget
            .expect("budget section")
            .final_guard_evaluation
            .as_deref(),
        Some("not_evaluated")
    );
    assert_eq!(
        signal_v2
            .calibration
            .expect("calibration section")
            .evaluation
            .as_deref(),
        Some("not_evaluated")
    );

    let starts = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    let guards = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .map(|event| serde_json::from_str::<ContextFinalGuardEvaluatedPayload>(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(starts.len(), 2);
    assert_eq!(guards.len(), 2);
    for (start, guard) in starts.iter().zip(&guards) {
        assert_eq!(start.provider, guard.provider);
        assert_eq!(start.model, guard.model);
        assert_eq!(
            serde_json::to_vec(&start.context_control_evidence_v2)?,
            serde_json::to_vec(&guard.context_control_evidence_v2)?,
        );
        let evidence = start
            .context_control_evidence_v2
            .as_ref()
            .expect("attempt V2");
        // The same reserve can be a conservative default or a known limit.
        let budget = serde_json::to_value(evidence.budget.as_ref().expect("budget section"))?;
        assert_eq!(budget["output_reserve_units"], 1_024);
        if start.is_fallback {
            assert_eq!(
                budget["degraded_reason"],
                "provider_window_missing_fallback"
            );
            assert_eq!(budget["output_reserve_source"], "effective_limit");
            assert_eq!(budget["output_limit_units"], 1_024);
        } else {
            assert!(budget["degraded_reason"].is_null());
            assert_eq!(budget["output_reserve_source"], "unknown_limit_default");
            assert!(budget.get("output_limit_units").is_none());
        }
        let calibration = evidence.calibration.as_ref().expect("calibration section");
        assert_eq!(calibration.evaluation.as_deref(), Some("evaluated"));
        assert_eq!(
            calibration.provider_id.as_deref(),
            Some(start.provider.as_str())
        );
        assert_eq!(calibration.model_id.as_deref(), Some(start.model.as_str()));
        assert_eq!(
            evidence
                .budget
                .as_ref()
                .expect("budget section")
                .provider_call_allowed,
            Some(guard.provider_call_allowed)
        );
        assert!(!start.global_planner_shadow_state.is_empty());
        assert!(guard.hard_input_limit_units > 0);
    }

    let fallback = starts.last().expect("fallback start");
    assert_eq!(fallback.provider, "fallback-evidence-provider");
    assert_eq!(fallback.model, "fallback-evidence-model");
    assert_ne!(
        starts[0].context_control_evidence_v2, fallback.context_control_evidence_v2,
        "primary and fallback projections must be route-specific"
    );
    Ok(())
}

#[tokio::test]
async fn projection_failure_keeps_flat_guard_decision_and_provider_behavior() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(ProjectionFaultModel)
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "projection failure must not block provider".to_owned(),
        )
        .await?;
    assert_eq!(reply.assistant_text, "projection fault is noninterfering");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let model_start: ModelCallStartedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ModelCallStarted")
            .expect("model start")
            .payload_json,
    )?;
    let guard: ContextFinalGuardEvaluatedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
            .expect("final guard")
            .payload_json,
    )?;
    assert!(model_start.context_control_evidence_v2.is_none());
    assert!(guard.context_control_evidence_v2.is_none());
    assert_eq!(
        model_start.context_evidence_projection_degraded_reason,
        Some(zen_agent_domain::EvidenceProjectionDegradedReason::ProjectionFailed)
    );
    assert_eq!(
        guard.context_evidence_projection_degraded_reason,
        model_start.context_evidence_projection_degraded_reason
    );
    assert!(guard.provider_call_allowed);
    assert_eq!(guard.reason, "within_hard_limit");
    Ok(())
}

#[tokio::test]
async fn evidence_distinguishes_unknown_from_zero() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(FallbackEvidenceModel)
        .await?;
    let session = app.session().start_session().await?.session_id;
    app.session()
        .submit_prompt(session.clone(), "must keep PRIVATE_MARKER".into())
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(session.clone(), 0)
        .await?;
    let mut guards = events
        .iter()
        .filter(|e| e.event_kind == "ContextFinalGuardEvaluated")
        .map(|e| serde_json::from_str::<serde_json::Value>(&e.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(guards.len(), 2);
    for guard in &mut guards {
        let mut future = guard.clone();
        future["context_attempt_metrics_v1"] = serde_json::json!({"future":true});
        let old: ContextFinalGuardEvaluatedPayload = serde_json::from_value(future)?;
        assert!(old.context_control_evidence_v2.is_some());
    }
    for start in events.iter().filter(|e| e.event_kind == "ModelCallStarted") {
        let mut future: serde_json::Value = serde_json::from_str(&start.payload_json)?;
        future["context_attempt_metrics_v1"] = serde_json::json!({"future":true});
        let old: ModelCallStartedPayload = serde_json::from_value(future)?;
        assert!(old.context_control_evidence_v2.is_some());
    }
    for guard in &guards {
        let metrics = &guard["context_attempt_metrics_v1"];
        assert_eq!(metrics["schema_revision"], 1);
        assert!(!metrics.to_string().contains("PRIVATE_MARKER"));
        assert_eq!(
            metrics["constraint_coverage"],
            serde_json::json!({"verified":1,"required":1})
        );
        let start: serde_json::Value = events
            .iter()
            .filter(|e| e.event_kind == "ModelCallStarted")
            .map(|e| serde_json::from_str::<serde_json::Value>(&e.payload_json).unwrap())
            .find(|e| e["attempt_id"] == guard["attempt_id"])
            .unwrap();
        assert_eq!(&start["context_attempt_metrics_v1"], metrics);
        let total: u64 = metrics["source_units"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum();
        assert_eq!(guard["estimated_input_units"], total);
        assert!(metrics["source_units"]["current_user"].as_u64().unwrap() > 0);
        assert!(metrics["saved_units"].is_i64());
    }
    use serde_json::{json, Value};
    use zen_agent_domain::{latest_context_attempt, ContextAttemptEvent};
    let rows = events
        .iter()
        .map(|e| ContextAttemptEvent {
            session_id: &session,
            sequence_no: e.sequence_no,
            kind: &e.event_kind,
            payload_json: &e.payload_json,
        })
        .collect::<Vec<_>>();
    let report = zen_agent_domain::aggregate_context_attempts(
        "workspace",
        rows.iter().copied().map(|e| (e, true)),
    );
    assert_eq!(report.groups.len(), 2);
    assert!(report
        .groups
        .iter()
        .all(|g| g.preparations == 1 && g.p50_micros == g.p95_micros));
    let observed = latest_context_attempt(&session, &rows, true).unwrap();
    assert_eq!(observed.actual_input_tokens, Some(0));
    assert!(observed.is_complete());
    assert_eq!(
        observed.task_outcome,
        Some(zen_agent_domain::ContextTaskOutcome::Completed)
    );
    let mut doubled = rows.clone();
    doubled.push(
        *rows
            .iter()
            .find(|r| r.kind == "ProviderUsageRecorded")
            .unwrap(),
    );
    assert_eq!(
        latest_context_attempt(&session, &doubled, true)
            .unwrap()
            .actual_input_tokens,
        None
    );
    let resolve = |g: &Value, usages: &[Value], complete| {
        let mut start = g.clone();
        start["private"] = json!("PRIVATE_MARKER");
        let start = start.to_string();
        let payload = g.to_string();
        let make = |sequence_no, kind, payload_json| ContextAttemptEvent {
            session_id: "s",
            sequence_no,
            kind,
            payload_json,
        };
        let strings: Vec<_> = usages.iter().map(Value::to_string).collect();
        let mut rows = vec![
            make(1, "ModelCallStarted", &start),
            make(2, "ContextFinalGuardEvaluated", &payload),
        ];
        rows.extend(
            strings
                .iter()
                .enumerate()
                .map(|(i, s)| make(i as i64 + 3, "ProviderUsageRecorded", s)),
        );
        let view = latest_context_attempt("s", &rows, complete).unwrap();
        assert!(!serde_json::to_string(&view)
            .unwrap()
            .contains("PRIVATE_MARKER"));
        rows.push(make(100, "ModelCallStarted", "{"));
        assert!(latest_context_attempt("s", &rows, true).is_none());
        view
    };
    let mut g = guards.pop().unwrap();
    let mut old = g.clone();
    old.as_object_mut()
        .unwrap()
        .remove("context_attempt_metrics_v1");
    old.as_object_mut()
        .unwrap()
        .remove("context_control_evidence_v2");
    let _: ContextFinalGuardEvaluatedPayload = serde_json::from_value(old.clone())?;
    let legacy = resolve(&old, &[], true);
    assert_eq!(legacy.actual_input_tokens, None);
    assert_eq!(legacy.saved_units, None);
    old["hard_input_limit_units"] = json!(0);
    old["estimated_input_units"] = json!(0);
    assert_eq!(resolve(&old, &[], true).estimated_input_units, None);
    let u = json!({"provider":g["provider"],"model":g["model"],"task_id":g["task_id"],"invocation_id":g["attempt_id"],"model_call_id":g["model_call_id"],"input_tokens":0,"route_digest":g["context_attempt_metrics_v1"]["route_digest"],"estimator_revision":1});
    let known = resolve(&g, std::slice::from_ref(&u), true);
    assert_eq!(known.actual_input_tokens, Some(0));
    assert!(known.is_complete());
    assert_eq!(resolve(&g, &[], true).actual_input_tokens, None);
    let mut omitted = u.clone();
    omitted.as_object_mut().unwrap().remove("invocation_id");
    assert_eq!(resolve(&g, &[omitted], true).actual_input_tokens, None);
    let mut invalid = g.clone();
    invalid["context_attempt_metrics_v1"]["drop_reasons"]["PRIVATE_MARKER"] = json!(1);
    assert!(resolve(&invalid, &[], true).drop_reasons.is_empty());
    let mut mismatched = g.clone();
    mismatched["context_control_evidence_v2"]["calibration"]["model_id"] = json!("PRIVATE_MARKER");
    assert_eq!(
        resolve(&mismatched, std::slice::from_ref(&u), true).actual_input_tokens,
        None
    );
    assert_eq!(
        resolve(&g, &[u.clone(), u.clone()], true).actual_input_tokens,
        None
    );
    assert_eq!(
        resolve(&g, std::slice::from_ref(&u), false).actual_input_tokens,
        None
    );
    for key in [
        "provider",
        "task_id",
        "model",
        "invocation_id",
        "model_call_id",
        "route_digest",
        "estimator_revision",
    ] {
        let mut other = u.clone();
        other[key] = json!("PRIVATE_MARKER");
        assert_eq!(resolve(&g, &[other], true).actual_input_tokens, None);
    }
    g["context_attempt_metrics_v1"]["before_units"] =
        json!(g["estimated_input_units"].as_u64().unwrap() - 48);
    g["context_attempt_metrics_v1"]["saved_units"] = json!(-48);
    let expanded = resolve(&g, &[], true);
    assert_eq!(expanded.saved_units, Some(-48));
    g["context_attempt_metrics_v1"]["source_units"]["PRIVATE_MARKER"] = json!(0);
    assert_eq!(resolve(&g, &[], true).source_units, None);

    Ok(())
}

mod review {
    use super::*;
    use serde_json::{json, Value};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use zen_agent_domain::{
        aggregate_context_attempts, latest_context_attempt, ContextAttemptEvent,
    };

    async fn fixture() -> Result<Value> {
        let app = zen_agent_app::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(FallbackEvidenceModel)
            .await?;
        let session = app.session().start_session().await?.session_id;
        app.session()
            .submit_prompt(session.clone(), "must keep".into())
            .await?;
        let events = app.session().list_runtime_events_after(session, 0).await?;
        Ok(serde_json::from_str(
            &events
                .iter()
                .rev()
                .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
                .unwrap()
                .payload_json,
        )?)
    }

    fn inspect(
        start: &Value,
        guard: &Value,
        usage: &Value,
    ) -> (
        zen_agent_domain::ContextAttemptView,
        zen_agent_domain::AttemptRollupReport,
    ) {
        let payloads = [start.to_string(), guard.to_string(), usage.to_string()];
        let rows = [
            "ModelCallStarted",
            "ContextFinalGuardEvaluated",
            "ProviderUsageRecorded",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| ContextAttemptEvent {
            session_id: "s",
            sequence_no: i as i64 + 1,
            kind,
            payload_json: &payloads[i],
        })
        .collect::<Vec<_>>();
        (
            latest_context_attempt("s", &rows, true).unwrap(),
            aggregate_context_attempts("w", rows.into_iter().map(|r| (r, true))),
        )
    }

    #[tokio::test]
    async fn review_attempt_modes_partition_samples() -> Result<()> {
        let mut g = fixture().await?;
        let group = |g: &Value| inspect(g, g, &Value::Null).1.groups.pop().unwrap().key;
        let wire = "context_control_evidence_v2";
        g[wire]["frontier"]["effective_mode"] = json!("legacy");
        let legacy = group(&g);
        g[wire]["frontier"]["effective_mode"] = json!("bounded");
        let bounded = group(&g);
        assert_ne!(legacy, bounded);
        g[wire]["frontier"]["semantic_fold"] = json!({"evaluation":"evaluated","mode":"canary"});
        g["context_attempt_metrics_v1"]["semantic_fold_evaluated"] = json!(true);
        assert_ne!(bounded, group(&g));
        g[wire]["frontier"]
            .as_object_mut()
            .unwrap()
            .remove("semantic_fold");
        assert_eq!(inspect(&g, &g, &Value::Null).1.unclassified_attempts, 1);
        g[wire]["frontier"]["semantic_fold"] = json!({"evaluation":"evaluated"});
        assert_eq!(inspect(&g, &g, &Value::Null).1.unclassified_attempts, 1);
        Ok(())
    }

    #[tokio::test]
    async fn review_attempt_route_conflicts() -> Result<()> {
        let mut g = fixture().await?;
        let mut s = g.clone();
        s["route_id"] = json!("different-route");
        assert_eq!(inspect(&s, &g, &Value::Null).1.unclassified_attempts, 1);
        g["route_id"] = s["route_id"].clone();
        assert_eq!(inspect(&s, &g, &Value::Null).1.unclassified_attempts, 1);
        assert!(inspect(&s, &g, &Value::Null).0.source_units.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn review_attempt_new_usage_requires_keys() -> Result<()> {
        let mut g = fixture().await?;
        let u = json!({"task_id":g["task_id"],"invocation_id":g["attempt_id"],"provider":g["provider"],"model":g["model"],"input_tokens":0});
        let mut keyed = u.clone();
        keyed["model_call_id"] = g["model_call_id"].clone();
        assert_eq!(inspect(&g, &g, &keyed).0.actual_input_tokens, None);
        let mut routed = u.clone();
        routed["route_digest"] = g["context_attempt_metrics_v1"]["route_digest"].clone();
        assert_eq!(inspect(&g, &g, &routed).0.actual_input_tokens, None);
        g.as_object_mut()
            .unwrap()
            .remove("context_attempt_metrics_v1");
        assert_eq!(inspect(&g, &g, &u).0.actual_input_tokens, Some(0));
        Ok(())
    }

    #[tokio::test]
    async fn review_attempt_blocked_omits_unsent_costs() -> Result<()> {
        let mut g = fixture().await?;
        g["context_attempt_metrics_v1"]["locally_blocked"] = json!(true);
        let (v, r) = inspect(&g, &g, &Value::Null);
        assert_eq!(v.locally_blocked, Some(true));
        assert!(v.estimated_input_units.is_some() && v.preparation_micros.is_some());
        assert!(
            v.source_units.is_none()
                && v.saved_units.is_none()
                && v.projection_reused.is_none()
                && v.constraint_coverage.is_none()
        );
        assert_eq!(r.groups[0].comparable_samples, 0);
        assert_eq!(r.groups[0].projection_samples, 0);
        Ok(())
    }

    #[derive(Clone, Default)]
    struct PreparationFault(Arc<AtomicBool>);
    #[async_trait]
    impl ChatModelPort for PreparationFault {
        async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
            ProjectionFaultModel.complete(request).await
        }
        fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
            FallbackEvidenceModel.capability_metadata()
        }
        fn effective_output_limit(
            &self,
            _: Option<usize>,
            requested: Option<u32>,
        ) -> Result<Option<u32>> {
            anyhow::ensure!(!self.0.load(Ordering::SeqCst), "preparation failed");
            Ok(requested)
        }
    }

    #[tokio::test]
    async fn review_attempt_preparation_failure_supersedes_success() -> Result<()> {
        let model = PreparationFault::default();
        let app = zen_agent_app::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?.session_id;
        app.session()
            .submit_prompt(session.clone(), "first".into())
            .await?;
        model.0.store(true, Ordering::SeqCst);
        assert!(app
            .session()
            .submit_prompt(session.clone(), "second".into())
            .await
            .is_err());
        let events = app
            .session()
            .list_runtime_events_after(session.clone(), 0)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|e| e.event_kind == "ModelCallStarted")
                .count(),
            1
        );
        let rows = events
            .iter()
            .map(|e| ContextAttemptEvent {
                session_id: &session,
                sequence_no: e.sequence_no,
                kind: &e.event_kind,
                payload_json: &e.payload_json,
            })
            .collect::<Vec<_>>();
        let v = latest_context_attempt(&session, &rows, true).unwrap();
        assert_eq!(v.locally_blocked, Some(true));
        assert!(v.estimated_input_units.is_none() && v.source_units.is_none());
        Ok(())
    }
    #[tokio::test]
    async fn review_attempt_mixed_correction_coverage() -> Result<()> {
        for (prompt, count) in [
            ("目标：迁移支付模块\n必须使用 SQLite", 1),
            ("目标：迁移支付模块，必须使用 SQLite", 2),
            ("必须使用 SQLite\n不要部署", 2),
        ] {
            let app = zen_agent_app::RuntimeTestBuilder::sqlite()
                .build_app_with_chat_model(PreparationFault::default())
                .await?;
            let session = app.session().start_session().await?.session_id;
            app.session()
                .submit_prompt(session.clone(), prompt.into())
                .await?;
            let events = app
                .session()
                .list_runtime_events_after(session.clone(), 0)
                .await?;
            let n = events
                .iter()
                .find(|e| e.event_kind == "UserPromptSubmitted")
                .unwrap()
                .sequence_no;
            for text in [
                format!("更正约束 #{n}：必须使用 PostgreSQL"),
                "continue".into(),
            ] {
                app.session().submit_prompt(session.clone(), text).await?;
                let events = app
                    .session()
                    .list_runtime_events_after(session.clone(), 0)
                    .await?;
                let guard: Value = serde_json::from_str(
                    &events
                        .iter()
                        .rev()
                        .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
                        .unwrap()
                        .payload_json,
                )?;
                assert_eq!(
                    guard["context_attempt_metrics_v1"]["constraint_coverage"],
                    json!({"required":count,"verified":count})
                );
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn review_attempt_reaffirmation_after_correction() -> Result<()> {
        let app = zen_agent_app::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(PreparationFault::default())
            .await?;
        let session = app.session().start_session().await?.session_id;
        app.session()
            .submit_prompt(session.clone(), "only use A".into())
            .await?;
        let events = app
            .session()
            .list_runtime_events_after(session.clone(), 0)
            .await?;
        let n = events
            .iter()
            .find(|e| e.event_kind == "UserPromptSubmitted")
            .unwrap()
            .sequence_no;
        app.session()
            .submit_prompt(
                session.clone(),
                format!("correct constraint #{n}: only use B"),
            )
            .await?;
        app.session()
            .submit_prompt(session.clone(), "only use A".into())
            .await?;
        let events = app
            .session()
            .list_runtime_events_after(session.clone(), 0)
            .await?;
        let g: Value = serde_json::from_str(
            &events
                .iter()
                .rev()
                .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
                .unwrap()
                .payload_json,
        )?;
        assert_eq!(
            g["context_attempt_metrics_v1"]["constraint_coverage"],
            json!({"required":2,"verified":2})
        );
        Ok(())
    }
}
