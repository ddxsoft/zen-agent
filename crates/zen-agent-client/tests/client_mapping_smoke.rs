use zen_agent_client::snapshots::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, RuntimeEventSnapshot, SessionSnapshot,
    TaskSnapshot,
};

#[test]
fn shared_snapshot_types_are_public_from_single_module() {
    let task = TaskSnapshot {
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: "RUNNING".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: "hello".to_owned(),
        task_event_count: 1,
        last_event_type: "task.started".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: String::new(),
        latest_background_job_id: String::new(),
        latest_background_job_state: String::new(),
    };
    assert_eq!(task.task_id, "task-1");

    let _approval: Option<ApprovalRequestSnapshot> = None;
    let _background: Option<BackgroundJobSnapshot> = None;
    let _event: Option<RuntimeEventSnapshot> = None;
    let _session: Option<SessionSnapshot> = None;
}

#[test]
fn crate_root_reexports_shared_snapshot_types() {
    let snapshot = zen_agent_client::TaskSnapshot {
        task_id: "task-2".to_owned(),
        session_id: "session-2".to_owned(),
        lifecycle_state: "COMPLETED".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: "done".to_owned(),
        task_event_count: 2,
        last_event_type: "task.completed".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: String::new(),
        latest_background_job_id: String::new(),
        latest_background_job_state: String::new(),
    };
    assert_eq!(snapshot.lifecycle_state, "COMPLETED");
}

#[test]
fn events_module_reexports_watch_session_events_until() {
    let _: fn(String, String, u64, u32, usize) -> _ = zen_agent_client::watch_session_events_until;
}

#[test]
fn session_module_reexports_session_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::start_session;
    let _: fn(String, String, String) -> _ = zen_agent_client::submit_prompt;
    let _: fn(String, String, String, Vec<String>) -> _ =
        zen_agent_client::submit_prompt_with_skills;
    let _: fn(String, String, String, String, Vec<String>) -> _ =
        zen_agent_client::submit_acp_prompt;
    let _: fn(String, String) -> _ = zen_agent_client::fetch_session_transcript;
    let _: fn(String, String) -> _ = zen_agent_client::fetch_session_snapshot;
    let _: fn(String, String, u64, u32) -> _ = zen_agent_client::get_session_diagnostics;
    let _: fn(String, String) -> _ = zen_agent_client::interrupt_session;
    let _: fn(String, String) -> _ = zen_agent_client::resume_session;
}

#[test]
fn chat_session_module_reexports_driver_and_skill_helpers() {
    let _: fn(&str) -> zen_agent_client::SkillDirectiveParseResult =
        zen_agent_client::parse_skill_directive;
    let driver = zen_agent_client::ChatSessionDriver::new("http://127.0.0.1:50051", "session-1");
    assert_eq!(driver.session_id(), "session-1");
}

#[test]
fn task_module_reexports_task_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::list_tasks;
    let _: fn(String, String) -> _ = zen_agent_client::get_task;
    let _: fn(String, String, u64, u32) -> _ = zen_agent_client::get_task_diagnostics;
    let _: fn(String, usize) -> _ = zen_agent_client::list_task_graphs;
    let _: fn(String, String) -> _ = zen_agent_client::get_task_graph;
    let _: fn(String, zen_agent_client::CreateDelegatedTaskPlanCommand) -> _ =
        zen_agent_client::create_delegated_task_plan;
    let _: fn(String, String, String, String) -> _ = zen_agent_client::review_delegated_task_plan;
    let _: fn(String, String, String) -> _ = zen_agent_client::cancel_child_task_graph;
    let _: fn(String, String, String) -> _ = zen_agent_client::cancel_task_graph;
    let _: fn(String, String, String) -> _ = zen_agent_client::resume_parent_from_task_graph;
    let _: fn(String, String, String) -> _ = zen_agent_client::cancel_task;
}

#[test]
fn events_module_reexports_watch_task_events_until() {
    let _: fn(String, String, u64, usize) -> _ = zen_agent_client::watch_task_events_until;
}

#[test]
fn approval_module_reexports_approval_rpc_functions() {
    let _: fn(String, String, String, String, bool) -> _ = zen_agent_client::respond_approval;
    let _: fn(String, zen_agent_client::ScopedApprovalResponseRequest) -> _ =
        zen_agent_client::respond_approval_scoped;
    let _: fn(String) -> _ = zen_agent_client::list_remembered_approvals;
    let _: fn(String, String) -> _ = zen_agent_client::revoke_remembered_approval;
}

#[test]
fn typed_approval_snapshots_keep_unknown_scope_safe_and_summaries_separate() {
    let snapshot = zen_agent_client::SandboxApprovalProtocolSnapshot {
        execution_summary: Some(zen_agent_client::TypedApprovalSummarySnapshot {
            safe_action: "native.shell.run".to_owned(),
            target: "bound sandbox operation".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            operation_family: "process".to_owned(),
            risks: vec!["process_execute".to_owned()],
            policy_revision: "policy-v1".to_owned(),
            backend: "docker".to_owned(),
            bounded_attestation: "sha256:bounded".to_owned(),
            resource_identity_changed: false,
            mounts: Vec::new(),
            network_mode: "none".to_owned(),
            environment_policy: None,
            resource_ceilings: None,
            expires_at: "2030-01-01T00:00:00Z".to_owned(),
            execution_state: "pending".to_owned(),
            breaker_state: "unknown".to_owned(),
            fixed_program: None,
        }),
        reusable_scope_summary: None,
        legal_scopes: vec![zen_agent_client::ApprovalScopeSnapshot::Once],
        requested_scope: zen_agent_client::ApprovalScopeSnapshot::Unknown(99),
        effective_scope: zen_agent_client::ApprovalScopeSnapshot::Unspecified,
        origin: "local_interactive".to_owned(),
        sandbox_readiness: None,
    };

    assert_eq!(
        snapshot.requested_scope,
        zen_agent_client::ApprovalScopeSnapshot::Unknown(99)
    );
    assert!(snapshot.reusable_scope_summary.is_none());
}

#[test]
fn channel_module_reexports_channel_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::list_channels;
    let _: fn(String, String, bool) -> _ = zen_agent_client::set_channel_enabled;
    let _: fn(String, String) -> _ = zen_agent_client::test_channel;
    let _: fn(String, String) -> _ = zen_agent_client::test_channel_transport;
    let _: fn(String, String, Option<String>, usize) -> _ =
        zen_agent_client::poll_channel_transport;
    let _: fn(String, String, String, String, String, String) -> _ =
        zen_agent_client::submit_channel_ingress;
    let _: fn(String, Option<String>) -> _ = zen_agent_client::list_channel_bindings;
    let _: fn(String, String, String, String, String, Option<String>, String, String) -> _ =
        zen_agent_client::approve_channel_binding;
    let _: fn(String, String, String, String, String, String, String) -> _ =
        zen_agent_client::reject_channel_binding;
    let _: fn(String, String, String, String, String) -> _ =
        zen_agent_client::reset_channel_binding;
    let _: fn(String, String, String, String, String, String) -> _ =
        zen_agent_client::rebind_channel_thread;
    let _: fn(String, Option<String>, usize) -> _ =
        zen_agent_client::list_channel_binding_decisions;
    let _: fn(String, Option<String>, usize) -> _ =
        zen_agent_client::list_channel_ingress_diagnostics;
    let _: fn(String, Option<String>) -> _ = zen_agent_client::list_channel_thread_bindings;
    let _: fn(String, usize) -> _ = zen_agent_client::list_channel_delivery_attempts;
    let _: fn(String) -> _ = zen_agent_client::fetch_channel_delivery_worker_status;
    let _: fn(String, usize) -> _ = zen_agent_client::tick_channel_delivery;
    let _: fn(String, String, usize) -> _ = zen_agent_client::tick_channel_transport_delivery;
    let _: fn(String, String) -> _ = zen_agent_client::run_feishu_transport_check;
}

#[test]
fn extension_module_reexports_extension_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::list_extensions;
    let _: fn(String, String, String, String, Vec<String>) -> _ =
        zen_agent_client::submit_gateway_prompt;
}

#[test]
fn provider_module_reexports_provider_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::get_provider_status;
    let _: fn(String) -> _ = zen_agent_client::list_models;
    let _: fn(String, String) -> _ = zen_agent_client::switch_model;
    let _: fn(String) -> _ = zen_agent_client::list_provider_profiles;
    let _: fn(String) -> _ = zen_agent_client::list_external_source_trust_policies;
    let _: fn(String, zen_agent_client::ExternalSourceTrustUpsertRequest) -> _ =
        zen_agent_client::upsert_external_source_trust_policy;
    let _: fn(String, String) -> _ = zen_agent_client::switch_provider_profile;
    let _: fn(String, Option<String>) -> _ = zen_agent_client::check_provider_profile;
}

#[test]
fn diagnostics_module_reexports_diagnostics_rpc_functions() {
    let _: fn(String, zen_agent_client::ReadinessCommand) -> _ = zen_agent_client::get_readiness;
    let _: fn(String, Option<String>, Option<String>, Option<String>, usize) -> _ =
        zen_agent_client::fetch_aggregated_diagnostics;
    let _: fn(String, String, i64, i64) -> _ = zen_agent_client::fetch_workspace_reduction_metrics;
    let _: fn(String, zen_agent_client::RecordCanaryPromotionAssessmentInput) -> _ =
        zen_agent_client::record_canary_promotion_assessment;
}

#[test]
fn mcp_module_reexports_mcp_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::list_mcp_servers;
    let _: fn(String, String) -> _ = zen_agent_client::inspect_mcp_server;
    let _: fn(String, String, bool, String) -> _ = zen_agent_client::set_mcp_server_enabled;
    let _: fn(String, String) -> _ = zen_agent_client::check_mcp_server;
    let _: fn(String, String, bool) -> _ = zen_agent_client::start_mcp_authorization;
    let _: fn(String, String) -> _ = zen_agent_client::get_mcp_authorization_status;
    let _: fn(String, String) -> _ = zen_agent_client::revoke_mcp_authorization;
    let _: fn(String, String, String, String, Option<String>) -> _ =
        zen_agent_client::apply_mcp_registry_draft;
    let _: fn(String) -> _ = zen_agent_client::list_remote_registries;
    let _: fn(String, String) -> _ = zen_agent_client::inspect_remote_registry;
    let _: fn(String, String) -> _ = zen_agent_client::refresh_remote_registry;
    let _: fn(String, String) -> _ = zen_agent_client::list_remote_catalog_entries;
    let _: fn(String, String, String) -> _ = zen_agent_client::inspect_remote_catalog_entry;
    let _: fn(String, String, String) -> _ = zen_agent_client::review_remote_catalog_entry;
    let _: fn(String, String, String, String) -> _ =
        zen_agent_client::approve_remote_registry_review;
    let _: fn(String, String, String, String) -> _ =
        zen_agent_client::reject_remote_registry_review;
    let _: fn(String) -> _ = zen_agent_client::list_remote_registry_staged_proposals;
    let _: fn(String, String, String) -> _ = zen_agent_client::inspect_executable_source_lifecycle;
    let _: fn(String, String, String, String, String, String) -> _ =
        zen_agent_client::set_executable_source_lifecycle;
}

#[test]
fn skill_module_reexports_skill_rpc_functions() {
    let _: fn(String) -> _ = zen_agent_client::list_skill_packages;
    let _: fn(String, String) -> _ = zen_agent_client::inspect_skill_package;
    let _: fn(String, Option<String>, usize) -> _ = zen_agent_client::list_skill_candidates;
    let _: fn(String, Option<String>, usize) -> _ = zen_agent_client::list_learning_intents;
    let _: fn(String, Option<String>, usize) -> _ = zen_agent_client::list_skill_registry_entries;
}

#[test]
fn profile_module_reexports_profile_rpc_functions() {
    let _: fn(String, Option<String>, usize) -> _ = zen_agent_client::list_profile_facts;
    let _: fn(String, String) -> _ = zen_agent_client::get_profile_fact;
    let _: fn(String) -> _ = zen_agent_client::reset_profile_facts;
}

#[test]
fn autonomy_stewardship_memory_compatibility_reexports() {
    let _: fn(String, String, String) -> _ = zen_agent_client::set_autonomy_level;
    let _: fn(String, String, String, String) -> _ = zen_agent_client::create_stewardship_goal;
    let _: fn(String, String, usize) -> _ = zen_agent_client::list_goal_memory_links;
    let _: fn(String) -> _ = zen_agent_client::list_compatibility;
}
#[test]
fn unified_ingress_client_types_are_public_and_legacy_methods_remain() {
    let request = zen_agent_client::UnifiedIngressRequest {
        ingress_kind: zen_agent_client::IngressKind::Channel,
        adapter_id: "feishu.default".to_owned(),
        external_message_id: Some("message-1".to_owned()),
        external_thread_id: "thread-1".to_owned(),
        external_user_id: Some("user-1".to_owned()),
        text: "hello".to_owned(),
        attachments_json: Some("[]".to_owned()),
        skill_names: vec!["skill.safe-execution".to_owned()],
    };
    assert_eq!(request.ingress_kind.as_str(), "channel");

    let _: fn(String, zen_agent_client::UnifiedIngressRequest) -> _ =
        zen_agent_client::submit_ingress;
    let _: fn(String, String, String, String, String, String) -> _ =
        zen_agent_client::submit_channel_ingress;
    let _: fn(String, String, String, String, Vec<String>) -> _ =
        zen_agent_client::submit_gateway_prompt;
}

#[test]
fn connected_unified_ingress_helper_is_public() {
    let _ = zen_agent_client::submit_ingress_with_client;
    let _ = zen_agent_client::submit_ingress;
    let _ = zen_agent_client::submit_channel_ingress;
}

#[test]
fn scheduler_unknown_values_are_preserved_without_panics() {
    use zen_agent_client::scheduler::{
        map_execution_state, map_health, map_lease_state, SchedulerExecutionState, SchedulerHealth,
        SchedulerLeaseState,
    };

    assert_eq!(
        map_health(777, "FUTURE_HEALTH"),
        SchedulerHealth::Unknown("FUTURE_HEALTH".to_owned())
    );
    assert_eq!(
        map_execution_state(778, "FUTURE_STATE"),
        SchedulerExecutionState::Unknown("FUTURE_STATE".to_owned())
    );
    assert_eq!(
        map_lease_state(779, "FUTURE_LEASE"),
        SchedulerLeaseState::Unknown("FUTURE_LEASE".to_owned())
    );

    let missing_codes = std::panic::catch_unwind(|| {
        assert_eq!(
            map_health(777, ""),
            SchedulerHealth::Unknown("UNKNOWN_777".to_owned())
        );
        assert_eq!(
            map_execution_state(778, ""),
            SchedulerExecutionState::Unknown("UNKNOWN_778".to_owned())
        );
        assert_eq!(
            map_lease_state(779, ""),
            SchedulerLeaseState::Unknown("UNKNOWN_779".to_owned())
        );
    });
    assert!(missing_codes.is_ok());
}

#[test]
fn scheduler_client_surface_is_public_and_serializable() {
    use zen_agent_client::scheduler::{
        SchedulerMutationRequest, SchedulerQueueQuery, SchedulerWorkDetail, SchedulerWorkRef,
    };

    fn assert_inspect_signature<F, Fut>(_f: F)
    where
        F: Fn(String, SchedulerWorkRef) -> Fut,
        Fut: std::future::Future<
            Output = Result<SchedulerWorkDetail, zen_agent_client::ClientError>,
        >,
    {
    }

    let query = SchedulerQueueQuery {
        kind: Some("BACKGROUND_JOB".to_owned()),
        execution_state: Some("RETRY_SCHEDULED".to_owned()),
        limit: 20,
    };
    assert!(serde_json::to_string(&query).is_ok());

    let mutation = SchedulerMutationRequest {
        work: SchedulerWorkRef {
            kind: "BACKGROUND_JOB".to_owned(),
            work_id: "job-1".to_owned(),
        },
        expected_state: "RETRY_SCHEDULED".to_owned(),
        expected_updated_at: "2026-07-16T00:00:00Z".to_owned(),
        operator_reason: "operator requested retry".to_owned(),
    };
    assert!(serde_json::to_string(&mutation).is_ok());

    let _: fn(String) -> _ = zen_agent_client::get_scheduler_status;
    let _: fn(String, SchedulerQueueQuery) -> _ = zen_agent_client::list_scheduler_queue;
    let _: fn(String, SchedulerWorkRef) -> _ = zen_agent_client::inspect_scheduler_work;
    assert_inspect_signature(zen_agent_client::inspect_scheduler_work);
    let _: fn(String, SchedulerMutationRequest) -> _ = zen_agent_client::retry_scheduler_work;
    let _: fn(String, SchedulerMutationRequest) -> _ = zen_agent_client::cancel_scheduler_work;
    let _: fn(String, Option<String>, usize) -> _ =
        zen_agent_client::preview_recover_stale_scheduler_work;
    let _: fn(String, String, String) -> _ = zen_agent_client::apply_recover_stale_scheduler_work;
}

#[test]
fn scheduler_snapshot_mapping_tolerates_missing_optional_proto_fields() {
    use zen_agent_client::scheduler::{map_status_snapshot, SchedulerHealth};
    use zen_agent_proto::control::SchedulerStatusSnapshot as ProtoSchedulerStatusSnapshot;

    let mapped = std::panic::catch_unwind(|| {
        map_status_snapshot(ProtoSchedulerStatusSnapshot {
            observed_at: "2026-07-16T00:00:00Z".to_owned(),
            ..Default::default()
        })
    });

    assert!(mapped.is_ok());
    assert_eq!(
        mapped.unwrap().health,
        SchedulerHealth::Unknown("MISSING".to_owned())
    );
}


#[test]
fn m3_t41_optional_empty_and_zero_helpers_keep_semantic_distinction() {
    assert_eq!(zen_agent_client::non_empty(String::new()), None);
    assert_eq!(
        zen_agent_client::non_empty(" ".to_owned()),
        Some(" ".to_owned())
    );
    assert_eq!(
        zen_agent_client::non_empty("ws-1".to_owned()),
        Some("ws-1".to_owned())
    );

    assert_eq!(zen_agent_client::non_zero(0), None);
    assert_eq!(zen_agent_client::non_zero(1), Some(1));
    assert_eq!(zen_agent_client::non_zero_i64(0), None);
    assert_eq!(zen_agent_client::non_zero_i64(-1), Some(-1));
    assert_eq!(zen_agent_client::non_zero_i64(42), Some(42));
}

#[test]
fn m3_t41_unknown_and_unspecified_scheduler_enums_never_collapse_to_success_defaults() {
    use zen_agent_client::scheduler::{
        map_execution_state, map_health, map_lease_state, SchedulerExecutionState, SchedulerHealth,
        SchedulerLeaseState,
    };

    // Proto unspecified enum tag 0 must stay Unspecified, never collapsing to Succeeded/Healthy/Active.
    assert_eq!(map_execution_state(0, ""), SchedulerExecutionState::Unspecified);
    assert_ne!(map_execution_state(0, ""), SchedulerExecutionState::Succeeded);
    assert_eq!(
        map_execution_state(999, ""),
        SchedulerExecutionState::Unknown("UNKNOWN_999".to_owned())
    );
    assert_eq!(
        map_execution_state(999, "FUTURE_EXEC"),
        SchedulerExecutionState::Unknown("FUTURE_EXEC".to_owned())
    );

    assert_eq!(map_health(0, ""), SchedulerHealth::Unspecified);
    assert_ne!(map_health(0, ""), SchedulerHealth::Healthy);

    assert_eq!(map_lease_state(0, ""), SchedulerLeaseState::Unspecified);
    assert_ne!(map_lease_state(0, ""), SchedulerLeaseState::Active);
}

#[test]
fn m3_t4_scheduler_accepts_known_wire_enum_formats_and_preserves_unknowns() {
    use zen_agent_client::scheduler::{
        map_execution_state, map_health, map_lease_state, map_operation_result,
        map_retry_disposition, map_worker_state, SchedulerExecutionState, SchedulerHealth,
        SchedulerLeaseState, SchedulerOperationResult, SchedulerRetryDisposition,
        SchedulerWorkerState,
    };

    for (tag, code) in [
        (1, "READY"),
        (1, "SCHEDULER_EXECUTION_STATE_READY"),
        (1, ""),
        (0, "READY"),
        (0, "SCHEDULER_EXECUTION_STATE_READY"),
    ] {
        assert_eq!(
            map_execution_state(tag, code),
            SchedulerExecutionState::Ready
        );
    }
    assert_eq!(map_health(1, "DISABLED"), SchedulerHealth::Disabled);
    assert_eq!(
        map_worker_state(8, "UNAVAILABLE"),
        SchedulerWorkerState::Unavailable
    );
    assert_eq!(map_lease_state(1, "NONE"), SchedulerLeaseState::None);
    assert_eq!(
        map_operation_result(1, "APPLIED"),
        SchedulerOperationResult::Applied
    );
    assert_eq!(
        map_retry_disposition(2, "RETRY_SCHEDULED"),
        SchedulerRetryDisposition::RetryScheduled
    );

    for (tag, code) in [
        (999, "SUCCEEDED"),
        (1, "SCHEDULER_EXECUTION_STATE_SUCCEEDED"),
        (4, "FUTURE_STATE"),
    ] {
        assert_eq!(
            map_execution_state(tag, code),
            SchedulerExecutionState::Unknown(code.to_owned())
        );
    }
}

#[derive(Default)]
struct ProfileBoundaryServer;

#[tonic::async_trait]
impl zen_agent_proto::control::profile_control_server::ProfileControl for ProfileBoundaryServer {
    async fn list_profile_facts(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ListProfileFactsRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListProfileFactsReply>, tonic::Status>
    {
        Ok(tonic::Response::new(
            zen_agent_proto::control::ListProfileFactsReply {
                facts: vec![
                    zen_agent_proto::control::ProfileFactSnapshot {
                        profile_fact_id: "fact-empty".to_owned(),
                        profile_key: "pref.tone".to_owned(),
                        workspace_id: String::new(),
                        kind: "preference".to_owned(),
                        scope: "USER".to_owned(),
                        state: "ACTIVE".to_owned(),
                        value: String::new(),
                        explanation: String::new(),
                        confidence: 90,
                        stable_evidence_count: 2,
                        source_experience_ids: vec!["exp-1".to_owned()],
                        disabled_reason: String::new(),
                    },
                    zen_agent_proto::control::ProfileFactSnapshot {
                        profile_fact_id: "fact-populated".to_owned(),
                        profile_key: "pref.format".to_owned(),
                        workspace_id: "ws-alpha".to_owned(),
                        kind: "preference".to_owned(),
                        scope: "WORKSPACE".to_owned(),
                        state: "DISABLED".to_owned(),
                        value: "concise".to_owned(),
                        explanation: "observed twice".to_owned(),
                        confidence: 75,
                        stable_evidence_count: 3,
                        source_experience_ids: vec!["exp-2".to_owned()],
                        disabled_reason: "operator_disabled".to_owned(),
                    },
                ],
            },
        ))
    }

    async fn get_profile_fact(
        &self,
        _request: tonic::Request<zen_agent_proto::control::GetProfileFactRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetProfileFactReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("get_profile_fact"))
    }

    async fn explain_profile_fact(
        &self,
        request: tonic::Request<zen_agent_proto::control::ExplainProfileFactRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ExplainProfileFactReply>, tonic::Status>
    {
        let id = request.into_inner().profile_fact_id;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ExplainProfileFactReply {
                profile_fact_id: id,
                explanation: "lossless explanation".to_owned(),
                source_experience_ids: vec!["exp-1".to_owned(), "exp-2".to_owned()],
            },
        ))
    }

    async fn disable_profile_fact(
        &self,
        _request: tonic::Request<zen_agent_proto::control::DisableProfileFactRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DisableProfileFactReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("disable_profile_fact"))
    }

    async fn reset_profile_facts(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ResetProfileFactsRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ResetProfileFactsReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("reset_profile_facts"))
    }
}

#[tokio::test]
async fn m3_t41_profile_fact_mapping_preserves_empty_string_vs_none_semantics() {
    use zen_agent_proto::control::profile_control_server::ProfileControlServer;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(ProfileControlServer::new(ProfileBoundaryServer))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    let endpoint = format!("http://{address}");

    let facts = zen_agent_client::list_profile_facts(endpoint.clone(), None, 10)
        .await
        .unwrap();
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0].profile_fact_id, "fact-empty");
    assert_eq!(facts[0].workspace_id, None);
    assert_eq!(facts[0].disabled_reason, None);
    assert_eq!(facts[0].value, "");
    assert_eq!(facts[0].explanation, "");

    assert_eq!(facts[1].profile_fact_id, "fact-populated");
    assert_eq!(facts[1].workspace_id.as_deref(), Some("ws-alpha"));
    assert_eq!(
        facts[1].disabled_reason.as_deref(),
        Some("operator_disabled")
    );
    assert_eq!(facts[1].value, "concise");

    let explained = zen_agent_client::explain_profile_fact(endpoint, "fact-empty".to_owned())
        .await
        .unwrap();
    assert_eq!(explained.profile_fact_id, "fact-empty");
    assert_eq!(explained.explanation, "lossless explanation");
    assert_eq!(explained.source_experience_ids, vec!["exp-1", "exp-2"]);

    server.abort();
}
