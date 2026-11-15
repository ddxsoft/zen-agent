//! Retained storage only: no OIDC verifier or tuple-to-user mapping.
use super::sqlite::*;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{document_delivery::*, mobile_access::*, SessionId, UserId};
use zen_agent_ports::{
    document_delivery::DocumentExportStorePort,
    mobile_access::{TeamAccessStorePort, TeamStoredResource, TeamStoredResourceKind},
    SessionStorePort,
};
impl SqliteAccessStore {
    async fn migration_blocked(&self)->AccessResult<bool> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_data_migration_barrier WHERE active=1)").fetch_one(&self.pool).await.map_err(db_error)
    }
    /// Real file bytes are the PDF/PNG blobs. Receipt/artifact/output JSON stays in
    /// its existing metadata tables and is never guessed into a file attachment.
    pub async fn owned_document_files(
        &self,
        owner: &UserId,
    ) -> AccessResult<Vec<LegacyDocumentFile>> {
        if self.migration_blocked().await? {return Err(db_error("migration_pending"));}
        if *owner == UserId::local_single_user() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query("SELECT e.*,o.session_id FROM document_exports e JOIN outputs o ON o.output_id=e.output_id AND o.owner=e.owner AND o.user_id=e.user_id WHERE e.user_id=? AND e.phase='ready' ORDER BY e.seq")
            .bind(owner.0.to_string()).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut files = Vec::new();
        for row in rows {
            let r: DocumentExportRecord = decode(row.get("body"))?;
            let r = super::document_exports::record(&row, &r.owner)?;
            if owner_key(&r.owner) != row.get::<String, _>("owner") {
                return Err(AccessError::invalid_result());
            }
            let session_id =
                SessionId(uuid::Uuid::parse_str(row.get("session_id")).map_err(db_error)?);
            for (index, file) in r
                .manifest
                .as_ref()
                .ok_or_else(AccessError::invalid_result)?
                .files
                .iter()
                .enumerate()
            {
                files.push(LegacyDocumentFile {
                    legacy: zen_agent_domain::LegacyWorkspaceFile {
                        source_id: self.workspace_source_id.clone(),
                        export_id: r.export_id.clone(),
                        kind: if index == 0 {
                            DocumentBlobKind::Pdf
                        } else {
                            DocumentBlobKind::PagePng
                        },
                        page: index as u16,
                    },
                    session_id: session_id.clone(),
                    sha256: file.sha256.clone(),
                    size: file.bytes,
                });
            }
        }
        Ok(files)
    }
    /// Maintenance composition only. A canonical non-local Session owner is the evidence;
    /// artifacts have no Session provenance and remain NULL until a separate verified claim.
    pub async fn backfill_team_ownership(
        &self,
        runtime: &crate::SqliteRuntimeStateStore,
    ) -> AccessResult<()> {
        if self.migration_blocked().await? {return Err(db_error("migration_pending"));}
        let sessions: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT session_id FROM outputs WHERE user_id IS NULL")
                .fetch_all(&self.pool)
                .await
                .map_err(db_error)?;
        let mut tx = self.transaction().await?;
        for id in sessions {
            let Ok(uuid) = uuid::Uuid::parse_str(&id) else {
                continue;
            };
            if let Some(session) = runtime
                .get_session(&SessionId(uuid))
                .await
                .map_err(db_error)?
            {
                if session.owner_id == UserId::local_single_user() {
                    continue;
                }
                sqlx::query("UPDATE outputs SET user_id=? WHERE session_id=? AND user_id IS NULL")
                    .bind(session.owner_id.0.to_string())
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_error)?;
            }
        }
        sqlx::query("UPDATE document_exports SET user_id=(SELECT o.user_id FROM outputs o WHERE o.output_id=document_exports.output_id AND o.owner=document_exports.owner) WHERE user_id IS NULL").execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
}

pub struct LegacyDocumentFile {
    pub legacy: zen_agent_domain::LegacyWorkspaceFile,
    pub session_id: SessionId,
    pub sha256: String,
    pub size: u64,
}
#[async_trait]
impl TeamAccessStorePort for SqliteAccessStore {
    async fn team_resource(
        &self,
        owner: &UserId,
        kind: TeamStoredResourceKind,
        id: &str,
    ) -> AccessResult<Option<TeamStoredResource>> {
        if self.migration_blocked().await? {return Ok(None);}
        if *owner == UserId::local_single_user() {
            return Ok(None);
        }
        let sql = match kind {
            TeamStoredResourceKind::Artifact => "SELECT a.body,a.owner,NULL AS session_id FROM artifacts a WHERE a.user_id=? AND a.id=?",
            TeamStoredResourceKind::Output => "SELECT o.body,o.owner,o.session_id FROM outputs o WHERE o.user_id=? AND o.output_id=?",
            TeamStoredResourceKind::DocumentExport => "SELECT e.*,o.session_id FROM document_exports e JOIN outputs o ON o.output_id=e.output_id AND o.owner=e.owner AND o.user_id=e.user_id WHERE e.user_id=? AND e.export_id=?",
        };
        let Some(row) = sqlx::query(sql)
            .bind(owner.0.to_string())
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
        else {
            return Ok(None);
        };
        let mut payload = match kind {
            TeamStoredResourceKind::Artifact => {
                let a: Artifact = decode(row.get("body"))?;
                if a.id != id || owner_key(&a.owner) != row.get::<String, _>("owner") {
                    return Err(AccessError::invalid_result());
                }
                serde_json::to_value(a).map_err(db_error)?
            }
            TeamStoredResourceKind::Output => {
                let o = OutputRecord::from_storage(parse_json_strict(row.get("body"))?)?;
                if o.output_id != id
                    || o.session_id != row.get::<String, _>("session_id")
                    || owner_key(&o.owner) != row.get::<String, _>("owner")
                {
                    return Err(AccessError::invalid_result());
                }
                serde_json::to_value(o).map_err(db_error)?
            }
            TeamStoredResourceKind::DocumentExport => {
                let r: DocumentExportRecord = decode(row.get("body"))?;
                let r = super::document_exports::record(&row, &r.owner)?;
                if owner_key(&r.owner) != row.get::<String, _>("owner") {
                    return Err(AccessError::invalid_result());
                }
                serde_json::to_value(r).map_err(db_error)?
            }
        };
        let session_id = row
            .get::<Option<String>, _>("session_id")
            .map(|s| uuid::Uuid::parse_str(&s).map(SessionId).map_err(db_error))
            .transpose()?;
        if let Some(object) = payload.as_object_mut() {
            object.remove("owner");
            object.insert("owner_id".into(), serde_json::json!(owner.0.to_string()));
        }
        Ok(Some(TeamStoredResource {
            session_id,
            payload,
        }))
    }
    async fn team_document_blob(
        &self,
        owner: &UserId,
        id: &str,
        kind: DocumentBlobKind,
        page: u16,
    ) -> AccessResult<Vec<u8>> {
        // Reuse the existing ready/manifest/hash/byte-count checks after the SQL UserId gate.
        let Some(_) = self
            .team_resource(owner, TeamStoredResourceKind::DocumentExport, id)
            .await?
        else {
            return Err(AccessError::not_found());
        };
        let row = sqlx::query("SELECT e.body FROM document_exports e JOIN outputs o ON o.output_id=e.output_id AND o.owner=e.owner AND o.user_id=e.user_id WHERE e.user_id=? AND e.export_id=?").bind(owner.0.to_string()).bind(id).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or_else(AccessError::not_found)?;
        let r: DocumentExportRecord = decode(row.get("body"))?;
        self.blob(&r.owner, id, kind, page).await
    }
}
