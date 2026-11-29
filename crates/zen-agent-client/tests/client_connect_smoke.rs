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
            assert!(
                message.starts_with("Bearer [REDACTED] denied; "),
                "{message}"
            );
            assert!(message.contains("auth login"), "{message}");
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
async fn connect_lazy_does_not_require_live_service() {
    let client = zen_agent_client::ZenAgentClient::connect_lazy("http://127.0.0.1:1")
        .expect("lazy client must not probe the endpoint");
    assert_eq!(client.endpoint(), "http://127.0.0.1:1");
    let _channel = client.channel();
}

#[test]
fn connect_lazy_rejects_malformed_endpoint() {
    let error = zen_agent_client::ZenAgentClient::connect_lazy("").unwrap_err();
    assert!(matches!(
        error,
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

#[tokio::test]
async fn skill_daily_plan_client_preserves_request_and_snapshot() {
    let recording = start_recording_extension_control().await;
    let snapshot = zen_agent_client::preview_skill_daily_plan(
        recording.endpoint(),
        zen_agent_client::PreviewSkillDailyPlanRequest {
            workspace_id: "workspace.default".to_owned(),
            focus_skill_name: Some("skill.focus".to_owned()),
            prompt_preview: Some("review a pdf".to_owned()),
            active_skill_names: vec!["skill.z".to_owned(), "skill.a".to_owned()],
            limit: 9,
        },
    )
    .await
    .expect("daily plan response");

    let requests = recording.daily_plan_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].workspace_id, "workspace.default");
    assert_eq!(requests[0].focus_skill_name.as_deref(), Some("skill.focus"));
    assert_eq!(requests[0].prompt_preview.as_deref(), Some("review a pdf"));
    assert_eq!(requests[0].active_skill_names, ["skill.z", "skill.a"]);
    assert_eq!(requests[0].limit, 9);
    assert_eq!(snapshot.mode.as_str(), "future.mode");
    assert_eq!(snapshot.items[0].stable_name, "skill.z");
    assert_eq!(snapshot.items[1].stable_name, "skill.a");
    assert_eq!(
        snapshot.items[0].availability.as_str(),
        "future.availability"
    );
    assert_eq!(snapshot.items[0].next_action.as_str(), "future.action");
    assert_eq!(
        snapshot.unknown_active_skill_names,
        ["skill.unknown.z", "skill.unknown.a"]
    );
}

#[tokio::test]
async fn skill_daily_plan_client_rejects_missing_top_level_snapshot() {
    let recording =
        start_recording_extension_control_with_daily_plan_reply(PreviewSkillDailyPlanReply {
            snapshot: None,
        })
        .await;
    let error = zen_agent_client::preview_skill_daily_plan(
        recording.endpoint(),
        zen_agent_client::PreviewSkillDailyPlanRequest {
            workspace_id: "workspace.default".to_owned(),
            focus_skill_name: None,
            prompt_preview: Some("review a pdf".to_owned()),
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
        other => panic!("expected RpcFailed, got {other:?}"),
    }
}

#[tokio::test]
async fn skill_effectiveness_client_round_trips_typed_record_and_get_calls() {
    let recording = start_recording_extension_control().await;
    let recorded = zen_agent_client::record_explicit_skill_feedback(
        recording.endpoint(),
        zen_agent_client::RecordExplicitSkillFeedbackRequest {
            workspace_id: "workspace".to_owned(),
            request_id: "request-1".to_owned(),
            stable_skill_name: "skill.demo".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
            session_id: Some("session-1".to_owned()),
            task_id: Some("task-1".to_owned()),
            choice: zen_agent_client::ExplicitSkillFeedbackChoice::Helpful,
            occurred_at: "2026-07-13T12:00:00Z".to_owned(),
        },
    )
    .await
    .expect("record explicit feedback");
    let fetched = zen_agent_client::get_skill_effectiveness_feedback(
        recording.endpoint(),
        zen_agent_client::GetSkillEffectivenessFeedbackRequest {
            workspace_id: "workspace".to_owned(),
            stable_skill_name: "skill.demo".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
        },
    )
    .await
    .expect("get effectiveness feedback");

    assert_eq!(recorded.status, "recorded");
    assert_eq!(recorded.stable_snapshot.helpful_count, 2);
    assert_eq!(fetched.posture, "skill.feedback.future_posture");
    assert_eq!(
        fetched.latest_positive_evidence[0].task_id.as_deref(),
        Some("task-1")
    );
}
#[tokio::test]
async fn skill_authoring_client_preserves_all_three_requests_and_snapshots() {
    let recording = start_recording_extension_control().await;

    let created = zen_agent_client::create_skill_package(
        recording.endpoint(),
        zen_agent_client::CreateSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
            description: "Demo skill".to_owned(),
            category: Some("test".to_owned()),
            tags: vec!["pdf".to_owned()],
        },
    )
    .await
    .expect("create response");
    let checked = zen_agent_client::check_skill_package(
        recording.endpoint(),
        zen_agent_client::CheckSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
        },
    )
    .await
    .expect("check response");
    let dry_run = zen_agent_client::dry_run_skill_package(
        recording.endpoint(),
        zen_agent_client::DryRunSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
            fixture_prompt: "inspect this safely".to_owned(),
        },
    )
    .await
    .expect("dry-run response");

    assert_eq!(recording.create_requests().len(), 1);
    assert_eq!(recording.check_requests().len(), 1);
    assert_eq!(recording.dry_run_requests().len(), 1);
    assert_eq!(created.stable_name, "skill.demo");
    assert_eq!(
        checked.issues[0].code.as_str(),
        "skill.catalog.scan_warning"
    );
    assert_eq!(dry_run.blocks[0].title, "Demo");
}

#[tokio::test]
async fn skill_authoring_client_preserves_unknown_codes() {
    let recording = start_recording_extension_control_with_authoring_replies(
        CreateSkillPackageReply {
            snapshot: Some(skill_authoring_create_snapshot_fixture()),
        },
        CheckSkillPackageReply {
            snapshot: Some(skill_authoring_check_snapshot_fixture()),
        },
        DryRunSkillPackageReply {
            snapshot: Some(skill_authoring_dry_run_snapshot_fixture("future.posture")),
        },
    )
    .await;
    let snapshot = zen_agent_client::dry_run_skill_package(
        recording.endpoint(),
        zen_agent_client::DryRunSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
            fixture_prompt: "fixture".to_owned(),
        },
    )
    .await
    .expect("unknown values must round-trip");

    assert_eq!(snapshot.simulation_posture.as_str(), "future.posture");
    assert_eq!(
        snapshot.would_require[0].kind.as_str(),
        "future.would_require"
    );
}

#[tokio::test]
async fn skill_authoring_client_rejects_missing_top_level_and_nested_snapshots() {
    let missing_top_level = start_recording_extension_control_with_authoring_replies(
        CreateSkillPackageReply { snapshot: None },
        CheckSkillPackageReply {
            snapshot: Some(skill_authoring_check_snapshot_fixture()),
        },
        DryRunSkillPackageReply {
            snapshot: Some(skill_authoring_dry_run_snapshot_fixture(
                "skill.authoring.simulation.attachable",
            )),
        },
    )
    .await;
    let top_level = zen_agent_client::create_skill_package(
        missing_top_level.endpoint(),
        zen_agent_client::CreateSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
            description: "Demo".to_owned(),
            category: None,
            tags: vec![],
        },
    )
    .await
    .expect_err("missing top-level snapshot must fail");
    let nested = start_recording_extension_control_with_authoring_replies(
        CreateSkillPackageReply {
            snapshot: Some(zen_agent_proto::control::SkillAuthoringCreateSnapshot {
                check: None,
                ..skill_authoring_create_snapshot_fixture()
            }),
        },
        CheckSkillPackageReply {
            snapshot: Some(skill_authoring_check_snapshot_fixture()),
        },
        DryRunSkillPackageReply {
            snapshot: Some(skill_authoring_dry_run_snapshot_fixture(
                "skill.authoring.simulation.attachable",
            )),
        },
    )
    .await;
    let nested_error = zen_agent_client::create_skill_package(
        nested.endpoint(),
        zen_agent_client::CreateSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
            description: "Demo".to_owned(),
            category: None,
            tags: vec![],
        },
    )
    .await
    .expect_err("missing nested check must fail");

    for error in [top_level, nested_error] {
        match error {
            zen_agent_client::ClientError::RpcFailed { code, .. } => {
                assert_eq!(code, "MISSING_FIELD")
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
}

#[tokio::test]
async fn skill_authoring_client_preserves_degraded_create_success() {
    let recording = start_recording_extension_control().await;
    let snapshot = zen_agent_client::create_skill_package(
        recording.endpoint(),
        zen_agent_client::CreateSkillPackageRequest {
            workspace_id: "workspace".to_owned(),
            name: "demo".to_owned(),
            description: "Demo".to_owned(),
            category: None,
            tags: vec![],
        },
    )
    .await
    .expect("degraded create is a successful typed response");

    assert_eq!(
        snapshot.posture.as_str(),
        "skill.authoring.created_but_validation_failed"
    );
    assert_eq!(
        snapshot
            .failure_reason
            .as_ref()
            .map(|reason| reason.as_str()),
        Some("skill.authoring.write_check_degraded")
    );
}
use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;
use zen_agent_proto::control as wire;
use zen_agent_proto::control::skill_control_server::{SkillControl, SkillControlServer};
use zen_agent_proto::control::{
    extension_control_server::{ExtensionControl, ExtensionControlServer},
    CheckSkillPackageReply, CheckSkillPackageRequest, CreateSkillPackageReply,
    CreateSkillPackageRequest, DryRunSkillPackageReply, DryRunSkillPackageRequest,
    ExplainSkillCatalogReply, ExplainSkillCatalogRequest, GetSkillEffectivenessFeedbackReply,
    GetSkillEffectivenessFeedbackRequest, ListSkillCatalogReply, ListSkillCatalogRequest,
    PreviewSkillDailyPlanReply, PreviewSkillDailyPlanRequest, PreviewSkillForSessionReply,
    PreviewSkillForSessionRequest, RecommendSkillsReply, RecommendSkillsRequest,
    RecordExplicitSkillFeedbackReply, RecordExplicitSkillFeedbackRequest,
    SkillCatalogDiagnosticsSummary, SkillCatalogEffectivenessSummary, SkillCatalogEntry,
    SkillCatalogEntryIdentity, SkillCatalogLifecycleSummary, SkillCatalogProjectionSnapshot,
    SkillCatalogReadinessSummary, SkillCatalogScopeMetadata, SkillDailyActionItem,
    SkillDailyPlanSnapshot, SkillRecommendationEntry, SkillRecommendationOmittedCounts,
    SkillRecommendationSnapshot,
};

#[derive(Clone)]
struct RecordingExtensionControl {
    catalog_reply: Arc<Mutex<ListSkillCatalogReply>>,
    legacy_write_count: Arc<std::sync::atomic::AtomicUsize>,
    list_refresh_values: Arc<Mutex<Vec<bool>>>,
    explain_refresh_values: Arc<Mutex<Vec<bool>>>,
    recommend_requests: Arc<Mutex<Vec<RecommendSkillsRequest>>>,
    daily_plan_requests: Arc<Mutex<Vec<PreviewSkillDailyPlanRequest>>>,
    recommend_reply: RecommendSkillsReply,
    daily_plan_reply: PreviewSkillDailyPlanReply,
    create_reply: CreateSkillPackageReply,
    check_reply: CheckSkillPackageReply,
    dry_run_reply: DryRunSkillPackageReply,
    create_requests: Arc<Mutex<Vec<CreateSkillPackageRequest>>>,
    check_requests: Arc<Mutex<Vec<CheckSkillPackageRequest>>>,
    dry_run_requests: Arc<Mutex<Vec<DryRunSkillPackageRequest>>>,
}

#[tonic::async_trait]
impl ExtensionControl for RecordingExtensionControl {
    async fn prepare_skill_use(
        &self,
        _request: tonic::Request<zen_agent_proto::control::PrepareSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PrepareSkillUseReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "daily use unavailable on this server",
        ))
    }
    async fn confirm_skill_use(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ConfirmSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ConfirmSkillUseReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "daily use unavailable on this server",
        ))
    }
    async fn get_session_skill_usage(
        &self,
        _request: tonic::Request<zen_agent_proto::control::GetSessionSkillUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillUsageReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented(
            "daily use unavailable on this server",
        ))
    }
    async fn list_skill_catalog(
        &self,
        request: tonic::Request<ListSkillCatalogRequest>,
    ) -> Result<tonic::Response<ListSkillCatalogReply>, tonic::Status> {
        self.list_refresh_values
            .lock()
            .expect("list refresh lock")
            .push(request.into_inner().refresh);
        Ok(tonic::Response::new(ListSkillCatalogReply {
            projection: self.catalog_reply.lock().unwrap().projection.clone(),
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

    async fn preview_skill_for_session(
        &self,
        _request: tonic::Request<PreviewSkillForSessionRequest>,
    ) -> Result<tonic::Response<PreviewSkillForSessionReply>, tonic::Status> {
        Ok(tonic::Response::new(PreviewSkillForSessionReply {
            snapshot: None,
        }))
    }

    async fn resolve_skill_attachment_proposal(
        &self,
        _request: tonic::Request<zen_agent_proto::control::ResolveSkillAttachmentProposalRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ResolveSkillAttachmentProposalReply>,
        tonic::Status,
    > {
        self.legacy_write_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(tonic::Response::new(
            zen_agent_proto::control::ResolveSkillAttachmentProposalReply { snapshot: None },
        ))
    }

    async fn attach_session_skill(
        &self,
        _request: tonic::Request<zen_agent_proto::control::AttachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::AttachSessionSkillReply>, tonic::Status>
    {
        self.legacy_write_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(tonic::Response::new(
            zen_agent_proto::control::AttachSessionSkillReply { snapshot: None },
        ))
    }

    async fn detach_session_skill(
        &self,
        _request: tonic::Request<zen_agent_proto::control::DetachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DetachSessionSkillReply>, tonic::Status>
    {
        self.legacy_write_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(tonic::Response::new(
            zen_agent_proto::control::DetachSessionSkillReply { snapshot: None },
        ))
    }

    async fn get_session_skill_state(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSessionSkillStateRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillStateReply>, tonic::Status>
    {
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSessionSkillStateReply {
                snapshot: Some(zen_agent_proto::control::SessionSkillStateSnapshot {
                    session_id: request.into_inner().session_id,
                    revision: 7,
                    active: vec![],
                    pending: vec![],
                    updated_at_unix_secs: 0,
                }),
            },
        ))
    }

    async fn preview_skill_daily_plan(
        &self,
        request: tonic::Request<PreviewSkillDailyPlanRequest>,
    ) -> Result<tonic::Response<PreviewSkillDailyPlanReply>, tonic::Status> {
        self.daily_plan_requests
            .lock()
            .expect("daily plan request lock")
            .push(request.into_inner());
        Ok(tonic::Response::new(self.daily_plan_reply.clone()))
    }

    async fn record_explicit_skill_feedback(
        &self,
        _request: tonic::Request<RecordExplicitSkillFeedbackRequest>,
    ) -> Result<tonic::Response<RecordExplicitSkillFeedbackReply>, tonic::Status> {
        Ok(tonic::Response::new(RecordExplicitSkillFeedbackReply {
            status: "recorded".to_owned(),
            stable_snapshot: Some(skill_effectiveness_feedback_fixture()),
            version_snapshot: Some(skill_effectiveness_feedback_fixture()),
        }))
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        _request: tonic::Request<GetSkillEffectivenessFeedbackRequest>,
    ) -> Result<tonic::Response<GetSkillEffectivenessFeedbackReply>, tonic::Status> {
        Ok(tonic::Response::new(GetSkillEffectivenessFeedbackReply {
            snapshot: Some(skill_effectiveness_feedback_fixture()),
        }))
    }

    async fn create_skill_package(
        &self,
        request: tonic::Request<CreateSkillPackageRequest>,
    ) -> Result<tonic::Response<CreateSkillPackageReply>, tonic::Status> {
        self.create_requests
            .lock()
            .expect("create requests lock")
            .push(request.into_inner());
        Ok(tonic::Response::new(self.create_reply.clone()))
    }

    async fn check_skill_package(
        &self,
        request: tonic::Request<CheckSkillPackageRequest>,
    ) -> Result<tonic::Response<CheckSkillPackageReply>, tonic::Status> {
        self.check_requests
            .lock()
            .expect("check requests lock")
            .push(request.into_inner());
        Ok(tonic::Response::new(self.check_reply.clone()))
    }

    async fn dry_run_skill_package(
        &self,
        request: tonic::Request<DryRunSkillPackageRequest>,
    ) -> Result<tonic::Response<DryRunSkillPackageReply>, tonic::Status> {
        self.dry_run_requests
            .lock()
            .expect("dry run requests lock")
            .push(request.into_inner());
        Ok(tonic::Response::new(self.dry_run_reply.clone()))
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

// Use the same captured request/response fixtures for unified skill RPCs.
macro_rules! recording_skill_control {
    (forward { $( $name:ident($request:ident) -> $reply:ident; )* }
     unsupported { $( $other:ident($other_request:ident) -> $other_reply:ident; )* }) => {
        #[tonic::async_trait]
        impl SkillControl for RecordingExtensionControl {
            async fn get_skill_usage(
                &self,
                request: tonic::Request<wire::GetSkillUsageRequest>,
            ) -> Result<tonic::Response<wire::GetSkillUsageReply>, tonic::Status> {
                let request = request.into_inner();
                let plan = request.daily_plan.ok_or_else(|| {
                    tonic::Status::unimplemented("outside fixture coverage")
                })?;
                assert!(request.session_id.is_none());
                assert_eq!(request.page_size, 0);
                assert!(request.page_token.is_none());
                assert!(!request.refresh);
                let reply = ExtensionControl::preview_skill_daily_plan(
                    self,
                    tonic::Request::new(wire::PreviewSkillDailyPlanRequest {
                        workspace_id: request.workspace_id.unwrap_or_default(),
                        focus_skill_name: plan.focus_skill_name,
                        prompt_preview: plan.prompt_preview,
                        active_skill_names: plan.active_skill_names,
                        limit: plan.limit,
                    }),
                )
                .await?
                .into_inner();
                Ok(tonic::Response::new(wire::GetSkillUsageReply {
                    snapshot: None,
                    daily_plan: reply.snapshot,
                }))
            }
            $(
                async fn $name(
                    &self,
                    request: tonic::Request<wire::$request>,
                ) -> Result<tonic::Response<wire::$reply>, tonic::Status> {
                    ExtensionControl::$name(self, request).await
                }
            )*
            $(
                async fn $other(
                    &self,
                    _request: tonic::Request<wire::$other_request>,
                ) -> Result<tonic::Response<wire::$other_reply>, tonic::Status> {
                    Err(tonic::Status::unimplemented("outside fixture coverage"))
                }
            )*
        }
    };
}

recording_skill_control! {
    forward {
        list_skill_catalog(ListSkillCatalogRequest) -> ListSkillCatalogReply;
        explain_skill_catalog(ExplainSkillCatalogRequest) -> ExplainSkillCatalogReply;
        recommend_skills(RecommendSkillsRequest) -> RecommendSkillsReply;
        create_skill_package(CreateSkillPackageRequest) -> CreateSkillPackageReply;
        check_skill_package(CheckSkillPackageRequest) -> CheckSkillPackageReply;
        dry_run_skill_package(DryRunSkillPackageRequest) -> DryRunSkillPackageReply;
        record_explicit_skill_feedback(RecordExplicitSkillFeedbackRequest) -> RecordExplicitSkillFeedbackReply;
        get_skill_effectiveness_feedback(GetSkillEffectivenessFeedbackRequest) -> GetSkillEffectivenessFeedbackReply;
    }
    unsupported {
        list_skill_packages(ListSkillPackagesRequest) -> ListSkillPackagesReply;
        inspect_skill_package(InspectSkillPackageRequest) -> InspectSkillPackageReply;
        view_skill_package_file(ViewSkillPackageFileRequest) -> ViewSkillPackageFileReply;
        set_skill_package_state(SetSkillPackageStateRequest) -> SetSkillPackageStateReply;
        explain_skill_package(ExplainSkillPackageRequest) -> ExplainSkillPackageReply;
        prepare_skill_use(PrepareSkillUseRequest) -> PrepareSkillUseReply;
        confirm_skill_use(ConfirmSkillUseRequest) -> ConfirmSkillUseReply;
        preview_skill_for_session(PreviewSkillForSessionRequest) -> PreviewSkillForSessionReply;
        resolve_skill_attachment_proposal(ResolveSkillAttachmentProposalRequest) -> ResolveSkillAttachmentProposalReply;
        attach_session_skill(AttachSessionSkillRequest) -> AttachSessionSkillReply;
        detach_session_skill(DetachSessionSkillRequest) -> DetachSessionSkillReply;
        get_session_skill_state(GetSessionSkillStateRequest) -> GetSessionSkillStateReply;
        list_skill_candidates(ListSkillCandidatesRequest) -> ListSkillCandidatesReply;
        get_skill_candidate(GetSkillCandidateRequest) -> GetSkillCandidateReply;
        review_skill_candidate(ReviewSkillCandidateRequest) -> ReviewSkillCandidateReply;
        import_skill_candidate(ImportSkillCandidateRequest) -> ImportSkillCandidateReply;
        import_skill_package(ImportSkillPackageRequest) -> ImportSkillPackageReply;
        export_skill_package(ExportSkillPackageRequest) -> ExportSkillPackageReply;
        list_skill_registry_entries(ListSkillRegistryEntriesRequest) -> ListSkillRegistryEntriesReply;
        activate_skill_version(ActivateSkillVersionRequest) -> SkillRegistryEntryReply;
        disable_skill_registry_entry(DisableSkillRegistryEntryRequest) -> SkillRegistryEntryReply;
        retire_skill_registry_entry(RetireSkillRegistryEntryRequest) -> SkillRegistryEntryReply;
        rollback_skill_registry_entry(RollbackSkillRegistryEntryRequest) -> SkillRegistryEntryReply;
    }
}

struct RecordingExtensionControlServer {
    legacy_write_count: Arc<std::sync::atomic::AtomicUsize>,
    endpoint: String,
    list_refresh_values: Arc<Mutex<Vec<bool>>>,
    explain_refresh_values: Arc<Mutex<Vec<bool>>>,
    recommend_requests: Arc<Mutex<Vec<RecommendSkillsRequest>>>,
    daily_plan_requests: Arc<Mutex<Vec<PreviewSkillDailyPlanRequest>>>,
    create_requests: Arc<Mutex<Vec<CreateSkillPackageRequest>>>,
    check_requests: Arc<Mutex<Vec<CheckSkillPackageRequest>>>,
    dry_run_requests: Arc<Mutex<Vec<DryRunSkillPackageRequest>>>,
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

    fn daily_plan_requests(&self) -> Vec<PreviewSkillDailyPlanRequest> {
        self.daily_plan_requests
            .lock()
            .expect("daily plan request lock")
            .clone()
    }

    fn create_requests(&self) -> Vec<CreateSkillPackageRequest> {
        self.create_requests
            .lock()
            .expect("create requests lock")
            .clone()
    }

    fn check_requests(&self) -> Vec<CheckSkillPackageRequest> {
        self.check_requests
            .lock()
            .expect("check requests lock")
            .clone()
    }

    fn dry_run_requests(&self) -> Vec<DryRunSkillPackageRequest> {
        self.dry_run_requests
            .lock()
            .expect("dry run requests lock")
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
    start_recording_skill_services(
        recommend_reply,
        CreateSkillPackageReply {
            snapshot: Some(skill_authoring_create_snapshot_fixture()),
        },
        CheckSkillPackageReply {
            snapshot: Some(skill_authoring_check_snapshot_fixture()),
        },
        DryRunSkillPackageReply {
            snapshot: Some(skill_authoring_dry_run_snapshot_fixture(
                "skill.authoring.simulation.attachable",
            )),
        },
        PreviewSkillDailyPlanReply {
            snapshot: Some(skill_daily_plan_snapshot_fixture()),
        },
        true,
    )
    .await
}

async fn start_recording_extension_control_with_authoring_replies(
    create_reply: CreateSkillPackageReply,
    check_reply: CheckSkillPackageReply,
    dry_run_reply: DryRunSkillPackageReply,
) -> RecordingExtensionControlServer {
    start_recording_skill_services(
        RecommendSkillsReply {
            snapshot: Some(skill_recommendation_snapshot_fixture()),
        },
        create_reply,
        check_reply,
        dry_run_reply,
        PreviewSkillDailyPlanReply {
            snapshot: Some(skill_daily_plan_snapshot_fixture()),
        },
        true,
    )
    .await
}

async fn start_recording_extension_control_with_daily_plan_reply(
    daily_plan_reply: PreviewSkillDailyPlanReply,
) -> RecordingExtensionControlServer {
    start_recording_skill_services(
        RecommendSkillsReply {
            snapshot: Some(skill_recommendation_snapshot_fixture()),
        },
        CreateSkillPackageReply {
            snapshot: Some(skill_authoring_create_snapshot_fixture()),
        },
        CheckSkillPackageReply {
            snapshot: Some(skill_authoring_check_snapshot_fixture()),
        },
        DryRunSkillPackageReply {
            snapshot: Some(skill_authoring_dry_run_snapshot_fixture(
                "skill.authoring.simulation.attachable",
            )),
        },
        daily_plan_reply,
        true,
    )
    .await
}
async fn start_recording_skill_services(
    recommend_reply: RecommendSkillsReply,
    create_reply: CreateSkillPackageReply,
    check_reply: CheckSkillPackageReply,
    dry_run_reply: DryRunSkillPackageReply,
    daily_plan_reply: PreviewSkillDailyPlanReply,
    unified: bool,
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
    let daily_plan_requests = Arc::new(Mutex::new(Vec::new()));
    let create_requests = Arc::new(Mutex::new(Vec::new()));
    let check_requests = Arc::new(Mutex::new(Vec::new()));
    let dry_run_requests = Arc::new(Mutex::new(Vec::new()));
    let legacy_write_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let catalog_reply = Arc::new(Mutex::new(ListSkillCatalogReply {
        projection: Some(skill_catalog_projection_fixture()),
    }));
    let service = RecordingExtensionControl {
        catalog_reply: catalog_reply.clone(),
        legacy_write_count: Arc::clone(&legacy_write_count),
        list_refresh_values: Arc::clone(&list_refresh_values),
        explain_refresh_values: Arc::clone(&explain_refresh_values),
        recommend_requests: Arc::clone(&recommend_requests),
        daily_plan_requests: Arc::clone(&daily_plan_requests),
        recommend_reply,
        daily_plan_reply,
        create_reply,
        check_reply,
        dry_run_reply,
        create_requests: Arc::clone(&create_requests),
        check_requests: Arc::clone(&check_requests),
        dry_run_requests: Arc::clone(&dry_run_requests),
    };
    let task = tokio::spawn(async move {
        let unified_service = unified.then(|| SkillControlServer::new(service.clone()));
        Server::builder()
            .add_optional_service(unified_service)
            .add_service(ExtensionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .expect("recording extension control server");
    });

    RecordingExtensionControlServer {
        legacy_write_count,
        endpoint,
        list_refresh_values,
        explain_refresh_values,
        recommend_requests,
        daily_plan_requests,
        create_requests,
        check_requests,
        dry_run_requests,
        _task: task,
    }
}

fn skill_authoring_check_snapshot_fixture() -> zen_agent_proto::control::SkillAuthoringCheckSnapshot
{
    zen_agent_proto::control::SkillAuthoringCheckSnapshot {
        workspace_id: "workspace".to_owned(),
        stable_name: "skill.demo".to_owned(),
        catalog_fingerprint: "fingerprint".to_owned(),
        posture: "skill.authoring.check.warning".to_owned(),
        issues: vec![zen_agent_proto::control::SkillAuthoringIssueSnapshot {
            severity: "warning".to_owned(),
            code: "skill.catalog.scan_warning".to_owned(),
            source_kind: "package".to_owned(),
            relative_source_path: Some("SKILL.md".to_owned()),
            line: None,
            column: None,
            message: "warning".to_owned(),
            next_action: "skill.catalog.inspect_diagnostics".to_owned(),
        }],
        counts: Some(zen_agent_proto::control::SkillAuthoringIssueCounts {
            errors: 0,
            warnings: 1,
            infos: 0,
        }),
        next_action: "skill.catalog.inspect_diagnostics".to_owned(),
    }
}

fn skill_authoring_create_snapshot_fixture(
) -> zen_agent_proto::control::SkillAuthoringCreateSnapshot {
    zen_agent_proto::control::SkillAuthoringCreateSnapshot {
        workspace_id: "workspace".to_owned(),
        stable_name: "skill.demo".to_owned(),
        relative_package_path: "skills/demo".to_owned(),
        posture: "skill.authoring.created_but_validation_failed".to_owned(),
        check: Some(skill_authoring_check_snapshot_fixture()),
        failure_reason: Some("skill.authoring.write_check_degraded".to_owned()),
        next_action: "skill.catalog.inspect_diagnostics".to_owned(),
    }
}

fn skill_authoring_dry_run_snapshot_fixture(
    simulation_posture: &str,
) -> zen_agent_proto::control::SkillAuthoringDryRunSnapshot {
    zen_agent_proto::control::SkillAuthoringDryRunSnapshot {
        check: Some(skill_authoring_check_snapshot_fixture()),
        simulation_posture: simulation_posture.to_owned(),
        attachment_reasons: vec!["skill.catalog.active_version_ready".to_owned()],
        blocks: vec![
            zen_agent_proto::control::SkillAuthoringBlockSummarySnapshot {
                title: "Demo".to_owned(),
                estimated_bytes: 4,
                included: true,
                reason: None,
            },
        ],
        rendered_preview: "Demo".to_owned(),
        rendered_digest: "sha256:demo".to_owned(),
        estimated_bytes: 4,
        estimated_tokens: 1,
        limit_bytes: 16384,
        budget_posture: "skill.authoring.budget.within_limit".to_owned(),
        requirements: vec![
            zen_agent_proto::control::SkillAuthoringRequirementSnapshot {
                kind: "skill.authoring.requirement.tool".to_owned(),
                name: "demo.tool".to_owned(),
                available: true,
            },
        ],
        would_require: vec![
            zen_agent_proto::control::SkillAuthoringWouldRequireSnapshot {
                kind: "future.would_require".to_owned(),
                reason: "skill.catalog.active_version_ready".to_owned(),
            },
        ],
        side_effects: "skill.authoring.side_effects.none".to_owned(),
    }
}
fn skill_catalog_scope_fixture() -> SkillCatalogScopeMetadata {
    SkillCatalogScopeMetadata {
        workspace_id: "workspace".to_owned(),
        source_roots: Vec::new(),
        readiness_revision: "revision".to_owned(),
    }
}

fn skill_effectiveness_feedback_fixture(
) -> zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot {
    zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot {
        stable_skill_name: "skill.demo".to_owned(),
        lifecycle_version_id: Some("version-1".to_owned()),
        generated_at: "2026-07-13T12:00:00Z".to_owned(),
        sample_count: 3,
        recommended_count: 3,
        selected_count: 2,
        attached_count: 2,
        skipped_reason_histogram: Vec::new(),
        succeeded_outcome_count: 1,
        failed_outcome_count: 0,
        helpful_count: 2,
        unhelpful_count: 0,
        needs_review_count: 0,
        posture: "skill.feedback.future_posture".to_owned(),
        reason_codes: vec!["skill.feedback.future_reason".to_owned()],
        next_action: "skill.feedback.future_action".to_owned(),
        latest_positive_evidence: vec![zen_agent_proto::control::SkillFeedbackEvidence {
            occurred_at: "2026-07-13T11:00:00Z".to_owned(),
            signal_kind: "skill.feedback.operator_helpful".to_owned(),
            reason_code: None,
            session_id: Some("session-1".to_owned()),
            task_id: Some("task-1".to_owned()),
        }],
        latest_negative_evidence: Vec::new(),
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
            feedback: None,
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

fn skill_daily_plan_snapshot_fixture() -> SkillDailyPlanSnapshot {
    SkillDailyPlanSnapshot {
        mode: "future.mode".to_owned(),
        catalog_generated_at: "2026-07-12T00:00:00Z".to_owned(),
        generated_at: "2026-07-12T00:01:00Z".to_owned(),
        active_skill_names: vec!["skill.z".to_owned(), "skill.a".to_owned()],
        items: vec![
            SkillDailyActionItem {
                stable_name: "skill.z".to_owned(),
                display_name: "Zed".to_owned(),
                availability: "future.availability".to_owned(),
                recommendation_posture: Some("future.posture".to_owned()),
                recommendation_score: Some(77),
                reason_codes: vec!["future.reason".to_owned()],
                next_action: "future.action".to_owned(),
                command_hint: Some("/skill skill.z".to_owned()),
                requires_confirmation: true,
                is_directly_usable: false,
                human_summary: "Use zed carefully.".to_owned(),
                effectiveness: None,
            },
            SkillDailyActionItem {
                stable_name: "skill.a".to_owned(),
                display_name: "Alpha".to_owned(),
                availability: "skill.catalog.ready".to_owned(),
                recommendation_posture: None,
                recommendation_score: None,
                reason_codes: vec!["skill.catalog.active_version_ready".to_owned()],
                next_action: "skill.catalog.use_active_version".to_owned(),
                command_hint: None,
                requires_confirmation: false,
                is_directly_usable: true,
                human_summary: "Alpha is ready.".to_owned(),
                effectiveness: None,
            },
        ],
        unknown_active_skill_names: vec![
            "skill.unknown.z".to_owned(),
            "skill.unknown.a".to_owned(),
        ],
        next_action: Some("future.snapshot_action".to_owned()),
        human_summary: "Daily plan summary.".to_owned(),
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
            effectiveness: None,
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

#[tokio::test]
async fn daily_skill_old_server_returns_unimplemented_without_fallback_write() {
    let server = start_recording_skill_services(
        RecommendSkillsReply::default(),
        CreateSkillPackageReply::default(),
        CheckSkillPackageReply::default(),
        DryRunSkillPackageReply::default(),
        PreviewSkillDailyPlanReply::default(),
        false,
    )
    .await;
    let error = zen_agent_client::prepare_skill_use(
        server.endpoint.clone(),
        zen_agent_client::PrepareSkillUseRequest {
            session_id: "session".into(),
            skill_name: "skill.safe".into(),
            operator_source: "operator_cli".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, zen_agent_client::ClientError::RpcFailed { code, .. } if code == "UNIMPLEMENTED")
    );
    let error = zen_agent_client::confirm_skill_use(
        server.endpoint.clone(),
        zen_agent_client::ConfirmSkillUseRequest {
            session_id: "session".into(),
            skill_name: "skill.safe".into(),
            proposal_id: "proposal".into(),
            expected_revision: 0,
            operator_source: "operator_cli".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, zen_agent_client::ClientError::RpcFailed { code, .. } if code == "UNIMPLEMENTED")
    );
    let error = zen_agent_client::get_session_skill_usage(
        server.endpoint.clone(),
        zen_agent_client::GetSessionSkillUsageRequest {
            session_id: "session".into(),
            page_size: 100,
            page_token: None,
            refresh: false,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, zen_agent_client::ClientError::RpcFailed { code, .. } if code == "UNIMPLEMENTED")
    );
    assert_eq!(
        server
            .legacy_write_count
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}
