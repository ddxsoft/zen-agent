use anyhow::{ensure, Context, Result};
use serde_json::Value;
use sqlx::{FromRow, SqliteConnection};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::TaskId;
use zen_agent_ports::{
    DelegationParent, ResearchEvidenceRef, ResearchResultEvidence, ResearchResultEvidencePage,
    ResearchResultEvidenceRequest, RESEARCH_MAX_EVIDENCE,
};

use super::{
    session_store::format_timestamp, subagent_plan_store::epoch_us,
    subagent_run_store::authorize_parent, SqliteRuntimeStateStore,
};

#[derive(FromRow)]
struct SealedResult {
    session_id: String,
    evidence_json: String,
    generation: i64,
    result_ref: String,
}

impl SealedResult {
    fn evidence(&self) -> Result<Vec<ResearchEvidenceRef>> {
        ensure!(
            self.evidence_json.len() <= 128 * 1024,
            "subagent.invalid_result"
        );
        let references: Vec<ResearchEvidenceRef> = serde_json::from_str(&self.evidence_json)?;
        ensure!(
            references.len() <= RESEARCH_MAX_EVIDENCE as usize,
            "subagent.invalid_result"
        );
        Ok(references)
    }
}

pub(super) async fn project(
    store: &SqliteRuntimeStateStore,
    parent: &DelegationParent,
    child: &TaskId,
    page: ResearchResultEvidenceRequest<'_>,
) -> Result<ResearchResultEvidence> {
    ensure!(
        page.offset <= RESEARCH_MAX_EVIDENCE as usize && page.limit <= 2,
        "subagent.invalid_result_range"
    );
    ensure!(
        !page.result_tool_call_id.is_empty() && page.result_tool_call_id.len() <= 256,
        "subagent.invalid_result"
    );
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let root = parent_root(&mut tx, parent, page.now).await?;
    let child_id = child.0.to_string();
    let result = sealed_result(&mut tx, &root, &child_id).await?;
    let references = result.evidence()?;
    let start = page.offset.min(references.len());
    let end = (start + page.limit).min(references.len());
    let mut pages = Vec::with_capacity(end - start);
    let parent_id = parent.task_id.0.to_string();
    let at = format_timestamp(page.now)?;
    for reference in &references[start..end] {
        let verified = verify_page(&mut tx, &root, &child_id, &result, reference, page.now).await?;
        let changed = sqlx::query(
            "INSERT INTO research_parent_evidence (parent_task_id, root_task_id, evidence_id,
                 child_task_id, child_generation, result_ref, reference_json, registered_at, result_tool_call_id)
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?
             WHERE EXISTS (SELECT 1 FROM research_parent_evidence WHERE root_task_id = ? AND evidence_id = ?)
                OR (SELECT COUNT(DISTINCT evidence_id) FROM research_parent_evidence WHERE root_task_id = ?) < ?
             ON CONFLICT(parent_task_id, evidence_id) DO UPDATE SET result_tool_call_id = excluded.result_tool_call_id
             WHERE research_parent_evidence.root_task_id = excluded.root_task_id
               AND research_parent_evidence.child_task_id = excluded.child_task_id
               AND research_parent_evidence.child_generation = excluded.child_generation
               AND research_parent_evidence.result_ref = excluded.result_ref
               AND research_parent_evidence.reference_json = excluded.reference_json",
        )
        .bind(&parent_id)
        .bind(&root)
        .bind(&reference.evidence_id)
        .bind(&child_id)
        .bind(result.generation)
        .bind(&result.result_ref)
        .bind(serde_json::to_string(reference)?)
        .bind(&at)
        .bind(page.result_tool_call_id)
        .bind(&root)
        .bind(&reference.evidence_id)
        .bind(&root)
        .bind(RESEARCH_MAX_EVIDENCE)
        .execute(&mut *tx)
        .await?;
        ensure!(changed.rows_affected() == 1, "subagent.invalid_result");
        pages.push(verified);
    }
    tx.commit().await?;
    Ok(ResearchResultEvidence {
        child_id: child.clone(),
        generation: result.generation,
        result_ref: result.result_ref,
        pages,
        next_evidence_offset: (end < references.len()).then_some(end),
    })
}

#[derive(FromRow)]
struct RegisteredEvidence {
    child_task_id: String,
    child_generation: i64,
    result_ref: String,
    reference_json: String,
}

pub(super) async fn read_projected(
    store: &SqliteRuntimeStateStore,
    parent: &DelegationParent,
    ids: &[&str],
    now: OffsetDateTime,
) -> Result<Vec<ResearchResultEvidencePage>> {
    ensure!(
        ids.len() <= RESEARCH_MAX_EVIDENCE as usize,
        "subagent.invalid_result"
    );
    let mut tx = store.read_pool.begin().await?;
    let root = parent_root(&mut tx, parent, now).await?;
    let registered: Vec<RegisteredEvidence> = sqlx::query_as(
        "SELECT child_task_id, child_generation, result_ref, reference_json
         FROM research_parent_evidence
         WHERE parent_task_id = ? AND root_task_id = ? AND result_tool_call_id <> ''
           AND evidence_id IN (SELECT value FROM json_each(?)) ORDER BY evidence_id",
    )
    .bind(parent.task_id.0.to_string())
    .bind(&root)
    .bind(serde_json::to_string(ids)?)
    .fetch_all(&mut *tx)
    .await?;
    let mut pages = Vec::with_capacity(registered.len());
    for entry in registered {
        let result = sealed_result(&mut tx, &root, &entry.child_task_id).await?;
        let reference: ResearchEvidenceRef = serde_json::from_str(&entry.reference_json)?;
        ensure!(
            result.generation == entry.child_generation
                && result.result_ref == entry.result_ref
                && result.evidence()?.contains(&reference),
            "subagent.invalid_result"
        );
        pages.push(
            verify_page(
                &mut tx,
                &root,
                &entry.child_task_id,
                &result,
                &reference,
                now,
            )
            .await?,
        );
    }
    tx.commit().await?;
    Ok(pages)
}

async fn parent_root(
    db: &mut SqliteConnection,
    parent: &DelegationParent,
    now: OffsetDateTime,
) -> Result<String> {
    let (root, original_turn): (String, String) = sqlx::query_as(
        "SELECT r.root_task_id, original.turn_id FROM tasks foreground
         JOIN delegation_roots r ON r.root_task_id = COALESCE(foreground.resumed_from_task_id, foreground.task_id)
         JOIN tasks original ON original.task_id = r.root_task_id
         WHERE foreground.task_id = ? AND foreground.turn_id = ? AND foreground.session_id = ?
           AND foreground.owner_id = ? AND foreground.owner_id = r.owner_id
           AND foreground.workspace_id = r.workspace_id AND foreground.project_id IS r.project_id
           AND foreground.session_id = r.session_id AND foreground.delegation_stopped_at_us IS NULL
           AND foreground.lifecycle_state IN ('EXECUTING', 'WAITING_TOOL')
           AND r.state IN ('OPEN', 'SEALED', 'MERGING') AND r.deadline_us > ?
           AND (foreground.task_id = r.root_task_id OR (foreground.task_id = r.merge_task_id AND EXISTS (
               SELECT 1 FROM subagent_resume_requests req WHERE req.root_task_id = r.root_task_id
                 AND req.session_id = r.session_id AND req.resume_task_id = foreground.task_id
                 AND req.state = 'STARTED' AND req.lease_until_us > ?
                 AND req.lease_generation = foreground.lease_generation AND req.worker_id = foreground.claimed_by)))",
    )
    .bind(parent.task_id.0.to_string())
    .bind(parent.turn_id.to_string())
    .bind(parent.session_id.0.to_string())
    .bind(parent.owner_id.to_string())
    .bind(epoch_us(now))
    .bind(epoch_us(now))
    .fetch_optional(&mut *db)
    .await?
    .context("subagent.not_found_or_forbidden")?;
    authorize_parent(
        db,
        &DelegationParent {
            task_id: TaskId(uuid::Uuid::parse_str(&root)?),
            session_id: parent.session_id.clone(),
            turn_id: uuid::Uuid::parse_str(&original_turn)?,
            owner_id: parent.owner_id,
        },
    )
    .await?;
    Ok(root)
}

async fn sealed_result(db: &mut SqliteConnection, root: &str, child: &str) -> Result<SealedResult> {
    sqlx::query_as(
        "SELECT r.child_session_id AS session_id, s.evidence_json,
                 s.sealed_generation AS generation, s.result_ref
         FROM subagent_runs r JOIN delegation_roots root ON root.root_task_id = r.root_task_id
         JOIN task_graph_edges edge ON edge.parent_task_id = root.root_task_id
           AND edge.child_task_id = r.child_task_id AND edge.relationship_kind = 'delegated_subtask'
         JOIN tasks t ON t.task_id = r.child_task_id AND t.session_id = r.child_session_id
         JOIN sessions child_session ON child_session.session_id = t.session_id
         JOIN subagent_results s ON s.child_task_id = r.child_task_id AND s.result_ref = r.result_ref
         WHERE r.root_task_id = ? AND r.child_task_id = ? AND r.parent_task_id = root.root_task_id
           AND r.parent_session_id = root.session_id AND r.workspace_id = root.workspace_id
           AND r.owner_id = root.owner_id AND r.project_id IS root.project_id
           AND t.workspace_id = r.workspace_id AND t.owner_id = r.owner_id AND t.project_id IS r.project_id
           AND child_session.workspace_id = r.workspace_id AND child_session.owner_id = r.owner_id
           AND child_session.project_id IS r.project_id AND child_session.governance_stop_required = 0
           AND r.preset = 'web_research' AND r.state = 'COMPLETED' AND t.lifecycle_state = 'COMPLETED'
           AND s.parent_task_id = r.parent_task_id AND s.sealed_generation > 0
           AND s.sealed_generation = r.lease_generation AND s.sealed_generation = t.lease_generation",
    )
    .bind(root)
    .bind(child)
    .fetch_optional(db)
    .await?
    .context("subagent.result_unavailable")
}

async fn verify_page(
    db: &mut SqliteConnection,
    root: &str,
    child: &str,
    result: &SealedResult,
    reference: &ResearchEvidenceRef,
    now: OffsetDateTime,
) -> Result<ResearchResultEvidencePage> {
    let (indexed, output): (String, String) = sqlx::query_as(
        "SELECT e.reference_json, c.output_json FROM research_run_evidence e
         JOIN research_runs run ON run.task_id = e.task_id AND run.session_id = ?
         JOIN delegation_roots root ON root.root_task_id = run.root_task_id
           AND root.owner_id = run.owner_id AND root.workspace_id = run.workspace_id
         JOIN tasks child ON child.task_id = run.task_id AND child.turn_id = run.turn_id
         JOIN research_run_calls call ON call.task_id = e.task_id AND call.call_id = e.call_id
           AND call.kind IN ('extract', 'continue')
         JOIN tool_calls c ON c.task_id = e.task_id AND c.tool_call_id = e.call_id AND c.session_id = run.session_id
         JOIN research_run_extract_origins o ON o.task_id = e.task_id AND o.snapshot_id = ? AND o.url = ?
         JOIN research_run_snapshots s ON s.task_id = o.task_id AND s.snapshot_id = o.snapshot_id AND s.call_id = o.call_id
         JOIN research_run_calls origin ON origin.task_id = o.task_id AND origin.call_id = o.call_id AND origin.kind = 'extract'
         JOIN tool_calls original ON original.task_id = o.task_id AND original.tool_call_id = o.call_id
           AND original.session_id = run.session_id AND original.tool_name = 'native.web.fetch'
           AND original.lifecycle_state = 'SUCCEEDED' AND json_extract(original.output_json, '$.snapshot_id') = o.snapshot_id
         WHERE root.root_task_id = ? AND run.parent_task_id = root.root_task_id AND run.credential_id IS NOT NULL
           AND e.task_id = ? AND e.evidence_id = ? AND c.tool_call_id = ? AND o.call_id = ?
           AND c.tool_name = 'native.web.fetch' AND c.lifecycle_state = 'SUCCEEDED'
           AND run.ended_at > ?",
    )
    .bind(&result.session_id)
    .bind(&reference.snapshot_id)
    .bind(&reference.url)
    .bind(root)
    .bind(child)
    .bind(&reference.evidence_id)
    .bind(&reference.tool_call_id)
    .bind(&reference.fetch_origin)
    .bind((now - Duration::hours(24)).unix_timestamp())
    .fetch_optional(db)
    .await?
    .context("subagent.result_unavailable")?;
    let indexed: ResearchEvidenceRef = serde_json::from_str(&indexed)?;
    let output: Value = serde_json::from_str(&output)?;
    ensure!(
        &indexed == reference
            && output["snapshot_id"].as_str() == Some(reference.snapshot_id.as_str()),
        "subagent.invalid_result"
    );
    let page = output["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|page| page["evidence_id"].as_str() == Some(reference.evidence_id.as_str()))
        .context("subagent.invalid_result")?;
    let derived = crate::web::research_page_reference(
        page,
        &reference.tool_call_id,
        &reference.snapshot_id,
        &reference.fetch_origin,
    );
    ensure!(
        derived.as_ref() == Some(reference),
        "subagent.invalid_result"
    );
    Ok(ResearchResultEvidencePage {
        reference: indexed,
        content: page["content"]
            .as_str()
            .context("subagent.invalid_result")?
            .to_owned(),
    })
}
