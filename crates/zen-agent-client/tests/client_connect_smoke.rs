#[test]
fn map_status_produces_rpc_failed() {
    let status = tonic::Status::invalid_argument("bad input");
    let err = zen_agent_client::connect::map_status(status);
    assert!(matches!(
        err,
        zen_agent_client::ClientError::RpcFailed { .. }
    ));
}

#[test]
fn map_status_redacts_bearer_token_in_stored_message() {
    let status = tonic::Status::unauthenticated("Bearer secret.token.value denied");
    let err = zen_agent_client::connect::map_status(status);
    match err {
        zen_agent_client::ClientError::RpcFailed { message, .. } => {
            assert!(
                !message.contains("secret.token.value"),
                "raw token leaked into stored rpc message: {message}"
            );
            assert_eq!(message, "Bearer [REDACTED] denied");
        }
        other => panic!("expected RpcFailed, got {other:?}"),
    }
}

#[test]
fn map_status_redacts_common_token_and_secret_keys() {
    let status = tonic::Status::permission_denied(
        "approval_token=APPROVAL_TOKEN_M4_SENTINEL access_token=ACCESS refresh_token=REFRESH secret=SECRET token: TOKEN",
    );
    let err = zen_agent_client::connect::map_status(status);
    match err {
        zen_agent_client::ClientError::RpcFailed { message, .. } => {
            for leaked in [
                "APPROVAL_TOKEN_M4_SENTINEL",
                "ACCESS",
                "REFRESH",
                "SECRET",
                "TOKEN",
            ] {
                assert!(
                    !message.contains(leaked),
                    "raw token leaked into stored rpc message: {message}"
                );
            }
            assert!(message.contains("approval_token=[REDACTED]"));
            assert!(message.contains("access_token=[REDACTED]"));
            assert!(message.contains("refresh_token=[REDACTED]"));
            assert!(message.contains("secret=[REDACTED]"));
            assert!(message.contains("token: [REDACTED]"));
        }
        other => panic!("expected RpcFailed, got {other:?}"),
    }
}

#[tokio::test]
async fn connect_channel_rejects_empty_endpoint() {
    let err = zen_agent_client::connect::connect_channel("")
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        zen_agent_client::ClientError::InvalidEndpoint { .. }
    ));
}

#[tokio::test]
async fn skill_catalog_requests_preserve_refresh_values() {
    let recording = start_recording_extension_control().await;

    zen_agent_client::list_skill_catalog(recording.endpoint(), false)
        .await
        .expect("list catalog response");
    zen_agent_client::list_skill_catalog(recording.endpoint(), true)
        .await
        .expect("refreshed list catalog response");
    zen_agent_client::explain_skill_catalog(recording.endpoint(), "skill.demo".to_owned(), false)
        .await
        .expect("explain catalog response");
    zen_agent_client::explain_skill_catalog(recording.endpoint(), "skill.demo".to_owned(), true)
        .await
        .expect("refreshed explain catalog response");

    assert_eq!(recording.list_refresh_values(), vec![false, true]);
    assert_eq!(recording.explain_refresh_values(), vec![false, true]);
}

#[tokio::test]
async fn skill_recommendation_client_preserves_request_and_snapshot() {
    let recording = start_recording_extension_control().await;
    let snapshot = zen_agent_client::recommend_skills(
        recording.endpoint(),
        zen_agent_client::RecommendSkillsRequest {
            prompt_preview: "review a pdf".to_owned(),
            session_id: Some("opaque-session".to_owned()),
            active_skill_names: vec!["skill.active".to_owned()],
            limit: 7,
        },
    )
    .await
    .expect("recommendation response");

    let requests = recording.recommend_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].prompt_preview, "review a pdf");
    assert_eq!(requests[0].session_id.as_deref(), Some("opaque-session"));
    assert_eq!(requests[0].active_skill_names, ["skill.active"]);
    assert_eq!(requests[0].limit, 7);
    assert_eq!(snapshot.entries[0].identity.stable_name, "skill.demo");
    assert_eq!(snapshot.catalog_generated_at, "2026-07-11T00:00:00Z");
}

#[tokio::test]
async fn skill_recommendation_client_rejects_missing_top_level_snapshot() {
    let recording = start_recording_extension_control_with_recommend_reply(RecommendSkillsReply {
        snapshot: None,
    })
    .await;
    let error = zen_agent_client::recommend_skills(
        recording.endpoint(),
        zen_agent_client::RecommendSkillsRequest {
            prompt_preview: "review a pdf".to_owned(),
            session_id: None,
            active_skill_names: vec![],
            limit: 5,
        },
    )
    .await
    .expect_err("missing snapshot must fail");

    match error {
        zen_agent_client::ClientError::RpcFailed { code, message } => {
            assert_eq!(code, "MISSING_FIELD");
            assert!(message.contains("snapshot"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;
use zen_agent_proto::control::{
    extension_control_server::{ExtensionControl, ExtensionControlServer},
    ExplainSkillCatalogReply, ExplainSkillCatalogRequest, ListSkillCatalogReply,
    ListSkillCatalogRequest, RecommendSkillsReply, RecommendSkillsRequest,
    SkillCatalogDiagnosticsSummary, SkillCatalogEffectivenessSummary, SkillCatalogEntry,
    SkillCatalogEntryIdentity, SkillCatalogLifecycleSummary, SkillCatalogProjectionSnapshot,
    SkillCatalogReadinessSummary, SkillCatalogScopeMetadata, SkillRecommendationEntry,
    SkillRecommendationOmittedCounts, SkillRecommendationSnapshot,
};

struct RecordingExtensionControl {
    list_refresh_values: Arc<Mutex<Vec<bool>>>,
    explain_refresh_values: Arc<Mutex<Vec<bool>>>,
    recommend_requests: Arc<Mutex<Vec<RecommendSkillsRequest>>>,
    recommend_reply: RecommendSkillsReply,
}

#[tonic::async_trait]
impl ExtensionControl for RecordingExtensionControl {
    async fn list_skill_catalog(
        &self,
        request: tonic::Request<ListSkillCatalogRequest>,
    ) -> Result<tonic::Response<ListSkillCatalogReply>, tonic::Status> {
        self.list_refresh_values
            .lock()
            .expect("list refresh lock")
            .push(request.into_inner().refresh);
        Ok(tonic::Response::new(ListSkillCatalogReply {
            projection: Some(skill_catalog_projection_fixture()),
        }))
    }

    async fn explain_skill_catalog(
        &self,
        request: tonic::Request<ExplainSkillCatalogRequest>,
    ) -> Result<tonic::Response<ExplainSkillCatalogReply>, tonic::Status> {
        self.explain_refresh_values
            .lock()
            .expect("explain refresh lock")
            .push(request.into_inner().refresh);
        Ok(tonic::Response::new(ExplainSkillCatalogReply {
            entry: Some(skill_catalog_entry_fixture()),
            scope: Some(skill_catalog_scope_fixture()),
            generated_at: "2026-07-10T00:00:00Z".to_owned(),
        }))
    }

    async fn recommend_skills(
        &self,
        request: tonic::Request<RecommendSkillsRequest>,
    ) -> Result<tonic::Response<RecommendSkillsReply>, tonic::Status> {
        self.recommend_requests
            .lock()
            .expect("recommend request lock")
            .push(request.into_inner());
        Ok(tonic::Response::new(self.recommend_reply.clone()))
    }

    async fn list_extensions(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ListExtensionsRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListExtensionsReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn list_skill_packages(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ListSkillPackagesRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListSkillPackagesReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn inspect_skill_package(
        &self,
        _request: tonic::Request<zen_agent_proto::control::InspectSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::InspectSkillPackageReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn view_skill_package_file(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ViewSkillPackageFileRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ViewSkillPackageFileReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn set_skill_package_state(
        &self,
        _request: tonic::Request<zen_agent_proto::control::SetSkillPackageStateRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SetSkillPackageStateReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn explain_skill_package(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ExplainSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ExplainSkillPackageReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn submit_gateway_prompt(
        &self,
        _request: tonic::Request<zen_agent_proto::control::SubmitGatewayPromptRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SubmitGatewayPromptReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn list_mcp_servers(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ListMcpServersRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListMcpServersReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn inspect_mcp_server(
        &self,
        _request: tonic::Request<zen_agent_proto::control::InspectMcpServerRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::InspectMcpServerReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn set_mcp_server_enabled(
        &self,
        _request: tonic::Request<zen_agent_proto::control::SetMcpServerEnabledRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SetMcpServerEnabledReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn check_mcp_server(
        &self,
        _request: tonic::Request<zen_agent_proto::control::CheckMcpServerRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CheckMcpServerReply>, tonic::Status> {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn start_mcp_authorization(
        &self,
        _request: tonic::Request<zen_agent_proto::control::StartMcpAuthorizationRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::StartMcpAuthorizationReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn complete_mcp_pkce_authorization(
        &self,
        _request: tonic::Request<zen_agent_proto::control::CompleteMcpPkceAuthorizationRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RevokeMcpAuthorizationReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn wait_for_mcp_pkce_callback(
        &self,
        _request: tonic::Request<zen_agent_proto::control::WaitForMcpPkceCallbackRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RevokeMcpAuthorizationReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn get_mcp_authorization_status(
        &self,
        _request: tonic::Request<zen_agent_proto::control::GetMcpAuthorizationStatusRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::GetMcpAuthorizationStatusReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn revoke_mcp_authorization(
        &self,
        _request: tonic::Request<zen_agent_proto::control::RevokeMcpAuthorizationRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RevokeMcpAuthorizationReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn apply_mcp_registry_draft(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ApplyMcpRegistryDraftRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ApplyMcpRegistryDraftReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        _request: tonic::Request<zen_agent_proto::control::InspectExecutableSourceLifecycleRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::InspectExecutableSourceLifecycleReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn set_executable_source_lifecycle(
        &self,
        _request: tonic::Request<zen_agent_proto::control::SetExecutableSourceLifecycleRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::SetExecutableSourceLifecycleReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn list_remote_registries(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ListRemoteRegistriesRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListRemoteRegistriesReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn inspect_remote_registry(
        &self,
        _request: tonic::Request<zen_agent_proto::control::InspectRemoteRegistryRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::InspectRemoteRegistryReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn refresh_remote_registry(
        &self,
        _request: tonic::Request<zen_agent_proto::control::RefreshRemoteRegistryRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RefreshRemoteRegistryReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn list_remote_catalog_entries(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ListRemoteCatalogEntriesRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ListRemoteCatalogEntriesReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn inspect_remote_catalog_entry(
        &self,
        _request: tonic::Request<zen_agent_proto::control::InspectRemoteCatalogEntryRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::InspectRemoteCatalogEntryReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn review_remote_catalog_entry(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ReviewRemoteCatalogEntryRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ReviewRemoteCatalogEntryReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn approve_remote_registry_review(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ApproveRemoteRegistryReviewRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RemoteRegistryReviewReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn reject_remote_registry_review(
        &self,
        _request: tonic::Request<zen_agent_proto::control::RejectRemoteRegistryReviewRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RemoteRegistryReviewReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }

    async fn list_remote_registry_staged_proposals(
        &self,
        _request: tonic::Request<
            zen_agent_proto::control::ListRemoteRegistryStagedProposalsRequest,
        >,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ListRemoteRegistryStagedProposalsReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented(
            "not used by this client contract test",
        ))
    }
}

struct RecordingExtensionControlServer {
    endpoint: String,
    list_refresh_values: Arc<Mutex<Vec<bool>>>,
    explain_refresh_values: Arc<Mutex<Vec<bool>>>,
    recommend_requests: Arc<Mutex<Vec<RecommendSkillsRequest>>>,
    _task: JoinHandle<()>,
}

impl RecordingExtensionControlServer {
    fn endpoint(&self) -> String {
        self.endpoint.clone()
    }

    fn list_refresh_values(&self) -> Vec<bool> {
        self.list_refresh_values
            .lock()
            .expect("list refresh lock")
            .clone()
    }

    fn explain_refresh_values(&self) -> Vec<bool> {
        self.explain_refresh_values
            .lock()
            .expect("explain refresh lock")
            .clone()
    }

    fn recommend_requests(&self) -> Vec<RecommendSkillsRequest> {
        self.recommend_requests
            .lock()
            .expect("recommend request lock")
            .clone()
    }
}

async fn start_recording_extension_control() -> RecordingExtensionControlServer {
    start_recording_extension_control_with_recommend_reply(RecommendSkillsReply {
        snapshot: Some(skill_recommendation_snapshot_fixture()),
    })
    .await
}

async fn start_recording_extension_control_with_recommend_reply(
    recommend_reply: RecommendSkillsReply,
) -> RecordingExtensionControlServer {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind recording extension control");
    let endpoint = format!(
        "http://{}",
        listener.local_addr().expect("listener address")
    );
    let list_refresh_values = Arc::new(Mutex::new(Vec::new()));
    let explain_refresh_values = Arc::new(Mutex::new(Vec::new()));
    let recommend_requests = Arc::new(Mutex::new(Vec::new()));
    let service = RecordingExtensionControl {
        list_refresh_values: Arc::clone(&list_refresh_values),
        explain_refresh_values: Arc::clone(&explain_refresh_values),
        recommend_requests: Arc::clone(&recommend_requests),
        recommend_reply,
    };
    let task = tokio::spawn(async move {
        Server::builder()
            .add_service(ExtensionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .expect("recording extension control server");
    });

    RecordingExtensionControlServer {
        endpoint,
        list_refresh_values,
        explain_refresh_values,
        recommend_requests,
        _task: task,
    }
}

fn skill_catalog_scope_fixture() -> SkillCatalogScopeMetadata {
    SkillCatalogScopeMetadata {
        workspace_id: "workspace".to_owned(),
        source_roots: Vec::new(),
        readiness_revision: "revision".to_owned(),
    }
}

fn skill_catalog_entry_fixture() -> SkillCatalogEntry {
    SkillCatalogEntry {
        identity: Some(SkillCatalogEntryIdentity {
            source_kind: "workspace".to_owned(),
            root_label: "workspace".to_owned(),
            relative_package_path: "skills/demo".to_owned(),
            stable_name: "skill.demo".to_owned(),
        }),
        display_name: "Demo".to_owned(),
        description: "Demo skill".to_owned(),
        category: "test".to_owned(),
        tags: Vec::new(),
        format: "markdown".to_owned(),
        runtime_state: "enabled".to_owned(),
        scan_verdict: "allow".to_owned(),
        is_attachable: true,
        diagnostics: Some(SkillCatalogDiagnosticsSummary {
            posture: "clean".to_owned(),
            highest_severity: String::new(),
            reason_codes: Vec::new(),
            issue_count: 0,
            source_categories: Vec::new(),
        }),
        readiness: Some(SkillCatalogReadinessSummary {
            posture: "ready".to_owned(),
            missing_requirement_kinds: Vec::new(),
            missing_requirement_names: Vec::new(),
            reason_codes: Vec::new(),
        }),
        effectiveness: Some(SkillCatalogEffectivenessSummary {
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: Vec::new(),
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
        shadowed_sources: Vec::new(),
        human_summary: "Demo is ready to use.".to_owned(),
    }
}

fn skill_catalog_projection_fixture() -> SkillCatalogProjectionSnapshot {
    SkillCatalogProjectionSnapshot {
        scope: Some(skill_catalog_scope_fixture()),
        generated_at: "2026-07-10T00:00:00Z".to_owned(),
        entries: vec![skill_catalog_entry_fixture()],
    }
}

fn skill_recommendation_snapshot_fixture() -> SkillRecommendationSnapshot {
    SkillRecommendationSnapshot {
        catalog_scope: Some(skill_catalog_scope_fixture()),
        catalog_generated_at: "2026-07-11T00:00:00Z".to_owned(),
        entries: vec![SkillRecommendationEntry {
            identity: Some(SkillCatalogEntryIdentity {
                source_kind: "workspace".to_owned(),
                root_label: "workspace".to_owned(),
                relative_package_path: "skills/demo".to_owned(),
                stable_name: "skill.demo".to_owned(),
            }),
            display_name: "Demo".to_owned(),
            description: "Demo recommendation.".to_owned(),
            category: "test".to_owned(),
            tags: vec!["pdf".to_owned()],
            relevance_score: 42,
            effectiveness_adjustment: 3,
            final_score: 45,
            posture: "skill.recommendation.recommended".to_owned(),
            reason_codes: vec!["skill.recommendation.tag_matched".to_owned()],
            human_summary: "Demo matches the requested task.".to_owned(),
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
    }
}
