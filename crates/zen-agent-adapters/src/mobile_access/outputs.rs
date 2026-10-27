//! Same-transaction admission/output claim and ready commit. No second execution epoch.
use super::{admissions, sqlite::*};
use async_trait::async_trait;
use serde_json::Value;
use sqlx::{Row, Sqlite, Transaction};
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_outputs::OutputStorePort;
fn decode_output(raw: &str) -> AccessResult<OutputRecord> {
    OutputRecord::from_storage(parse_json_strict(raw)?)
}
fn phase(p: OutputPhase) -> &'static str {
    match p {
        OutputPhase::Queued => "queued",
        OutputPhase::Generating => "generating",
        OutputPhase::Validating => "validating",
        OutputPhase::Ready => "ready",
        OutputPhase::Failed => "failed",
        OutputPhase::Cancelled => "cancelled",
        OutputPhase::Interrupted => "interrupted",
    }
}
async fn load(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &OwnerKey,
    id: &str,
) -> AccessResult<OutputRecord> {
    let row = sqlx::query("SELECT body FROM outputs WHERE owner=? AND output_id=?")
        .bind(owner_key(owner))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or_else(AccessError::not_found)?;
    let record = decode_output(row.get("body"))?;
    if &record.owner != owner {
        return Err(AccessError::invalid_result());
    }
    Ok(record)
}
async fn admission(
    tx: &mut Transaction<'_, Sqlite>,
    r: &OutputRecord,
) -> AccessResult<MessageAdmission> {
    let row = sqlx::query(
        "SELECT body FROM message_admissions WHERE owner=? AND session_id=? AND turn_id=?",
    )
    .bind(owner_key(&r.owner))
    .bind(&r.session_id)
    .bind(&r.turn_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?
    .ok_or_else(AccessError::not_found)?;
    decode(row.get("body"))
}
async fn write(
    tx: &mut Transaction<'_, Sqlite>,
    r: &OutputRecord,
    expected: u64,
) -> AccessResult<()> {
    let n=sqlx::query("UPDATE outputs SET record_revision=?,phase=?,body=? WHERE owner=? AND output_id=? AND record_revision=?")
  .bind(r.record_revision as i64).bind(phase(r.phase)).bind(encode(r)?).bind(owner_key(&r.owner)).bind(&r.output_id).bind(expected as i64).execute(&mut **tx).await.map_err(db_error)?.rows_affected();
    if n != 1 {
        return Err(AccessError::conflict());
    }
    Ok(())
}
fn stopped_stage(r: &OutputRecord) -> OutputStage {
    if r.validation_result.as_ref().is_some_and(|v| v.valid) {
        OutputStage::Storage
    } else if r.generation_result.is_some() {
        OutputStage::Validation
    } else {
        OutputStage::Generation
    }
}
#[async_trait]
impl OutputStorePort for SqliteAccessStore {
    async fn find_output(
        &self,
        o: &OwnerKey,
        session: &str,
        key: &str,
    ) -> AccessResult<Option<OutputRecord>> {
        sqlx::query(
            "SELECT body FROM outputs WHERE owner=? AND session_id=? AND client_output_id=?",
        )
        .bind(owner_key(o))
        .bind(session)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .map(|r| decode_output(r.get("body")))
        .transpose()
    }
    async fn claim_output(
        &self,
        o: &OwnerKey,
        session: &str,
        c: &OutputCommand,
        frozen: &FrozenOutputContext,
        preset: &str,
        turn: &str,
    ) -> AccessResult<OutputClaim> {
        c.validate()?;
        text_id(session)?;
        text_id(turn)?;
        let intent = c.intent_digest()?;
        let mut tx = self.transaction().await?;
        if let Some(row) = sqlx::query(
            "SELECT body FROM outputs WHERE owner=? AND session_id=? AND client_output_id=?",
        )
        .bind(owner_key(o))
        .bind(session)
        .bind(&c.client_output_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        {
            let old = decode_output(row.get("body"))?;
            if old.intent_digest != intent {
                return Err(AccessError::conflict());
            }
            return Ok(OutputClaim::Replay(old));
        }
        let message = MessageCommand {
            client_message_id: c.client_output_id.clone(),
            text: c.question.clone(),
            context_refs: c.artifact_refs.clone(),
        };
        if !matches!(
            admissions::claim_in(self, &mut tx, o, session, &message, &intent, turn).await?,
            AdmissionClaim::Created(_)
        ) {
            return Err(AccessError::conflict());
        }
        let r = OutputRecord::queued(
            o.clone(),
            session.into(),
            turn.into(),
            c.clone(),
            frozen.clone(),
            preset.into(),
        )?;
        sqlx::query("INSERT INTO outputs(owner,output_id,session_id,client_output_id,turn_id,intent_digest,record_revision,phase,body) VALUES(?,?,?,?,?,?,0,'queued',?)")
   .bind(owner_key(o)).bind(&r.output_id).bind(session).bind(&c.client_output_id).bind(turn).bind(&intent).bind(encode(&r)?).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(OutputClaim::Created(r))
    }
    async fn get_output(&self, o: &OwnerKey, id: &str) -> AccessResult<Option<OutputRecord>> {
        sqlx::query("SELECT body FROM outputs WHERE owner=? AND output_id=?")
            .bind(owner_key(o))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .map(|r| decode_output(r.get("body")))
            .transpose()
    }
    async fn list_outputs(&self, o: &OwnerKey, q: &PageQuery) -> AccessResult<Page<OutputRecord>> {
        if q.kind.is_some() {
            return Err(AccessError::invalid_input());
        }
        let after = self.after(o, "outputs", q)?;
        let rows = sqlx::query(
            "SELECT seq,body FROM outputs WHERE owner=? AND seq<? ORDER BY seq DESC LIMIT ?",
        )
        .bind(owner_key(o))
        .bind(after)
        .bind((q.limit + 1) as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let page = self.page::<Value>(o, "outputs", q, rows)?;
        Ok(Page {
            items: page
                .items
                .into_iter()
                .map(OutputRecord::from_storage)
                .collect::<AccessResult<_>>()?,
            next_cursor: page.next_cursor,
        })
    }
    async fn cas_output(
        &self,
        o: &OwnerKey,
        id: &str,
        revision: u64,
        u: &OutputUpdate,
    ) -> AccessResult<OutputRecord> {
        let mut tx = self.transaction().await?;
        let mut r = load(&mut tx, o, id).await?;
        if r.record_revision != revision || r.phase.terminal() || u.phase == OutputPhase::Ready {
            return Err(AccessError::conflict());
        }
        let allowed = matches!(
            (r.phase, u.phase),
            (OutputPhase::Queued, OutputPhase::Generating)
                | (OutputPhase::Generating, OutputPhase::Generating)
                | (OutputPhase::Generating, OutputPhase::Validating)
                | (OutputPhase::Validating, OutputPhase::Validating)
        ) || matches!(
            u.phase,
            OutputPhase::Failed | OutputPhase::Cancelled | OutputPhase::Interrupted
        );
        if !allowed || u.phase.terminal() != u.failure_stage.is_some() {
            return Err(AccessError::invalid_input());
        }
        if let Some(g) = &u.generation_result {
            if r.generation_result
                .as_ref()
                .is_some_and(|old| encode(old).ok() != encode(g).ok())
            {
                return Err(AccessError::conflict());
            }
            if serde_json::to_vec(&g.draft_json).map_err(db_error)?.len() > 16384 {
                return Err(AccessError::invalid_input());
            }
            parse_json_strict(&g.draft_json)?;
            r.generation_result = Some(g.clone());
        }
        if let Some(v) = &u.validation_result {
            if r.validation_result
                .as_ref()
                .is_some_and(|old| encode(old).ok() != encode(v).ok())
            {
                return Err(AccessError::conflict());
            }
            r.validation_result = Some(v.clone());
        }
        if u.phase == OutputPhase::Validating && r.generation_result.is_none() {
            return Err(AccessError::invalid_input());
        }
        if let Some(raw) = &u.failure_draft {
            if serde_json::to_vec(raw).map_err(db_error)?.len() > 16384 {
                return Err(AccessError::invalid_input());
            }
            r.failure_draft = Some(raw.clone());
        }
        r.phase = u.phase;
        r.failure_stage = u.failure_stage;
        r.error_code = u.error_code.clone();
        r.record_revision += 1;
        r.updated_at = self.now();
        write(&mut tx, &r, revision).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(r)
    }
    async fn commit_ready(
        &self,
        o: &OwnerKey,
        id: &str,
        revision: u64,
        proof: &ValidatedOutput,
    ) -> AccessResult<OutputRecord> {
        let mut tx = self.transaction().await?;
        let mut r = load(&mut tx, o, id).await?;
        let a = admission(&mut tx, &r).await?;
        if r.record_revision != revision
            || r.phase != OutputPhase::Validating
            || a.owner_epoch != self.epoch()
            || matches!(
                a.status,
                PublicTurnStatus::Cancelling
                    | PublicTurnStatus::Cancelled
                    | PublicTurnStatus::Interrupted
                    | PublicTurnStatus::Failed
            )
            || r.generation_result
                .as_ref()
                .is_none_or(|g| encode(g).ok() != encode(proof.generation()).ok())
            || r.validation_result
                .as_ref()
                .is_some_and(|v| encode(v).ok() != encode(proof.validation()).ok())
        {
            return Err(AccessError::conflict());
        }
        ValidatedOutput::new(
            &r.frozen,
            proof.generation().clone(),
            proof.validation().clone(),
            proof.document().clone(),
        )?;
        r.validation_result = Some(proof.validation().clone());
        r.document = Some(proof.document().clone());
        r.phase = OutputPhase::Ready;
        r.failure_stage = None;
        r.error_code = None;
        r.record_revision += 1;
        r.updated_at = self.now();
        if serde_json::to_vec(&project_output(&r, &a)?)
            .map_err(db_error)?
            .len()
            > 65536
        {
            return Err(AccessError::new("result_too_large", 413, false));
        }
        write(&mut tx, &r, revision).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(r)
    }
    async fn reconcile_outputs(&self, o: &OwnerKey) -> AccessResult<usize> {
        let mut tx = self.transaction().await?;
        let rows=sqlx::query("SELECT body FROM outputs WHERE owner=? AND phase IN ('queued','generating','validating')").bind(owner_key(o)).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut count = 0;
        for row in rows {
            let mut r = decode_output(row.get("body"))?;
            let a = admission(&mut tx, &r).await?;
            let next = match a.status {
                PublicTurnStatus::Cancelled => OutputPhase::Cancelled,
                PublicTurnStatus::Failed => OutputPhase::Failed,
                PublicTurnStatus::Interrupted | PublicTurnStatus::Succeeded => {
                    OutputPhase::Interrupted
                }
                _ => continue,
            };
            let revision = r.record_revision;
            r.failure_stage = Some(stopped_stage(&r));
            r.phase = next;
            r.error_code = Some(a.reason_code.unwrap_or_else(|| "output_interrupted".into()));
            r.record_revision += 1;
            r.updated_at = self.now();
            write(&mut tx, &r, revision).await?;
            count += 1;
        }
        tx.commit().await.map_err(db_error)?;
        Ok(count)
    }
}
