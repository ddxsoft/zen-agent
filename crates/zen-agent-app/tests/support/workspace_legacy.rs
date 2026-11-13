//! A retained, ready document with real validated bytes; ownership starts unknown.
#[allow(dead_code)]
#[path = "../../../zen-agent-adapters/tests/support/document_bundle.rs"]
mod bundle_fixture;
use anyhow::Result;
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};
use std::path::Path;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_domain::document_delivery::*;

pub async fn seed(
    path: &Path,
    session: &str,
) -> Result<(
    SqliteAccessStore,
    SqlitePool,
    DocumentExportRecord,
    DocumentBundle,
)> {
    let access = SqliteAccessStore::connect(path).await?;
    // Seed an existing storage fixture, including its old foreign-key provenance.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .foreign_keys(false),
        )
        .await?;
    let mut output = bundle_fixture::original();
    output.session_id = session.to_owned();
    let owner = document_sha256(&serde_json::to_vec(&output.owner)?);
    sqlx::query("INSERT INTO outputs(owner,output_id,session_id,client_output_id,turn_id,intent_digest,record_revision,phase,body) VALUES(?,?,?,?,?,?,0,'ready',?)")
        .bind(&owner).bind(&output.output_id).bind(session).bind(uuid::Uuid::new_v4().to_string()).bind(uuid::Uuid::new_v4().to_string()).bind("fixture").bind(serde_json::to_string(&output)?).execute(&pool).await?;
    let input = bundle_fixture::input(&output);
    let bundle = bundle_fixture::bundle(&input);
    let command = DocumentExportCommand {
        client_export_id: uuid::Uuid::new_v4().to_string(),
        format: "pdf".into(),
        layout_id: "report-a4-v1".into(),
    };
    let now = time::OffsetDateTime::now_utc();
    let record = DocumentExportRecord {
        export_id: input.export_id.clone(),
        owner: output.owner.clone(),
        output_id: output.output_id.clone(),
        intent_digest: command.intent_digest(&output.output_id)?,
        command,
        execution_input_digest: input.digest()?,
        input,
        record_revision: 1,
        phase: DocumentExportPhase::Ready,
        generation_usage: None,
        export_status: DocumentStageStatus::Succeeded,
        render_status: DocumentStageStatus::Succeeded,
        pdf_sha256: Some(bundle.manifest().files[0].sha256.clone()),
        page_count: Some(1),
        manifest: Some(bundle.manifest().clone()),
        reserved_bytes: 0,
        cancel_requested: false,
        execution_blocked: false,
        execution_epoch: access.epoch(),
        approval: None,
        error_code: None,
        created_at: now,
        updated_at: now,
    };
    sqlx::query("INSERT INTO document_exports(export_id,owner,output_id,client_export_id,phase,record_revision,reserved_bytes,execution_blocked,updated_at,body) VALUES(?,?,?,?,'ready',1,0,0,?,?)")
        .bind(&record.export_id).bind(&owner).bind(&record.output_id).bind(&record.command.client_export_id).bind(now.unix_timestamp()).bind(serde_json::to_string(&record)?).execute(&pool).await?;
    for (index, bytes) in std::iter::once(bundle.pdf())
        .chain(bundle.pages().iter())
        .enumerate()
    {
        sqlx::query("INSERT INTO document_export_blobs(export_id,kind,page_no,sha256,bytes) VALUES(?,?,?,?,?)")
            .bind(&record.export_id).bind(if index == 0 { "pdf" } else { "page_png" }).bind(index as i64).bind(document_sha256(bytes)).bind(bytes).execute(&pool).await?;
    }
    Ok((access, pool, record, bundle))
}

#[allow(dead_code)]
pub async fn legacy_migration_resumes_and_keeps_unknown_owners_closed() -> Result<()> {
    use std::sync::Arc;
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_app::workspace::WorkspaceService;
    use zen_agent_domain::{ActorContext, ExecutionOrigin, OrgRole, TeamUser, UserId};
    use zen_agent_ports::TeamIdentityStorePort;
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("runtime.db").display()).replace('\\', "/");
    let runtime = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    runtime.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    let service = WorkspaceService::new(runtime.clone(), temp.path().join("users"))?;
    let session = service.create_session(&actor, None, None).await?;
    let (access, pool, record, bundle) = seed(
        &temp.path().join("access.db"),
        &session.session_id.0.to_string(),
    )
    .await?;
    assert_eq!(service.migrate_legacy_files(&actor, &access).await?, 0);
    assert!(service
        .read_legacy_document(&actor, &access, &record.export_id, DocumentBlobKind::Pdf, 0)
        .await
        .is_err());
    access.backfill_team_ownership(&runtime).await?;
    // A crash/corrupt second item leaves the first immutable copy installed. Retry
    // must reuse that item rather than creating duplicate bytes or quota usage.
    sqlx::query("UPDATE document_export_blobs SET bytes=? WHERE kind='page_png'")
        .bind(b"corrupt".as_slice())
        .execute(&pool)
        .await?;
    assert!(service.migrate_legacy_files(&actor, &access).await.is_err());
    sqlx::query("UPDATE document_export_blobs SET bytes=? WHERE kind='page_png'")
        .bind(&bundle.pages()[0])
        .execute(&pool)
        .await?;
    assert_eq!(service.migrate_legacy_files(&actor, &access).await?, 1);
    assert_eq!(service.migrate_legacy_files(&actor, &access).await?, 0);
    sqlx::query("DELETE FROM document_export_blobs")
        .execute(&pool)
        .await?;
    assert_eq!(
        service
            .read_legacy_document(&actor, &access, &record.export_id, DocumentBlobKind::Pdf, 0)
            .await?,
        *bundle.pdf()
    );
    runtime.set_user_enabled(&user.user_id, false).await?;
    assert!(service
        .read_legacy_document(&actor, &access, &record.export_id, DocumentBlobKind::Pdf, 0)
        .await
        .is_err());
    Ok(())
}
