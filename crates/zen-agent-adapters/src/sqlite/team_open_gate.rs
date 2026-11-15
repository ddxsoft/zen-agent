//! Read-only ownership evidence. This gate never runs migration or repairs data.
use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use serde::Serialize;
use sqlx::{Row, SqliteConnection};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TeamOpenGateIssue {
    pub table: String,
    pub row_id: String,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct TeamOpenGateReport {
    pub checked_at: String,
    pub database_path: PathBuf,
    pub issues: Vec<TeamOpenGateIssue>,
}
impl TeamOpenGateReport {
    pub fn data_ready(&self) -> bool {
        self.issues.is_empty()
    }
    pub fn require_ready(&self) -> Result<()> {
        ensure!(
            self.data_ready(),
            "team.migration_required: {}",
            serde_json::to_string(self)?
        );
        Ok(())
    }
    fn issue(&mut self, table: &str, row_id: impl Into<String>, reason: &str) {
        self.issues.push(TeamOpenGateIssue {
            table: table.into(),
            row_id: row_id.into(),
            reason: reason.into(),
        });
    }
}
impl SqliteRuntimeStateStore {
    pub async fn inspect_team_open_gate(configured: &Path) -> Result<TeamOpenGateReport> {
        let database_path =
            super::approval_migration::ownership_check_database_path(configured).await?;
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&database_path)
                    .read_only(true)
                    .create_if_missing(false),
            )
            .await?;
        let result = async {
            let mut tx = pool.begin().await?;
            let mut report = TeamOpenGateReport {
                checked_at: time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)?,
                database_path,
                issues: Vec::new(),
            };
            let mut session_columns = Vec::new();
            if !columns(&mut tx,"team_data_migration_control").await?.is_empty() {
                let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_data_migration_control WHERE active=1)").fetch_one(&mut *tx).await?;
                if active { report.issue("team_data_migration_control","1","migration.finalization_pending"); }
            }
            // A metadata proposal is not a completed quarantine or migration.
            // Until every source is finished, no ordinary Runtime may start.
            if !columns(&mut tx, "team_data_migration_issues").await?.is_empty() {
                let pending: Vec<String> = sqlx::query_scalar(
                    "SELECT DISTINCT aggregate_id FROM team_data_migration_issues WHERE state!='complete' ORDER BY aggregate_id"
                ).fetch_all(&mut *tx).await?;
                for id in pending {
                    report.issue("team_data_migration_issues", id, "migration.aggregate_incomplete");
                }
            }
            let mut schema_ready = true;
            for table in ["sessions", "team_users", "team_workspaces"] {
                let columns = columns(&mut tx, table).await?;
                if columns.is_empty() {
                    schema_ready = false;
                    report.issue(table, "*", "schema.required");
                }
                if table == "sessions" {
                    session_columns = columns;
                }
            }
            if schema_ready {
                // Missing columns are evidence, never an invitation to ALTER or assign owners.
                let owner = if session_columns.iter().any(|c| c == "owner_id") {
                    "s.owner_id"
                } else {
                    "NULL"
                };
                let project = if session_columns.iter().any(|c| c == "project_id") {
                    "s.project_id"
                } else {
                    "NULL"
                };
                let rows = sqlx::query(&format!(
                    "SELECT s.session_id,s.workspace_id,{owner} AS owner_id,u.enabled,
                        w.workspace_id AS known_workspace,w.owner_id AS workspace_owner,
                        w.project_id AS workspace_project,{project} AS session_project,w.archived
                     FROM sessions s LEFT JOIN team_users u ON u.user_id={owner}
                     LEFT JOIN team_workspaces w ON w.workspace_id=s.workspace_id ORDER BY s.session_id"
                )).fetch_all(&mut *tx).await?;
                for row in rows {
                    let id: String = row.try_get("session_id")?;
                    let owner: Option<String> = row.try_get("owner_id")?;
                    let workspace: Option<String> = row.try_get("workspace_id")?;
                    if missing_identity(owner.as_deref()) {
                        report.issue("sessions", &id, "session.owner_missing");
                    } else {
                        match row.try_get::<Option<i64>, _>("enabled")? {
                            None => report.issue("sessions", &id, "session.owner_unknown"),
                            Some(1) => {},
                            Some(_) => report.issue("sessions", &id, "session.owner_disabled"),
                        }
                    }
                    if workspace.as_deref().is_none_or(|s| s.trim().is_empty()) {
                        report.issue("sessions", &id, "session.workspace_missing");
                    } else if row.try_get::<Option<String>, _>("known_workspace")?.is_none() {
                        report.issue("sessions", &id, "session.workspace_unknown");
                    } else if row.try_get::<Option<String>, _>("workspace_owner")? != owner
                        || row.try_get::<Option<String>, _>("workspace_project")?
                            != row.try_get::<Option<String>, _>("session_project")?
                        || row.try_get::<Option<i64>, _>("archived")? != Some(0)
                    {
                        report.issue("sessions", &id, "session.workspace_scope_mismatch");
                    }
                }
                // Default creation stays lazy for users without Sessions. Existing
                // Session owners need one usable default; duplicate defaults always fail.
                let defaults = sqlx::query(
                    "SELECT w.workspace_id FROM team_workspaces w WHERE w.is_default=1
                     AND (SELECT COUNT(*) FROM team_workspaces d
                          WHERE d.owner_id=w.owner_id AND d.is_default=1)>1
                     ORDER BY w.workspace_id"
                ).fetch_all(&mut *tx).await?;
                for row in defaults {
                    report.issue("team_workspaces", row.try_get::<String, _>("workspace_id")?,
                        "workspace.default_not_unique");
                }
                let missing = sqlx::query(&format!(
                    "SELECT s.session_id FROM sessions s WHERE
                     (SELECT COUNT(*) FROM team_workspaces w WHERE w.owner_id={owner}
                      AND w.is_default=1 AND w.archived=0)!=1 ORDER BY s.session_id"
                )).fetch_all(&mut *tx).await?;
                for row in missing {
                    report.issue("sessions", row.try_get::<String, _>("session_id")?,
                        "workspace.default_missing");
                }
            }
            let approval_columns = columns(&mut tx, "scoped_approval_requests_v1").await?;
            if !approval_columns.is_empty() {
                let unowned = if approval_columns.iter().any(|c| c == "owner_id") {
                    "owner_id IS NULL OR trim(owner_id)='' OR owner_id='00000000-0000-0000-0000-000000000000'"
                } else {
                    "1=1"
                };
                let rows = sqlx::query(&format!(
                    "SELECT request_id FROM scoped_approval_requests_v1
                     WHERE lifecycle_state IN ('PENDING','APPROVED') AND ({unowned})
                     ORDER BY request_id"
                )).fetch_all(&mut *tx).await?;
                for row in rows {
                    report.issue("scoped_approval_requests_v1",
                        row.try_get::<String, _>("request_id")?, "approval.identity_missing");
                }
            }
            tx.commit().await?;
            Ok::<_, anyhow::Error>(report)
        }.await;
        pool.close().await;
        result
    }
}
async fn columns(conn: &mut SqliteConnection, table: &str) -> Result<Vec<String>> {
    let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
        .fetch_all(conn)
        .await?;
    let mut names = Vec::with_capacity(rows.len());
    for row in rows {
        names.push(row.try_get("name")?);
    }
    Ok(names)
}

fn missing_identity(value: Option<&str>) -> bool {
    value.is_none_or(|s| s.trim().is_empty() || s == "00000000-0000-0000-0000-000000000000")
}
