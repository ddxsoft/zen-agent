use zen_agent_client::{ContextControlEvidenceV2ClientSnapshot, ContextEvidenceReasonSnapshot};
use zen_agent_proto::control::{
    diagnostics_control_server::{DiagnosticsControl, DiagnosticsControlServer},
    AssemblyEvidenceV2Snapshot, BootstrapManagedRuntimeReply, BootstrapManagedRuntimeRequest,
    BudgetEvidenceV2Snapshot, BudgetUsageSnapshot, CalibrationEvidenceV2Snapshot,
    ContextControlEvidenceV2Snapshot, ContextEvidenceReasonCountSnapshot,
    FrontierEvidenceV2Snapshot, GetAggregatedDiagnosticsReply, GetAggregatedDiagnosticsRequest,
    GetCanaryPromotionAssessmentReply, GetCanaryPromotionAssessmentRequest, GetReadinessReply,
    GetReadinessRequest, GetSessionDiagnosticsReply, GetSessionDiagnosticsRequest, GetSessionReply,
    GetTaskDiagnosticsReply, GetTaskDiagnosticsRequest, GetWorkspaceReductionMetricsReply,
    GetWorkspaceReductionMetricsRequest, ListCanaryPromotionAssessmentsReply,
    ListCanaryPromotionAssessmentsRequest, ListExternalSourceTrustPoliciesReply,
    ListExternalSourceTrustPoliciesRequest, RecallEvidenceV2Snapshot,
    RecordCanaryPromotionAssessmentReply, RecordCanaryPromotionAssessmentRequest,
    ReductionEvidenceV2Snapshot, SemanticFoldEvidenceV2Snapshot,
    UpsertExternalSourceTrustPolicyReply, UpsertExternalSourceTrustPolicyRequest,
};

#[test]
fn typed_context_evidence_contract_is_public_and_unknown_safe() {
    let snapshot = ContextControlEvidenceV2ClientSnapshot {
        schema_revision: 2,
        budget: None,
        assembly: None,
        reduction: None,
        frontier: None,
        recall: None,
        calibration: None,
    };

    assert_eq!(snapshot.schema_revision, 2);
    assert_eq!(
        ContextEvidenceReasonSnapshot::Unknown.canonical_name(),
        "unknown"
    );
    assert_eq!(
        ContextEvidenceReasonSnapshot::Known("release_default".to_owned()).canonical_name(),
        "release_default"
    );
}

#[test]
fn diagnostics_snapshot_carries_additive_context_evidence_fields() {
    let snapshot = zen_agent_client::SessionDiagnosticsSnapshot::empty_for_test();

    assert!(snapshot.context_control_evidence_v2.is_none());
    assert!(snapshot.context_evidence_authority_source.is_none());
    assert_eq!(snapshot.context_evidence_conflict_count, 0);
    assert!(snapshot.context_evidence_degraded_reason.is_none());
}

#[derive(Default)]
struct EvidenceDiagnosticsServer;

#[tonic::async_trait]
impl DiagnosticsControl for EvidenceDiagnosticsServer {
    async fn get_session_diagnostics(
        &self,
        request: tonic::Request<GetSessionDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetSessionDiagnosticsReply>, tonic::Status> {
        let session_id = request.into_inner().session_id;
        if session_id == "missing-session" {
            return Ok(tonic::Response::new(GetSessionDiagnosticsReply::default()));
        }
        let mut reply = GetSessionDiagnosticsReply {
            session: Some(GetSessionReply {
                session_id: session_id.clone(),
                ..Default::default()
            }),
            budget_usage: Some(BudgetUsageSnapshot {
                session_id: session_id.clone(),
                ..Default::default()
            }),
            latest_context_pressure_state: if session_id == "zero-legacy" {
                String::new()
            } else {
                "ok".to_owned()
            },
            latest_context_used_units: if session_id == "zero-legacy" { 0 } else { 810 },
            latest_context_max_units: if session_id == "zero-legacy" { 0 } else { 6278 },
            active_provider: if session_id == "zero-legacy" {
                String::new()
            } else {
                "provider-a".to_owned()
            },
            active_model: if session_id == "zero-legacy" {
                String::new()
            } else {
                "model-a".to_owned()
            },
            ..Default::default()
        };

        if session_id != "legacy" && session_id != "zero-legacy" {
            let unknown = session_id == "unknown";
            let unsafe_inputs = if session_id == "unsafe" {
                serde_json::from_str::<serde_json::Value>(include_str!(
                    "../../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
                ))
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|case| case["input"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
            } else {
                vec!["shareable_fact".to_owned()]
            };
            reply.context_control_evidence_v2 = Some(ContextControlEvidenceV2Snapshot {
                schema_revision: if session_id == "future-root" { 3 } else { 2 },
                budget: Some(BudgetEvidenceV2Snapshot {
                    section_schema_revision: 1,
                    effective_estimated_input_units: 810,
                    hard_input_limit_units: 6278,
                    pressure_state: "ok".to_owned(),
                    final_guard_evaluation: "evaluated".to_owned(),
                    final_guard_state: "safe".to_owned(),
                    final_guard_reason: "within_hard_limit".to_owned(),
                    provider_call_allowed: Some(true),
                    ..Default::default()
                }),
                assembly: (session_id != "partial").then(|| AssemblyEvidenceV2Snapshot {
                    section_schema_revision: 1,
                    request_source: "planned".to_owned(),
                    policy_source: "release_default".to_owned(),
                    candidate_count: 1,
                    decision_count: 1,
                    selected_candidate_count: 1,
                    decision_reason_counts: vec![ContextEvidenceReasonCountSnapshot {
                        reason: "required_candidate".to_owned(),
                        count: 1,
                    }],
                    ..Default::default()
                }),
                reduction: (session_id != "partial").then(|| ReductionEvidenceV2Snapshot {
                    section_schema_revision: 1,
                    applied_stages: if unknown {
                        vec!["future_stage".to_owned(), "release_default".to_owned()]
                    } else {
                        vec!["microcompact".to_owned()]
                    },
                    ..Default::default()
                }),
                frontier: (session_id != "partial").then(|| FrontierEvidenceV2Snapshot {
                    section_schema_revision: 1,
                    configured_mode: "bounded".to_owned(),
                    effective_mode: "bounded".to_owned(),
                    resolution_reason: "release_default_selected".to_owned(),
                    selection: "committed".to_owned(),
                    semantic_fold: (session_id != "semantic-absent").then(|| {
                        SemanticFoldEvidenceV2Snapshot {
                            evaluation: "evaluated".to_owned(),
                            mode: "canary".to_owned(),
                            attempt_state: if unknown {
                                "future_attempt".to_owned()
                            } else if session_id == "fallback" {
                                "fell_back".to_owned()
                            } else {
                                "succeeded".to_owned()
                            },
                            fallback_reason: if unknown {
                                "future_reason".to_owned()
                            } else if session_id == "fallback" {
                                "provider_failure".to_owned()
                            } else {
                                String::new()
                            },
                            outbound_digest_sha256:
                                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                                    .to_owned(),
                            outbound_policy_decision: "allow".to_owned(),
                            outbound_policy_revision: 1,
                            outbound_data_classes: unsafe_inputs,
                            summary_bytes: Some(512),
                            summary_units: Some(128),
                            input_tokens: Some(256),
                            output_tokens: Some(64),
                            total_tokens: Some(320),
                            estimated_cost_micros: Some(500),
                            cost_state: "estimated".to_owned(),
                            latency_micros: Some(100_000),
                        }
                    }),
                    ..Default::default()
                }),
                recall: (session_id != "partial").then(|| RecallEvidenceV2Snapshot {
                    section_schema_revision: 1,
                    configured_mode: "release_default".to_owned(),
                    production_path: "normalized".to_owned(),
                    runtime_reason: "release_default".to_owned(),
                    reason_counts: vec![ContextEvidenceReasonCountSnapshot {
                        reason: "selected".to_owned(),
                        count: 1,
                    }],
                    ..Default::default()
                }),
                calibration: (session_id != "partial").then(|| CalibrationEvidenceV2Snapshot {
                    section_schema_revision: 1,
                    evaluation: "evaluated".to_owned(),
                    provider_id: "provider-a".to_owned(),
                    model_id: "model-a".to_owned(),
                    runtime_reason: if unknown {
                        "future_reason".to_owned()
                    } else {
                        "release_default".to_owned()
                    },
                    ..Default::default()
                }),
            });
            reply.context_evidence_authority_source = "v2_section".to_owned();
        }

        Ok(tonic::Response::new(reply))
    }

    async fn get_task_diagnostics(
        &self,
        _request: tonic::Request<GetTaskDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetTaskDiagnosticsReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("get_task_diagnostics"))
    }

    async fn get_aggregated_diagnostics(
        &self,
        _request: tonic::Request<GetAggregatedDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetAggregatedDiagnosticsReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("get_aggregated_diagnostics"))
    }

    async fn get_workspace_reduction_metrics(
        &self,
        _request: tonic::Request<GetWorkspaceReductionMetricsRequest>,
    ) -> Result<tonic::Response<GetWorkspaceReductionMetricsReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "get_workspace_reduction_metrics",
        ))
    }

    async fn record_canary_promotion_assessment(
        &self,
        _request: tonic::Request<RecordCanaryPromotionAssessmentRequest>,
    ) -> Result<tonic::Response<RecordCanaryPromotionAssessmentReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "record_canary_promotion_assessment",
        ))
    }

    async fn get_canary_promotion_assessment(
        &self,
        _request: tonic::Request<GetCanaryPromotionAssessmentRequest>,
    ) -> Result<tonic::Response<GetCanaryPromotionAssessmentReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "get_canary_promotion_assessment",
        ))
    }

    async fn list_canary_promotion_assessments(
        &self,
        _request: tonic::Request<ListCanaryPromotionAssessmentsRequest>,
    ) -> Result<tonic::Response<ListCanaryPromotionAssessmentsReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "list_canary_promotion_assessments",
        ))
    }

    async fn get_readiness(
        &self,
        _request: tonic::Request<GetReadinessRequest>,
    ) -> Result<tonic::Response<GetReadinessReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("get_readiness"))
    }

    async fn bootstrap_managed_runtime(
        &self,
        _request: tonic::Request<BootstrapManagedRuntimeRequest>,
    ) -> Result<tonic::Response<BootstrapManagedRuntimeReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("bootstrap_managed_runtime"))
    }

    async fn list_external_source_trust_policies(
        &self,
        _request: tonic::Request<ListExternalSourceTrustPoliciesRequest>,
    ) -> Result<tonic::Response<ListExternalSourceTrustPoliciesReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "list_external_source_trust_policies",
        ))
    }

    async fn upsert_external_source_trust_policy(
        &self,
        _request: tonic::Request<UpsertExternalSourceTrustPolicyRequest>,
    ) -> Result<tonic::Response<UpsertExternalSourceTrustPolicyReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "upsert_external_source_trust_policy",
        ))
    }
}

#[tokio::test]
async fn real_client_maps_full_partial_unknown_future_and_legacy_replies() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(DiagnosticsControlServer::new(EvidenceDiagnosticsServer))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    let endpoint = format!("http://{address}");

    let full =
        zen_agent_client::get_session_diagnostics(endpoint.clone(), "full".to_owned(), 0, 16)
            .await
            .unwrap();
    assert_eq!(
        full.context_control_evidence_v2
            .as_ref()
            .unwrap()
            .schema_revision,
        2
    );
    let full_evidence = full.context_control_evidence_v2.as_ref().unwrap();
    assert!(full_evidence.budget.is_some());
    assert!(full_evidence.assembly.is_some());
    assert!(full_evidence.reduction.is_some());
    assert!(full_evidence.frontier.is_some());
    let semantic = full_evidence
        .frontier
        .as_ref()
        .unwrap()
        .semantic_fold
        .as_ref()
        .unwrap();
    assert_eq!(semantic.attempt_state, "succeeded");
    assert_eq!(semantic.total_tokens, Some(320));
    assert!(full_evidence.recall.is_some());
    assert!(full_evidence.calibration.is_some());
    assert_eq!(
        full.context_evidence_authority_source.as_deref(),
        Some("v2_section")
    );
    assert_eq!(full.context_evidence_conflict_count, 0);

    let partial =
        zen_agent_client::get_session_diagnostics(endpoint.clone(), "partial".to_owned(), 0, 16)
            .await
            .unwrap();
    assert!(partial
        .context_control_evidence_v2
        .as_ref()
        .unwrap()
        .recall
        .is_none());
    assert!(partial
        .context_control_evidence_v2
        .as_ref()
        .unwrap()
        .calibration
        .is_none());

    let unknown =
        zen_agent_client::get_session_diagnostics(endpoint.clone(), "unknown".to_owned(), 0, 16)
            .await
            .unwrap();
    let evidence = unknown.context_control_evidence_v2.as_ref().unwrap();
    assert_eq!(
        evidence
            .calibration
            .as_ref()
            .unwrap()
            .runtime_reason
            .as_ref()
            .unwrap()
            .canonical_name(),
        "unknown"
    );
    assert!(evidence
        .reduction
        .as_ref()
        .unwrap()
        .applied_stages
        .iter()
        .all(|reason| reason.canonical_name() == "unknown"));
    let unknown_semantic = evidence
        .frontier
        .as_ref()
        .unwrap()
        .semantic_fold
        .as_ref()
        .unwrap();
    assert_eq!(unknown_semantic.attempt_state, "future_attempt");
    assert_eq!(
        unknown_semantic.fallback_reason.as_deref(),
        Some("future_reason")
    );

    let fallback =
        zen_agent_client::get_session_diagnostics(endpoint.clone(), "fallback".to_owned(), 0, 16)
            .await
            .unwrap();
    let fallback_semantic = fallback
        .context_control_evidence_v2
        .unwrap()
        .frontier
        .unwrap()
        .semantic_fold
        .unwrap();
    assert_eq!(fallback_semantic.attempt_state, "fell_back");
    assert_eq!(
        fallback_semantic.fallback_reason.as_deref(),
        Some("provider_failure")
    );

    let absent = zen_agent_client::get_session_diagnostics(
        endpoint.clone(),
        "semantic-absent".to_owned(),
        0,
        16,
    )
    .await
    .unwrap();
    assert!(absent
        .context_control_evidence_v2
        .unwrap()
        .frontier
        .unwrap()
        .semantic_fold
        .is_none());

    let unsafe_snapshot =
        zen_agent_client::get_session_diagnostics(endpoint.clone(), "unsafe".to_owned(), 0, 16)
            .await
            .unwrap();
    let encoded = format!("{unsafe_snapshot:?}");
    let corpus: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    ))
    .unwrap();
    for case in corpus.as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        assert!(
            !encoded.contains(input),
            "client leaked safety corpus input"
        );
    }

    let future = zen_agent_client::get_session_diagnostics(
        endpoint.clone(),
        "future-root".to_owned(),
        0,
        16,
    )
    .await
    .unwrap();
    assert_eq!(
        future.context_control_evidence_v2.unwrap().schema_revision,
        3
    );

    let legacy = zen_agent_client::get_session_diagnostics(
        endpoint.clone(),
        "legacy".to_owned(),
        0,
        16,
    )
    .await
    .unwrap();
    assert!(legacy.context_control_evidence_v2.is_none());
    assert_eq!(legacy.latest_context_pressure_state.as_deref(), Some("ok"));
    assert_eq!(legacy.latest_context_used_units, Some(810));
    assert_eq!(legacy.latest_context_max_units, Some(6278));
    assert_eq!(legacy.active_provider.as_deref(), Some("provider-a"));
    assert_eq!(legacy.active_model.as_deref(), Some("model-a"));

    let zero_legacy = zen_agent_client::get_session_diagnostics(
        endpoint.clone(),
        "zero-legacy".to_owned(),
        0,
        16,
    )
    .await
    .unwrap();
    assert!(zero_legacy.context_control_evidence_v2.is_none());
    assert_eq!(zero_legacy.latest_context_pressure_state, None);
    assert_eq!(zero_legacy.latest_context_used_units, None);
    assert_eq!(zero_legacy.latest_context_max_units, None);
    assert_eq!(zero_legacy.active_provider, None);
    assert_eq!(zero_legacy.active_model, None);
    assert_eq!(zero_legacy.context_evidence_conflict_count, 0);

    let missing_err = zen_agent_client::get_session_diagnostics(
        endpoint,
        "missing-session".to_owned(),
        0,
        16,
    )
    .await
    .expect_err("missing required session sub-message must fail closed");
    match missing_err {
        zen_agent_client::ClientError::RpcFailed { code, .. } => {
            assert_eq!(code, "MISSING_FIELD");
        }
        other => panic!("expected RpcFailed(MISSING_FIELD), got {other:?}"),
    }

    server.abort();
}
