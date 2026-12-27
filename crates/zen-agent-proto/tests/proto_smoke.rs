use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, autonomy_control_client::AutonomyControlClient,
    channel_control_client::ChannelControlClient,
    compatibility_control_client::CompatibilityControlClient,
    diagnostics_control_client::DiagnosticsControlClient,
    extension_control_client::ExtensionControlClient, health_control_client::HealthControlClient,
    learning_intent_control_client::LearningIntentControlClient,
    memory_evidence_control_client::MemoryEvidenceControlClient,
    profile_control_client::ProfileControlClient, provider_control_client::ProviderControlClient,
    runtime_control_client::RuntimeControlClient,
    stewardship_control_client::StewardshipControlClient, task_control_client::TaskControlClient,
    ApproveScheduleIntentReply, ApproveScheduleIntentRequest, AutonomyAuditEventSnapshot,
    AutonomyDecisionSnapshot, AutonomyLevelSnapshot, BootstrapManagedRuntimeReply,
    BootstrapManagedRuntimeRequest, CancelChildTaskRequest, CancelTaskGraphRequest,
    CancelTaskReply, CheckMcpServerReply, CheckMcpServerRequest, CheckProviderProfileReply,
    CheckProviderProfileRequest, CompleteMcpPkceAuthorizationRequest,
    CreateDelegatedTaskPlanRequest, DelegatedTaskPlanSnapshot, DelegatedTaskScopeSnapshot,
    ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleSnapshot,
    ExecuteScheduledAutomationRunsReply, ExecuteScheduledAutomationRunsRequest,
    ExplainProfileFactReply, ExplainSkillPackageReply, ExplainSkillPackageRequest,
    ExternalSourceTrustPolicySnapshot, GetMcpAuthorizationStatusReply,
    GetMcpAuthorizationStatusRequest, GetProfileFactReply, GetProviderStatusReply,
    GetProviderStatusRequest, GetReadinessReply, GetReadinessRequest, GetSessionDiagnosticsReply,
    GetSessionDiagnosticsRequest, GetSessionReply, GetSessionRequest, GetSessionShellRequest,
    GetSessionTranscriptReply, GetSessionTranscriptRequest, GetSkillCandidateReply,
    GetSkillCandidateRequest, GetTaskDiagnosticsReply, GetTaskDiagnosticsRequest,
    GetTaskGraphRequest, GetTaskReply, GetVersionRequest, HealthCheckRequest,
    InspectExecutableSourceLifecycleReply, InspectExecutableSourceLifecycleRequest,
    InspectMcpServerReply, InspectMcpServerRequest, InspectSkillPackageReply,
    InspectSkillPackageRequest, InterruptSessionReply, InterruptSessionRequest,
    LearningIntentRouteResultSnapshot, LearningIntentSnapshot, LearningIntentSourceSnapshot,
    ListExtensionsReply, ListExtensionsRequest, ListExternalSourceTrustPoliciesReply,
    ListLearningIntentsReply, ListLearningIntentsRequest, ListManagedRuntimesReply,
    ListManagedRuntimesRequest, ListMcpServersReply, ListMcpServersRequest,
    ListMemoryEvidenceReply, ListMemoryEvidenceRequest, ListModelsReply, ListModelsRequest,
    ListProfileFactsReply, ListProviderProfilesReply, ListRemoteCatalogEntriesReply,
    ListRemoteCatalogEntriesRequest, ListRemoteRegistriesReply, ListRemoteRegistriesRequest,
    ListRemoteRegistryStagedProposalsReply, ListRemoteRegistryStagedProposalsRequest,
    ListScheduledAutomationRunsReply, ListScheduledAutomationRunsRequest, ListSessionItem,
    ListSessionsReply, ListSessionsRequest, ListSkillCandidatesReply, ListSkillCandidatesRequest,
    ListSkillPackagesReply, ListSkillPackagesRequest, ListTaskGraphsRequest, ListTasksReply,
    ListUpcomingSchedulesReply, ListUpcomingSchedulesRequest, ManagedRuntimeStatusSnapshot,
    McpAuthorizationGrantIntent, McpAuthorizationSnapshot, McpServerAuthorizationStartSnapshot,
    McpServerCheckEvidence, McpServerOperatorSnapshot, MemoryEvidenceChunkSnapshot,
    MemoryEvidenceProvenanceSnapshot, MemoryRecallCitationSnapshot, ModelDescriptor,
    PreviewScheduleReply, PreviewScheduleRequest, ProfileFactSnapshot,
    ProviderCheckEvidenceSnapshot, ProviderProfileSnapshot, ProviderStatusSnapshot,
    ReadinessCheckSnapshot, ReadinessSnapshot, ReadinessSummarySnapshot, RejectScheduleIntentReply,
    RejectScheduleIntentRequest, RemoteCatalogEntryOperatorSnapshot,
    RemoteRegistryInstallReviewSnapshot, RemoteRegistryReviewReply,
    RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
    RespondApprovalReply, ResumeParentFromTaskGraphRequest, ResumeSessionReply,
    ResumeSessionRequest, ReviewDelegatedTaskPlanRequest, ReviewLearningIntentReply,
    ReviewLearningIntentRequest, ReviewRemoteCatalogEntryReply, ReviewRemoteCatalogEntryRequest,
    ReviewSkillCandidateReply, ReviewSkillCandidateRequest, RevokeMcpAuthorizationReply,
    RevokeMcpAuthorizationRequest, RouteLearningIntentReply, RouteLearningIntentRequest,
    ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot, SetExecutableSourceLifecycleReply,
    SetExecutableSourceLifecycleRequest, SetMcpServerEnabledReply, SetMcpServerEnabledRequest,
    SetSkillPackageStateReply, SetSkillPackageStateRequest, SkillAuthoringDiagnosticIssue,
    SkillAuthoringDiagnostics, SkillCandidateContentBlock, SkillCandidateSnapshot,
    SkillCandidateSource, SkillPackageExportSnapshot, SkillPackageSummary,
    StartMcpAuthorizationReply, StartMcpAuthorizationRequest, StartSessionRequest,
    SubmitGatewayPromptReply, SubmitPromptReply, SubmitPromptRequest, SwitchModelReply,
    SwitchModelRequest, SwitchProviderProfileRequest, TaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot, TaskGraphResumeProjectionSnapshot, TaskSnapshot,
    ValidateSessionResourcePathReply, ValidateSessionResourcePathRequest,
    ViewSkillPackageFileReply, ViewSkillPackageFileRequest, WaitForMcpPkceCallbackRequest,
    WatchSessionEventsReply, WatchSessionEventsRequest, WatchTaskEventsReply,
};

#[test]
fn subagent_preset_remains_an_optional_wire_field() {
    use prost::Message;

    let old_wire = SubmitPromptRequest {
        session_id: "parent".into(),
        prompt_text: "Inspect the workspace".into(),
        ..Default::default()
    };
    assert_eq!(
        SubmitPromptRequest::decode(old_wire.encode_to_vec().as_slice())
            .unwrap()
            .subagent_preset,
        None
    );
    let readonly_wire = SubmitPromptRequest {
        subagent_preset: Some("readonly".into()),
        ..old_wire
    };
    assert_eq!(
        SubmitPromptRequest::decode(readonly_wire.encode_to_vec().as_slice()).unwrap(),
        readonly_wire
    );
}

#[test]
fn proto_contains_memory_importance_review_surface() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message ListMemoryImportanceRequest"));
    assert!(proto.contains("rpc ListMemoryImportance"));
    assert!(proto.contains("rpc CommitMemoryImportance"));
    assert!(proto.contains("rpc OverrideMemoryImportance"));
}

#[test]
fn proto_contains_read_only_export_ops_metrics_contract() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains(
        "rpc ExportOpsMetrics(ExportOpsMetricsRequest) returns (ExportOpsMetricsReply);"
    ));
    let request = proto
        .split("message ExportOpsMetricsRequest {")
        .nth(1)
        .and_then(|tail| tail.split('}').next())
        .expect("ExportOpsMetricsRequest message");
    for field in [
        "optional string workspace_id = 1;",
        "optional string session_id = 2;",
        "optional string intent_id = 3;",
        "optional string since = 4;",
        "optional string until = 5;",
    ] {
        assert!(request.contains(field), "missing `{field}` in {request}");
    }
    let reply = proto
        .split("message ExportOpsMetricsReply {")
        .nth(1)
        .and_then(|tail| tail.split('}').next())
        .expect("ExportOpsMetricsReply message");
    assert!(reply.contains("string report_json = 1;"));
}

#[test]
fn skill_preview_proto_contract_is_additive_and_scope_safe() {
    let source = include_str!("../proto/zen_agent/control_plane.proto");
    let skill_service = include_str!("../proto/zen_agent/skill_control.proto");
    assert!(skill_service.contains("rpc PreviewSkillForSession(PreviewSkillForSessionRequest) returns (PreviewSkillForSessionReply);"));
    let request = source
        .split("message PreviewSkillForSessionRequest {")
        .nth(1)
        .and_then(|tail| tail.split('}').next())
        .expect("preview request message");
    assert!(request.contains("string session_id = 1;"));
    assert!(request.contains("string skill_name = 2;"));
    assert!(request.contains("optional string intent_summary = 3;"));
    for forbidden in [
        "workspace",
        "root",
        "path",
        "content_hash",
        "scan_verdict",
        "revision",
    ] {
        assert!(!request.contains(forbidden));
    }
}

#[test]
fn skill_preview_proto_reply_round_trips_structured_projection() {
    use prost::Message;

    let reply = zen_agent_proto::control::PreviewSkillForSessionReply {
        snapshot: Some(zen_agent_proto::control::SkillPreviewSnapshot {
            contract_kind: "skill.preview.v1".to_owned(),
            content_identity: Some(zen_agent_proto::control::SkillPreviewContentIdentity {
                identity_version: 2,
                stable_skill_name: "skill.pdf".to_owned(),
                source_kind: zen_agent_proto::control::SkillSourceKind::Workspace as i32,
                source_root_identity: "workspace".to_owned(),
                package_version: None,
                lifecycle_version_id: None,
                content_hash: "sha256:content".to_owned(),
                catalog_scope_fingerprint: "sha256:scope".to_owned(),
                attachment_decision_digest: "sha256:decision".to_owned(),
            }),
            metadata: Some(zen_agent_proto::control::SkillPreviewMetadata {
                display_name: "PDF".to_owned(),
                description: "Read PDF documents".to_owned(),
                category: "documents".to_owned(),
                tags: vec!["pdf".to_owned()],
            }),
            catalog_generated_at: "2026-08-01T00:00:00Z".to_owned(),
            posture: "ready".to_owned(),
            match_reason_codes: vec![],
            diagnostics: Some(Default::default()),
            linked_files: vec![],
            budget: Some(Default::default()),
            executable: Some(Default::default()),
            proposal: None,
            reason_codes: vec!["skill.preview.ready".to_owned()],
            next_action: "confirm".to_owned(),
            omitted_counts: Some(Default::default()),
            human_summary: "Preview is ready.".to_owned(),
        }),
    };
    let decoded = zen_agent_proto::control::PreviewSkillForSessionReply::decode(
        reply.encode_to_vec().as_slice(),
    )
    .expect("skill preview reply round trip");
    assert_eq!(
        decoded.snapshot.unwrap().metadata.unwrap().display_name,
        "PDF"
    );
}

#[test]
fn session_skill_proto_contract_is_additive_and_bounded() {
    let source = include_str!("../proto/zen_agent/control_plane.proto");
    let skill_service = include_str!("../proto/zen_agent/skill_control.proto");
    for rpc in [
        "rpc ResolveSkillAttachmentProposal(",
        "rpc AttachSessionSkill(",
        "rpc DetachSessionSkill(",
        "rpc GetSessionSkillState(",
    ] {
        assert!(skill_service.contains(rpc), "missing {rpc}");
    }
    let request = source
        .split("message AttachSessionSkillRequest {")
        .nth(1)
        .and_then(|tail| tail.split('}').next())
        .expect("attach request");
    for field in [
        "session_id",
        "skill_name",
        "expected_revision",
        "operator_source",
    ] {
        assert!(request.contains(field), "missing {field}");
    }
    for forbidden in [
        "content_hash",
        "scan_verdict",
        "workspace",
        "path",
        "executable",
    ] {
        assert!(
            !request.contains(forbidden),
            "unsafe client-controlled field {forbidden}"
        );
    }
}

#[test]
fn session_skill_state_proto_round_trips_active_and_pending_entries() {
    use prost::Message;
    let reply = zen_agent_proto::control::GetSessionSkillStateReply {
        snapshot: Some(zen_agent_proto::control::SessionSkillStateSnapshot {
            session_id: "session".to_owned(),
            revision: 2,
            active: vec![zen_agent_proto::control::SessionSkillAttachmentSnapshot {
                stable_skill_name: "skill.safe-execution".to_owned(),
                content_identity_digest: "sha256:identity".to_owned(),
                proposal_id: None,
                attached_by: "operator_api".to_owned(),
                attached_at_unix_secs: 1,
            }],
            pending: vec![
                zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
                    proposal_id: "proposal".to_owned(),
                    stable_skill_name: "skill.pdf".to_owned(),
                    status: "pending".to_owned(),
                    content_identity_digest: "sha256:proposal".to_owned(),
                    created_at_unix_secs: 2,
                    expires_at_unix_secs: 302,
                    reason_codes: vec!["skill.preview.ready".to_owned()],
                },
            ],
            active_stage: None,
            updated_at_unix_secs: 3,
        }),
    };
    let decoded = zen_agent_proto::control::GetSessionSkillStateReply::decode(
        reply.encode_to_vec().as_slice(),
    )
    .expect("session skill state round trip");
    let snapshot = decoded.snapshot.expect("snapshot");
    assert_eq!(snapshot.revision, 2);
    assert_eq!(snapshot.active.len(), 1);
    assert_eq!(snapshot.pending.len(), 1);
}

#[test]
fn proto_exposes_standalone_bounded_knowledge_control() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("service KnowledgeControl {"));
    for rpc in [
        "rpc ListKnowledgeBackends(",
        "rpc InspectKnowledgeBackend(",
        "rpc CheckKnowledgeBackend(",
        "rpc SearchKnowledge(",
    ] {
        assert!(proto.contains(rpc), "missing {rpc}");
    }
    let start = proto
        .find("message ListKnowledgeBackendsRequest")
        .expect("knowledge request definitions");
    let end = proto
        .find("service KnowledgeControl")
        .expect("knowledge service");
    let boundary = &proto[start..end];
    for forbidden in [
        "workspace_root",
        "authorization_root",
        "profile_dir",
        "credential_value",
        "query_vector",
        "embedding_vector",
        "memory_id",
    ] {
        assert!(
            !boundary.contains(forbidden),
            "knowledge transport must not expose {forbidden}"
        );
    }
}

#[test]
fn knowledge_control_messages_are_constructible() {
    use zen_agent_proto::control as proto;

    let _ = proto::KnowledgeCheckStateValue::KnowledgeCheckStateReady;
    let _ = proto::KnowledgeBackendPolicySnapshot::default();
    let _ = proto::KnowledgeBackendCapabilitiesSnapshot::default();
    let _ = proto::KnowledgeConfigSourceSnapshot::default();
    let _ = proto::KnowledgeValidationSnapshot::default();
    let _ = proto::KnowledgeCheckEvidenceSnapshot::default();
    let _ = proto::KnowledgeBackendSnapshot::default();
    let _ = proto::ListKnowledgeBackendsRequest::default();
    let _ = proto::ListKnowledgeBackendsReply::default();
    let _ = proto::InspectKnowledgeBackendRequest::default();
    let _ = proto::InspectKnowledgeBackendReply::default();
    let _ = proto::CheckKnowledgeBackendRequest::default();
    let _ = proto::CheckKnowledgeBackendReply::default();
    let _ = proto::SearchKnowledgeRequest::default();
    let _ = proto::KnowledgeReferenceSnapshot::default();
    let _ = proto::KnowledgeCitationSnapshot::default();
    let _ = proto::KnowledgeHitSnapshot::default();
    let _ = proto::KnowledgeBackendDiagnosticSnapshot::default();
    let _ = proto::KnowledgeSearchDiagnosticsSnapshot::default();
    let _ = proto::SearchKnowledgeReply::default();
}

#[test]
fn proto_exposes_additive_model_reliability_snapshots() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");

    for declaration in [
        "message ModelReliabilitySnapshot {",
        "bool transient_recovery_enabled = 1;",
        "uint32 max_attempts_per_provider = 2;",
        "uint32 max_total_attempts = 3;",
        "uint64 base_delay_ms = 4;",
        "uint64 max_delay_ms = 5;",
        "optional uint32 client_rebuild_after_failures = 6;",
        "bool fallback_enabled = 7;",
        "string active_attempt_id = 8;",
        "uint32 provider_generation = 9;",
        "string recovery_path = 10;",
        "message AssistantTerminalSnapshot {",
        "string category = 1;",
        "string display_message = 2;",
        "bool partial_output_preserved = 3;",
        "optional ModelReliabilitySnapshot model_reliability = 138;",
        "optional AssistantTerminalSnapshot assistant_terminal = 139;",
    ] {
        assert!(
            proto.contains(declaration),
            "missing additive reliability declaration: {declaration}"
        );
    }
}

#[test]
fn context_evidence_v2_contract_is_additive_and_constructible() {
    use zen_agent_proto::control as proto;

    let source = include_str!("../proto/zen_agent/control_plane.proto");
    let reply = source
        .split_once("message GetSessionDiagnosticsReply {")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(block, _)| block)
        .expect("GetSessionDiagnosticsReply block");
    for declaration in [
        "optional ContextControlEvidenceV2Snapshot context_control_evidence_v2 = 140;",
        "string context_evidence_authority_source = 141;",
        "uint32 context_evidence_conflict_count = 142;",
        "string context_evidence_degraded_reason = 143;",
    ] {
        assert!(
            reply.contains(declaration),
            "missing declaration: {declaration}"
        );
    }
    for message in [
        "message ContextEvidenceReasonCountSnapshot {",
        "message BudgetEvidenceV2Snapshot {",
        "message AssemblyEvidenceV2Snapshot {",
        "message ReductionEvidenceV2Snapshot {",
        "message FrontierEvidenceV2Snapshot {",
        "message SemanticFoldEvidenceV2Snapshot {",
        "message RecallEvidenceV2Snapshot {",
        "message CalibrationEvidenceV2Snapshot {",
        "message ContextControlEvidenceV2Snapshot {",
    ] {
        assert!(source.contains(message), "missing message: {message}");
    }
    let frontier = source
        .split_once("message FrontierEvidenceV2Snapshot {")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(block, _)| block)
        .expect("FrontierEvidenceV2Snapshot block");
    assert!(frontier.contains("optional SemanticFoldEvidenceV2Snapshot semantic_fold = 16;"));

    let evidence = proto::ContextControlEvidenceV2Snapshot {
        schema_revision: 2,
        budget: Some(proto::BudgetEvidenceV2Snapshot {
            final_guard_evaluation: "not_evaluated".to_owned(),
            provider_call_allowed: None,
            ..Default::default()
        }),
        assembly: Some(proto::AssemblyEvidenceV2Snapshot::default()),
        reduction: Some(proto::ReductionEvidenceV2Snapshot::default()),
        frontier: Some(proto::FrontierEvidenceV2Snapshot {
            semantic_fold: Some(proto::SemanticFoldEvidenceV2Snapshot {
                evaluation: "not_evaluated".to_owned(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        recall: Some(proto::RecallEvidenceV2Snapshot::default()),
        calibration: Some(proto::CalibrationEvidenceV2Snapshot {
            evaluation: "not_evaluated".to_owned(),
            ..Default::default()
        }),
    };
    let diagnostics = proto::GetSessionDiagnosticsReply {
        context_control_evidence_v2: Some(evidence),
        context_evidence_authority_source: "v2_section".to_owned(),
        context_evidence_conflict_count: 0,
        context_evidence_degraded_reason: String::new(),
        ..Default::default()
    };
    assert_eq!(
        diagnostics
            .context_control_evidence_v2
            .expect("V2 evidence")
            .schema_revision,
        2
    );
}

#[test]
fn context_evidence_v2_compat_fixture_is_generated_from_current_proto() {
    use prost::Message;
    use zen_agent_proto::control as proto;

    let evidence = proto::ContextControlEvidenceV2Snapshot {
        schema_revision: 2,
        budget: Some(proto::BudgetEvidenceV2Snapshot {
            section_schema_revision: 1,
            hard_input_limit_units: 6278,
            effective_estimated_input_units: 810,
            pressure_state: "ok".to_owned(),
            final_guard_evaluation: "evaluated".to_owned(),
            final_guard_state: "safe".to_owned(),
            final_guard_reason: "within_hard_limit".to_owned(),
            provider_call_allowed: Some(true),
            ..Default::default()
        }),
        assembly: Some(proto::AssemblyEvidenceV2Snapshot {
            section_schema_revision: 1,
            request_source: "planned".to_owned(),
            policy_source: "release_default".to_owned(),
            candidate_count: 5,
            decision_count: 5,
            selected_candidate_count: 3,
            dropped_candidate_count: 2,
            ..Default::default()
        }),
        reduction: Some(proto::ReductionEvidenceV2Snapshot {
            section_schema_revision: 1,
            invocation: "submit_prompt".to_owned(),
            apply_mode: "no_apply".to_owned(),
            effective_units_before: 810,
            effective_units_after: 810,
            final_estimated_input_units: 810,
            final_guard_evaluation: "evaluated".to_owned(),
            final_guard_state: "safe".to_owned(),
            final_guard_reason: "within_hard_limit".to_owned(),
            provider_call_allowed: Some(true),
            ..Default::default()
        }),
        frontier: Some(proto::FrontierEvidenceV2Snapshot {
            section_schema_revision: 1,
            configured_mode: "bounded".to_owned(),
            effective_mode: "bounded".to_owned(),
            resolution_reason: "release_default_selected".to_owned(),
            selection: "committed".to_owned(),
            semantic_fold: Some(proto::SemanticFoldEvidenceV2Snapshot {
                evaluation: "evaluated".to_owned(),
                mode: "canary".to_owned(),
                attempt_state: "succeeded".to_owned(),
                outbound_digest_sha256:
                    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
                outbound_policy_decision: "allow".to_owned(),
                outbound_policy_revision: 1,
                outbound_data_classes: vec!["shareable_fact".to_owned()],
                summary_bytes: Some(512),
                summary_units: Some(128),
                input_tokens: Some(256),
                output_tokens: Some(64),
                total_tokens: Some(320),
                estimated_cost_micros: Some(500),
                cost_state: "estimated".to_owned(),
                latency_micros: Some(100_000),
                ..Default::default()
            }),
            ..Default::default()
        }),
        recall: Some(proto::RecallEvidenceV2Snapshot {
            section_schema_revision: 1,
            configured_mode: "release_default".to_owned(),
            production_path: "normalized".to_owned(),
            runtime_reason: "release_default".to_owned(),
            ..Default::default()
        }),
        calibration: Some(proto::CalibrationEvidenceV2Snapshot {
            section_schema_revision: 1,
            evaluation: "evaluated".to_owned(),
            state: "calibrated".to_owned(),
            provider_id: "provider-a".to_owned(),
            model_id: "model-a".to_owned(),
            configured_mode: "release_default".to_owned(),
            production_path: "calibrated".to_owned(),
            runtime_reason: "release_default".to_owned(),
            raw_estimated_input_units: 640,
            effective_estimated_input_units: 810,
            effective_ratio_millis: Some(1266),
            ..Default::default()
        }),
    };
    let reply = proto::GetSessionDiagnosticsReply {
        latest_context_pressure_state: "ok".to_owned(),
        latest_context_used_units: 810,
        latest_context_max_units: 6278,
        context_effective_units_before: 810,
        context_effective_units_after: 810,
        reduction_apply_mode: "no_apply".to_owned(),
        context_control_evidence_v2: Some(evidence),
        context_evidence_authority_source: "v2_section".to_owned(),
        context_evidence_conflict_count: 0,
        context_evidence_degraded_reason: String::new(),
        ..Default::default()
    };
    let encoded = encode_base64(&reply.encode_to_vec());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fixtures/v0192-m4-new-diagnostics.pb.base64");
    if std::env::var("ZEN_UPDATE_M4_COMPAT_FIXTURES").as_deref() == Ok("1") {
        std::fs::write(&path, &encoded).expect("update proto compatibility fixture");
    }
    assert_eq!(std::fs::read_to_string(path).unwrap().trim(), encoded);
}

fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        output.push(ALPHABET[((value >> 18) & 63) as usize] as char);
        output.push(ALPHABET[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

#[test]
fn session_workspace_fields_are_additive_and_default_empty() {
    let start = StartSessionRequest::default();
    assert_eq!(start.working_directory, "");

    let started = zen_agent_proto::control::StartSessionReply::default();
    assert_eq!(started.authorization_root, "");
    assert_eq!(started.working_directory, "");
    let fetched = GetSessionReply::default();
    assert_eq!(fetched.authorization_root, "");
    assert_eq!(fetched.working_directory, "");
    let listed = ListSessionItem::default();
    assert_eq!(listed.authorization_root, "");
    assert_eq!(listed.working_directory, "");
    let interrupted = InterruptSessionReply::default();
    assert_eq!(interrupted.authorization_root, "");
    assert_eq!(interrupted.working_directory, "");
    let resumed = ResumeSessionReply::default();
    assert_eq!(resumed.authorization_root, "");
    assert_eq!(resumed.working_directory, "");
    let approval = zen_agent_proto::control::ApprovalRequestSnapshot::default();
    assert_eq!(approval.authorization_root, None);
    assert_eq!(approval.working_directory, None);

    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("string working_directory = 1;"));
    assert!(!proto.contains("repeated string applied_skills = 14;"));
}

#[test]
fn session_resource_path_contract_is_additive_and_content_free() {
    let request = ValidateSessionResourcePathRequest {
        session_id: "session-1".to_owned(),
        candidate_path: "E:/workspace/project/src/lib.rs".to_owned(),
    };
    let reply = ValidateSessionResourcePathReply {
        canonical_path: "E:/workspace/project/src/lib.rs".to_owned(),
    };

    assert_eq!(request.session_id, "session-1");
    assert_eq!(request.candidate_path, reply.canonical_path);
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message ValidateSessionResourcePathRequest"));
    assert!(proto.contains("string session_id = 1;"));
    assert!(proto.contains("string candidate_path = 2;"));
    assert!(proto.contains("message ValidateSessionResourcePathReply"));
    assert!(proto.contains("string canonical_path = 1;"));
    assert!(proto.contains("rpc ValidateSessionResourcePath"));
    assert!(!proto.contains("resource_content"));
}

#[test]
fn scheduler_control_is_additive_typed_and_keeps_lease_authority_private() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    for declaration in [
        "service SchedulerControl {",
        "rpc GetSchedulerStatus(GetSchedulerStatusRequest) returns (GetSchedulerStatusReply);",
        "rpc ListSchedulerQueue(ListSchedulerQueueRequest) returns (ListSchedulerQueueReply);",
        "rpc InspectSchedulerWork(InspectSchedulerWorkRequest) returns (InspectSchedulerWorkReply);",
        "rpc RetrySchedulerWork(RetrySchedulerWorkRequest) returns (RetrySchedulerWorkReply);",
        "rpc CancelSchedulerWork(CancelSchedulerWorkRequest) returns (CancelSchedulerWorkReply);",
        "rpc PreviewRecoverStaleSchedulerWork(PreviewRecoverStaleSchedulerWorkRequest) returns (PreviewRecoverStaleSchedulerWorkReply);",
        "rpc ApplyRecoverStaleSchedulerWork(ApplyRecoverStaleSchedulerWorkRequest) returns (ApplyRecoverStaleSchedulerWorkReply);",
        "message SchedulerExecutionStateValue {",
        "SchedulerExecutionState value = 1;",
        "string code = 2;",
    ] {
        assert!(proto.contains(declaration), "missing declaration: {declaration}");
    }
    for message in ["RetrySchedulerWorkRequest", "CancelSchedulerWorkRequest"] {
        let block = proto
            .split_once(&format!("message {message} {{"))
            .and_then(|(_, rest)| rest.split_once("\n}"))
            .map(|(block, _)| block)
            .expect("scheduler mutation request block");
        for required in ["expected_state", "expected_updated_at", "operator_reason"] {
            assert!(block.contains(required), "{message} missing {required}");
        }
        assert!(!block.contains("fencing_token"));
        assert!(!block.contains("holder_id"));
    }
}

#[test]
fn skill_catalog_proto_constructs_read_only_projection() {
    use zen_agent_proto::control::{
        ExplainSkillCatalogRequest, ListSkillCatalogRequest, SkillCatalogDiagnosticsSummary,
        SkillCatalogEffectivenessSummary, SkillCatalogEntry, SkillCatalogEntryIdentity,
        SkillCatalogLifecycleSummary, SkillCatalogProjectionSnapshot, SkillCatalogReadinessSummary,
        SkillCatalogScopeMetadata, SkillCatalogSourceIdentity, SkillCatalogSourceRootMetadata,
    };

    let request = ListSkillCatalogRequest {
        refresh: true,
        workspace_id: None,
    };
    assert!(request.refresh);

    let entry = SkillCatalogEntry {
        identity: Some(SkillCatalogEntryIdentity {
            source_kind: zen_agent_proto::control::SkillSourceKind::Workspace as i32,
            root_label: "workspace".to_owned(),
            relative_package_path: "skills/demo".to_owned(),
            stable_name: "skill.demo".to_owned(),
        }),
        display_name: "Demo".to_owned(),
        description: "Demo skill".to_owned(),
        category: "test".to_owned(),
        tags: vec!["daily".to_owned()],
        format: "markdown".to_owned(),
        runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Enabled as i32,
        scan_verdict: zen_agent_proto::control::SkillScanVerdictKind::Allow as i32,
        is_attachable: true,
        diagnostics: Some(SkillCatalogDiagnosticsSummary {
            posture: "clean".to_owned(),
            highest_severity: String::new(),
            reason_codes: vec![],
            issue_count: 0,
            source_categories: vec![],
        }),
        readiness: Some(SkillCatalogReadinessSummary {
            posture: "ready".to_owned(),
            missing_requirement_kinds: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
        }),
        effectiveness: Some(SkillCatalogEffectivenessSummary {
            feedback: None,
            posture: zen_agent_proto::control::SkillEffectivenessPostureKind::InsufficientData
                as i32,
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec!["skill.catalog.future_reason".to_owned()],
        }),
        lifecycle: Some(SkillCatalogLifecycleSummary {
            has_registry_entry: true,
            has_active_version: true,
            rollback_available: false,
            readiness_posture: "ready".to_owned(),
        }),
        availability: "skill.catalog.ready".to_owned(),
        reason_codes: vec!["skill.catalog.active_version_ready".to_owned()],
        next_action: "skill.catalog.use_active_version".to_owned(),
        shadowed_sources: vec![SkillCatalogSourceIdentity {
            source_kind: zen_agent_proto::control::SkillSourceKind::Profile as i32,
            root_label: "profile".to_owned(),
            relative_package_path: "skills/demo".to_owned(),
        }],
        human_summary: "Demo is ready to use.".to_owned(),
        package_version: Some("1.2.3".to_owned()),
        manifest_sha256: None,
        stages: vec!["review".to_owned()],
        exclusive_group: None,
    };

    let projection = SkillCatalogProjectionSnapshot {
        scope: Some(SkillCatalogScopeMetadata {
            workspace_id: "workspace".to_owned(),
            source_roots: vec![SkillCatalogSourceRootMetadata {
                source_kind: zen_agent_proto::control::SkillSourceKind::Workspace as i32,
                root_label: "workspace".to_owned(),
            }],
            readiness_revision: "rev:opaque".to_owned(),
        }),
        generated_at: "2026-07-10T00:00:00Z".to_owned(),
        entries: vec![entry],
    };
    assert_eq!(projection.entries[0].availability, "skill.catalog.ready");

    let explain = ExplainSkillCatalogRequest {
        skill_name: "skill.demo".to_owned(),
        refresh: false,
        workspace_id: None,
    };
    assert_eq!(explain.skill_name, "skill.demo");
}
#[test]
fn skill_recommendation_proto_constructs_dedicated_request_and_snapshot() {
    use zen_agent_proto::control::{
        RecommendSkillsReply, RecommendSkillsRequest, SkillCatalogEntryIdentity,
        SkillCatalogScopeMetadata, SkillRecommendationEntry, SkillRecommendationOmittedCounts,
        SkillRecommendationSnapshot,
    };

    let request = RecommendSkillsRequest {
        prompt_preview: "review a pdf".to_owned(),
        session_id: Some("opaque-session".to_owned()),
        active_skill_names: vec!["skill.active".to_owned()],
        limit: 5,
        workspace_id: None,
    };
    assert_eq!(request.session_id.as_deref(), Some("opaque-session"));

    let snapshot = SkillRecommendationSnapshot {
        catalog_scope: Some(SkillCatalogScopeMetadata {
            workspace_id: "workspace".to_owned(),
            source_roots: vec![],
            readiness_revision: "revision".to_owned(),
        }),
        catalog_generated_at: "2026-07-11T00:00:00Z".to_owned(),
        entries: vec![SkillRecommendationEntry {
            effectiveness: None,
            identity: Some(SkillCatalogEntryIdentity {
                source_kind: zen_agent_proto::control::SkillSourceKind::Workspace as i32,
                root_label: "workspace".to_owned(),
                relative_package_path: "skills/pdf".to_owned(),
                stable_name: "skill.pdf-reader".to_owned(),
            }),
            display_name: "PDF Reader".to_owned(),
            description: "Read PDF documents".to_owned(),
            category: "documents".to_owned(),
            tags: vec!["pdf".to_owned()],
            relevance_score: 55,
            effectiveness_adjustment: 5,
            final_score: 60,
            posture: "skill.recommendation.recommended".to_owned(),
            reason_codes: vec!["skill.recommendation.tag_matched".to_owned()],
            human_summary: "PDF Reader matches the requested task.".to_owned(),
            availability: "skill.catalog.ready".to_owned(),
            next_action: "skill.recommendation.use_skill".to_owned(),
        }],
        matched_count: 1,
        returned_count: 1,
        omitted_counts: Some(SkillRecommendationOmittedCounts {
            recommended: 0,
            already_active: 0,
            setup_needed: 0,
            blocked: 0,
        }),
        reason_codes: vec![],
        human_summary: "One relevant skill found.".to_owned(),
        next_action: Some("skill.recommendation.use_skill".to_owned()),
        unknown_active_skill_names: vec![],
        omitted_unknown_active_skill_count: 0,
    };
    let reply = RecommendSkillsReply {
        snapshot: Some(snapshot),
    };
    assert_eq!(reply.snapshot.unwrap().entries.len(), 1);

    let proto = include_str!("../proto/zen_agent/skill_control.proto");
    assert!(proto
        .contains("rpc RecommendSkills(RecommendSkillsRequest) returns (RecommendSkillsReply);"));
}
#[test]
fn proto_constructs_skill_usage_daily_plan_messages() {
    use zen_agent_proto::control::{
        GetSkillUsageReply, GetSkillUsageRequest, SkillDailyActionItem, SkillDailyPlanQuery,
        SkillDailyPlanSnapshot,
    };

    let request = GetSkillUsageRequest {
        workspace_id: Some("workspace.default".into()),
        daily_plan: Some(SkillDailyPlanQuery {
            focus_skill_name: Some("skill.pdf".into()),
            prompt_preview: None,
            active_skill_names: vec!["skill.chat".into()],
            limit: 5,
        }),
        ..Default::default()
    };
    let item = SkillDailyActionItem {
        effectiveness: None,
        stable_name: "skill.pdf".into(),
        display_name: "PDF".into(),
        availability: "future.availability".into(),
        recommendation_posture: Some("future.posture".into()),
        recommendation_score: Some(77),
        reason_codes: vec!["future.reason".into()],
        next_action: "future.action".into(),
        command_hint: None,
        requires_confirmation: true,
        is_directly_usable: false,
        human_summary: "Inspect before use.".into(),
    };
    let snapshot = SkillDailyPlanSnapshot {
        mode: "future.mode".into(),
        catalog_generated_at: "2026-07-12T00:00:00Z".into(),
        generated_at: "2026-07-12T00:00:01Z".into(),
        active_skill_names: vec!["skill.chat".into()],
        items: vec![item],
        unknown_active_skill_names: vec!["skill.unknown".into()],
        next_action: Some("future.action".into()),
        human_summary: "One daily plan item.".into(),
    };
    let reply = GetSkillUsageReply {
        snapshot: None,
        daily_plan: Some(snapshot),
    };

    assert_eq!(
        request.daily_plan.unwrap().focus_skill_name.as_deref(),
        Some("skill.pdf")
    );
    assert_eq!(
        reply.daily_plan.expect("snapshot").items[0].availability,
        "future.availability"
    );
}

#[test]
fn channel_prompt_evidence_snapshot_carries_delivery_target() {
    let evidence = zen_agent_proto::control::ChannelPromptEvidenceSnapshot {
        task_id: "task-1".to_owned(),
        adapter_id: "email.default".to_owned(),
        channel_kind: "EMAIL".to_owned(),
        risk_class: "USER_EXTERNAL".to_owned(),
        external_message_id: "msg-1".to_owned(),
        external_thread_id: "thread-1".to_owned(),
        external_user_id: "user-1".to_owned(),
        identity_binding_id: "identity-1".to_owned(),
        thread_binding_id: "thread-binding-1".to_owned(),
        binding_state: "ACTIVE".to_owned(),
        attachment_skipped_reason: String::new(),
        ingress_diagnostic_id: "diag-1".to_owned(),
        source_ingress_event_id: "ingress-1".to_owned(),
        delivery_target: "email.default:email:thread-1".to_owned(),
    };
    assert_eq!(evidence.delivery_target, "email.default:email:thread-1");
}

#[test]
fn proto_contains_memory_quality_surface() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message GetMemoryQualityRequest"));
    assert!(proto.contains("message MemoryQualitySnapshot"));
    assert!(proto.contains("rpc GetMemoryQuality"));
    assert!(proto.contains("vector_candidate_readiness"));
    assert!(!proto.contains("embedding_vector"));
}

#[test]
fn proto_exposes_phase3_tool_activity_and_approval_contract() {
    let _ = std::any::type_name::<HealthCheckRequest>();
    let _ = std::any::type_name::<GetVersionRequest>();
    let _ = std::any::type_name::<GetSessionShellRequest>();
    let _ = std::any::type_name::<StartSessionRequest>();
    let _ = std::any::type_name::<GetSessionRequest>();
    let _ = std::any::type_name::<SubmitPromptRequest>();
    let _ = std::any::type_name::<SubmitPromptReply>();
    let _ = std::any::type_name::<GetSessionTranscriptRequest>();
    let _ = std::any::type_name::<GetSessionTranscriptReply>();
    let _ = std::any::type_name::<WatchSessionEventsRequest>();
    let _ = std::any::type_name::<WatchSessionEventsReply>();
    let _ = std::any::type_name::<InterruptSessionRequest>();
    let _ = std::any::type_name::<InterruptSessionReply>();
    let _ = std::any::type_name::<ResumeSessionRequest>();
    let _ = std::any::type_name::<ResumeSessionReply>();
    let _ = std::any::type_name::<HealthControlClient<tonic::transport::Channel>>();
    let _ = std::any::type_name::<RuntimeControlClient<tonic::transport::Channel>>();
    let _ = std::any::type_name::<ApprovalControlClient<tonic::transport::Channel>>();
    let _ = std::any::type_name::<ExtensionControlClient<tonic::transport::Channel>>();
    let submit = SubmitPromptReply {
        approval_request_id: "approval-1".to_owned(),
        approval_request_state: "PENDING".to_owned(),
        task_lifecycle_state: "WAITING_APPROVAL".to_owned(),
        ..Default::default()
    };
    let approval = RespondApprovalReply {
        approval_request_id: "approval-1".to_owned(),
        approval_state: "APPROVED".to_owned(),
        task_lifecycle_state: "COMPLETED".to_owned(),
        ..Default::default()
    };
    let session = GetSessionReply {
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        ..Default::default()
    };

    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(submit.approval_request_state, "PENDING");
    assert_eq!(approval.approval_state, "APPROVED");
    assert_eq!(session.latest_approval_request_state, "PENDING");
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p5-m1-extension-ingress"
    );
}

#[test]
fn task_graph() {
    let _client = std::any::type_name::<TaskControlClient<tonic::transport::Channel>>();
    let _ = std::any::type_name::<ListTaskGraphsRequest>();
    let _ = std::any::type_name::<GetTaskGraphRequest>();
    let _ = std::any::type_name::<CreateDelegatedTaskPlanRequest>();
    let _ = std::any::type_name::<ReviewDelegatedTaskPlanRequest>();
    let _ = std::any::type_name::<CancelChildTaskRequest>();
    let _ = std::any::type_name::<CancelTaskGraphRequest>();
    let _ = std::any::type_name::<ResumeParentFromTaskGraphRequest>();

    let child = TaskGraphChildDiagnosticsSnapshot {
        task_id: "child-1".to_owned(),
        lifecycle_state: "FAILED".to_owned(),
        relationship_kind: "delegated_subtask".to_owned(),
        propagation_policy: "block_parent_on_required_child_failure".to_owned(),
        operator_reason: "required child".to_owned(),
        progress_state: "child_failed".to_owned(),
    };
    let graph = TaskGraphDiagnosticsSnapshot {
        root_task_id: "parent-1".to_owned(),
        inspected_task_id: "parent-1".to_owned(),
        parent_task_id: String::new(),
        graph_depth: 0,
        child_count: 1,
        running_child_count: 0,
        completed_child_count: 0,
        failed_child_count: 1,
        canceled_child_count: 0,
        waiting_approval_child_count: 0,
        progress_state: "parent_blocked_by_child".to_owned(),
        parent_propagation_state: "parent_blocked_by_child".to_owned(),
        resume_readiness: "blocked".to_owned(),
        latest_child_failure: "child-1".to_owned(),
        latest_child_approval: String::new(),
        children: vec![child],
        redaction_marker: "names_only".to_owned(),
    };
    let scope = DelegatedTaskScopeSnapshot {
        workspace_id: "default".to_owned(),
        session_id: "session-1".to_owned(),
        goal: "bounded child".to_owned(),
        input_summary: "service-owned bounded parent task projection".to_owned(),
        allowed_toolsets: vec!["core".to_owned()],
        denied_toolsets: vec![],
        allowed_tools: vec!["native.echo".to_owned()],
        sandbox_capabilities: vec!["workspace_read".to_owned()],
        budget_cap_units: 1,
        approval_posture: "parent_or_stricter".to_owned(),
        skill_attachment_policy: "inherit_bounded".to_owned(),
        memory_context_policy: "projected_only".to_owned(),
        operator_reason: "operator".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };
    let plan = DelegatedTaskPlanSnapshot {
        plan_id: "plan-1".to_owned(),
        parent_task_id: "parent-1".to_owned(),
        state: "drafted".to_owned(),
        scope: Some(scope),
        propagation_policy: "no_auto_cancel".to_owned(),
        review_reason: String::new(),
        child_task_id: String::new(),
        redaction_marker: "names_only".to_owned(),
    };
    let projection = TaskGraphResumeProjectionSnapshot {
        parent_task_id: "parent-1".to_owned(),
        progress_state: "child_failed".to_owned(),
        completed_child_count: 0,
        failed_child_count: 1,
        canceled_child_count: 0,
        child_completion_summary: vec![],
        child_failure_summary: vec!["child=child-1 state=FAILED".to_owned()],
        bounded_output_summary: vec!["child=child-1 progress=child_failed".to_owned()],
        redaction_marker: "names_only".to_owned(),
    };

    assert_eq!(graph.children[0].progress_state, "child_failed");
    assert_eq!(
        plan.scope.as_ref().expect("scope").sandbox_capabilities,
        vec!["workspace_read"]
    );
    assert_eq!(projection.redaction_marker, "names_only");
}

#[test]
fn proto_exposes_local_ecosystem_snapshot_contract() {
    let snapshot = zen_agent_proto::control::LocalEcosystemSnapshot {
        ecosystem_ready: false,
        source_count: 1,
        visible_tool_count: 0,
        hidden_tool_count: 1,
        mcp_server_count: 1,
        skill_package_count: 0,
        plugin_source_count: 0,
        invalid_count: 0,
        trust_blocked_count: 1,
        credential_missing_count: 0,
        degraded_count: 0,
        conflicted_count: 0,
        side_effects: "none".to_owned(),
        next_actions: vec!["review trust policy".to_owned()],
        sources: vec![zen_agent_proto::control::EcosystemSourceSnapshot {
            source_id: "mcp.docs".to_owned(),
            display_name: "Docs MCP".to_owned(),
            source_kind: "mcp.stdio".to_owned(),
            state: "trust_blocked".to_owned(),
            reason_code: "ecosystem.source.trust.blocked".to_owned(),
            original_reason_code: "mcp.server.trust_blocked".to_owned(),
            trust_state: "blocked".to_owned(),
            credential_refs: vec!["mcp.docs.token".to_owned()],
            lifecycle_state: "configured".to_owned(),
            rollback_posture: "evidence_only".to_owned(),
            latest_evidence: "readiness".to_owned(),
            next_actions: vec!["review trust policy".to_owned()],
            recoverable: false,
        }],
        tools: vec![],
    };

    assert_eq!(snapshot.side_effects, "none");
    assert_eq!(snapshot.sources[0].source_kind, "mcp.stdio");
}

#[test]
fn proto_exposes_mcp_operator_workflow_contract() {
    let _ = std::any::type_name::<ListMcpServersRequest>();
    let _ = std::any::type_name::<InspectMcpServerRequest>();
    let _ = std::any::type_name::<SetMcpServerEnabledRequest>();
    let _ = std::any::type_name::<CheckMcpServerRequest>();
    let evidence = McpServerCheckEvidence {
        evidence_id: "evidence-1".to_owned(),
        workspace_id: "default".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: "sha256:docs".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "ready".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: "trusted".to_owned(),
        startup_result: "initialized".to_owned(),
        timeout_ms: 10_000,
        tool_count: 1,
        resource_count: 2,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        redaction_marker: "credential_refs_only".to_owned(),
        checked_at: "2026-05-25T00:00:00Z".to_owned(),
        transport: "stdio".to_owned(),
        endpoint_summary: String::new(),
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: String::new(),
        runtime_kind: String::new(),
        runtime_source: String::new(),
        runtime_resolution_state: String::new(),
        runtime_version: String::new(),
        runtime_path_label: String::new(),
        runtime_reason_code: String::new(),
        grant_status: Some("ready".to_owned()),
        active_mutation_grant_count: 1,
        mutation_scope: Some("docs/out".to_owned()),
        descriptor_hint_conflicts: vec!["write_docs".to_owned()],
    };
    let server = McpServerOperatorSnapshot {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        endpoint_summary: String::new(),
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        config_digest: "sha256:docs".to_owned(),
        catalog_digest: String::new(),
        startup_policy: "manual".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: "none".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: "trusted".to_owned(),
        allowed_tool_name_prefixes: vec!["mcp.docs.".to_owned()],
        allowed_resource_uri_prefixes: vec!["mcp://docs/".to_owned()],
        latest_check: Some(evidence.clone()),
        next_action: "check".to_owned(),
        runtime_kind: String::new(),
        runtime_source: String::new(),
        runtime_resolution_state: String::new(),
        runtime_version: String::new(),
        runtime_path_label: String::new(),
        runtime_reason_code: String::new(),
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
        grant_status: Some("ready".to_owned()),
        active_mutation_grant_count: 1,
        mutation_scope: Some("docs/out".to_owned()),
        descriptor_hint_conflicts: vec!["write_docs".to_owned()],
        mutation_risk_class: Some("write_workspace".to_owned()),
        network_scope: None,
    };
    let listed = ListMcpServersReply {
        servers: vec![server.clone()],
    };
    let inspected = InspectMcpServerReply {
        server: Some(server),
    };
    let toggled = SetMcpServerEnabledReply {
        server: inspected.server.clone(),
    };
    let checked = CheckMcpServerReply {
        evidence: Some(evidence),
    };

    assert_eq!(listed.servers[0].server_id, "docs");
    assert_eq!(
        inspected
            .server
            .as_ref()
            .and_then(|server| server.latest_check.as_ref())
            .expect("latest check")
            .credential_refs,
        vec!["DOCS_TOKEN"]
    );
    assert!(toggled.server.as_ref().expect("server").enabled);
    assert_eq!(
        checked.evidence.as_ref().expect("evidence").reason_code,
        "mcp.operator.check.succeeded"
    );
    assert_eq!(
        listed.servers[0].grant_status.as_deref(),
        Some("ready")
    );
    assert_eq!(listed.servers[0].active_mutation_grant_count, 1);
    assert_eq!(
        listed.servers[0].mutation_scope.as_deref(),
        Some("docs/out")
    );
    assert_eq!(
        listed.servers[0].descriptor_hint_conflicts,
        vec!["write_docs".to_owned()]
    );
    let checked_evidence = checked.evidence.as_ref().expect("evidence");
    assert_eq!(checked_evidence.grant_status.as_deref(), Some("ready"));
    assert_eq!(checked_evidence.active_mutation_grant_count, 1);
    assert_eq!(
        checked_evidence.mutation_scope.as_deref(),
        Some("docs/out")
    );
    assert_eq!(
        checked_evidence.descriptor_hint_conflicts,
        vec!["write_docs".to_owned()]
    );
}

#[test]
fn proto_exposes_mcp_authorization_control_contract() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message StartMcpAuthorizationRequest"));
    assert!(proto.contains("enum McpAuthorizationGrantIntent"));
    assert!(proto.contains("AUTHORIZATION_CODE_PKCE"));
    assert!(proto.contains("CompleteMcpPkceAuthorizationRequest"));
    assert!(proto.contains("WaitForMcpPkceCallbackRequest"));
    assert!(proto.contains("message GetMcpAuthorizationStatusRequest"));
    assert!(proto.contains("message RevokeMcpAuthorizationRequest"));
    assert!(proto.contains("rpc StartMcpAuthorization"));
    assert!(proto.contains("rpc CompleteMcpPkceAuthorization"));
    assert!(proto.contains("rpc WaitForMcpPkceCallback"));
    assert!(proto.contains("rpc GetMcpAuthorizationStatus"));
    assert!(proto.contains("rpc RevokeMcpAuthorization"));
    assert!(!proto.contains("access_token"));
    assert!(!proto.contains("refresh_token"));
    assert!(!proto.contains("client_secret"));
    assert!(!proto.contains("device_code"));
    assert!(!proto.contains("raw_body"));

    let _client = std::any::type_name::<ExtensionControlClient<tonic::transport::Channel>>();
    let start_request = StartMcpAuthorizationRequest {
        server_id: "docs_http".to_owned(),
        grant_intent: McpAuthorizationGrantIntent::DeviceAuthorization as i32,
    };
    let status_request = GetMcpAuthorizationStatusRequest {
        server_id: "docs_http".to_owned(),
    };
    let revoke_request = RevokeMcpAuthorizationRequest {
        server_id: "docs_http".to_owned(),
    };
    let complete_request = CompleteMcpPkceAuthorizationRequest {
        job_id: "pkce-job-1".to_owned(),
        authorization_code: "code".to_owned(),
        state: "state".to_owned(),
        redirect_uri: "http://127.0.0.1:51234/callback".to_owned(),
    };
    let wait_request = WaitForMcpPkceCallbackRequest {
        job_id: "pkce-job-1".to_owned(),
        timeout_millis: 1000,
    };
    let start = McpServerAuthorizationStartSnapshot {
        server_id: "docs_http".to_owned(),
        job_id: "job-1".to_owned(),
        verification_uri: "https://issuer.example/device".to_owned(),
        user_code: "ABCD-EFGH".to_owned(),
        expires_at: "2026-06-23T00:10:00Z".to_owned(),
        poll_interval_secs: 5,
        state: "pending".to_owned(),
        reason_code: "mcp.authorization.device_pending".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        authorization_url: String::new(),
        redirect_uri: String::new(),
        callback_address: String::new(),
        binding_digest: String::new(),
    };
    let status = McpAuthorizationSnapshot {
        server_id: "docs_http".to_owned(),
        state: "revoked".to_owned(),
        reason_code: "mcp.authorization.revoked".to_owned(),
        job_id: String::new(),
        job_state: String::new(),
        next_action: "mcp authorize docs_http".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        binding_digest: String::new(),
    };
    let start_reply = StartMcpAuthorizationReply {
        authorization: Some(start),
    };
    let status_reply = GetMcpAuthorizationStatusReply {
        authorization: Some(status.clone()),
    };
    let revoke_reply = RevokeMcpAuthorizationReply {
        authorization: Some(status),
    };
    let rendered = format!("{start_reply:?}{status_reply:?}{revoke_reply:?}");

    assert_eq!(start_request.server_id, "docs_http");
    assert_eq!(status_request.server_id, "docs_http");
    assert_eq!(revoke_request.server_id, "docs_http");
    assert_eq!(complete_request.job_id, "pkce-job-1");
    assert_eq!(wait_request.timeout_millis, 1000);
    assert!(!rendered.contains("ACCESS_TOKEN_M3_GRPC_SENTINEL"));
    assert!(!rendered.contains("REFRESH_TOKEN_M3_GRPC_SENTINEL"));
    assert!(!rendered.contains("CLIENT_SECRET_M3_GRPC_SENTINEL"));
    assert!(!rendered.contains("RAW_BODY_M3_GRPC_SENTINEL"));
}

#[test]
fn proto_v076_m3_feishu_transport_check_rpc_is_additive() {
    let _client = std::any::type_name::<ChannelControlClient<tonic::transport::Channel>>();
    let request = zen_agent_proto::control::RunFeishuTransportCheckRequest {
        adapter_id: "feishu.default".to_owned(),
        operator_id: "operator:test".to_owned(),
    };
    let snapshot = zen_agent_proto::control::FeishuChannelCheckEvidenceSnapshot {
        adapter_id: "feishu.default".to_owned(),
        state: "blocked".to_owned(),
        reason_code: "channel.feishu.delivery.config_missing".to_owned(),
        transport: "http".to_owned(),
        endpoint_host_summary: "not_configured".to_owned(),
        credential_ref_summary: vec![],
        trust_posture: "unknown".to_owned(),
        network_egress_posture: "unknown".to_owned(),
        redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
        message: Some("config missing".to_owned()),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
    };
    let reply = zen_agent_proto::control::RunFeishuTransportCheckReply {
        check: Some(snapshot),
    };

    assert_eq!(request.adapter_id, "feishu.default");
    assert_eq!(
        reply.check.as_ref().expect("check").reason_code,
        "channel.feishu.delivery.config_missing"
    );
}

#[test]
fn proto_v076_m3_feishu_check_snapshot_has_redacted_fields() {
    let snapshot = zen_agent_proto::control::FeishuChannelCheckEvidenceSnapshot {
        adapter_id: "feishu.default".to_owned(),
        state: "ready".to_owned(),
        reason_code: "channel.feishu.delivery.ready".to_owned(),
        transport: "http".to_owned(),
        endpoint_host_summary: "open.feishu.cn".to_owned(),
        credential_ref_summary: vec!["app secret ref:present".to_owned()],
        trust_posture: "trusted".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
        message: Some("transport ready".to_owned()),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
    };
    let rendered = format!("{snapshot:?}");

    assert!(rendered.contains("credential_ref_summary"));
    assert!(!rendered.contains("fixture-app-secret"));
    assert!(!rendered.contains("tenant_access_token"));
}

#[test]
fn provider_check_proto_surface_carries_redacted_latest_evidence() {
    let evidence = ProviderCheckEvidenceSnapshot {
        provider: "anthropic".to_owned(),
        provider_family: "anthropic".to_owned(),
        profile_name: "anthropic-runtime".to_owned(),
        profile_id: "profile-1".to_owned(),
        active_model: "claude-sonnet-4-5".to_owned(),
        api_format: "anthropic_compatible".to_owned(),
        api_version: Some("2023-06-01".to_owned()),
        base_url_host_summary: Some("api.anthropic.com".to_owned()),
        transport: "http".to_owned(),
        credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
        trust_state: "trusted".to_owned(),
        endpoint_posture: "default_host".to_owned(),
        redaction_marker: "secret_redacted".to_owned(),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
        status: "ready".to_owned(),
        reason_code: "provider.anthropic.check.ready".to_owned(),
        message: "Provider check succeeded".to_owned(),
    };
    let request = CheckProviderProfileRequest {
        profile_name: Some("anthropic-runtime".to_owned()),
    };
    let reply = CheckProviderProfileReply {
        evidence: Some(evidence.clone()),
    };
    let profile = ProviderProfileSnapshot {
        provider_family: "anthropic".to_owned(),
        api_version: Some("2023-06-01".to_owned()),
        endpoint_posture: "default_host".to_owned(),
        latest_check: Some(evidence.clone()),
        ..Default::default()
    };
    let status = ProviderStatusSnapshot {
        api_format: "anthropic_compatible".to_owned(),
        configured_tool_name_policy: "auto".to_owned(),
        effective_tool_name_policy: "provider_safe_v1".to_owned(),
        provider_family: "anthropic".to_owned(),
        api_version: Some("2023-06-01".to_owned()),
        ..Default::default()
    };

    assert_eq!(request.profile_name.as_deref(), Some("anthropic-runtime"));
    assert_eq!(
        reply.evidence.as_ref().expect("evidence").reason_code,
        "provider.anthropic.check.ready"
    );
    assert_eq!(profile.provider_family, "anthropic");
    assert_eq!(profile.endpoint_posture, "default_host");
    assert_eq!(status.api_format, "anthropic_compatible");
    assert_eq!(status.configured_tool_name_policy, "auto");
    assert_eq!(status.effective_tool_name_policy, "provider_safe_v1");
    assert_eq!(status.api_version.as_deref(), Some("2023-06-01"));
    assert!(!format!("{reply:?}").contains("sk-ant"));
}

#[test]
fn proto_exposes_remote_registry_review_contract() {
    let _ = std::any::type_name::<ListRemoteRegistriesRequest>();
    let _ = std::any::type_name::<ListRemoteCatalogEntriesRequest>();
    let _ = std::any::type_name::<ReviewRemoteCatalogEntryRequest>();
    let _ = std::any::type_name::<ListRemoteRegistryStagedProposalsRequest>();
    let registry = RemoteRegistrySourceOperatorSnapshot {
        registry_id: "registry.docs".to_owned(),
        display_name: "Docs Registry".to_owned(),
        enabled: true,
        transport: "file".to_owned(),
        index_url_summary: "file://registry-index.json".to_owned(),
        trust_policy_ref: Some("trust.registry.docs".to_owned()),
        credential_ref: Some("credential.registry.docs".to_owned()),
        latest_refresh_reason_code: Some("remote_registry.refresh.succeeded".to_owned()),
        latest_refresh_entry_count: 1,
        latest_refresh_blocked_entry_count: 0,
        redaction_marker: "names_only".to_owned(),
        next_action: Some("Review catalog entries.".to_owned()),
    };
    let entry = RemoteCatalogEntryOperatorSnapshot {
        registry_id: "registry.docs".to_owned(),
        entry_id: "skill.docs-search".to_owned(),
        kind: "skill_package".to_owned(),
        state: "review_required".to_owned(),
        name: "Docs Search".to_owned(),
        summary: "Search docs.".to_owned(),
        publisher: "docs-team".to_owned(),
        version: "1.0.0".to_owned(),
        digest_algorithm: "sha256".to_owned(),
        digest: "0123456789abcdef".repeat(4),
        license: "MIT".to_owned(),
        capability_declarations: vec!["docs.search".to_owned()],
        required_credentials: vec!["credential.registry.docs".to_owned()],
        required_transports: vec!["file".to_owned()],
        declared_tools: vec!["skill.docs-search".to_owned()],
        declared_resources: vec![],
        sandbox_projection: "workspace_read".to_owned(),
        approval_projection: "operator_review".to_owned(),
        budget_projection: "low".to_owned(),
        compatibility_warnings: vec![],
        reason_code: "remote_registry.entry.review_required".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };
    let review = RemoteRegistryInstallReviewSnapshot {
        review_id: "review.registry.docs.skill.docs-search".to_owned(),
        registry_id: entry.registry_id.clone(),
        entry_id: entry.entry_id.clone(),
        entry_kind: entry.kind.clone(),
        entry_name: entry.name.clone(),
        entry_version: entry.version.clone(),
        publisher: entry.publisher.clone(),
        digest_algorithm: entry.digest_algorithm.clone(),
        digest: entry.digest.clone(),
        license: entry.license.clone(),
        capability_declarations: entry.capability_declarations.clone(),
        required_credentials: entry.required_credentials.clone(),
        required_transports: entry.required_transports.clone(),
        sandbox_projection: entry.sandbox_projection.clone(),
        approval_projection: entry.approval_projection.clone(),
        budget_projection: entry.budget_projection.clone(),
        compatibility_warnings: entry.compatibility_warnings.clone(),
        target_kind: "skill_package.import_candidate".to_owned(),
        target_summary: "stage inactive skill package import candidate".to_owned(),
        stageable: true,
        decision: "pending".to_owned(),
        reason_code: "remote_registry.review.pending".to_owned(),
        reviewed_by: None,
        review_note: None,
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        decided_at: None,
        redaction_marker: "names_only".to_owned(),
    };
    let proposal = RemoteRegistryStagedProposalSnapshot {
        proposal_id: "proposal.registry.docs.skill.docs-search".to_owned(),
        review_id: review.review_id.clone(),
        registry_id: review.registry_id.clone(),
        entry_id: review.entry_id.clone(),
        source_digest_algorithm: review.digest_algorithm.clone(),
        source_digest: review.digest.clone(),
        target_kind: review.target_kind.clone(),
        target_summary: review.target_summary.clone(),
        state: "staged".to_owned(),
        next_action: "Inspect and consume through a future explicit local import workflow."
            .to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };

    let registries = ListRemoteRegistriesReply {
        registries: vec![registry],
    };
    let entries = ListRemoteCatalogEntriesReply {
        entries: vec![entry],
    };
    let opened = ReviewRemoteCatalogEntryReply {
        review: Some(review.clone()),
    };
    let approved = RemoteRegistryReviewReply {
        review: Some(RemoteRegistryInstallReviewSnapshot {
            decision: "approved_for_staging".to_owned(),
            ..review
        }),
    };
    let proposals = ListRemoteRegistryStagedProposalsReply {
        proposals: vec![proposal],
    };

    assert_eq!(registries.registries[0].registry_id, "registry.docs");
    assert_eq!(entries.entries[0].redaction_marker, "names_only");
    assert_eq!(opened.review.as_ref().expect("review").decision, "pending");
    assert_eq!(
        approved.review.as_ref().expect("review").decision,
        "approved_for_staging"
    );
    assert_eq!(proposals.proposals[0].state, "staged");
}

#[test]
fn proto_exposes_executable_source_lifecycle_contract() {
    let _ = std::any::type_name::<InspectExecutableSourceLifecycleRequest>();
    let _ = std::any::type_name::<SetExecutableSourceLifecycleRequest>();
    let evidence = ExecutableSourceLifecycleEvidence {
        evidence_id: "evidence-1".to_owned(),
        workspace_id: "default".to_owned(),
        source_kind: "plugin.local".to_owned(),
        source_id: "plugin.local.echo".to_owned(),
        tool_names: vec!["plugin.echo.run".to_owned()],
        action: "degrade".to_owned(),
        previous_state: "catalog_visible".to_owned(),
        next_state: "degraded".to_owned(),
        reason_code: "executable_source.lifecycle.runtime_degraded".to_owned(),
        reason: "runtime probe failed".to_owned(),
        operator_intent_id: "intent-1".to_owned(),
        trust_state: "trust.plugin.local.echo".to_owned(),
        credential_refs: vec!["ECHO_TOKEN".to_owned()],
        manifest_digest: "sha256:manifest".to_owned(),
        tool_metadata_digest: "sha256:tools".to_owned(),
        rollback_posture: "recoverable".to_owned(),
        next_action: "recover".to_owned(),
        recorded_at: "2026-05-25T00:00:00Z".to_owned(),
    };
    let snapshot = ExecutableSourceLifecycleSnapshot {
        source_kind: "plugin.local".to_owned(),
        source_id: "plugin.local.echo".to_owned(),
        state: "degraded".to_owned(),
        recoverable: true,
        rollback_posture: "recoverable".to_owned(),
        latest_transition: Some(evidence.clone()),
        next_action: "recover".to_owned(),
    };
    let inspected = InspectExecutableSourceLifecycleReply {
        source: Some(snapshot.clone()),
    };
    let updated = SetExecutableSourceLifecycleReply {
        evidence: Some(evidence),
        source: Some(snapshot),
    };

    assert!(inspected.source.as_ref().expect("source").recoverable);
    assert_eq!(
        updated.evidence.as_ref().expect("evidence").credential_refs,
        vec!["ECHO_TOKEN"]
    );
}

#[test]
fn trust_policy_proto_snapshots_are_constructible() {
    let policy = ExternalSourceTrustPolicySnapshot {
        source_kind: "provider".to_owned(),
        source_id: "provider.default".to_owned(),
        allowed_credential_scopes: vec!["provider".to_owned()],
        allowed_tool_permission_levels: vec!["read".to_owned()],
        allowed_transports: vec!["local".to_owned()],
        allow_network_egress: false,
        allow_local_process: false,
        secret_injection_mode: "env_reference_only".to_owned(),
        diagnostics_visibility: "redacted_summary".to_owned(),
        approval_requirement_override: None,
        redaction_policy_ref: Some("default-redaction".to_owned()),
        readiness_state: "trusted".to_owned(),
    };
    let reply = ListExternalSourceTrustPoliciesReply {
        policies: vec![policy],
    };

    assert_eq!(reply.policies[0].source_id, "provider.default");
    assert_eq!(reply.policies[0].readiness_state, "trusted");
}

#[test]
fn proto_exposes_phase3_background_job_contract() {
    let submit = SubmitPromptReply {
        background_job_id: "job-1".to_owned(),
        background_job_state: "PENDING".to_owned(),
        task_lifecycle_state: "PLANNED".to_owned(),
        ..Default::default()
    };
    let session = GetSessionReply {
        latest_background_job_id: "job-1".to_owned(),
        latest_background_job_state: "SUCCEEDED".to_owned(),
        ..Default::default()
    };

    assert_eq!(submit.background_job_state, "PENDING");
    assert_eq!(session.latest_background_job_state, "SUCCEEDED");
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p5-m1-extension-ingress"
    );
}

#[test]
fn hook_readiness_proto_snapshot_is_constructible() {
    let check = ReadinessCheckSnapshot {
        check_id: "hook.lifecycle".to_owned(),
        category: "hook".to_owned(),
        state: "blocked".to_owned(),
        reason_code: "readiness.hook.external_execution_deferred".to_owned(),
        message: "hook lifecycle readiness reports deferred external execution".to_owned(),
        evidence_json: r#"{"side_effects":"none","dry_run_mode":"inspect_only"}"#.to_owned(),
        next_action: Some(
            "Use audit_only hooks or keep external action kinds deferred.".to_owned(),
        ),
    };
    let snapshot = ReadinessSnapshot {
        snapshot_id: "snapshot-hook-1".to_owned(),
        generated_at: "2026-05-22T00:00:00Z".to_owned(),
        workspace_id: "default".to_owned(),
        session_id: Some("session-1".to_owned()),
        overall_state: "blocked".to_owned(),
        checks: vec![check],
        summary: Some(ReadinessSummarySnapshot {
            ready_count: 0,
            warning_count: 0,
            blocked_count: 1,
        }),
        next_actions: vec![
            "Use audit_only hooks or keep external action kinds deferred.".to_owned(),
        ],
        side_effects: "none".to_owned(),
    };
    let reply = GetReadinessReply {
        snapshot: Some(snapshot),
    };

    let snapshot = reply.snapshot.expect("snapshot");
    assert_eq!(snapshot.checks[0].check_id, "hook.lifecycle");
    assert_eq!(snapshot.checks[0].category, "hook");
    assert_eq!(
        snapshot.checks[0].reason_code,
        "readiness.hook.external_execution_deferred"
    );
    assert!(snapshot.checks[0].evidence_json.contains("inspect_only"));
}

#[test]
fn proto_exposes_phase3_task_control_contract() {
    let _ = std::any::type_name::<TaskControlClient<tonic::transport::Channel>>();
    let task = TaskSnapshot {
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: "WAITING_APPROVAL".to_owned(),
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        ..Default::default()
    };
    let listed = ListTasksReply {
        tasks: vec![task.clone()],
    };
    let fetched = GetTaskReply {
        task: Some(task.clone()),
    };
    let canceled = CancelTaskReply {
        task: Some(TaskSnapshot {
            lifecycle_state: "CANCELED".to_owned(),
            ..task.clone()
        }),
    };
    let watched = WatchTaskEventsReply {
        task_id: "task-1".to_owned(),
        sequence_no: 2,
        event_type: "TaskTransitioned".to_owned(),
        payload_json: "{\"to_state\":\"CANCELED\"}".to_owned(),
        recorded_at: "2026-05-04T00:00:00Z".to_owned(),
    };

    assert_eq!(listed.tasks[0].latest_approval_request_state, "PENDING");
    assert_eq!(fetched.task.as_ref().expect("task").task_id, "task-1");
    assert_eq!(
        canceled.task.as_ref().expect("task").lifecycle_state,
        "CANCELED"
    );
    assert_eq!(watched.event_type, "TaskTransitioned");
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p5-m1-extension-ingress"
    );
}

#[test]
fn proto_exposes_memory_evidence_control_contract() {
    let _ = std::any::type_name::<MemoryEvidenceControlClient<tonic::transport::Channel>>();
    let request = ListMemoryEvidenceRequest {
        workspace_id: "workspace-1".to_owned(),
        goal_id: String::new(),
        session_id: "session-1".to_owned(),
        scope: "SESSION".to_owned(),
        limit: 10,
    };
    let reply = ListMemoryEvidenceReply {
        chunks: vec![MemoryEvidenceChunkSnapshot {
            chunk_id: "mev:test".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            normalized_content: "bounded content".to_owned(),
            chunk_index: 0,
            score: 80,
            lifecycle_state: "ADMITTED".to_owned(),
            review_state: "ACCEPTED".to_owned(),
            provenance: Some(MemoryEvidenceProvenanceSnapshot {
                source_kind: "TOOL_OUTPUT_PROJECTION".to_owned(),
                source_identity: "tool-output:call-1".to_owned(),
                source_session_id: "session-1".to_owned(),
                source_task_id: "task-1".to_owned(),
                source_goal_id: String::new(),
            }),
        }],
    };

    assert_eq!(request.scope, "SESSION");
    assert_eq!(
        reply.chunks[0]
            .provenance
            .as_ref()
            .expect("provenance")
            .source_kind,
        "TOOL_OUTPUT_PROJECTION"
    );
}

#[test]
fn proto_exposes_phase5_extension_ingress_contract() {
    let _ = std::any::type_name::<ListExtensionsRequest>();
    let catalog = ListExtensionsReply {
        gateways: vec![zen_agent_proto::control::GatewayDescriptor {
            name: "gateway.loopback".to_owned(),
            description: "Loopback ingress".to_owned(),
        }],
        plugins: vec![zen_agent_proto::control::PluginDescriptor {
            name: "plugin.control-plane-observer".to_owned(),
            description: "RPC consumer".to_owned(),
            allowed_rpcs: vec!["GetSession".to_owned()],
        }],
        skills: vec![zen_agent_proto::control::SkillDescriptor {
            name: "skill.safe-execution".to_owned(),
            description: "Policy-aware context".to_owned(),
            context_titles: vec!["skill.safe-execution".to_owned()],
            source: "Static".to_owned(),
            format: "StaticCompatibility".to_owned(),
            scan_verdict: "Allow".to_owned(),
            is_attachable: true,
            linked_file_count: 0,
            required_environment_variables: vec![],
            required_config_keys: vec![],
        }],
    };
    let submitted = SubmitGatewayPromptReply {
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        task_lifecycle_state: "COMPLETED".to_owned(),
        created_session: true,
        applied_skills: vec!["skill.safe-execution".to_owned()],
    };

    assert_eq!(catalog.gateways[0].name, "gateway.loopback");
    assert_eq!(catalog.skills[0].source, "Static");
    assert_eq!(catalog.skills[0].format, "StaticCompatibility");
    assert_eq!(catalog.skills[0].scan_verdict, "Allow");
    assert!(catalog.skills[0].is_attachable);
    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p5-m1-extension-ingress"
    );
}

#[test]
fn proto_exposes_v054_m3_skill_package_management_contract() {
    let _ = std::any::type_name::<ListSkillPackagesRequest>();
    let _ = std::any::type_name::<InspectSkillPackageRequest>();
    let _ = std::any::type_name::<ViewSkillPackageFileRequest>();
    let _ = std::any::type_name::<SetSkillPackageStateRequest>();
    let _ = std::any::type_name::<ExplainSkillPackageRequest>();

    let summary = SkillPackageSummary {
        manifest_sha256: None,
        name: "skill.workspace-research".to_owned(),
        description: "Workspace research guidance.".to_owned(),
        version: "1.0.0".to_owned(),
        category: "research".to_owned(),
        tags: vec!["workspace".to_owned()],
        source: "Workspace".to_owned(),
        format: "DirectorySkillPackage".to_owned(),
        runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Enabled as i32,
        disabled_reason: String::new(),
        scan_verdict: zen_agent_proto::control::SkillScanVerdictKind::Allow as i32,
        is_attachable: true,
        readiness_state: "ready".to_owned(),
        linked_file_count: 1,
        latest_evidence_kind: String::new(),
        latest_evidence_reason_code: String::new(),
        latest_evidence_reason: String::new(),
        reason_code: "skill.package.ready".to_owned(),
        attach_decision: "attachable".to_owned(),
        script_warning_count: 0,
        unsafe_linked_file_count: 0,
        oversized_linked_file_count: 0,
        redaction_marker: "names_only".to_owned(),
        authoring_status: "warnings".to_owned(),
        authoring_issue_count: 1,
        authoring_error_count: 0,
        authoring_warning_count: 1,
    };
    let listed = ListSkillPackagesReply {
        packages: vec![summary],
    };
    let inspected = InspectSkillPackageReply { package: None };
    let viewed = ViewSkillPackageFileReply {
        skill_name: "skill.workspace-research".to_owned(),
        relative_path: "SKILL.md".to_owned(),
        content: "# Skill".to_owned(),
        size_bytes: 7,
        truncated: false,
    };
    let updated = SetSkillPackageStateReply {
        skill_name: "skill.workspace-research".to_owned(),
        runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Disabled as i32,
        disabled_reason: "operator".to_owned(),
        updated_at: "2026-05-18T00:00:00Z".to_owned(),
    };
    let explained = ExplainSkillPackageReply {
        skill_name: "skill.workspace-research".to_owned(),
        runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Disabled as i32,
        attach_decision: "skipped".to_owned(),
        reason_code: "disabled".to_owned(),
        reason: "skill package is disabled".to_owned(),
        scan_verdict: zen_agent_proto::control::SkillScanVerdictKind::Allow as i32,
        disabled_reason: "operator".to_owned(),
        latest_evidence_kind: String::new(),
        latest_evidence_reason_code: String::new(),
        latest_evidence_reason: String::new(),
    };

    assert_eq!(
        listed.packages[0].runtime_state(),
        zen_agent_proto::control::SkillRuntimeStateKind::Enabled
    );
    assert_eq!(listed.packages[0].reason_code, "skill.package.ready");
    assert_eq!(listed.packages[0].attach_decision, "attachable");
    assert_eq!(listed.packages[0].script_warning_count, 0);
    assert_eq!(listed.packages[0].redaction_marker, "names_only");
    assert_eq!(listed.packages[0].authoring_status, "warnings");
    assert_eq!(listed.packages[0].authoring_warning_count, 1);
    assert!(inspected.package.is_none());
    assert_eq!(viewed.relative_path, "SKILL.md");
    assert_eq!(
        updated.runtime_state(),
        zen_agent_proto::control::SkillRuntimeStateKind::Disabled
    );
    assert_eq!(explained.reason_code, "disabled");
}

#[test]
fn proto_exposes_skill_authoring_diagnostics_contract() {
    let issue = SkillAuthoringDiagnosticIssue {
        severity: "warning".to_owned(),
        reason_code: "skill.authoring.linked_file.script_present".to_owned(),
        source: "scripts/setup.ps1".to_owned(),
        message: "A script file is present in the skill package.".to_owned(),
        next_action: "Review the script before enabling tool execution.".to_owned(),
    };
    let diagnostics = SkillAuthoringDiagnostics {
        skill_name: "skill.scripted".to_owned(),
        package_path: "skills/scripted".to_owned(),
        status: "warnings".to_owned(),
        issue_count: 1,
        issues: vec![issue],
    };
    let inspected = InspectSkillPackageReply {
        package: Some(zen_agent_proto::control::SkillPackageInspectSnapshot {
            authoring_diagnostics: Some(diagnostics),
            ..Default::default()
        }),
    };

    let diagnostics = inspected
        .package
        .expect("package")
        .authoring_diagnostics
        .expect("authoring diagnostics");
    assert_eq!(diagnostics.status, "warnings");
    assert_eq!(
        diagnostics.issues[0].reason_code,
        "skill.authoring.linked_file.script_present"
    );
}

#[test]
fn proto_exposes_v051_channel_binding_review_contract() {
    let _client = std::any::type_name::<ChannelControlClient<tonic::transport::Channel>>();
    let submit = zen_agent_proto::control::SubmitChannelIngressReply {
        binding_state: "REVIEW_NEEDED".to_owned(),
        binding_decision_id: "decision-1".to_owned(),
        ingress_diagnostic_id: "diag-1".to_owned(),
        duplicate_reason: String::new(),
        ..Default::default()
    };
    let bindings = zen_agent_proto::control::ListChannelBindingsReply {
        identity_bindings: vec![zen_agent_proto::control::ChannelIdentityBindingSnapshot {
            identity_binding_id: "identity-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "user-1".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            state: "REVIEW_NEEDED".to_owned(),
        }],
        thread_bindings: vec![zen_agent_proto::control::ChannelThreadBindingSnapshot {
            thread_binding_id: "thread-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            session_id: String::new(),
            state: "REVIEW_NEEDED".to_owned(),
        }],
    };
    let decision = zen_agent_proto::control::ApproveChannelBindingReply {
        decision: Some(zen_agent_proto::control::ChannelBindingDecisionSnapshot {
            binding_decision_id: "decision-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "user-1".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            decision_kind: "APPROVED".to_owned(),
            reason: "operator approved".to_owned(),
            operator_id: "operator:test".to_owned(),
            created_at: "2026-05-14T00:00:00Z".to_owned(),
            channel_trace_id: None,
        }),
    };
    let diagnostics = zen_agent_proto::control::ListChannelIngressDiagnosticsReply {
        diagnostics: vec![zen_agent_proto::control::ChannelIngressDiagnosticSnapshot {
            ingress_diagnostic_id: "diag-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "msg-1".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            binding_state: "REVIEW_NEEDED".to_owned(),
            duplicate_reason: String::new(),
            out_of_order_reason: String::new(),
            attachment_skipped_reason: "unsupported attachment".to_owned(),
            payload_hash: "sha256:abc".to_owned(),
            cursor: "cursor-1".to_owned(),
            received_at: "2026-05-14T00:00:00Z".to_owned(),
            normalized_at: "2026-05-14T00:00:00Z".to_owned(),
            binding_decision_id: "decision-1".to_owned(),
            channel_trace_id: None,
        }],
    };

    assert_eq!(submit.binding_state, "REVIEW_NEEDED");
    assert_eq!(bindings.identity_bindings[0].state, "REVIEW_NEEDED");
    assert_eq!(bindings.identity_bindings[0].workspace_id, "workspace-1");
    assert_eq!(
        decision.decision.as_ref().expect("decision").decision_kind,
        "APPROVED"
    );
    assert_eq!(diagnostics.diagnostics[0].payload_hash, "sha256:abc");
}

#[test]
fn proto_exposes_v051_delivery_retry_and_tick_contract() {
    let attempt = zen_agent_proto::control::DeliveryAttemptSnapshot {
        delivery_attempt_id: "attempt-1".to_owned(),
        egress_event_id: "egress-1".to_owned(),
        state: "RETRY_SCHEDULED".to_owned(),
        details: String::new(),
        retry_count: 1,
        max_attempts: 3,
        next_attempt_at: "2026-05-14T00:00:00Z".to_owned(),
        last_error: "render failed: simulated adapter failure".to_owned(),
        terminal_reason: String::new(),
        adapter_payload_hash: String::new(),
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    };
    let tick = zen_agent_proto::control::TickChannelDeliveryReply {
        processed_attempts: 1,
        sent: 0,
        retry_scheduled: 1,
        degraded: 0,
        failed: 0,
    };
    let _ = zen_agent_proto::control::TickChannelDeliveryRequest { limit: 10 };

    assert_eq!(attempt.retry_count, 1);
    assert_eq!(attempt.max_attempts, 3);
    assert_eq!(tick.retry_scheduled, 1);
}

#[test]
fn channel_delivery_worker_status_snapshot_is_redaction_safe() {
    let status = zen_agent_proto::control::ChannelDeliveryWorkerStatusSnapshot {
        enabled: true,
        lease_name: "channel_delivery_worker".to_owned(),
        lease_acquired: true,
        holder_summary: "holder:***1234".to_owned(),
        held_by_current_process: true,
        heartbeat_at: "2026-07-07T00:00:00Z".to_owned(),
        expires_at: "2026-07-07T00:00:10Z".to_owned(),
        last_tick_started_at: "2026-07-07T00:00:01Z".to_owned(),
        last_tick_finished_at: "2026-07-07T00:00:02Z".to_owned(),
        last_tick_result_summary: "processed=1 sent=1 retry_scheduled=0 degraded=0 failed=0"
            .to_owned(),
        contention_state: "held_by_current_process".to_owned(),
        backoff_reason: String::new(),
    };
    assert_eq!(status.lease_name, "channel_delivery_worker");
    assert!(!format!("{status:?}").contains("tenant_access_token"));
    assert!(!status.last_tick_result_summary.contains("raw_response"));
}

#[test]
fn proto_exposes_direct_prompt_skill_injection_contract() {
    let submit = SubmitPromptRequest {
        subagent_preset: None,
        interaction_capabilities: Vec::new(),
        session_id: "session-1".to_owned(),
        prompt_text: "summarize".to_owned(),
        skill_names: vec!["skill.safe-execution".to_owned()],
        turn_id: String::new(),
    };
    let reply = SubmitPromptReply {
        applied_skills: vec!["skill.safe-execution".to_owned()],
        ..Default::default()
    };

    assert_eq!(submit.skill_names, vec!["skill.safe-execution".to_owned()]);
    assert_eq!(
        reply.applied_skills,
        vec!["skill.safe-execution".to_owned()]
    );
}

#[test]
fn submit_prompt_turn_correlation_uses_frozen_additive_fields() {
    let submit = SubmitPromptRequest {
        subagent_preset: None,
        interaction_capabilities: Vec::new(),
        session_id: "session-1".to_owned(),
        prompt_text: "hello".to_owned(),
        skill_names: Vec::new(),
        turn_id: "11111111-1111-4111-8111-111111111111".to_owned(),
    };
    let reply = SubmitPromptReply {
        turn_id: submit.turn_id.clone(),
        ..Default::default()
    };
    let schema = include_str!("../proto/zen_agent/control_plane.proto");

    assert_eq!(reply.turn_id, submit.turn_id);
    assert!(schema.contains("string turn_id = 4;"));
    assert!(schema.contains("string turn_id = 14;"));
}

#[test]
fn proto_exposes_streaming_watch_replay_metadata_contract() {
    let request = WatchSessionEventsRequest {
        session_id: "session-1".to_owned(),
        after_sequence_no: 3,
        replay_limit: 32,
    };
    let reply = WatchSessionEventsReply {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "AssistantDelta".to_owned(),
        payload_json: "{}".to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 3,
        latest_sequence_no: 4,
        replay_kind: "REPLAY".to_owned(),
        stream_terminal: false,
    };

    assert_eq!(request.replay_limit, 32);
    assert_eq!(reply.event_type, "AssistantDelta");
    assert_eq!(reply.replay_kind, "REPLAY");
}

#[test]
fn proto_exposes_phase5_diagnostics_contract() {
    let _client = std::any::type_name::<DiagnosticsControlClient<tonic::transport::Channel>>();
    let session = GetSessionDiagnosticsReply {
        session: None,
        latest_task: None,
        latest_approval: None,
        latest_background_job: None,
        budget_usage: None,
        runtime_events: vec![],
        latest_runtime_sequence_no: 9,
        latest_streaming_event_type: "TaskStateChanged".to_owned(),
        ..Default::default()
    };
    let task = GetTaskDiagnosticsReply {
        task: None,
        latest_approval: None,
        background_jobs: vec![],
        tool_calls: vec![],
        task_events: vec![],
        latest_failure_chain: String::new(),
        latest_stuck_reason: String::new(),
        latest_recovery_path: String::new(),
        latest_replay_rebuild_source: String::new(),
        channel_prompt_evidence: None,
        draft_follow_up_resume: None,
    };

    assert!(session.runtime_events.is_empty());
    assert_eq!(session.latest_runtime_sequence_no, 9);
    assert_eq!(session.latest_streaming_event_type, "TaskStateChanged");
    assert!(task.tool_calls.is_empty());
    let _ = GetSessionDiagnosticsRequest {
        session_id: "session-1".to_owned(),
        after_sequence_no: 0,
        limit: 20,
    };
    let _ = GetTaskDiagnosticsRequest {
        task_id: "task-1".to_owned(),
        after_sequence_no: 0,
        limit: 20,
    };
}

#[test]
fn proto_exposes_m3_context_memory_recovery_diagnostics_contract() {
    let reply = GetSessionDiagnosticsReply {
        latest_context_pressure_state: "OK".to_owned(),
        latest_context_used_units: 42,
        latest_context_max_units: 8000,
        memory_recall_state: "OK".to_owned(),
        memory_recall_count: 2,
        latest_memory_recall_summary:
            "limit=12,char_budget=4096,rendered_chars=42,results=1,memory=memory-1,scope=USER,score=5,reason=content_term_match,terms=concise"
                .to_owned(),
        memory_recall_citations: vec![MemoryRecallCitationSnapshot {
            memory_id: "memory-1".to_owned(),
            scope: "USER".to_owned(),
            score: 5,
            reason: "content_term_match".to_owned(),
            matched_terms: vec!["concise".to_owned()],
            title: "Output preference".to_owned(),
            updated_at: "2026-06-07T00:00:00Z".to_owned(),
            degraded_reason: None,
        }],
        memory_recall_adapter_path: "fts".to_owned(),
        memory_recall_candidate_count: 4,
        memory_recall_scored_count: 3,
        memory_recall_post_min_score_count: 2,
        memory_recall_selected_count: 1,
        memory_write_state: "OK".to_owned(),
        recovery_projection_state: "REBUILT".to_owned(),
        latest_compression_summary: "threshold_exceeded through=17".to_owned(),
        latest_provider_error_category: "timeout".to_owned(),
        latest_provider_error_message: "provider request timed out".to_owned(),
        latest_provider_error_provider: "openai-compatible".to_owned(),
        latest_provider_error_model: "qwen2.5-coder".to_owned(),
        latest_provider_error_note:
            "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
        active_provider: "openai-compatible".to_owned(),
        active_model: "qwen2.5-coder".to_owned(),
        latest_tool_name: String::new(),
        latest_tool_outcome: String::new(),
        latest_tool_contract_kind: String::new(),
        latest_tool_not_executed: false,
        latest_tool_message: String::new(),
        latest_failure_chain:
            "latest_failure_chain: provider_error: timeout provider=openai-compatible model=qwen2.5-coder note=Retry or increase timeout_secs if the provider is healthy."
                .to_owned(),
        latest_stuck_reason: String::new(),
        latest_recovery_path: "latest_recovery_path: projection=REBUILT memory_recall=OK"
            .to_owned(),
        latest_replay_rebuild_source: "latest_replay_rebuild_source: projection=REBUILT"
            .to_owned(),
        ..Default::default()
    };

    assert_eq!(reply.recovery_projection_state, "REBUILT");
    assert_eq!(reply.active_model, "qwen2.5-coder");
    assert!(reply.latest_memory_recall_summary.contains("scope=USER"));
    assert_eq!(reply.memory_recall_citations[0].matched_terms, ["concise"]);
    assert_eq!(reply.memory_recall_adapter_path, "fts");
    assert_eq!(reply.memory_recall_candidate_count, 4);
    assert_eq!(reply.memory_recall_selected_count, 1);
    assert_eq!(reply.latest_provider_error_model, "qwen2.5-coder");
    assert!(reply
        .latest_failure_chain
        .contains("provider_error: timeout"));
    assert!(reply.latest_recovery_path.contains("projection=REBUILT"));
    assert!(reply
        .latest_replay_rebuild_source
        .contains("projection=REBUILT"));
}

#[test]
fn bounded_recall_linkage_fields_are_additive() {
    let reply = GetSessionDiagnosticsReply {
        memory_recall_top_result_breakdown:
            "version=1 title_exact=60 content_term=8 importance_boost=8 path=fts".to_owned(),
        tool_rule_projection_state: "OK".to_owned(),
        tool_rule_projection_count: 2,
        tool_rule_projection_rendered_chars: 128,
        tool_rule_projection_truncated: true,
        tool_rule_projection_note: "used_tool_rules".to_owned(),
        ..Default::default()
    };
    let recall = zen_agent_proto::control::RecallMemoryOnDemandReply {
        state: "ok".to_owned(),
        reason: "matched".to_owned(),
        top_result_breakdown: Some(
            "version=1 title_exact=60 content_term=8 importance_boost=8 path=fts".to_owned(),
        ),
        ..Default::default()
    };

    assert!(reply
        .memory_recall_top_result_breakdown
        .contains("importance_boost=8"));
    assert_eq!(reply.tool_rule_projection_state, "OK");
    assert_eq!(reply.tool_rule_projection_count, 2);
    assert_eq!(reply.tool_rule_projection_rendered_chars, 128);
    assert!(reply.tool_rule_projection_truncated);
    assert_eq!(reply.tool_rule_projection_note, "used_tool_rules");
    assert!(recall
        .top_result_breakdown
        .as_deref()
        .is_some_and(|value| value.contains("importance_boost=8")));
}

#[test]
fn proto_exposes_m3_compression_retry_diagnostics_contract() {
    let diagnostics = GetSessionDiagnosticsReply {
        latest_checkpoint_id: "checkpoint-1".to_owned(),
        latest_checkpoint_layer: "microcompact".to_owned(),
        latest_checkpoint_trigger_reason: "truncated_tool_output".to_owned(),
        latest_checkpoint_gap: 3,
        microcompact_available: true,
        reactive_retry_available: true,
        latest_retry_attempt_id: "retry-1".to_owned(),
        latest_retry_state: "succeeded".to_owned(),
        latest_retry_trigger_error: "prompt_too_long".to_owned(),
        latest_retry_input_units_before: 9000,
        latest_retry_input_units_after: 4200,
        ..Default::default()
    };
    assert_eq!(diagnostics.latest_checkpoint_layer, "microcompact");
    assert!(diagnostics.reactive_retry_available);
    assert_eq!(diagnostics.latest_retry_state, "succeeded");
}

#[test]
fn proto_exposes_v082_m3_llm_compaction_diagnostics_contract() {
    let diagnostics = GetSessionDiagnosticsReply {
        latest_checkpoint_id: "checkpoint-1".to_owned(),
        latest_checkpoint_layer: "microcompact".to_owned(),
        latest_checkpoint_source_sequence_start: 10,
        latest_checkpoint_source_sequence_end: 42,
        llm_compaction_policy_enabled: true,
        llm_compaction_configured_mode: "llm_assisted".to_owned(),
        llm_compaction_active_mode: "llm_assisted".to_owned(),
        llm_compaction_breaker_state: "closed".to_owned(),
        llm_compaction_breaker_reason: String::new(),
        llm_compaction_consecutive_failures: 0,
        latest_llm_compaction_attempt_id: "attempt-1".to_owned(),
        latest_llm_compaction_attempt_layer: "microcompact".to_owned(),
        latest_llm_compaction_attempt_state: "succeeded".to_owned(),
        latest_llm_compaction_provider: "stub".to_owned(),
        latest_llm_compaction_model: "stub-llm-compactor".to_owned(),
        latest_llm_compaction_input_units: 100,
        latest_llm_compaction_output_units: 40,
        latest_llm_compaction_fallback_reason: String::new(),
        latest_llm_compaction_validation_failure: String::new(),
        latest_llm_compaction_cost_micros: 0,
        llm_compaction_deterministic_fallback_available: true,
        ..Default::default()
    };

    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(diagnostics.latest_checkpoint_source_sequence_start, 10);
    assert_eq!(diagnostics.latest_llm_compaction_attempt_state, "succeeded");
    assert!(diagnostics.llm_compaction_deterministic_fallback_available);
}

#[test]
fn proto_exposes_m4_latest_tool_outcome_diagnostics_contract() {
    let reply = GetSessionDiagnosticsReply {
        latest_tool_name: "native.fs.write".to_owned(),
        latest_tool_outcome: "FAILED".to_owned(),
        latest_tool_contract_kind: "tool_failed".to_owned(),
        latest_tool_not_executed: false,
        latest_tool_message: "tool execution failed".to_owned(),
        ..Default::default()
    };

    assert_eq!(reply.latest_tool_name, "native.fs.write");
    assert_eq!(reply.latest_tool_outcome, "FAILED");
    assert_eq!(reply.latest_tool_contract_kind, "tool_failed");
    assert!(!reply.latest_tool_not_executed);
}

#[test]
fn proto_exposes_phase5_compatibility_contract() {
    let _client = std::any::type_name::<CompatibilityControlClient<tonic::transport::Channel>>();
    let reply = zen_agent_proto::control::ListCompatibilityReply {
        entries: vec![zen_agent_proto::control::CompatibilityEntry {
            entry_id: "tool.echo_alias".to_owned(),
            legacy_surface: "tool:echo".to_owned(),
            replacement_surface: "tool:native.echo".to_owned(),
            status: "RETIRED".to_owned(),
            operator_action: "use tool:native.echo {\"text\":\"...\"}".to_owned(),
            evidence_ref: "crates/zen-agent-adapters/src/tools/registry.rs".to_owned(),
        }],
    };

    assert_eq!(reply.entries[0].status, "RETIRED");
    let _ = zen_agent_proto::control::ListCompatibilityRequest {};
}

#[test]
fn proto_exposes_m2_stewardship_control_contract() {
    let _client = std::any::type_name::<StewardshipControlClient<tonic::transport::Channel>>();
    let goal = zen_agent_proto::control::StewardshipGoalSnapshot {
        goal_id: "goal-1".to_owned(),
        title: "Track reply".to_owned(),
        state: "ACTIVE".to_owned(),
        success_criteria: "Draft after reply.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
        ..Default::default()
    };
    let follow_up = zen_agent_proto::control::FollowUpTaskSnapshot {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: goal.goal_id.clone(),
        state: "READY".to_owned(),
        ready_reason: "TIME trigger fired".to_owned(),
        ..Default::default()
    };
    let trigger = zen_agent_proto::control::WatchTriggerSnapshot {
        watch_trigger_id: "trigger-1".to_owned(),
        goal_id: goal.goal_id.clone(),
        follow_up_task_id: follow_up.follow_up_task_id.clone(),
        kind: "TIME".to_owned(),
        state: "FIRED".to_owned(),
        ..Default::default()
    };
    let link = zen_agent_proto::control::GoalMemoryLinkSnapshot {
        goal_memory_link_id: "link-1".to_owned(),
        goal_id: goal.goal_id.clone(),
        kind: "TASK".to_owned(),
        source_id: "task-1".to_owned(),
        source_description: "completed task".to_owned(),
        ..Default::default()
    };
    let schedule_intent = zen_agent_proto::control::ScheduleIntentSnapshot {
        schedule_intent_id: "sched-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: goal.goal_id.clone(),
        action_summary: "daily report".to_owned(),
        recurrence_kind: "DAILY".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: "2026-05-18T09:00:00Z".to_owned(),
        required_autonomy_level: "DRAFT_ONLY".to_owned(),
        state: "PENDING_REVIEW".to_owned(),
        review_state: "PENDING_REVIEW".to_owned(),
        watch_trigger_created: false,
        ..Default::default()
    };

    let created = zen_agent_proto::control::CreateStewardshipGoalReply {
        goal: Some(goal.clone()),
    };
    let listed = zen_agent_proto::control::ListFollowUpsReply {
        follow_ups: vec![follow_up],
    };
    let tick = zen_agent_proto::control::EvaluateFollowUpTriggersReply {
        fired_trigger_count: 1,
        ready_follow_up_count: 1,
        rescheduled_trigger_count: 1,
        skipped_trigger_count: 0,
        gated_trigger_count: 0,
        degraded_trigger_count: 0,
    };
    let schedule_created = zen_agent_proto::control::CreateScheduleIntentReply {
        intent: Some(schedule_intent.clone()),
    };
    let schedule_listed = zen_agent_proto::control::ListScheduleIntentsReply {
        intents: vec![schedule_intent],
    };

    assert_eq!(created.goal.expect("goal").state, "ACTIVE");
    assert_eq!(listed.follow_ups[0].state, "READY");
    assert_eq!(trigger.kind, "TIME");
    assert_eq!(link.kind, "TASK");
    assert_eq!(tick.ready_follow_up_count, 1);
    assert!(
        !schedule_created
            .intent
            .expect("intent")
            .watch_trigger_created
    );
    assert_eq!(schedule_listed.intents[0].recurrence_summary, "DAILY 09:00");
}

#[test]
fn proto_exposes_v074_m3_scheduled_tick_diagnostics() {
    let _client = std::any::type_name::<StewardshipControlClient<tonic::transport::Channel>>();
    let run = ScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: "run-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        follow_up_task_id: "follow-1".to_owned(),
        watch_trigger_id: "trigger-1".to_owned(),
        origin_schedule_intent_id: "sched-1".to_owned(),
        trigger_run_count: 1,
        kind: "OBSERVE_ONLY".to_owned(),
        state: "OBSERVED".to_owned(),
        dedupe_key: "WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
        action_summary: "observe".to_owned(),
        autonomy_level: "OBSERVE_ONLY".to_owned(),
        autonomy_decision_kind: "OBSERVE_ONLY".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: String::new(),
        prompt_guard_verdict: "ALLOW".to_owned(),
        approval_request_id: String::new(),
        delivery_attempt_id: String::new(),
        tool_call_id: String::new(),
        draft_task_id: String::new(),
        audit_event_id: String::new(),
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        created_at: "2026-05-17T00:00:00Z".to_owned(),
        updated_at: "2026-05-17T00:00:00Z".to_owned(),
        graph_evidence_pointer: "SCHEDULED_GRAPH_HANDOFF:WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
    };
    assert!(run
        .graph_evidence_pointer
        .starts_with("SCHEDULED_GRAPH_HANDOFF:"));
    let tick = ExecuteScheduledAutomationRunsReply {
        inspected_count: 1,
        observed_count: 1,
        draft_created_count: 0,
        approval_created_count: 0,
        delivery_queued_count: 0,
        tool_executed_count: 0,
        blocked_count: 0,
        degraded_count: 0,
        deduped_count: 1,
        missed_count: 2,
        retry_scheduled_count: 3,
    };
    assert_eq!(tick.deduped_count, 1);
    assert_eq!(tick.missed_count, 2);
    assert_eq!(tick.retry_scheduled_count, 3);
    let diagnostics = zen_agent_proto::control::AggregatedDiagnosticsSnapshot {
        learning_intent_count: 1,
        pending_learning_intent_count: 1,
        latest_learning_intent_kind: "PROFILE_FACT_UPDATE".to_owned(),
        latest_prompt_guard_verdict: "ALLOW".to_owned(),
        latest_tool_compaction_rule_id: "json_field_prune".to_owned(),
        latest_tool_compaction_original_bytes: 128,
        latest_tool_compaction_compacted_bytes: 64,
        scheduled_automation_run_count: 1,
        latest_scheduled_automation_run_id: run.scheduled_automation_run_id.clone(),
        latest_scheduled_automation_state: run.state.clone(),
        latest_scheduled_automation_kind: run.kind.clone(),
        latest_scheduled_automation_autonomy_decision_kind: run.autonomy_decision_kind.clone(),
        ..Default::default()
    };
    let listed = ListScheduledAutomationRunsReply {
        runs: vec![run.clone()],
    };

    let _ = ExecuteScheduledAutomationRunsRequest {
        workspace_id: "default".to_owned(),
        limit: 10,
    };
    let _ = ListScheduledAutomationRunsRequest {
        goal_id: run.goal_id.clone(),
        limit: 10,
    };
    assert_eq!(tick.observed_count, 1);
    assert_eq!(listed.runs[0].state, "OBSERVED");
    assert_eq!(diagnostics.learning_intent_count, 1);
    assert_eq!(diagnostics.pending_learning_intent_count, 1);
    assert_eq!(
        diagnostics.latest_learning_intent_kind,
        "PROFILE_FACT_UPDATE"
    );
    assert_eq!(diagnostics.latest_prompt_guard_verdict, "ALLOW");
    assert_eq!(
        diagnostics.latest_tool_compaction_rule_id,
        "json_field_prune"
    );
    assert_eq!(diagnostics.latest_tool_compaction_original_bytes, 128);
    assert_eq!(diagnostics.latest_tool_compaction_compacted_bytes, 64);
    assert_eq!(diagnostics.latest_scheduled_automation_state, "OBSERVED");
}

#[test]
fn proto_exposes_v074_m2_schedule_preview_and_review_contract() {
    let preview = ScheduleRunPreviewSnapshot {
        schedule_intent_id: "sched-1".to_owned(),
        watch_trigger_id: "trigger-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        action_summary: "daily report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: "2026-05-18T09:00:00Z".to_owned(),
        upcoming_due_at: vec![
            "2026-05-18T09:00:00Z".to_owned(),
            "2026-05-19T09:00:00Z".to_owned(),
            "2026-05-20T09:00:00Z".to_owned(),
        ],
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: String::new(),
        missed_run_policy: "RUN_LATEST_ONLY".to_owned(),
        missed_run_outcome: "no missed run".to_owned(),
        retry_policy: "DEGRADE_AFTER_LIMIT".to_owned(),
        retry_posture: "no retry scheduled in preview".to_owned(),
        reason_code: "schedule.preview.ready".to_owned(),
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        side_effects: "none".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };
    let reply = PreviewScheduleReply {
        preview: Some(preview.clone()),
    };
    let upcoming = ListUpcomingSchedulesReply {
        previews: vec![preview.clone()],
    };
    let approve_reply = ApproveScheduleIntentReply { intent: None };
    let reject_reply = RejectScheduleIntentReply { intent: None };

    let _ = PreviewScheduleRequest {
        schedule_intent_id: preview.schedule_intent_id.clone(),
        now: "2026-05-17T08:00:00Z".to_owned(),
    };
    let _ = ApproveScheduleIntentRequest {
        schedule_intent_id: preview.schedule_intent_id.clone(),
        review_note: "operator approved".to_owned(),
    };
    let _ = RejectScheduleIntentRequest {
        schedule_intent_id: preview.schedule_intent_id.clone(),
        review_note: "operator rejected".to_owned(),
    };
    let _ = ListUpcomingSchedulesRequest {
        workspace_id: "default".to_owned(),
        now: "2026-05-17T08:00:00Z".to_owned(),
        limit: 10,
    };

    let rendered = reply.preview.expect("preview");
    assert_eq!(rendered.reason_code, "schedule.preview.ready");
    assert_eq!(rendered.side_effects, "none");
    assert_eq!(rendered.missed_run_policy, "RUN_LATEST_ONLY");
    assert_eq!(rendered.retry_policy, "DEGRADE_AFTER_LIMIT");
    assert_eq!(rendered.upcoming_due_at.len(), 3);
    assert_eq!(upcoming.previews[0].redaction_marker, "names_only");
    assert!(approve_reply.intent.is_none());
    assert!(reject_reply.intent.is_none());
}

#[test]
fn proto_exposes_m3_autonomy_control_contract() {
    let _client = std::any::type_name::<AutonomyControlClient<tonic::transport::Channel>>();
    let level = AutonomyLevelSnapshot {
        workspace_id: "default".to_owned(),
        level: "SCOPED_AUTO_ACTION".to_owned(),
    };
    let scope = zen_agent_proto::control::DelegationScopeSnapshot {
        delegation_scope_id: "scope-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        autonomy_level: level.level.clone(),
        allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
        allowed_channels: vec!["email".to_owned()],
        state: "ACTIVE".to_owned(),
        grant_reason: "operator grant".to_owned(),
        ..Default::default()
    };
    let decision = AutonomyDecisionSnapshot {
        decision_kind: "ALLOWED".to_owned(),
        action_kind: "DRAFT_RESPONSE".to_owned(),
        reason: "active delegation scope matched".to_owned(),
    };
    let audit = AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        workspace_id: "default".to_owned(),
        event_kind: "DECISION_RECORDED".to_owned(),
        delegation_scope_id: "scope-1".to_owned(),
        decision_kind: decision.decision_kind.clone(),
        action_kind: decision.action_kind.clone(),
        reason: decision.reason.clone(),
        evidence: "goal=goal-1".to_owned(),
    };

    let listed = zen_agent_proto::control::ListDelegationScopesReply {
        scopes: vec![scope.clone()],
    };
    let audit_list = zen_agent_proto::control::ListAutonomyAuditEventsReply {
        events: vec![audit],
    };

    assert_eq!(scope.state, "ACTIVE");
    assert_eq!(listed.scopes[0].allowed_actions, vec!["DRAFT_RESPONSE"]);
    assert_eq!(audit_list.events[0].event_kind, "DECISION_RECORDED");
    assert_eq!(audit_list.events[0].workspace_id, "default");
    assert_eq!(audit_list.events[0].delegation_scope_id, "scope-1");
    let _ = zen_agent_proto::control::SetAutonomyLevelRequest {
        workspace_id: level.workspace_id,
        level: level.level,
    };
}

#[test]
fn proto_exposes_m3_watch_trigger_reason_fields_and_autonomy_workspace_contract() {
    let trigger = zen_agent_proto::control::WatchTriggerSnapshot {
        watch_trigger_id: "trigger-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        follow_up_task_id: "follow-1".to_owned(),
        kind: "CHANNEL_MESSAGE".to_owned(),
        state: "FIRED".to_owned(),
        due_at: String::new(),
        channel_adapter_id: "email.default".to_owned(),
        external_thread_id: "subject:renewal".to_owned(),
        task_id: String::new(),
        fire_reason: "CHANNEL_MESSAGE trigger fired: message=mail-1".to_owned(),
        cancel_reason: String::new(),
        created_at: "2026-05-14T00:00:00Z".to_owned(),
        updated_at: "2026-05-14T00:00:00Z".to_owned(),
        origin_schedule_intent_id: String::new(),
        recurrence_summary: String::new(),
        timezone: String::new(),
        next_due_at: String::new(),
        last_fired_at: String::new(),
        run_count: 0,
        failure_count: 0,
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: String::new(),
        pause_reason: String::new(),
        degraded_reason: String::new(),
    };
    let audit = AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        workspace_id: "workspace-a".to_owned(),
        event_kind: "ACTION_BLOCKED".to_owned(),
        delegation_scope_id: String::new(),
        decision_kind: "BLOCKED".to_owned(),
        action_kind: "CHANNEL_SEND".to_owned(),
        reason: "audit write failed".to_owned(),
        evidence: "workspace=workspace-a".to_owned(),
    };

    assert_eq!(trigger.kind, "CHANNEL_MESSAGE");
    assert_eq!(trigger.state, "FIRED");
    assert!(trigger.fire_reason.contains("mail-1"));
    assert_eq!(audit.workspace_id, "workspace-a");
}

#[test]
fn proto_exposes_m4_provider_control_contract() {
    let _client = std::any::type_name::<ProviderControlClient<tonic::transport::Channel>>();
    let status = ProviderStatusSnapshot {
        provider: "openai-compatible".to_owned(),
        active_model: "qwen2.5-coder".to_owned(),
        base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
        api_key_env: Some("OPENAI_API_KEY".to_owned()),
        timeout_secs: 30,
        streaming: true,
        tool_calls: true,
        max_context_units: Some(32_000),
        unsupported_feature_reason: None,
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "supported".to_owned(),
        tool_calls_unsupported_reason: None,
        api_format: "openai_compatible".to_owned(),
        configured_tool_name_policy: "auto".to_owned(),
        effective_tool_name_policy: "provider_safe_v1".to_owned(),
        provider_family: "openai_compatible".to_owned(),
        api_version: None,
        runtime_implementation: "taiyi".to_owned(),
        active_route_summary: "anthropic/claude-3-5-sonnet-latest".to_owned(),
        fallback_routes: vec![zen_agent_proto::control::ProviderRouteSummary {
            provider: "openai-compatible".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            route_id: "fallback.openai-mini".to_owned(),
            api_format: "openai_compatible".to_owned(),
            streaming_state: "supported".to_owned(),
        }],
        streaming_mode: "stream".to_owned(),
        catalog_validation_state: "not_enforced".to_owned(),
        rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
        latest_provider_check_status: "ready".to_owned(),
        latest_provider_check_reason: "provider.anthropic.check.ready".to_owned(),
        latest_provider_fallback_summary: "none".to_owned(),
        latest_provider_error_category: String::new(),
        latest_provider_error_message: String::new(),
    };
    let get = GetProviderStatusReply {
        status: Some(status.clone()),
    };
    let list = ListModelsReply {
        active_model: status.active_model.clone(),
        models: vec![ModelDescriptor {
            model: "qwen2.5-coder".to_owned(),
            display_name: "Qwen Coder".to_owned(),
            max_context_units: Some(32_000),
            supports_tools: true,
            supports_streaming: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
        }],
    };
    let switched = SwitchModelReply {
        status: Some(status),
        previous_model: "llama3.2".to_owned(),
    };

    assert_eq!(list.models[0].model, "qwen2.5-coder");
    assert_eq!(switched.previous_model, "llama3.2");
    assert_eq!(
        get.status.expect("status").base_url.as_deref(),
        Some("http://127.0.0.1:11434/v1")
    );
    let closure = ProviderStatusSnapshot {
        runtime_implementation: "taiyi".to_owned(),
        active_route_summary: "anthropic/claude-3-5-sonnet-latest".to_owned(),
        fallback_routes: vec![zen_agent_proto::control::ProviderRouteSummary {
            provider: "openai-compatible".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            route_id: "fallback.openai-mini".to_owned(),
            api_format: "openai_compatible".to_owned(),
            streaming_state: "supported".to_owned(),
        }],
        streaming_mode: "stream".to_owned(),
        catalog_validation_state: "not_enforced".to_owned(),
        rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
        latest_provider_check_status: "ready".to_owned(),
        latest_provider_check_reason: "provider.anthropic.check.ready".to_owned(),
        latest_provider_fallback_summary: "none".to_owned(),
        latest_provider_error_category: String::new(),
        latest_provider_error_message: String::new(),
        ..Default::default()
    };
    assert_eq!(closure.runtime_implementation, "taiyi");
    assert_eq!(
        closure.active_route_summary,
        "anthropic/claude-3-5-sonnet-latest"
    );
    assert_eq!(closure.fallback_routes[0].provider, "openai-compatible");
    assert_eq!(closure.fallback_routes[0].model, "gpt-4o-mini");
    assert_eq!(closure.streaming_mode, "stream");
    assert_eq!(closure.catalog_validation_state, "not_enforced");
    assert_eq!(
        closure.rollback_hint,
        "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy"
    );
    assert_eq!(closure.latest_provider_check_status, "ready");
    assert_eq!(closure.latest_provider_fallback_summary, "none");
    assert_eq!(closure.latest_provider_error_category, "");
    let _ = GetProviderStatusRequest {};
    let _ = ListModelsRequest {};
    let _ = SwitchModelRequest {
        model: "qwen2.5-coder".to_owned(),
    };
}

#[test]
fn provider_profile_proto_contract_supports_named_profiles() {
    let profile = ProviderProfileSnapshot {
        profile_id: "00000000-0000-0000-0000-000000000061".to_owned(),
        profile_name: "local-stub".to_owned(),
        provider: "stub".to_owned(),
        api_format: "stub".to_owned(),
        auth_source: "none".to_owned(),
        credential_ref: None,
        base_url_host_summary: None,
        default_model: "stub".to_owned(),
        active_model: "stub".to_owned(),
        allowed_model_count: 2,
        tool_calls_state: "supported".to_owned(),
        streaming_state: "supported".to_owned(),
        max_context_units: 8000,
        auto_compact_threshold: 6000,
        readiness_state: "ready".to_owned(),
        trust_policy_ref: None,
        ..Default::default()
    };
    let list = ListProviderProfilesReply {
        active_profile_name: "local-stub".to_owned(),
        profiles: vec![profile.clone()],
    };
    assert_eq!(list.profiles[0].profile_name, "local-stub");
    let _ = zen_agent_proto::control::CreateProviderProfileRequest {
        profile_json: "{}".to_owned(),
    };
    let _ = SwitchProviderProfileRequest {
        profile_name: "local-stub".to_owned(),
    };
}

#[test]
fn proto_exposes_v032_m1_capability_taxonomy_contract() {
    let status = ProviderStatusSnapshot {
        provider: "openai-compatible".to_owned(),
        active_model: "small-model".to_owned(),
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        max_context_units: Some(4_000),
        ..Default::default()
    };
    let model = ModelDescriptor {
        model: "small-model".to_owned(),
        display_name: "Small Model".to_owned(),
        max_context_units: Some(4_000),
        supports_tools: false,
        supports_streaming: true,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
    };

    assert_eq!(status.tool_calls_state, "unsupported");
    assert_eq!(
        model.tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
}

#[test]
fn diagnostics_reply_carries_active_provider_metadata() {
    let reply = GetSessionDiagnosticsReply {
        active_provider: "stub".to_owned(),
        active_model: "stub-alt".to_owned(),
        active_streaming_state: "supported".to_owned(),
        active_tool_calls_state: "unsupported".to_owned(),
        active_tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        active_max_context_units: Some(4_000),
        ..Default::default()
    };

    assert_eq!(reply.active_tool_calls_state, "unsupported");
    assert_eq!(
        reply.active_tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
}

#[test]
fn proto_exposes_m4_tool_diagnostics_contract() {
    let diagnostics = zen_agent_proto::control::ToolDiagnosticsSnapshot {
        registered_tool_count: 8,
        visible_tool_count: 8,
        conflict_count: 0,
        toolsets: vec!["core".to_owned(), "filesystem".to_owned()],
        tools: vec![zen_agent_proto::control::ToolDiagnosticsEntrySnapshot {
            name: "native.fs.read".to_owned(),
            description: "Read file".to_owned(),
            source: "static_builtin".to_owned(),
            category: "filesystem".to_owned(),
            scope: "model_visible".to_owned(),
            permission_level: "read".to_owned(),
            toolset: "filesystem".to_owned(),
            required_sandbox_capabilities: vec!["workspace_read".to_owned()],
            requires_approval_hint: false,
            availability: "available".to_owned(),
            is_high_frequency: true,
            max_result_bytes: 16384,
            default_compaction_rule: "builtin_default".to_owned(),
            concurrency_safe: true,
            model_visible: true,
            visibility_reason_code: "VISIBLE".to_owned(),
            visibility_reason: "tool is model-visible".to_owned(),
        }],
        conflicts: vec![],
        executable_sources: vec![
            zen_agent_proto::control::ExecutableSourceDiagnosticsSnapshot {
                source_kind: "plugin.local".to_owned(),
                source_id: "plugin.local.echo".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Echo Plugin".to_owned(),
                enabled: true,
                state: "catalog_visible".to_owned(),
                reason_code: "executable_source.catalog.visible".to_owned(),
                trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                normalized_tool_names: vec!["plugin.echo.run".to_owned()],
                required_env_names: vec!["ECHO_TOKEN".to_owned()],
                required_config_keys: vec!["echo.endpoint".to_owned()],
                conflict_tool_names: vec![],
                conflict_source_names: vec![],
                next_action: None,
                lifecycle_state: "catalog_visible".to_owned(),
                latest_lifecycle_reason_code: String::new(),
                latest_lifecycle_reason: String::new(),
                recoverable: false,
                rollback_posture: "none".to_owned(),
                latest_runtime_kind: "node".to_owned(),
                latest_runtime_source: "managed_cache".to_owned(),
                latest_runtime_state: "ready".to_owned(),
                latest_runtime_version: "20.11.1".to_owned(),
                latest_runtime_path_label: "runtime://plugin.local.echo/node".to_owned(),
                latest_runtime_reason_code: "runtime.resolution.ready".to_owned(),
            },
        ],
        mcp_runtime: Some(zen_agent_proto::control::McpRuntimeDiagnosticsSnapshot {
            configured_server_count: 1,
            active_connection_count: 1,
            degraded_connection_count: 0,
            conflict_count: 0,
            servers: vec![zen_agent_proto::control::McpServerDiagnosticsSnapshot {
                server_id: "docs".to_owned(),
                transport: "http".to_owned(),
                endpoint_summary: "https://mcp.example.test/rpc".to_owned(),
                network_egress_posture: "policy_allowed".to_owned(),
                tls_policy: "required".to_owned(),
                connection_state: "catalog_visible".to_owned(),
                tool_count: 1,
                resource_count: 0,
                catalog_state: "catalog_visible".to_owned(),
                trust_state: "trusted".to_owned(),
                read_only: true,
                conflict_owners: vec![],
                reason_code: String::new(),
                degraded_reason: String::new(),
                latest_check_reason_code: String::new(),
                latest_check_message: String::new(),
                latest_check_checked_at: String::new(),
                latest_check_transport: "http".to_owned(),
                latest_check_network_egress_posture: "policy_allowed".to_owned(),
                latest_check_tls_policy: "required".to_owned(),
                latest_runtime_kind: String::new(),
                latest_runtime_source: String::new(),
                latest_runtime_state: String::new(),
                latest_runtime_version: String::new(),
                latest_runtime_path_label: String::new(),
                latest_runtime_reason_code: String::new(),
            }],
            latest_resource_read: None,
            latest_tool_invoke: Some(zen_agent_proto::control::McpToolInvokeOutcomeSnapshot {
                server_id: "docs".to_owned(),
                transport: "http".to_owned(),
                normalized_tool_name: "mcp.docs.search_docs".to_owned(),
                raw_tool_name: "search_docs".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                original_bytes: 128,
                returned_bytes: 128,
                truncated: false,
                reason_code: "mcp.tool.invoke_succeeded".to_owned(),
                truncation_reason_code: String::new(),
            }),
        }),
    };

    let reply = zen_agent_proto::control::GetSessionDiagnosticsReply {
        tool_diagnostics: Some(diagnostics),
        latest_policy_tool_category: "filesystem".to_owned(),
        latest_policy_tool_permission_level: "read".to_owned(),
        latest_policy_tool_toolset: "filesystem".to_owned(),
        ..Default::default()
    };

    let tool_diagnostics = reply.tool_diagnostics.unwrap();
    assert_eq!(tool_diagnostics.registered_tool_count, 8);
    assert_eq!(
        tool_diagnostics.executable_sources[0].source_id,
        "plugin.local.echo"
    );
    assert_eq!(
        tool_diagnostics.executable_sources[0].normalized_tool_names,
        vec!["plugin.echo.run"]
    );
    assert_eq!(
        tool_diagnostics.executable_sources[0].latest_runtime_kind,
        "node"
    );
    assert_eq!(
        tool_diagnostics.executable_sources[0].latest_runtime_source,
        "managed_cache"
    );
    assert_eq!(
        tool_diagnostics.executable_sources[0].latest_runtime_state,
        "ready"
    );
    let mcp = tool_diagnostics.mcp_runtime.expect("mcp runtime");
    let server = &mcp.servers[0];
    assert_eq!(server.server_id, "docs");
    assert_eq!(server.transport, "http");
    assert_eq!(server.tls_policy, "required");
    assert_eq!(server.catalog_state, "catalog_visible");
    assert_eq!(server.trust_state, "trusted");
    assert!(server.read_only);
    assert_eq!(server.reason_code, "");
    let invoke = mcp.latest_tool_invoke.expect("mcp invoke");
    assert_eq!(invoke.transport, "http");
    assert_eq!(invoke.original_bytes, 128);
    assert_eq!(invoke.reason_code, "mcp.tool.invoke_succeeded");
    assert_eq!(invoke.truncation_reason_code, "");
    assert_eq!(reply.latest_policy_tool_toolset, "filesystem");
}

#[test]
fn proto_mcp_check_evidence_preserves_transport_fields() {
    let evidence = zen_agent_proto::control::McpServerCheckEvidence {
        evidence_id: "evidence-1".to_owned(),
        workspace_id: "workspace".to_owned(),
        server_id: "docs_http".to_owned(),
        config_digest: "digest".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "HTTP MCP check succeeded".to_owned(),
        credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
        trust_state: "trusted".to_owned(),
        startup_result: "initialized".to_owned(),
        timeout_ms: 5000,
        tool_count: 1,
        resource_count: 0,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        redaction_marker: "credential_refs_only".to_owned(),
        checked_at: "2026-05-26T00:00:00Z".to_owned(),
        transport: "http".to_owned(),
        endpoint_summary: "https://mcp.example.test/rpc".to_owned(),
        network_egress_posture: "policy_allowed".to_owned(),
        tls_policy: "required".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: String::new(),
        runtime_kind: "node".to_owned(),
        runtime_source: "managed_cache".to_owned(),
        runtime_resolution_state: "ready".to_owned(),
        runtime_version: "v22.11.0".to_owned(),
        runtime_path_label: "managed-cache".to_owned(),
        runtime_reason_code: "runtime.ready".to_owned(),
        grant_status: None,
        active_mutation_grant_count: 0,
        mutation_scope: None,
        descriptor_hint_conflicts: Vec::new(),
    };

    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.endpoint_summary, "https://mcp.example.test/rpc");
    assert_eq!(evidence.network_egress_posture, "policy_allowed");
    assert_eq!(evidence.tls_policy, "required");
    assert_eq!(evidence.response_byte_bound, 65536);
    assert_eq!(evidence.runtime_kind, "node");
    assert_eq!(evidence.runtime_path_label, "managed-cache");
}

#[test]
fn proto_exposes_v0_6_1_m3_readiness_contract() {
    let request = GetReadinessRequest {
        session_id: Some("session-1".to_owned()),
        prompt_text: "tool:native.shell.run".to_owned(),
        skill_names: vec!["skill.safe-execution".to_owned()],
        shell_command: "vim Cargo.toml".to_owned(),
        path: ".env".to_owned(),
    };
    let summary = ReadinessSummarySnapshot {
        ready_count: 1,
        warning_count: 1,
        blocked_count: 1,
    };
    let check = ReadinessCheckSnapshot {
        check_id: "path.safety".to_owned(),
        category: "path".to_owned(),
        state: "blocked".to_owned(),
        reason_code: "readiness.path.sensitive_path".to_owned(),
        message: "path preview targets a sensitive path".to_owned(),
        evidence_json: r#"{"normalized_path_hint":".env"}"#.to_owned(),
        next_action: Some("Choose a non-sensitive workspace path before execution.".to_owned()),
    };
    let snapshot = ReadinessSnapshot {
        snapshot_id: "snapshot-1".to_owned(),
        generated_at: "2026-05-21T00:00:00Z".to_owned(),
        workspace_id: "default".to_owned(),
        session_id: Some("session-1".to_owned()),
        overall_state: "blocked".to_owned(),
        checks: vec![check],
        summary: Some(summary),
        next_actions: vec!["Choose a non-sensitive workspace path before execution.".to_owned()],
        side_effects: "none".to_owned(),
    };
    let reply = GetReadinessReply {
        snapshot: Some(snapshot),
    };

    assert_eq!(request.session_id.as_deref(), Some("session-1"));
    assert_eq!(request.skill_names, vec!["skill.safe-execution".to_owned()]);
    let snapshot = reply.snapshot.expect("snapshot");
    assert_eq!(snapshot.overall_state, "blocked");
    assert_eq!(
        snapshot.checks[0].evidence_json,
        r#"{"normalized_path_hint":".env"}"#
    );
    assert_eq!(snapshot.side_effects, "none");
}

#[test]
fn proto_exposes_v078_m2_explicit_managed_runtime_bootstrap_contract() {
    let _client = std::any::type_name::<DiagnosticsControlClient<tonic::transport::Channel>>();
    let request = BootstrapManagedRuntimeRequest {
        runtime_kind: "node".to_owned(),
        download_source: "fixture://node/v22.11.0".to_owned(),
        checksum: "sha256:test".to_owned(),
        cache_dir: String::new(),
    };
    let reply = BootstrapManagedRuntimeReply {
        evidence_json: r#"{"runtime_kind":"node","side_effects":"download"}"#.to_owned(),
        resolved_evidence_json: r#"{"source":"managed_cache","side_effects":"none"}"#.to_owned(),
        source_policy_state: Some("allowed".to_owned()),
        source_policy_reason_code: Some("runtime.source_policy.allowed".to_owned()),
        source_policy_label: Some("mirror:fixture".to_owned()),
    };

    assert_eq!(request.runtime_kind, "node");
    assert!(reply
        .evidence_json
        .contains("\"side_effects\":\"download\""));
    assert!(reply.resolved_evidence_json.contains("\"managed_cache\""));
}

#[test]
fn proto_exposes_v078_m4_managed_runtime_status_contract() {
    let _client = std::any::type_name::<RuntimeControlClient<tonic::transport::Channel>>();
    let request = ListManagedRuntimesRequest {
        cache_dir: String::new(),
    };
    let node = ManagedRuntimeStatusSnapshot {
        runtime_kind: "node".to_owned(),
        enabled: true,
        required_version: "22.x".to_owned(),
        resolution_state: "setup_needed".to_owned(),
        resolution_source: "unresolved".to_owned(),
        reason_code: "runtime.setup_needed".to_owned(),
        resolved_version: None,
        path_label: Some("system:node".to_owned()),
        cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
        checksum_state: Some("not_checked".to_owned()),
        download_source_label: None,
        operator_hint: Some("run explicit managed runtime bootstrap".to_owned()),
        side_effects: "none".to_owned(),
        latest_bootstrap_state: Some("checksum_failed".to_owned()),
        latest_bootstrap_reason_code: Some("runtime.checksum_failed".to_owned()),
        latest_bootstrap_source: Some("unresolved".to_owned()),
        latest_bootstrap_cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
        latest_bootstrap_checksum_state: Some("mismatch".to_owned()),
        latest_bootstrap_download_source_label: Some("fixture://node/v22.11.0".to_owned()),
        latest_bootstrap_path_label: Some("cache:runtime-node/windows-x64/22.x".to_owned()),
    };
    let reply = ListManagedRuntimesReply {
        runtimes: vec![node.clone()],
    };

    assert!(request.cache_dir.is_empty());
    assert_eq!(reply.runtimes[0].runtime_kind, "node");
    assert_eq!(reply.runtimes[0].required_version, "22.x");
    assert_eq!(reply.runtimes[0].side_effects, "none");
    assert_eq!(
        reply.runtimes[0].latest_bootstrap_reason_code.as_deref(),
        Some("runtime.checksum_failed")
    );
    assert!(!format!("{reply:?}").contains("C:\\Users"));
    assert!(!format!("{reply:?}").contains("/home/"));
}

#[test]
fn proto_exposes_v079_m2_source_policy_contract() {
    let _client = std::any::type_name::<RuntimeControlClient<tonic::transport::Channel>>();
    let request = zen_agent_proto::control::ListRuntimeSourcePoliciesRequest {};
    let reply = zen_agent_proto::control::ListRuntimeSourcePoliciesReply {
        policies: vec![zen_agent_proto::control::RuntimeSourcePolicySnapshot {
            policy_id: "runtime-source-default".to_owned(),
            enabled: true,
            offline_mode: false,
            rules: vec![zen_agent_proto::control::RuntimeSourcePolicyRuleSnapshot {
                source_label: "mirror:fixture".to_owned(),
                url_prefix: "fixture://".to_owned(),
                required_checksum: true,
                supported_platforms: vec!["windows-x64".to_owned()],
            }],
        }],
    };

    assert_eq!(
        request,
        zen_agent_proto::control::ListRuntimeSourcePoliciesRequest {}
    );
    assert_eq!(reply.policies[0].policy_id, "runtime-source-default");
    assert!(reply.policies[0].rules[0].required_checksum);
    assert_eq!(
        reply.policies[0].rules[0].supported_platforms,
        ["windows-x64"]
    );
}

#[test]
fn proto_exposes_v079_m2_dependency_preparation_contract() {
    let status = zen_agent_proto::control::DependencyPreparationSnapshot {
        manager: "npm".to_owned(),
        state: "missing".to_owned(),
        reason_code: "dependency.prepare.missing".to_owned(),
        manifest_path_label: "package.json".to_owned(),
        lockfile_path_label: Some("package-lock.json".to_owned()),
        dependency_root_label: Some("node_modules".to_owned()),
        operator_hint: Some("create a preparation proposal".to_owned()),
    };
    let proposal = zen_agent_proto::control::DependencyPreparationProposalSnapshot {
        proposal_id: "dependency-prepare-npm-package.json".to_owned(),
        manager: "npm".to_owned(),
        state: "proposal_ready".to_owned(),
        reason_code: "dependency.prepare.proposal_ready".to_owned(),
        command: Some(
            zen_agent_proto::control::DependencyPreparationCommandPreviewSnapshot {
                executable: "npm".to_owned(),
                args: vec!["install".to_owned()],
                working_dir_label: ".".to_owned(),
            },
        ),
        workspace_impact_summary: "Would prepare npm dependencies.".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval: true,
        run_policy: "disabled".to_owned(),
        review_decision: None,
    };

    let inspect = zen_agent_proto::control::InspectDependencyPreparationRequest {
        manager: "npm".to_owned(),
        manifest_path_label: "package.json".to_owned(),
        lockfile_path_label: Some("package-lock.json".to_owned()),
        dependency_root_label: Some("node_modules".to_owned()),
    };
    let create = zen_agent_proto::control::CreateDependencyPreparationProposalRequest {
        manager: inspect.manager.clone(),
        manifest_path_label: inspect.manifest_path_label.clone(),
        lockfile_path_label: inspect.lockfile_path_label.clone(),
        dependency_root_label: inspect.dependency_root_label.clone(),
    };
    let review = zen_agent_proto::control::ReviewDependencyPreparationProposalRequest {
        proposal_id: proposal.proposal_id.clone(),
        decision: "approve".to_owned(),
    };
    let run = zen_agent_proto::control::RunDependencyPreparationProposalRequest {
        proposal_id: proposal.proposal_id.clone(),
    };

    assert_eq!(status.manager, "npm");
    assert_eq!(create.manifest_path_label, "package.json");
    assert_eq!(review.decision, "approve");
    assert_eq!(run.proposal_id, proposal.proposal_id);
    assert_eq!(proposal.command.expect("command").args, ["install"]);
}

#[test]
fn proto_exposes_v079_m3_runtime_cache_lifecycle_contract() {
    let _client = std::any::type_name::<RuntimeControlClient<tonic::transport::Channel>>();
    let entry = zen_agent_proto::control::RuntimeCacheEntrySnapshot {
        runtime_kind: "node".to_owned(),
        cache_key: "runtime-node/test-platform/22.x".to_owned(),
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        manifest_status: "present".to_owned(),
        verification_state: Some("verified".to_owned()),
        checksum_state: Some("verified".to_owned()),
        source_label: Some("mirror:fixture".to_owned()),
        path_label: "managed-cache".to_owned(),
        reason_code: "runtime.cache.checksum_verified".to_owned(),
        operator_hint: None,
    };
    let proposal = zen_agent_proto::control::RuntimeCachePruneProposalSnapshot {
        proposal_id: "runtime-cache-prune-1".to_owned(),
        dry_run: true,
        entries: vec![entry.clone()],
        reason_code: "runtime.cache.cleanup_proposed".to_owned(),
        requires_operator_intent: true,
    };
    let cleanup = zen_agent_proto::control::RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: proposal.proposal_id.clone(),
        applied: false,
        deleted_cache_keys: Vec::new(),
        skipped_cache_keys: vec![entry.cache_key.clone()],
        reason_code: "runtime.cache.cleanup_noop".to_owned(),
        operator_hint: Some("Cleanup requires explicit operator intent.".to_owned()),
    };
    let list = zen_agent_proto::control::ListRuntimeCacheEntriesRequest {
        cache_dir: String::new(),
    };
    let inspect = zen_agent_proto::control::InspectRuntimeCacheEntryRequest {
        cache_dir: String::new(),
        cache_key: entry.cache_key.clone(),
    };
    let verify = zen_agent_proto::control::VerifyRuntimeCacheEntryRequest {
        cache_dir: String::new(),
        cache_key: entry.cache_key.clone(),
    };
    let prune = zen_agent_proto::control::CreateRuntimeCachePruneProposalRequest {
        cache_dir: String::new(),
    };
    let apply = zen_agent_proto::control::ApplyRuntimeCacheCleanupRequest {
        cache_dir: String::new(),
        apply: false,
        proposal: Some(proposal.clone()),
    };

    assert!(list.cache_dir.is_empty());
    assert_eq!(inspect.cache_key, "runtime-node/test-platform/22.x");
    assert_eq!(verify.cache_key, inspect.cache_key);
    assert!(prune.cache_dir.is_empty());
    assert!(proposal.dry_run);
    assert!(proposal.requires_operator_intent);
    assert_eq!(apply.proposal.expect("proposal").entries.len(), 1);
    assert_eq!(cleanup.reason_code, "runtime.cache.cleanup_noop");
    assert!(!format!("{cleanup:?}").contains("C:\\Users"));
    assert!(!format!("{cleanup:?}").contains("/home/"));
}

#[test]
fn proto_exposes_m5_approval_safety_contract() {
    let approval = zen_agent_proto::control::ApprovalRequestSnapshot {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: "native.shell.run".to_owned(),
        reason: "workspace shell command".to_owned(),
        resolution_note: String::new(),
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        working_directory: Some("E:/taiyi-soft/zen-agent/crates".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can read workspace state".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
        remembered_decision_state: "NONE".to_owned(),
        ..Default::default()
    };

    let remember = zen_agent_proto::control::RespondApprovalRequest {
        approval_request_id: "approval-1".to_owned(),
        decision: "approve".to_owned(),
        note: "ok".to_owned(),
        remember_for_profile: true,
        ..Default::default()
    };

    assert_eq!(approval.estimated_tool_units, 3);
    assert!(remember.remember_for_profile);
}

#[test]
fn proto_exposes_m6_typed_approval_scope_contract_without_renumbering_legacy_fields() {
    use zen_agent_proto::control::{
        ApprovalEnvironmentPolicySnapshot, ApprovalMountSnapshot, ApprovalResourceCeilingsSnapshot,
        ApprovalScopeValue, RespondApprovalRequest, SandboxReadinessSnapshot,
        TypedApprovalSummarySnapshot,
    };

    let request = RespondApprovalRequest {
        remember_for_profile: true,
        approval_scope: ApprovalScopeValue::ExactRule as i32,
        ..Default::default()
    };
    assert!(request.remember_for_profile);
    assert_eq!(request.approval_scope, ApprovalScopeValue::ExactRule as i32);

    let summary = TypedApprovalSummarySnapshot {
        safe_action: "native.shell.run".to_owned(),
        target: "workspace command".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        operation_family: "process".to_owned(),
        risks: vec!["process_execute".to_owned()],
        policy_revision: "policy-v1".to_owned(),
        backend: "docker".to_owned(),
        bounded_attestation: "sha256:bounded".to_owned(),
        resource_identity_changed: false,
        mounts: vec![ApprovalMountSnapshot {
            target: "/workspace".to_owned(),
            access: "read_write".to_owned(),
        }],
        network_mode: "none".to_owned(),
        environment_policy: Some(ApprovalEnvironmentPolicySnapshot {
            name: "default".to_owned(),
            digest: "sha256:environment".to_owned(),
        }),
        resource_ceilings: Some(ApprovalResourceCeilingsSnapshot {
            memory_bytes: 1024,
            cpu_millis: 100,
            process_count: 1,
            timeout_millis: 1000,
        }),
        expires_at: "2030-01-01T00:00:00Z".to_owned(),
        execution_state: "pending".to_owned(),
        breaker_state: "closed".to_owned(),
        fixed_program: None,
    };
    let approval = zen_agent_proto::control::ApprovalRequestSnapshot {
        execution_summary: Some(summary),
        reusable_scope_summary: None,
        legal_scopes: vec![ApprovalScopeValue::Once as i32],
        requested_scope: ApprovalScopeValue::Once as i32,
        effective_scope: ApprovalScopeValue::Unspecified as i32,
        origin: "local_interactive".to_owned(),
        sandbox_readiness: Some(SandboxReadinessSnapshot {
            state: "unknown".to_owned(),
            blocking_reasons: vec!["not_observed".to_owned()],
            backend: "docker".to_owned(),
            attestation: String::new(),
            authority_store_state: "unknown".to_owned(),
            audit_breaker_state: "unknown".to_owned(),
        }),
        ..Default::default()
    };
    assert_eq!(approval.legal_scopes, vec![ApprovalScopeValue::Once as i32]);

    let schema = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(schema.contains("bool remember_for_profile = 4;"));
    assert!(schema.contains("ApprovalScopeValue approval_scope = 9;"));
    assert!(schema.contains("ApprovalScopeValue effective_scope = 9;"));
    assert!(
        schema.contains("rpc SubmitAcpPrompt(SubmitPromptRequest) returns (SubmitPromptReply);")
    );
}

#[test]
fn frozen_v0192_approval_consumer_decodes_additive_m6_wire_payload() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let manifest = root.join("scripts/fixtures/v0200-m6-old-proto-consumer/Cargo.toml");
    let target = root.join("target/v0200-m6-old-proto-consumer");
    let status = std::process::Command::new("cargo")
        .arg("run")
        .arg("--quiet")
        .arg("--locked")
        .arg("--manifest-path")
        .arg(manifest)
        .arg("--target-dir")
        .arg(target)
        .status()
        .expect("run frozen v0.19.2 proto consumer");
    assert!(
        status.success(),
        "frozen old proto consumer must decode additive payload"
    );
}

#[test]
fn proto_exposes_m2_profile_control_contract() {
    let _client = std::any::type_name::<ProfileControlClient<tonic::transport::Channel>>();
    let fact = ProfileFactSnapshot {
        profile_fact_id: "profile-1".to_owned(),
        profile_key: "preference.output.concise_plans".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        kind: "PREFERENCE".to_owned(),
        scope: "USER".to_owned(),
        state: "ACTIVE".to_owned(),
        value: "Prefer concise implementation plans.".to_owned(),
        explanation: "Derived from repeated concise plan requests.".to_owned(),
        confidence: 75,
        stable_evidence_count: 2,
        source_experience_ids: vec!["experience-1".to_owned(), "experience-2".to_owned()],
        disabled_reason: String::new(),
    };
    let listed = ListProfileFactsReply {
        facts: vec![fact.clone()],
    };
    let fetched = GetProfileFactReply {
        fact: Some(fact.clone()),
    };
    let explained = ExplainProfileFactReply {
        profile_fact_id: fact.profile_fact_id.clone(),
        explanation: fact.explanation.clone(),
        source_experience_ids: fact.source_experience_ids.clone(),
    };
    let diagnostics = GetSessionDiagnosticsReply {
        profile_context_state: "OK".to_owned(),
        profile_context_count: 1,
        ..Default::default()
    };

    assert_eq!(listed.facts[0].state, "ACTIVE");
    assert_eq!(
        fetched.fact.as_ref().expect("profile fact").profile_key,
        "preference.output.concise_plans"
    );
    assert_eq!(explained.source_experience_ids.len(), 2);
    assert_eq!(diagnostics.profile_context_state, "OK");
    assert_eq!(diagnostics.profile_context_count, 1);
}

#[test]
fn memory_recall_on_demand_contract_is_additive() {
    let _client = std::any::type_name::<
        zen_agent_proto::control::memory_evidence_control_client::MemoryEvidenceControlClient<
            tonic::transport::Channel,
        >,
    >();
    let request = zen_agent_proto::control::RecallMemoryOnDemandRequest {
        workspace_id: "default".to_owned(),
        session_id: Some("session-1".to_owned()),
        query_text: "concise plans".to_owned(),
        scopes: vec!["USER".to_owned(), "WORKSPACE".to_owned()],
        limit: 5,
        min_score: Some(1),
        char_budget: Some(2048),
    };
    let reply = zen_agent_proto::control::RecallMemoryOnDemandReply {
        state: "ok".to_owned(),
        reason: "matched".to_owned(),
        summary: Some("results=1,score=7".to_owned()),
        citations: vec![MemoryRecallCitationSnapshot {
            memory_id: "memory-1".to_owned(),
            scope: "USER".to_owned(),
            score: 7,
            reason: "content_term_match".to_owned(),
            matched_terms: vec!["concise".to_owned()],
            title: String::new(),
            updated_at: "2026-06-21T00:00:00Z".to_owned(),
            degraded_reason: None,
        }],
        rendered_chars: 42,
        adapter_path: "fts".to_owned(),
        candidate_count: 4,
        scored_count: 3,
        post_min_score_count: 2,
        selected_count: 1,
        zero_match_bucket: None,
        degraded_reason: None,
        top_result_breakdown: Some("version=1 title_exact=3 path=fts".to_owned()),
    };
    let diagnostics = GetSessionDiagnosticsReply {
        memory_deposition: Some(
            zen_agent_proto::control::MemoryDepositionDiagnosticsSnapshot {
                policy_enabled: true,
                archivist_mode: "deterministic".to_owned(),
                archivist_trigger: "explicit_only".to_owned(),
                accepted_count: 1,
                confidence_vs_recall_score_note:
                    "deposition confidence and recall score are separate signals".to_owned(),
                ..Default::default()
            },
        ),
        memory_recall_tool: Some(
            zen_agent_proto::control::MemoryRecallToolDiagnosticsSnapshot {
                state: "ok".to_owned(),
                reason: "matched".to_owned(),
                citation_count: 1,
                adapter_path: "fts".to_owned(),
                candidate_count: 4,
                scored_count: 3,
                post_min_score_count: 2,
                selected_count: 1,
                top_result_breakdown: Some("version=1 title_exact=3 path=fts".to_owned()),
                ..Default::default()
            },
        ),
        ..Default::default()
    };

    assert_eq!(request.limit, 5);
    assert_eq!(reply.citations.len(), 1);
    assert_eq!(reply.citations[0].title, "");
    assert!(reply
        .top_result_breakdown
        .as_deref()
        .is_some_and(|value| value.contains("title_exact=")));
    assert_eq!(
        diagnostics
            .memory_deposition
            .expect("deposition diagnostics")
            .accepted_count,
        1
    );
    let recall_tool = diagnostics.memory_recall_tool.expect("recall diagnostics");
    assert_eq!(recall_tool.citation_count, 1);
    assert_eq!(recall_tool.adapter_path, "fts");
    assert_eq!(recall_tool.selected_count, 1);
    assert!(recall_tool
        .top_result_breakdown
        .as_deref()
        .is_some_and(|value| value.contains("title_exact=")));
}

#[test]
fn proto_exposes_additive_archivist_threshold_and_hygiene_fields() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message MemoryDepositionHygieneSnapshot"));
    assert!(proto.contains("string archivist_preset = 21;"));
    assert!(proto.contains("bool threshold_opt_in_effective = 22;"));
    assert!(proto.contains("uint32 threshold_turn_count = 23;"));
    assert!(proto.contains("optional string latest_threshold_outcome = 26;"));
    assert!(proto.contains("MemoryDepositionHygieneSnapshot hygiene = 27;"));
    assert!(proto.contains("bool policy_enabled = 1;"));
    assert!(proto.contains("optional string diagnostics_degraded_reason = 20;"));
}

#[test]
fn proto_exposes_skill_candidate_review_messages() {
    let list = ListSkillCandidatesRequest {
        state: "NEEDS_REVIEW".to_owned(),
        limit: 20,
    };
    let source = SkillCandidateSource {
        source_kind: "EXPERIENCE_RECORD".to_owned(),
        source_id: "experience-1".to_owned(),
    };
    let block = SkillCandidateContentBlock {
        title: "Workflow".to_owned(),
        content: "Prefer concise plans with focused validation.".to_owned(),
    };
    let snapshot = SkillCandidateSnapshot {
        skill_candidate_id: "candidate-1".to_owned(),
        dedupe_key: "skill-candidate:task_pattern:concise-plan-validation:LOW".to_owned(),
        title: "Concise planning workflow".to_owned(),
        rationale: "Repeated successful tasks asked for concise plans.".to_owned(),
        proposed_blocks: vec![block],
        source_links: vec![source],
        risk_label: "LOW".to_owned(),
        state: "NEEDS_REVIEW".to_owned(),
        confidence: 75,
        review_decision: String::new(),
    };
    let fetch = GetSkillCandidateRequest {
        skill_candidate_id: snapshot.skill_candidate_id.clone(),
    };
    let review = ReviewSkillCandidateRequest {
        skill_candidate_id: snapshot.skill_candidate_id.clone(),
        decision: "ACCEPTED".to_owned(),
        operator_note: "reviewed".to_owned(),
    };
    let listed = ListSkillCandidatesReply {
        candidates: vec![snapshot.clone()],
    };
    let fetched = GetSkillCandidateReply {
        candidate: Some(snapshot.clone()),
    };
    let reviewed = ReviewSkillCandidateReply {
        candidate: Some(snapshot),
    };

    assert_eq!(list.limit, 20);
    assert_eq!(fetch.skill_candidate_id, "candidate-1");
    assert_eq!(review.decision, "ACCEPTED");
    assert_eq!(listed.candidates.len(), 1);
    assert_eq!(
        fetched.candidate.as_ref().expect("candidate").state,
        "NEEDS_REVIEW"
    );
    assert_eq!(
        reviewed.candidate.as_ref().expect("candidate").risk_label,
        "LOW"
    );
}

#[test]
fn proto_exposes_learning_intent_control_messages() {
    let _client = std::any::type_name::<LearningIntentControlClient<tonic::transport::Channel>>();
    let source = LearningIntentSourceSnapshot {
        source_kind: "EXPERIENCE_RECORD".to_owned(),
        source_id: "experience-1".to_owned(),
    };
    let route = LearningIntentRouteResultSnapshot {
        target: "PROFILE_FACT".to_owned(),
        target_id: "profile-1".to_owned(),
        status: "ROUTED".to_owned(),
        degraded_reason: String::new(),
    };
    let intent = LearningIntentSnapshot {
        learning_intent_id: "intent-1".to_owned(),
        workspace_id: "default".to_owned(),
        kind: "PROFILE_FACT_UPDATE".to_owned(),
        proposed_content: "Prefer concise implementation plans.".to_owned(),
        confidence: 88,
        risk_label: "LOW".to_owned(),
        dedupe_key: "profile:preference.output.concise_plans".to_owned(),
        review_state: "PENDING_REVIEW".to_owned(),
        source_session_id: "session-1".to_owned(),
        source_task_id: "task-1".to_owned(),
        source_goal_id: String::new(),
        source_links: vec![source],
        route_result: Some(route),
    };
    let list = ListLearningIntentsRequest {
        workspace_id: "default".to_owned(),
        state_filter: "PENDING_REVIEW".to_owned(),
        limit: 20,
    };
    let listed = ListLearningIntentsReply {
        intents: vec![intent.clone()],
    };
    let review = ReviewLearningIntentRequest {
        learning_intent_id: intent.learning_intent_id.clone(),
        decision: "APPROVED".to_owned(),
        reviewed_by: "operator".to_owned(),
        review_note: "stable preference".to_owned(),
    };
    let route_request = RouteLearningIntentRequest {
        learning_intent_id: intent.learning_intent_id.clone(),
        operator_id: "operator".to_owned(),
        route_note: "route profile".to_owned(),
    };
    let reviewed = ReviewLearningIntentReply {
        intent: Some(intent.clone()),
    };
    let routed = RouteLearningIntentReply {
        intent: Some(intent),
    };

    assert_eq!(list.state_filter, "PENDING_REVIEW");
    assert_eq!(listed.intents[0].kind, "PROFILE_FACT_UPDATE");
    assert_eq!(listed.intents[0].risk_label, "LOW");
    assert_eq!(review.decision, "APPROVED");
    assert_eq!(route_request.operator_id, "operator");
    assert_eq!(
        reviewed.intent.as_ref().expect("reviewed").review_state,
        "PENDING_REVIEW"
    );
    assert_eq!(
        routed
            .intent
            .as_ref()
            .and_then(|intent| intent.route_result.as_ref())
            .expect("route")
            .target,
        "PROFILE_FACT"
    );
}

#[test]
fn proto_exposes_skill_lifecycle_registry_messages() {
    let version = zen_agent_proto::control::SkillVersionSnapshot {
        skill_version_id: "version-1".to_owned(),
        version: 1,
        rollout_state: "INACTIVE".to_owned(),
        content_hash: "hash:v1".to_owned(),
        context_titles: vec!["Workflow".to_owned()],
        usage_count: 0,
        successful_usage_count: 0,
        failed_usage_count: 0,
        operator_correction_count: 0,
        latest_outcome: String::new(),
        source_candidate_id: "candidate-1".to_owned(),
        filesystem_provenance_kind: "IMPORTED_PACKAGE".to_owned(),
        filesystem_package_name: "skill.planner".to_owned(),
        filesystem_package_version: "1.0.0".to_owned(),
        filesystem_package_path: "skills/planner".to_owned(),
        filesystem_operator_note: "import".to_owned(),
    };
    let entry = zen_agent_proto::control::SkillRegistryEntrySnapshot {
        skill_registry_entry_id: "entry-1".to_owned(),
        stable_name: "skill.lifecycle.concise-planning".to_owned(),
        display_name: "Concise planning workflow".to_owned(),
        description: "Prefer concise plans.".to_owned(),
        state: "ACTIVE".to_owned(),
        active_version_id: String::new(),
        source_candidate_id: "candidate-1".to_owned(),
        versions: vec![version],
    };
    let request = zen_agent_proto::control::ImportSkillCandidateRequest {
        skill_candidate_id: "candidate-1".to_owned(),
        operator_note: "import".to_owned(),
    };
    assert_eq!(request.skill_candidate_id, "candidate-1");
    assert_eq!(entry.versions.len(), 1);
}

#[test]
fn proto_exposes_v054_m4_lifecycle_filesystem_interop_messages() {
    let version = zen_agent_proto::control::SkillVersionSnapshot {
        skill_version_id: "version-1".to_owned(),
        version: 1,
        rollout_state: "INACTIVE".to_owned(),
        content_hash: "sha256:planner".to_owned(),
        filesystem_provenance_kind: "IMPORTED_PACKAGE".to_owned(),
        filesystem_package_name: "skill.planner".to_owned(),
        filesystem_package_version: "1.0.0".to_owned(),
        filesystem_package_path: "skills/planner".to_owned(),
        filesystem_operator_note: "import package".to_owned(),
        ..Default::default()
    };
    let entry = zen_agent_proto::control::SkillRegistryEntrySnapshot {
        skill_registry_entry_id: "entry-1".to_owned(),
        versions: vec![version],
        ..Default::default()
    };
    let import_request = zen_agent_proto::control::ImportSkillPackageRequest {
        skill_name: "skill.planner".to_owned(),
        operator_note: "import package".to_owned(),
    };
    let import_reply = zen_agent_proto::control::ImportSkillPackageReply { entry: Some(entry) };
    let export_snapshot = SkillPackageExportSnapshot {
        skill_registry_entry_id: "entry-1".to_owned(),
        skill_version_id: "version-1".to_owned(),
        stable_name: "skill.package.skill.planner".to_owned(),
        package_dir: "exported/skill.package.skill.planner".to_owned(),
        skill_md_relative_path: "exported/skill.package.skill.planner/SKILL.md".to_owned(),
        content_hash: "sha256:planner".to_owned(),
        operator_note: "export package".to_owned(),
        overwritten: true,
    };
    let export_request = zen_agent_proto::control::ExportSkillPackageRequest {
        skill_registry_entry_id: "entry-1".to_owned(),
        target_package_dir: "exported/planner".to_owned(),
        overwrite: true,
        operator_note: "export package".to_owned(),
    };
    let export_reply = zen_agent_proto::control::ExportSkillPackageReply {
        export: Some(export_snapshot),
    };

    assert_eq!(import_request.skill_name, "skill.planner");
    assert_eq!(
        import_reply.entry.as_ref().expect("entry").versions[0].filesystem_package_path,
        "skills/planner"
    );
    assert!(export_request.overwrite);
    assert_eq!(
        export_reply
            .export
            .as_ref()
            .expect("export")
            .skill_md_relative_path,
        "exported/skill.package.skill.planner/SKILL.md"
    );
}

#[test]
fn proto_exposes_v0_10_4_workspace_reduction_metrics_contract() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message GetWorkspaceReductionMetricsRequest"));
    assert!(proto.contains("message ReductionMetricsRollup"));
    assert!(proto.contains("message GetWorkspaceReductionMetricsReply"));
    assert!(proto.contains("rpc GetWorkspaceReductionMetrics"));
    assert!(proto.contains("eligible_invocation_count"));
    assert!(proto.contains("effective_units_ratio_p95_x100"));
    assert!(proto.contains("llm_attempt_count"));
    assert!(proto.contains("llm_breaker_open_count"));
    assert!(proto.contains("llm_validation_failure_count"));
    assert!(proto.contains("llm_provider_timeout_count"));
    let rollup = proto
        .split("message ReductionMetricsRollup")
        .nth(1)
        .and_then(|remaining| {
            remaining
                .split("message GetWorkspaceReductionMetricsReply")
                .next()
        })
        .expect("reduction metrics rollup block");
    assert!(!rollup.contains("raw_prompt"));
    assert!(!rollup.contains("raw_tool"));
}

#[test]
fn proto_exposes_v0_10_4_m4_canary_promotion_contract() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message RecordCanaryPromotionAssessmentRequest"));
    assert!(proto.contains("message ReductionMetricsRollupKey"));
    assert!(proto.contains("message CanaryPromotionRecordSnapshot"));
    assert!(proto.contains("message RecordCanaryPromotionAssessmentReply"));
    assert!(proto.contains("message GetCanaryPromotionAssessmentRequest"));
    assert!(proto.contains("message ListCanaryPromotionAssessmentsRequest"));
    assert!(proto.contains("rpc RecordCanaryPromotionAssessment"));
    assert!(proto.contains("rpc GetCanaryPromotionAssessment"));
    assert!(proto.contains("rpc ListCanaryPromotionAssessments"));
    assert!(proto.contains("slo_verdict"));
    assert!(proto.contains("rollback_owner"));
    assert!(proto.contains("baseline_llm_attempt_count"));
    assert!(proto.contains("canary_llm_attempt_count"));
    assert!(proto.contains("baseline_llm_breaker_open_count"));
    assert!(proto.contains("canary_llm_breaker_open_count"));
    assert!(proto.contains("baseline_llm_validation_failure_count"));
    assert!(proto.contains("canary_llm_validation_failure_count"));
    assert!(proto.contains("baseline_llm_provider_timeout_count"));
    assert!(proto.contains("canary_llm_provider_timeout_count"));
    let record = proto
        .split("message CanaryPromotionRecordSnapshot")
        .nth(1)
        .and_then(|remaining| {
            remaining
                .split("message RecordCanaryPromotionAssessmentReply")
                .next()
        })
        .expect("canary promotion record block");
    for forbidden in [
        "raw_prompt",
        "raw_tool",
        "prompt_text",
        "output_json",
        "message_content",
        "embedding_vector",
        "query_vector",
        "secret",
        "credential",
    ] {
        assert!(!record.contains(forbidden));
    }
}

#[test]
fn proto_exposes_v0_11_1_m2_forward_feishu_callback_contract() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message ForwardFeishuCallbackRequest"));
    assert!(proto.contains("string adapter_id = 1;"));
    assert!(proto.contains("string x_lark_request_timestamp = 2;"));
    assert!(proto.contains("string x_lark_request_nonce = 3;"));
    assert!(proto.contains("string x_lark_signature = 4;"));
    assert!(proto.contains("map<string, string> query_summary = 5;"));
    assert!(proto.contains("bytes body = 6;"));
    assert!(proto.contains("string received_at_rfc3339 = 7;"));
    assert!(proto.contains("string remote_addr_summary = 8;"));
    assert!(proto.contains("message ForwardFeishuCallbackReply"));
    assert!(proto.contains("int32 http_status = 1;"));
    assert!(proto.contains("bytes response_body = 2;"));
    assert!(proto.contains("string reason_code = 3;"));
    assert!(proto.contains("string receipt_id = 4;"));
    assert!(proto.contains("string adapter_payload_hash = 5;"));
    assert!(proto.contains("string redaction_marker = 6;"));
    assert!(proto.contains(
        "rpc ForwardFeishuCallback(ForwardFeishuCallbackRequest) returns (ForwardFeishuCallbackReply);"
    ));
}

#[test]
fn proto_forward_feishu_callback_reply_is_redaction_safe() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    let reply = proto
        .split("message ForwardFeishuCallbackReply")
        .nth(1)
        .and_then(|remaining| {
            remaining
                .split("message ChannelBindingDecisionSnapshot")
                .next()
        })
        .expect("ForwardFeishuCallbackReply block");
    for forbidden in [
        "app_secret",
        "verification_token",
        "encrypt_key",
        "tenant_access_token",
        "Bearer",
        "raw_payload",
        "raw_response",
        "body_text",
    ] {
        assert!(
            !reply.contains(forbidden),
            "reply leaked forbidden proto field: {forbidden}"
        );
    }
}

#[test]
fn proto_exposes_list_sessions_contract() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    assert!(proto.contains("message ListSessionsRequest"));
    assert!(proto.contains("message ListSessionItem"));
    assert!(proto.contains("message ListSessionsReply"));
    assert!(proto.contains("rpc ListSessions(ListSessionsRequest) returns (ListSessionsReply);"));

    let item = ListSessionItem {
        session_id: "session-1".to_owned(),
        lifecycle_state: "IDLE".to_owned(),
        workspace_id: "bootstrap".to_owned(),
        runtime_event_count: 1,
        last_event_type: "SessionStarted".to_owned(),
        last_activity_at: "2026-07-09T00:00:00Z".to_owned(),
        title_summary: "SessionStarted".to_owned(),
        authorization_root: "E:/taiyi-soft/zen-agent".to_owned(),
        working_directory: "E:/taiyi-soft/zen-agent/crates".to_owned(),
    };
    let reply = ListSessionsReply {
        items: vec![item.clone()],
    };
    let request = ListSessionsRequest {
        limit: 10,
        status_filter: String::new(),
    };

    assert_eq!(request.limit, 10);
    assert_eq!(reply.items[0].session_id, item.session_id);
    assert_eq!(reply.items[0].title_summary, "SessionStarted");
}

#[test]
fn proto_exposes_v0132_m3_skill_authoring_rpcs_and_snapshots() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    let skill_service = include_str!("../proto/zen_agent/skill_control.proto");
    for contract in [
        "message CreateSkillPackageRequest",
        "message CheckSkillPackageRequest",
        "message DryRunSkillPackageRequest",
        "message SkillAuthoringCreateSnapshot",
        "message SkillAuthoringCheckSnapshot",
        "message SkillAuthoringDryRunSnapshot",
    ] {
        assert!(proto.contains(contract), "missing {contract}");
    }
    for rpc in [
        "rpc CreateSkillPackage(CreateSkillPackageRequest) returns (CreateSkillPackageReply);",
        "rpc CheckSkillPackage(CheckSkillPackageRequest) returns (CheckSkillPackageReply);",
        "rpc DryRunSkillPackage(DryRunSkillPackageRequest) returns (DryRunSkillPackageReply);",
    ] {
        assert!(skill_service.contains(rpc), "missing {rpc}");
    }
}

#[test]
fn proto_v0132_m3_authoring_codes_are_string_backed() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    for field in [
        "string posture",
        "string severity",
        "string code",
        "string next_action",
        "string kind",
        "string reason",
    ] {
        assert!(proto.contains(field), "missing string-backed field {field}");
    }
    assert!(!proto.contains("enum SkillAuthoring"));
}

#[test]
fn proto_exposes_v0134_m4_typed_feedback_contracts() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    let skill_service = include_str!("../proto/zen_agent/skill_control.proto");
    for contract in [
        "message SkillEffectivenessFeedbackSnapshot",
        "message RecordExplicitSkillFeedbackRequest",
        "message RecordExplicitSkillFeedbackReply",
        "message GetSkillEffectivenessFeedbackRequest",
        "message GetSkillEffectivenessFeedbackReply",
    ] {
        assert!(proto.contains(contract), "missing {contract}");
    }
    for rpc in [
        "rpc RecordExplicitSkillFeedback(RecordExplicitSkillFeedbackRequest) returns (RecordExplicitSkillFeedbackReply);",
        "rpc GetSkillEffectivenessFeedback(GetSkillEffectivenessFeedbackRequest) returns (GetSkillEffectivenessFeedbackReply);",
    ] {
        assert!(skill_service.contains(rpc), "missing {rpc}");
    }
    assert!(!proto.contains("rpc RecordSkillFeedbackSignal"));
}

#[test]
fn channel_m6_operator_proto_is_additive_and_bounded() {
    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    for required in [
        "rpc SubmitPairingCode",
        "rpc ListChannelPairingChallenges",
        "rpc GetChannelBindingStatus",
        "rpc InspectChannelTrace",
        "rpc ListChannelTraces",
        "message ChannelPairingChallengeSnapshot",
        "message ChannelTraceSnapshot",
        "optional string channel_trace_id",
        "optional string governance_reason_code",
    ] {
        assert!(
            proto.contains(required),
            "missing M6 proto contract: {required}"
        );
    }
    assert!(proto.contains("message ListChannelsRequest {}"));
}
#[test]
fn unified_ingress_proto_is_additive_and_route_specific() {
    use zen_agent_proto::control::{
        submit_ingress_reply, SubmitChannelIngressReply, SubmitGatewayPromptReply,
        SubmitIngressReply, SubmitIngressRequest,
    };

    let gateway = SubmitIngressRequest {
        ingress_kind: "gateway".to_owned(),
        adapter_id: "gateway.loopback".to_owned(),
        external_message_id: None,
        external_thread_id: "thread-1".to_owned(),
        external_user_id: None,
        text: "hello".to_owned(),
        attachments_json: None,
        skill_names: vec!["skill.safe-execution".to_owned()],
    };
    assert_eq!(gateway.ingress_kind, "gateway");
    assert!(gateway.external_message_id.is_none());

    let gateway_reply = SubmitIngressReply {
        ingress_kind: "gateway".to_owned(),
        adapter_id: "gateway.loopback".to_owned(),
        result: Some(submit_ingress_reply::Result::GatewayResult(
            SubmitGatewayPromptReply {
                applied_skills: vec!["skill.safe-execution".to_owned()],
                ..Default::default()
            },
        )),
    };
    assert!(matches!(
        gateway_reply.result,
        Some(submit_ingress_reply::Result::GatewayResult(_))
    ));

    let channel_reply = SubmitIngressReply {
        ingress_kind: "channel".to_owned(),
        adapter_id: "feishu.default".to_owned(),
        result: Some(submit_ingress_reply::Result::ChannelResult(
            SubmitChannelIngressReply {
                duplicate_ingress: true,
                binding_state: "ACTIVE".to_owned(),
                ingress_diagnostic_id: "diagnostic-1".to_owned(),
                ..Default::default()
            },
        )),
    };
    assert!(matches!(
        channel_reply.result,
        Some(submit_ingress_reply::Result::ChannelResult(_))
    ));

    let proto = include_str!("../proto/zen_agent/control_plane.proto");
    let request_block = proto
        .split_once("message SubmitIngressRequest {")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(block, _)| block)
        .expect("SubmitIngressRequest block");
    for declaration in [
        "string ingress_kind = 1;",
        "string adapter_id = 2;",
        "optional string external_message_id = 3;",
        "string external_thread_id = 4;",
        "optional string external_user_id = 5;",
        "string text = 6;",
        "optional string attachments_json = 7;",
        "repeated string skill_names = 8;",
    ] {
        assert!(
            request_block.contains(declaration),
            "missing request declaration: {declaration}"
        );
    }

    let reply_block = proto
        .split_once("message SubmitIngressReply {")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(block, _)| block)
        .expect("SubmitIngressReply block");
    for declaration in [
        "string ingress_kind = 1;",
        "string adapter_id = 2;",
        "oneof result {",
        "SubmitGatewayPromptReply gateway_result = 3;",
        "SubmitChannelIngressReply channel_result = 4;",
    ] {
        assert!(
            reply_block.contains(declaration),
            "missing reply declaration: {declaration}"
        );
    }

    for declaration in [
        "rpc SubmitIngress(SubmitIngressRequest) returns (SubmitIngressReply);",
        "rpc SubmitGatewayPrompt(SubmitGatewayPromptRequest) returns (SubmitGatewayPromptReply);",
        "rpc SubmitChannelIngress(SubmitChannelIngressRequest) returns (SubmitChannelIngressReply);",
    ] {
        assert!(
            proto.contains(declaration),
            "missing declaration: {declaration}"
        );
    }
}

#[test]
fn daily_skill_requests_keep_fixed_wire_field_numbers() {
    use prost::Message;
    use zen_agent_proto::control::{
        ConfirmSkillUseRequest, GetSkillUsageRequest, PrepareSkillUseRequest,
    };
    let prepare = PrepareSkillUseRequest {
        session_id: "s".into(),
        skill_name: "k".into(),
        operator_source: "a".into(),
    };
    assert_eq!(
        prepare.encode_to_vec(),
        vec![10, 1, b's', 18, 1, b'k', 26, 1, b'a']
    );
    let confirm = ConfirmSkillUseRequest {
        session_id: "s".into(),
        skill_name: "k".into(),
        proposal_id: "p".into(),
        expected_revision: 7,
        operator_source: "a".into(),
    };
    assert_eq!(
        confirm.encode_to_vec(),
        vec![10, 1, b's', 18, 1, b'k', 26, 1, b'p', 32, 7, 42, 1, b'a']
    );
    let usage = GetSkillUsageRequest {
        session_id: Some("s".into()),
        workspace_id: Some("w".into()),
        page_size: 1,
        page_token: Some("p".into()),
        refresh: true,
        daily_plan: None,
    };
    assert_eq!(
        usage.encode_to_vec(),
        vec![10, 1, b's', 18, 1, b'w', 24, 1, 34, 1, b'p', 40, 1]
    );
}

#[test]
fn daily_skill_removal_capability_is_additive_and_defaults_to_false() {
    use prost::Message;
    use zen_agent_proto::control::SkillUsageItemSnapshot;
    assert!(
        !SkillUsageItemSnapshot::decode([10, 1, b'k'].as_slice())
            .unwrap()
            .removal_available
    );
    let item = SkillUsageItemSnapshot {
        skill_name: "k".into(),
        removal_available: true,
        ..Default::default()
    };
    assert_eq!(item.encode_to_vec(), [10, 1, b'k', 112, 1]);
}
