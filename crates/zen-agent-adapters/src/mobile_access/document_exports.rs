//! Claims, logical reservations and publication share one access database transaction.
use super::sqlite::*;
use async_trait::async_trait;
use sqlx::{Row, Sqlite, Transaction};
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::document_delivery::DocumentExportStorePort;

fn phase(p: DocumentExportPhase) -> &'static str {
    match p {
        DocumentExportPhase::Queued => "queued",
        DocumentExportPhase::AwaitingApproval => "awaiting_approval",
        DocumentExportPhase::Exporting => "exporting",
        DocumentExportPhase::Rendering => "rendering",
        DocumentExportPhase::Ready => "ready",
        DocumentExportPhase::Failed => "failed",
        DocumentExportPhase::Cancelled => "cancelled",
        DocumentExportPhase::Interrupted => "interrupted",
    }
}
pub(super) fn record(
    row: &sqlx::sqlite::SqliteRow,
    owner: &OwnerKey,
) -> AccessResult<DocumentExportRecord> {
    let r: DocumentExportRecord = decode(row.get("body"))?;
    if &r.owner != owner
        || row.get::<&str, _>("export_id") != r.export_id
        || row.get::<&str, _>("phase") != phase(r.phase)
        || row.get::<i64, _>("record_revision") < 0
        || row.get::<i64, _>("record_revision") as u64 != r.record_revision
        || row.get::<i64, _>("reserved_bytes") < 0
        || row.get::<i64, _>("reserved_bytes") as u64 != r.reserved_bytes
        || row.get::<bool, _>("execution_blocked") != r.execution_blocked
        || r.input.export_id != r.export_id
        || r.input.digest()? != r.execution_input_digest
    {
        return Err(AccessError::invalid_result());
    }
    if r.phase == DocumentExportPhase::Ready {
        let manifest = r
            .manifest
            .as_ref()
            .ok_or_else(AccessError::invalid_result)?;
        if manifest.export_id != r.export_id
            || manifest.input_sha256 != r.execution_input_digest
            || manifest.engine != r.input.engine
            || r.page_count != Some(manifest.page_count)
            || !(1..=20).contains(&manifest.page_count)
            || manifest.files.len() != usize::from(manifest.page_count) + 1
            || manifest.files.first().map(|f| f.sha256.as_str()) != r.pdf_sha256.as_deref()
            || r.execution_blocked
            || r.cancel_requested
            || r.reserved_bytes != 0
        {
            return Err(AccessError::invalid_result());
        }
    }
    Ok(r)
}
async fn load(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &OwnerKey,
    id: &str,
) -> AccessResult<DocumentExportRecord> {
    let row = sqlx::query("SELECT * FROM document_exports WHERE owner=? AND export_id=?")
        .bind(owner_key(owner))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or_else(AccessError::not_found)?;
    record(&row, owner)
}
async fn write(
    tx: &mut Transaction<'_, Sqlite>,
    r: &mut DocumentExportRecord,
    expected: u64,
) -> AccessResult<()> {
    r.record_revision = expected
        .checked_add(1)
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or_else(AccessError::invalid_result)?;
    let changed=sqlx::query("UPDATE document_exports SET phase=?,record_revision=?,reserved_bytes=?,execution_blocked=?,updated_at=?,body=? WHERE owner=? AND export_id=? AND record_revision=?")
        .bind(phase(r.phase)).bind(r.record_revision as i64).bind(r.reserved_bytes as i64).bind(r.execution_blocked).bind(r.updated_at.unix_timestamp()).bind(encode(r)?).bind(owner_key(&r.owner)).bind(&r.export_id).bind(expected as i64).execute(&mut **tx).await.map_err(db_error)?.rows_affected();
    if changed != 1 {
        return Err(AccessError::conflict());
    }
    Ok(())
}
async fn cleanup(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &OwnerKey,
    now: time::OffsetDateTime,
) -> AccessResult<()> {
    let key = format!("document_cleanup:{}", owner_key(owner));
    let last: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM access_metadata WHERE key=?")
        .bind(&key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?;
    let last = last
        .and_then(|s| String::from_utf8(s).ok())
        .and_then(|s| s.parse::<i64>().ok());
    if last.is_some_and(|last| now.unix_timestamp().saturating_sub(last) < 60) {
        return Ok(());
    }
    sqlx::query("DELETE FROM document_export_blobs WHERE export_id IN (SELECT export_id FROM document_exports e WHERE owner=? AND execution_blocked=0 AND phase IN ('failed','cancelled','interrupted') AND updated_at<? AND EXISTS(SELECT 1 FROM document_export_blobs b WHERE b.export_id=e.export_id) ORDER BY seq LIMIT 16)")
        .bind(owner_key(owner)).bind(now.unix_timestamp()-86400).execute(&mut **tx).await.map_err(db_error)?;
    sqlx::query("INSERT INTO access_metadata(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(key).bind(now.unix_timestamp().to_string().into_bytes()).execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}
fn stages(r: &mut DocumentExportRecord) {
    use DocumentExportPhase as P;
    use DocumentStageStatus as S;
    match r.phase {
        P::Queued | P::AwaitingApproval => {}
        P::Exporting => r.export_status = S::Running,
        P::Rendering => {
            r.export_status = S::Succeeded;
            r.render_status = S::Running;
        }
        P::Ready => {
            r.export_status = S::Succeeded;
            r.render_status = S::Succeeded;
        }
        P::Failed | P::Cancelled | P::Interrupted => {
            let s = match r.phase {
                P::Failed => S::Failed,
                P::Cancelled => S::Cancelled,
                _ => S::Interrupted,
            };
            if r.export_status != S::Succeeded {
                r.export_status = s;
            } else {
                r.render_status = s;
            }
        }
    }
}
#[async_trait]
impl DocumentExportStorePort for SqliteAccessStore {
    async fn find(
        &self,
        owner: &OwnerKey,
        client_export_id: &str,
    ) -> AccessResult<Option<DocumentExportRecord>> {
        let row =
            sqlx::query("SELECT * FROM document_exports WHERE owner=? AND client_export_id=?")
                .bind(owner_key(owner))
                .bind(client_export_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
        row.as_ref().map(|row| record(row, owner)).transpose()
    }
    async fn claim(
        &self,
        owner: &OwnerKey,
        output: &OutputRecord,
        command: &DocumentExportCommand,
        input: &DocumentEngineInput,
    ) -> AccessResult<DocumentExportClaim> {
        let intent = command.intent_digest(&output.output_id)?;
        let mut tx = self.transaction().await?;
        if let Some(row) =
            sqlx::query("SELECT * FROM document_exports WHERE owner=? AND client_export_id=?")
                .bind(owner_key(owner))
                .bind(&command.client_export_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
        {
            let old = record(&row, owner)?;
            if old.intent_digest != intent {
                return Err(AccessError::conflict());
            }
            return Ok(DocumentExportClaim::Replay(old));
        }
        let parent = sqlx::query("SELECT body FROM outputs WHERE owner=? AND output_id=?")
            .bind(owner_key(owner))
            .bind(&output.output_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or_else(AccessError::not_found)?;
        let stored = OutputRecord::from_storage(parse_json_strict(parent.get("body"))?)?;
        if &stored.owner != owner
            || serde_json::to_value(&stored).map_err(db_error)?
                != serde_json::to_value(output).map_err(db_error)?
        {
            return Err(AccessError::invalid_result());
        }
        input.validate()?;
        let report = ValidatedReport::from_ready_output(&stored, &input.projection)?;
        if input.frozen_context_sha256 != stored.frozen.sha256()
            || input.report_json != serde_json::to_string(report.report()).map_err(db_error)?
            || input.sources_json != serde_json::to_string(report.sources()).map_err(db_error)?
        {
            return Err(AccessError::invalid_result());
        }
        cleanup(&mut tx, owner, self.now()).await?;
        let (count,active,reserved):(i64,i64,i64)=sqlx::query_as("SELECT count(*),coalesce(sum(CASE WHEN phase IN ('queued','awaiting_approval','exporting','rendering') OR execution_blocked=1 THEN 1 ELSE 0 END),0),coalesce(sum(reserved_bytes),0) FROM document_exports WHERE owner=?").bind(owner_key(owner)).fetch_one(&mut *tx).await.map_err(db_error)?;
        let bytes:i64=sqlx::query_scalar("SELECT coalesce(sum(length(b.bytes)),0) FROM document_export_blobs b JOIN document_exports e ON b.export_id=e.export_id WHERE e.owner=?").bind(owner_key(owner)).fetch_one(&mut *tx).await.map_err(db_error)?;
        if count >= 32
            || active >= 4
            || bytes < 0
            || reserved < 0
            || (bytes as u64)
                .checked_add(reserved as u64)
                .and_then(|n| n.checked_add(DOCUMENT_BUNDLE_MAX))
                .is_none_or(|n| n > DOCUMENT_STORAGE_MAX)
        {
            return Err(AccessError::new("export_quota_exceeded", 409, false));
        }
        let usage = stored
            .generation_result
            .as_ref()
            .and_then(|g| g.usage.clone())
            .map(serde_json::from_value)
            .transpose()
            .map_err(db_error)?;
        let now = self.now();
        let r = DocumentExportRecord {
            export_id: input.export_id.clone(),
            owner: owner.clone(),
            output_id: output.output_id.clone(),
            command: command.clone(),
            intent_digest: intent,
            execution_input_digest: input.digest()?,
            input: input.clone(),
            record_revision: 0,
            phase: DocumentExportPhase::Queued,
            generation_usage: usage,
            export_status: DocumentStageStatus::Pending,
            render_status: DocumentStageStatus::Pending,
            pdf_sha256: None,
            page_count: None,
            manifest: None,
            reserved_bytes: DOCUMENT_BUNDLE_MAX,
            cancel_requested: false,
            execution_blocked: false,
            execution_epoch: self.epoch(),
            approval: None,
            error_code: None,
            created_at: now,
            updated_at: now,
        };
        sqlx::query("INSERT INTO document_exports(export_id,owner,output_id,client_export_id,phase,record_revision,reserved_bytes,execution_blocked,updated_at,body) VALUES(?,?,?,?,'queued',0,?,0,?,?)")
            .bind(&r.export_id).bind(owner_key(owner)).bind(&r.output_id).bind(&command.client_export_id).bind(DOCUMENT_BUNDLE_MAX as i64).bind(now.unix_timestamp()).bind(encode(&r)?).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(DocumentExportClaim::Created(r))
    }
    async fn get(&self, owner: &OwnerKey, id: &str) -> AccessResult<Option<DocumentExportRecord>> {
        sqlx::query("SELECT * FROM document_exports WHERE owner=? AND export_id=?")
            .bind(owner_key(owner))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .map(|row| record(&row, owner))
            .transpose()
    }
    async fn list(
        &self,
        owner: &OwnerKey,
        output_id: &str,
        page: &PageQuery,
    ) -> AccessResult<Page<DocumentExportView>> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM outputs WHERE owner=? AND output_id=?)",
        )
        .bind(owner_key(owner))
        .bind(output_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        if !exists {
            return Err(AccessError::not_found());
        }
        if page.kind.is_some() {
            return Err(AccessError::invalid_input());
        }
        let scope = format!("document_exports:{output_id}");
        let after = self.after(owner, &scope, page)?;
        let rows=sqlx::query("SELECT seq,body FROM document_exports WHERE owner=? AND output_id=? AND seq<? ORDER BY seq DESC LIMIT ?").bind(owner_key(owner)).bind(output_id).bind(after).bind((page.limit+1) as i64).fetch_all(&self.pool).await.map_err(db_error)?;
        let records = self.page::<DocumentExportRecord>(owner, &scope, page, rows)?;
        Ok(Page {
            items: records.items.iter().map(DocumentExportView::from).collect(),
            next_cursor: records.next_cursor,
        })
    }
    async fn transition(
        &self,
        owner: &OwnerKey,
        id: &str,
        expected: u64,
        u: &DocumentExportUpdate,
    ) -> AccessResult<DocumentExportRecord> {
        use DocumentExportPhase as P;
        let mut tx = self.transaction().await?;
        let mut r = load(&mut tx, owner, id).await?;
        let recovering = r.phase == P::Interrupted
            && u.phase == P::Interrupted
            && r.execution_blocked
            && !u.execution_blocked;
        let allowed = (!r.phase.terminal()
            && (r.phase == u.phase
                || matches!(
                    (r.phase, u.phase),
                    (P::Queued, P::AwaitingApproval | P::Exporting)
                        | (P::AwaitingApproval, P::Exporting)
                        | (P::Exporting, P::Rendering)
                )
                || matches!(u.phase, P::Failed | P::Cancelled | P::Interrupted)))
            || recovering;
        if r.record_revision != expected
            || r.execution_epoch != u.execution_epoch
            || (!recovering && r.execution_epoch != self.epoch())
            || !allowed
            || u.phase == P::Ready
            || (r.cancel_requested && !u.cancel_requested)
            || (matches!(u.phase, P::Exporting | P::Rendering) && !u.execution_blocked)
            || (u.stage_result.is_some() && !u.phase.terminal())
        {
            return Err(AccessError::conflict());
        }
        if let Some(approval) = &u.approval {
            if r.approval.as_ref().is_some_and(|a| a != approval)
                || !document_digest_valid(&approval.plan_digest)
                || uuid::Uuid::parse_str(&approval.request_id).is_err()
                || approval.expires_at <= r.created_at
                || approval.expires_at > self.now() + time::Duration::minutes(15)
            {
                return Err(AccessError::conflict());
            }
            r.approval = Some(approval.clone());
        }
        if let Some(code) = &u.error_code {
            AccessError::remote(code, false)?;
        }
        r.phase = u.phase;
        r.cancel_requested |= u.cancel_requested;
        r.execution_blocked = u.execution_blocked;
        r.error_code = u.error_code.clone();
        r.updated_at = self.now();
        stages(&mut r);
        if let Some((export, render)) = u.stage_result {
            use DocumentStageStatus as S;
            if matches!(export, S::Running)
                || matches!(render, S::Running)
                || (render == S::Succeeded && export != S::Succeeded)
                || (r.export_status == S::Succeeded && export != S::Succeeded)
            {
                return Err(AccessError::conflict());
            }
            r.export_status = export;
            r.render_status = render;
        }
        if r.phase.terminal() && !r.execution_blocked {
            r.reserved_bytes = 0;
        }
        write(&mut tx, &mut r, expected).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(r)
    }
    async fn commit_ready(
        &self,
        owner: &OwnerKey,
        id: &str,
        expected: u64,
        bundle: &DocumentBundle,
    ) -> AccessResult<DocumentExportRecord> {
        let mut tx = self.transaction().await?;
        let mut r = load(&mut tx, owner, id).await?;
        if r.record_revision != expected
            || r.phase != DocumentExportPhase::Rendering
            || r.cancel_requested
            || r.execution_epoch != self.epoch()
        {
            return Err(AccessError::conflict());
        }
        bundle.validate(&r.input)?;
        for (index, (file, bytes)) in bundle
            .manifest()
            .files
            .iter()
            .zip(std::iter::once(bundle.pdf()).chain(bundle.pages().iter()))
            .enumerate()
        {
            let (kind, page) = if index == 0 {
                ("pdf", 0)
            } else {
                ("page_png", index as i64)
            };
            sqlx::query("INSERT INTO document_export_blobs(export_id,kind,page_no,sha256,bytes) VALUES(?,?,?,?,?)").bind(id).bind(kind).bind(page).bind(&file.sha256).bind(bytes).execute(&mut *tx).await.map_err(db_error)?;
        }
        r.phase = DocumentExportPhase::Ready;
        r.execution_blocked = false;
        r.reserved_bytes = 0;
        r.pdf_sha256 = Some(bundle.manifest().files[0].sha256.clone());
        r.page_count = Some(bundle.manifest().page_count);
        r.manifest = Some(bundle.manifest().clone());
        r.updated_at = self.now();
        stages(&mut r);
        write(&mut tx, &mut r, expected).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(r)
    }
    async fn blob(
        &self,
        owner: &OwnerKey,
        id: &str,
        kind: DocumentBlobKind,
        page: u16,
    ) -> AccessResult<Vec<u8>> {
        let row=sqlx::query("SELECT e.*,b.bytes,b.sha256 FROM document_export_blobs b JOIN document_exports e ON b.export_id=e.export_id WHERE e.owner=? AND e.export_id=? AND e.phase='ready' AND b.kind=? AND b.page_no=?").bind(owner_key(owner)).bind(id).bind(kind.as_str()).bind(i64::from(page)).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or_else(AccessError::not_found)?;
        let r = record(&row, owner)?;
        let bytes: Vec<u8> = row.get("bytes");
        let sha: &str = row.get("sha256");
        let index = match kind {
            DocumentBlobKind::Pdf if page == 0 => 0,
            DocumentBlobKind::PagePng if page > 0 => usize::from(page),
            _ => return Err(AccessError::not_found()),
        };
        let file = r
            .manifest
            .as_ref()
            .and_then(|m| m.files.get(index))
            .ok_or_else(AccessError::invalid_result)?;
        if &r.owner != owner
            || r.phase != DocumentExportPhase::Ready
            || document_sha256(&bytes) != sha
            || file.sha256 != sha
            || file.bytes != bytes.len() as u64
        {
            return Err(AccessError::invalid_result());
        }
        Ok(bytes)
    }
    async fn delete_terminal(&self, owner: &OwnerKey, id: &str) -> AccessResult<()> {
        let mut tx = self.transaction().await?;
        let r = load(&mut tx, owner, id).await?;
        if !r.phase.terminal() || r.execution_blocked {
            return Err(AccessError::conflict());
        }
        sqlx::query("DELETE FROM document_exports WHERE owner=? AND export_id=?")
            .bind(owner_key(owner))
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
    async fn reconcile(&self, owner: &OwnerKey) -> AccessResult<usize> {
        let mut tx = self.transaction().await?;
        let rows=sqlx::query("SELECT * FROM document_exports WHERE owner=? AND phase IN ('queued','awaiting_approval','exporting','rendering')").bind(owner_key(owner)).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut count = 0;
        for row in &rows {
            let mut r = record(row, owner)?;
            if r.execution_epoch == self.epoch() {
                continue;
            }
            let expected = r.record_revision;
            r.phase = DocumentExportPhase::Interrupted;
            r.error_code = Some("export_interrupted".into());
            r.updated_at = self.now();
            stages(&mut r);
            if !r.execution_blocked {
                r.reserved_bytes = 0;
            }
            write(&mut tx, &mut r, expected).await?;
            count += 1;
        }
        cleanup(&mut tx, owner, self.now()).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(count)
    }
    async fn recovery_records(&self, owner: &OwnerKey) -> AccessResult<Vec<DocumentExportRecord>> {
        let rows=sqlx::query("SELECT * FROM document_exports WHERE owner=? AND phase='interrupted' ORDER BY seq LIMIT 33").bind(owner_key(owner)).fetch_all(&self.pool).await.map_err(db_error)?;
        if rows.len() > 32 {
            return Err(AccessError::unavailable());
        }
        rows.iter().map(|r| record(r, owner)).collect()
    }
    async fn interrupt_document_epoch(&self, owner: &OwnerKey) -> AccessResult<usize> {
        let mut tx = self.transaction().await?;
        let rows=sqlx::query("SELECT * FROM document_exports WHERE owner=? AND phase IN ('queued','awaiting_approval','exporting','rendering') LIMIT 5").bind(owner_key(owner)).fetch_all(&mut *tx).await.map_err(db_error)?;
        if rows.len() > 4 {
            return Err(AccessError::unavailable());
        }
        let mut count = 0;
        for row in &rows {
            let mut r = record(row, owner)?;
            if r.execution_epoch != self.epoch() {
                continue;
            }
            let expected = r.record_revision;
            r.phase = DocumentExportPhase::Interrupted;
            r.execution_blocked = true;
            r.cancel_requested = true;
            r.error_code = Some("export_shutdown_uncertain".into());
            r.updated_at = self.now();
            stages(&mut r);
            write(&mut tx, &mut r, expected).await?;
            count += 1;
        }
        tx.commit().await.map_err(db_error)?;
        Ok(count)
    }
}
