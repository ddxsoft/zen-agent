use anyhow::Result;
use sha2::Digest;
use std::sync::Arc;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    team_resources::TeamResourceService, workspace::WorkspaceService, RuntimeBuilder,
};
use zen_agent_domain::*;
use zen_agent_ports::{SessionListQuery, TaskStorePort, TeamIdentityStorePort};

#[tokio::test]
async fn private_resources_are_scoped_before_pagination_and_mutation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("runtime.db").display()).replace('\\', "/");
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &temp.path().join("runtime.db"),
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let mut actors = vec![];
    for (name, role) in [
        ("A", OrgRole::Member),
        ("B", OrgRole::Member),
        ("Admin", OrgRole::Admin),
    ] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    let (a, b, admin) = (&actors[0], &actors[1], &actors[2]);
    let workspaces = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let sa = workspaces.create_session(a, None, None).await?;
    let sb = workspaces.create_session(b, None, None).await?;
    let resources = TeamResourceService::new(store.clone());
    let task = store
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id: sb.session_id.clone(),
            turn_id: "turn-b".into(),
            workspace_id: sb.workspace_id.clone(),
            input_text: "B private input".into(),
            lifecycle_state: TaskLifecycleState::Queued,
            created_at: time::OffsetDateTime::now_utc(),
            updated_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    for actor in [a, admin] {
        assert!(resources
            .get_session(actor, &sb.session_id)
            .await?
            .is_none());
        assert!(resources
            .get_workspace(actor, &WorkspaceId(sb.workspace_id.clone()))
            .await?
            .is_none());
        assert!(resources.events(actor, &sb.session_id, 0, 1).await.is_err());
        assert!(resources.get_task(actor, &task.task_id).await?.is_none());
        assert!(resources.list_tasks(actor, 1).await?.is_empty());
    }
    assert_eq!(
        resources
            .get_session(b, &sb.session_id)
            .await?
            .unwrap()
            .owner_id,
        b.user_id()
    );
    assert!(!resources.events(b, &sb.session_id, 0, 1).await?.is_empty());
    let list = resources
        .list_sessions(
            a,
            SessionListQuery {
                limit: 1,
                status_filter: None,
            },
            None,
        )
        .await?;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].session_id, sa.session_id);
    assert!(resources
        .list_sessions(
            a,
            SessionListQuery {
                limit: 1,
                status_filter: None
            },
            Some(&sa.session_id)
        )
        .await?
        .is_empty());
    assert!(resources.require_admin(a).await.is_err());
    resources.require_admin(admin).await?;
    let app = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/policies/team-risk-policy.toml"))
        .with_database_url(url)
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(temp.path().join("users"))
        .with_session_workspace(Arc::new(workspaces))
        .build()
        .await?;
    for actor in [a, admin] {
        assert!(resources
            .cancel_task(actor, &app, &task.task_id, "deny")
            .await
            .is_err());
    }
    assert_eq!(
        store
            .get_task(&task.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        TaskLifecycleState::Queued
    );
    resources
        .cancel_task(b, &app, &task.task_id, "own cancellation")
        .await?;
    assert_eq!(
        store
            .get_task(&task.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        TaskLifecycleState::Canceled
    );
    // The global mutation must enforce Admin in the app even without a gRPC wrapper.
    assert!(app
        .channel()
        .set_channel_enabled_for_actor(a, "missing", true)
        .await
        .unwrap_err()
        .to_string()
        .contains("team.admin.required"));
    assert!(app
        .channel()
        .enable_channel_by_adapter_id("missing")
        .await
        .unwrap_err()
        .to_string()
        .contains("team.actor.required"));
    assert!(!app
        .channel()
        .set_channel_enabled_for_actor(admin, "missing", true)
        .await
        .unwrap_err()
        .to_string()
        .contains("team.admin.required"));
    retained_resources(
        &temp,
        store.clone(),
        &resources,
        a,
        b,
        admin,
        &sb.session_id,
    )
    .await?;
    store.set_user_enabled(&b.user_id(), false).await?;
    assert!(resources.get_session(b, &sb.session_id).await.is_err());
    Ok(())
}

#[allow(dead_code)]
#[path = "../../zen-agent-adapters/tests/support/document_bundle.rs"]
mod bundle;
async fn retained_resources(
    temp: &tempfile::TempDir,
    store: Arc<SqliteRuntimeStateStore>,
    resources: &TeamResourceService<SqliteRuntimeStateStore>,
    a: &ActorContext,
    b: &ActorContext,
    admin: &ActorContext,
    session: &SessionId,
) -> Result<()> {
    use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
    use zen_agent_domain::{document_delivery::*, mobile_access::*};
    use zen_agent_ports::{
        document_delivery::DocumentExportStorePort,
        mobile_access::{AccessStorePort, TeamStoredResourceKind as Kind},
        mobile_outputs::OutputStorePort,
    };
    let path = temp.path().join("access.db");
    let access = SqliteAccessStore::connect(&path).await?;
    let source = bundle::original();
    access
        .bind_session(&source.owner, &session.0.to_string(), None)
        .await?;
    let OutputClaim::Created(mut output) = access
        .claim_output(
            &source.owner,
            &session.0.to_string(),
            &source.command,
            &source.frozen,
            &source.preset_digest,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await?
    else {
        panic!("expected new output")
    };
    output = access
        .cas_output(
            &output.owner,
            &output.output_id,
            output.record_revision,
            &OutputUpdate::phase(OutputPhase::Generating),
        )
        .await?;
    let mut update = OutputUpdate::phase(OutputPhase::Validating);
    update.generation_result = source.generation_result.clone();
    output = access
        .cas_output(
            &output.owner,
            &output.output_id,
            output.record_revision,
            &update,
        )
        .await?;
    let validated = ValidatedOutput::new(
        &source.frozen,
        source.generation_result.unwrap(),
        source.validation_result.unwrap(),
        source.document.unwrap(),
    )?;
    output = OutputStorePort::commit_ready(
        &access,
        &output.owner,
        &output.output_id,
        output.record_revision,
        &validated,
    )
    .await?;
    let command = DocumentExportCommand {
        client_export_id: uuid::Uuid::new_v4().to_string(),
        format: "pdf".into(),
        layout_id: "report-a4-v1".into(),
    };
    let input = bundle::input(&output);
    let DocumentExportClaim::Created(mut export) = access
        .claim(&output.owner, &output, &command, &input)
        .await?
    else {
        panic!("expected new export")
    };
    for phase in [
        DocumentExportPhase::Exporting,
        DocumentExportPhase::Rendering,
    ] {
        let update = DocumentExportUpdate {
            stage_result: None,
            phase,
            execution_epoch: export.execution_epoch,
            cancel_requested: false,
            execution_blocked: true,
            approval: None,
            error_code: None,
        };
        export = access
            .transition(
                &export.owner,
                &export.export_id,
                export.record_revision,
                &update,
            )
            .await?;
    }
    let bytes = bundle::bundle(&input);
    export = DocumentExportStorePort::commit_ready(
        &access,
        &export.owner,
        &export.export_id,
        export.record_revision,
        &bytes,
    )
    .await?;
    assert!(resources
        .stored_resource(b, &access, Kind::Output, &output.output_id)
        .await?
        .is_none());
    access.backfill_team_ownership(&store).await?;
    for (kind, id) in [
        (Kind::Output, output.output_id.as_str()),
        (Kind::DocumentExport, export.export_id.as_str()),
    ] {
        assert!(resources
            .stored_resource(b, &access, kind, id)
            .await?
            .is_some());
        for other in [a, admin] {
            assert!(resources
                .stored_resource(other, &access, kind, id)
                .await?
                .is_none());
        }
    }
    assert_eq!(
        resources
            .document_blob(b, &access, &export.export_id, DocumentBlobKind::Pdf, 0)
            .await?
            .as_slice(),
        bytes.pdf().as_slice()
    );
    for other in [a, admin] {
        assert!(resources
            .document_blob(other, &access, &export.export_id, DocumentBlobKind::Pdf, 0)
            .await
            .is_err());
    }
    let pool =
        sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()).replace('\\', "/"))
            .await?;
    let artifact = Artifact {
        id: "artifact-b".into(),
        owner: output.owner.clone(),
        source_result_id: "receipt-b".into(),
        binding_id: "fixture".into(),
        title: None,
        content: VerifiedToolResult {
            payload: serde_json::json!({"private":"B"}),
            schema_digest: "digest".into(),
            binding_revision: "1".into(),
            mcp_bytes: 1,
            executor_bytes: 1,
        },
        input_digest: "input".into(),
        created_at: time::OffsetDateTime::now_utc(),
    };
    let hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&artifact.owner)?)
    );
    sqlx::query(
        "INSERT INTO artifacts(owner,id,source_result_id,kind,body) VALUES(?,?,?,'fixture',?)",
    )
    .bind(&hash)
    .bind(&artifact.id)
    .bind(&artifact.source_result_id)
    .bind(serde_json::to_string(&artifact)?)
    .execute(&pool)
    .await?;
    access.backfill_team_ownership(&store).await?;
    assert!(resources
        .stored_resource(b, &access, Kind::Artifact, &artifact.id)
        .await?
        .is_none());
    // A controlled verified claim is represented directly in the fixture, never inferred from a hash.
    sqlx::query("UPDATE artifacts SET user_id=? WHERE id=?")
        .bind(b.user_id().0.to_string())
        .bind(&artifact.id)
        .execute(&pool)
        .await?;
    assert!(resources
        .stored_resource(b, &access, Kind::Artifact, &artifact.id)
        .await?
        .is_some());
    for other in [a, admin] {
        assert!(resources
            .stored_resource(other, &access, Kind::Artifact, &artifact.id)
            .await?
            .is_none());
    }
    sqlx::query("UPDATE document_export_blobs SET bytes=X'00' WHERE export_id=?")
        .bind(&export.export_id)
        .execute(&pool)
        .await?;
    assert!(resources
        .document_blob(b, &access, &export.export_id, DocumentBlobKind::Pdf, 0)
        .await
        .is_err());
    pool.close().await;
    Ok(())
}
