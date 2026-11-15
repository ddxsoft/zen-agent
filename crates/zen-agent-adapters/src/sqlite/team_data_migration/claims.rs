use super::{hash, scan_team_data, TeamDataScanReport, TeamDataScanSources, TeamDataSourceItem};
use crate::sqlite::SqliteRuntimeStateStore;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::collections::{BTreeMap, BTreeSet};
use zen_agent_domain::{
    ActorContext, OrgRole, TeamAuditEvent, TeamDataClaimSummary, TeamPage, UserId,
};

pub(crate) async fn install(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(include_str!("claims.sql"))
        .execute(pool)
        .await?;
    crate::sqlite::schema::ensure_column(
        pool,
        "team_data_migration_issues",
        "source_after_sha256",
        "TEXT",
    )
    .await?;
    Ok(())
}

async fn current(conn: &mut SqliteConnection, actor: &ActorContext) -> Result<OrgRole> {
    ensure!(
        actor.user_id() != UserId::local_single_user() && actor.on_behalf_of().is_none(),
        "team.data.forbidden"
    );
    let role: Option<String> =
        sqlx::query_scalar("SELECT org_role FROM team_users WHERE user_id=? AND enabled=1")
            .bind(actor.user_id().0.to_string())
            .fetch_optional(conn)
            .await?;
    OrgRole::from_persistence(&role.context("team.data.forbidden")?)
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

/// Conservative dependency components. Identity and project membership are not
/// ownership edges; shared resource IDs and complete legacy-owner groups are.
pub(super) fn aggregates(items: &[TeamDataSourceItem]) -> Vec<Vec<usize>> {
    let mut parents: Vec<usize> = (0..items.len()).collect();
    let mut edges = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        let mut keys = Vec::new();
        if let Some(owner) = &item.owner_hash {
            keys.push(format!("legacy:{owner}"));
        }
        for (kind, ids) in &item.references {
            let kind = match kind.as_str() {
                "owner_id" | "user_id" | "project_id" => continue,
                "source_session_id" => "session_id",
                "approval_request_id" => "request_id",
                "source_request_id" => "request_id",
                "source_task_id" => "task_id",
                "source_memory_id" => "memory_id",
                "source_file_id" => "file_id",
                "source_document_id" => "document_id",
                other => other,
            };
            for id in ids {
                if !id.is_empty() && id != "00000000-0000-0000-0000-000000000000" {
                    keys.push(format!("{kind}:{id}"));
                }
            }
        }
        for key in keys {
            if let Some(previous) = edges.insert(key, i) {
                let a = root(&mut parents, i);
                let b = root(&mut parents, previous);
                parents[a] = b;
            }
        }
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for i in 0..items.len() {
        let parent = root(&mut parents, i);
        groups.entry(parent).or_default().push(i);
    }
    groups.into_values().collect()
}

pub(super) async fn validate_report(
    sources: &TeamDataScanSources,
    expected: &TeamDataScanReport,
) -> Result<TeamDataScanReport> {
    ensure!(expected.format_revision == 1, "team.data.report_revision");
    let actual = scan_team_data(sources).await?;
    validate_actual_report(actual, expected)
}

pub(super) fn validate_actual_report(
    actual: TeamDataScanReport,
    expected: &TeamDataScanReport,
) -> Result<TeamDataScanReport> {
    ensure!(expected.format_revision == 1, "team.data.report_revision");
    ensure!(
        actual.issues.is_empty() && expected.issues.is_empty(),
        "team.data.inventory_unresolved"
    );
    ensure!(
        serde_json::to_value(&actual.items)? == serde_json::to_value(&expected.items)?
            && serde_json::to_value(&actual.owners)? == serde_json::to_value(&expected.owners)?
            && super::immutable_files(&actual) == super::immutable_files(expected)
            && actual
                .file_roots
                .iter()
                .map(|r| (&r.path, &r.status))
                .collect::<Vec<_>>()
                == expected
                    .file_roots
                    .iter()
                    .map(|r| (&r.path, &r.status))
                    .collect::<Vec<_>>(),
        "team.data.source_changed"
    );
    Ok(actual)
}

pub(super) fn aggregate_digest(
    rows: &[&TeamDataSourceItem],
    report: &TeamDataScanReport,
) -> Result<String> {
    Ok(hash(serde_json::to_vec(&(
        rows,
        super::immutable_files(report),
    ))?))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamDataMapping {
    pub items: Vec<TeamDataMappingItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamDataMappingItem {
    pub source_item_id: String,
    pub target_user_id: UserId,
}
impl SqliteRuntimeStateStore {
    /// Authentication/claim metadata only. Never runs normal schema migration,
    /// recovery, token replay, Runtime construction or writable legacy bootstrap.
    pub async fn connect_team_data_maintenance(configured: &std::path::Path) -> Result<Self> {
        super::reject_links(configured)?;
        let path =
            crate::sqlite::approval_migration::ownership_check_database_path(configured).await?;
        super::reject_links(&path)?;
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(false)
                    .foreign_keys(true),
            )
            .await?;
        let mut conn = pool.acquire().await?;
        for table in [
            "team_users",
            "team_user_identities",
            "team_login_requests",
            "team_api_tokens",
            "team_audit_events",
            "sessions",
        ] {
            ensure!(
                super::has_table(&mut conn, table).await?,
                "team.data.maintenance_schema_required"
            );
        }
        drop(conn);
        install(&pool).await?;
        Ok(Self {
            pool,
            fts_recall_enabled: false,
            frontier_fault: std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0)),
        })
    }

    pub async fn stage_team_data_proposals(
        &self,
        actor: &ActorContext,
        sources: &TeamDataScanSources,
        report: &TeamDataScanReport,
        mapping: &TeamDataMapping,
    ) -> Result<()> {
        {
            let mut conn = self.pool.acquire().await?;
            ensure!(
                current(&mut conn, actor).await? == OrgRole::Admin,
                "team.data.forbidden"
            );
        }
        let actual = validate_report(sources, report).await?;
        // The metadata store must be the scanned core, not another deployment.
        let attached: String = sqlx::query("PRAGMA database_list")
            .fetch_one(&self.pool)
            .await?
            .try_get("file")?;
        ensure!(
            actual
                .databases
                .iter()
                .any(|d| d.roles.iter().any(|r| r == "runtime")
                    && std::fs::canonicalize(&attached).ok().as_ref() == Some(&d.path)),
            "team.data.database_mismatch"
        );
        let mut targets = BTreeMap::new();
        for item in &mapping.items {
            ensure!(
                actual
                    .items
                    .iter()
                    .any(|i| i.source_item_id == item.source_item_id),
                "team.data.unknown_source"
            );
            ensure!(
                targets
                    .insert(item.source_item_id.clone(), item.target_user_id)
                    .is_none(),
                "team.data.duplicate_source"
            );
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        ensure!(
            current(&mut tx, actor).await? == OrgRole::Admin,
            "team.data.forbidden"
        );
        for group in aggregates(&actual.items) {
            let rows = group.iter().map(|i| &actual.items[*i]).collect::<Vec<_>>();
            let requested = rows
                .iter()
                .filter_map(|i| targets.get(&i.source_item_id).map(|u| u.0.to_string()))
                .collect::<BTreeSet<_>>();
            ensure!(requested.len() <= 1, "team.data.aggregate_target_conflict");
            if rows.iter().all(|i| {
                matches!(
                    i.classification.as_str(),
                    "current_owner" | "current_project"
                )
            }) {
                ensure!(requested.is_empty(), "team.data.current_owner_immutable");
                continue;
            }
            let proofs = rows
                .iter()
                .filter_map(|i| i.target_user_id.clone())
                .collect::<BTreeSet<_>>();
            let proven = rows.iter().all(|i| {
                matches!(
                    i.classification.as_str(),
                    "proven" | "current_owner" | "current_project"
                ) || (i.classification == "unknown"
                    && i.owner_hash.is_none()
                    && matches!(
                        i.table.as_str(),
                        "approval_grants_v1"
                            | "approval_audit_events_v1"
                            | "document_export_blobs"
                            | "workspace_file_versions"
                    ))
            }) && proofs.len() == 1;
            let target = requested
                .first()
                .cloned()
                .or_else(|| proven.then(|| proofs.first().unwrap().clone()));
            if let Some(target) = &target {
                for item in &rows {
                    if let Some(owner) = &item.owner_id {
                        let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND user_id!='00000000-0000-0000-0000-000000000000')")
                            .bind(owner).fetch_one(&mut *tx).await?;
                        ensure!(
                            !known || owner == target,
                            "team.data.current_owner_immutable"
                        );
                    }
                }
                ensure!(
                    proofs.iter().all(|p| p == target),
                    "team.data.proven_owner_immutable"
                );
                let enabled: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000')").bind(target).fetch_one(&mut *tx).await?;
                ensure!(enabled, "team.data.target_disabled");
            }
            let mut ids = rows.iter().map(|i| &i.source_item_id).collect::<Vec<_>>();
            ids.sort();
            let aggregate_id = hash(serde_json::to_vec(&ids)?);
            let digest = aggregate_digest(&rows, &actual)?;
            let existing = sqlx::query("SELECT claim_id,aggregate_sha256,target_user_id,state,expires_at FROM team_data_migration_issues WHERE aggregate_id=? LIMIT 1").bind(&aggregate_id).fetch_optional(&mut *tx).await?;
            if let Some(old) = &existing {
                let state: String = old.try_get("state")?;
                ensure!(
                    state != "complete" && state != "applying",
                    "team.data.aggregate_already_applying"
                );
                if old.try_get::<String, _>("aggregate_sha256")? == digest
                    && old.try_get::<Option<String>, _>("target_user_id")? == target
                    && (matches!(state.as_str(), "quarantined" | "proven")
                        || old
                            .try_get::<Option<i64>, _>("expires_at")?
                            .is_some_and(|v| v > now))
                {
                    continue;
                }
            }
            let state = if target.is_none() {
                "quarantined"
            } else if proven {
                "proven"
            } else {
                "proposed"
            };
            let claim = (state == "proposed").then(|| uuid::Uuid::new_v4().to_string());
            let expires = claim.as_ref().map(|_| now + 86400);
            for item in &rows {
                sqlx::query("INSERT INTO team_data_migration_issues(source_item_id,source_database,source_table,source_row_id,source_sha256,aggregate_id,aggregate_sha256,reason,state,claim_id,target_user_id,proposed_by,expires_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(source_item_id) DO UPDATE SET source_sha256=excluded.source_sha256,aggregate_id=excluded.aggregate_id,aggregate_sha256=excluded.aggregate_sha256,reason=excluded.reason,state=excluded.state,claim_id=excluded.claim_id,target_user_id=excluded.target_user_id,proposed_by=excluded.proposed_by,expires_at=excluded.expires_at,confirmed_by=NULL,confirmed_at=NULL,result_code=NULL")
                    .bind(&item.source_item_id).bind(item.database.to_string_lossy().as_ref()).bind(&item.table).bind(&item.row_id).bind(&item.source_sha256).bind(&aggregate_id).bind(&digest).bind(&item.classification).bind(state).bind(&claim).bind(&target).bind(actor.user_id().0.to_string()).bind(expires).execute(&mut *tx).await?;
            }
            let mut audit = TeamAuditEvent::new(Some(actor), "team.data.propose")?;
            audit.on_behalf_of_user_id = target;
            audit.call_digest = Some(digest);
            audit.candidate_id = Some(aggregate_id);
            audit.execution_status = Some(state.into());
            crate::sqlite::team_audit::append_team_audit_in_tx(&mut tx, &audit).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

pub(crate) async fn list(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    after: Option<&str>,
    limit: usize,
) -> Result<TeamPage<TeamDataClaimSummary>> {
    ensure!((1..=100).contains(&limit), "team.data.invalid_page");
    ensure!(
        after.is_none_or(|s| uuid::Uuid::parse_str(s).is_ok()),
        "team.data.invalid_page"
    );
    let mut tx = store.pool.begin().await?;
    current(&mut tx, actor).await?;
    let rows = sqlx::query("SELECT claim_id,aggregate_sha256,COUNT(*) AS item_count,expires_at,MIN(state='confirmed') AS confirmed FROM team_data_migration_issues WHERE target_user_id=? AND claim_id>? AND state IN ('proposed','confirmed') AND expires_at>unixepoch() GROUP BY claim_id,aggregate_sha256,expires_at ORDER BY claim_id LIMIT ?")
        .bind(actor.user_id().0.to_string()).bind(after.unwrap_or("")).bind((limit+1) as i64).fetch_all(&mut *tx).await?;
    let mut items = rows
        .into_iter()
        .map(|r| {
            Ok(TeamDataClaimSummary {
                claim_id: r.try_get("claim_id")?,
                source_sha256: r.try_get("aggregate_sha256")?,
                item_count: u64::try_from(r.try_get::<i64, _>("item_count")?)?,
                expires_at: r.try_get("expires_at")?,
                confirmed: r.try_get::<i64, _>("confirmed")? == 1,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = if more {
        items.last().map(|i| i.claim_id.clone())
    } else {
        None
    };
    tx.commit().await?;
    Ok(TeamPage { items, next_cursor })
}

pub(crate) async fn confirm(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    claim: &str,
    digest: &str,
) -> Result<()> {
    ensure!(
        uuid::Uuid::parse_str(claim).is_ok()
            && digest.len() == 64
            && digest.bytes().all(|c| c.is_ascii_hexdigit()),
        "team.data.invalid_claim"
    );
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    current(&mut tx, actor).await?;
    let result=sqlx::query("UPDATE team_data_migration_issues SET state='confirmed',confirmed_by=?,confirmed_at=COALESCE(confirmed_at,unixepoch()) WHERE claim_id=? AND aggregate_sha256=? AND target_user_id=? AND state IN ('proposed','confirmed') AND expires_at>unixepoch()")
        .bind(actor.user_id().0.to_string()).bind(claim).bind(digest).bind(actor.user_id().0.to_string()).execute(&mut *tx).await?;
    ensure!(result.rows_affected() > 0, "team.data.claim_not_found");
    let mut audit = TeamAuditEvent::new(Some(actor), "team.data.confirm")?;
    audit.call_digest = Some(digest.into());
    audit.candidate_id = Some(claim.into());
    audit.execution_status = Some("confirmed".into());
    audit.dedup_key = Some(format!("data-claim:{claim}:confirmed"));
    crate::sqlite::team_audit::append_team_audit_in_tx(&mut tx, &audit).await?;
    tx.commit().await?;
    Ok(())
}
