use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    OrgRole, ProjectId, ProjectRole, TeamProject, TeamUser, UserId, Workspace, WorkspaceId,
};
use zen_agent_ports::{TeamIdentityStorePort, WorkspaceStorePort};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl TeamIdentityStorePort for SqliteRuntimeStateStore {
    async fn managed_users(
        &self,
        actor: &zen_agent_domain::ActorContext,
        after: Option<&str>,
        limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::TeamUserSummary>> {
        super::team_management::users(self, actor, after, limit).await
    }
    async fn managed_projects(
        &self,
        actor: &zen_agent_domain::ActorContext,
        after: Option<&str>,
        limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::TeamProjectSummary>> {
        super::team_management::projects(self, actor, after, limit).await
    }
    async fn managed_project_members(
        &self,
        actor: &zen_agent_domain::ActorContext,
        project: &ProjectId,
        after: Option<&str>,
        limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::TeamMemberSummary>> {
        super::team_management::members(self, actor, project, after, limit).await
    }
    async fn apply_team_governance(
        &self,
        actor: &zen_agent_domain::ActorContext,
        change: &zen_agent_ports::TeamGovernanceChange,
    ) -> Result<()> {
        super::team_governance::apply(self, actor, change).await
    }
    async fn pending_team_stops(
        &self,
        limit: usize,
    ) -> Result<Vec<zen_agent_ports::TeamStopRequest>> {
        super::team_governance::pending(self, limit).await
    }
    async fn finish_team_stop(
        &self,
        request: &zen_agent_ports::TeamStopRequest,
        stopped: bool,
    ) -> Result<()> {
        super::team_governance::finish(self, request, stopped).await
    }
    async fn user_quotas(
        &self,
        actor: &zen_agent_domain::ActorContext,
        user: &UserId,
        platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamUserQuotas> {
        super::team_quotas::user(self, actor, user, None, platform_limit).await
    }
    async fn set_user_quotas(
        &self,
        actor: &zen_agent_domain::ActorContext,
        user: &UserId,
        patch: &zen_agent_domain::TeamUserQuotaPatch,
        platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamUserQuotas> {
        super::team_quotas::user(self, actor, user, Some(patch), platform_limit).await
    }
    async fn project_quotas(
        &self,
        actor: &zen_agent_domain::ActorContext,
        project: &ProjectId,
        platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamProjectQuotas> {
        super::team_quotas::project(self, actor, project, None, platform_limit).await
    }
    async fn set_project_quotas(
        &self,
        actor: &zen_agent_domain::ActorContext,
        project: &ProjectId,
        patch: &zen_agent_domain::TeamProjectQuotaPatch,
        platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamProjectQuotas> {
        super::team_quotas::project(self, actor, project, Some(patch), platform_limit).await
    }
    async fn create_user(&self, user: &TeamUser) -> Result<TeamUser> {
        let now = now_rfc3339()?;
        sqlx::query(
            "INSERT INTO team_users(user_id,display_name,org_role,enabled,created_at,updated_at) \
             VALUES(?,?,?,?,?,?)",
        )
        .bind(user.user_id.0.to_string())
        .bind(&user.display_name)
        .bind(user.org_role.as_str())
        .bind(i64::from(user.enabled))
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|error| unique_error(error, "team.user.already_exists"))?;
        Ok(user.clone())
    }

    async fn get_user(&self, user_id: &UserId) -> Result<Option<TeamUser>> {
        let row = sqlx::query(
            "SELECT user_id,display_name,org_role,enabled FROM team_users WHERE user_id=?",
        )
        .bind(user_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.as_ref().map(map_user_row).transpose()
    }

    async fn list_users(&self) -> Result<Vec<TeamUser>> {
        let rows = sqlx::query(
            "SELECT user_id,display_name,org_role,enabled FROM team_users ORDER BY display_name,user_id",
        )
        .fetch_all(&self.read_pool)
        .await?;
        rows.iter().map(map_user_row).collect()
    }

    async fn list_enabled_project_maintainers(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<TeamUser>> {
        let rows = sqlx::query(
            "SELECT u.user_id,u.display_name,u.org_role,u.enabled FROM team_users u \
             JOIN team_project_members m ON m.user_id=u.user_id \
             JOIN team_projects p ON p.project_id=m.project_id \
             WHERE p.project_id=? AND p.enabled=1 AND m.project_role='maintainer' AND u.enabled=1 \
             ORDER BY u.user_id",
        )
        .bind(project_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;
        rows.iter().map(map_user_row).collect()
    }

    async fn list_provider_identities(
        &self,
        user_id: &UserId,
    ) -> Result<Vec<zen_agent_ports::TeamProviderIdentity>> {
        let rows = sqlx::query(
            "SELECT i.provider,i.external_user_id FROM team_user_identities i \
             JOIN team_users u ON u.user_id=i.user_id \
             WHERE i.user_id=? AND u.enabled=1 ORDER BY i.provider,i.external_user_id",
        )
        .bind(user_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(zen_agent_ports::TeamProviderIdentity {
                    provider: row.try_get("provider")?,
                    external_user_id: row.try_get("external_user_id")?,
                })
            })
            .collect()
    }

    async fn find_user_by_identity(
        &self,
        provider: &str,
        external_user_id: &str,
    ) -> Result<Option<TeamUser>> {
        let row = sqlx::query(
            "SELECT u.user_id,u.display_name,u.org_role,u.enabled FROM team_users u \
             JOIN team_user_identities i ON i.user_id=u.user_id \
             WHERE i.provider=? AND i.external_user_id=?",
        )
        .bind(provider)
        .bind(external_user_id)
        .fetch_optional(&self.read_pool)
        .await?;
        row.as_ref().map(map_user_row).transpose()
    }

    async fn link_identity(
        &self,
        user_id: &UserId,
        provider: &str,
        external_user_id: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO team_user_identities(provider,external_user_id,user_id,created_at) \
             VALUES(?,?,?,?)",
        )
        .bind(provider)
        .bind(external_user_id)
        .bind(user_id.0.to_string())
        .bind(now_rfc3339()?)
        .execute(&self.pool)
        .await
        .map_err(|error| unique_error(error, "team.identity.already_linked"))?;
        Ok(())
    }

    async fn set_user_enabled(&self, user_id: &UserId, enabled: bool) -> Result<()> {
        let result = sqlx::query("UPDATE team_users SET enabled=?,updated_at=? WHERE user_id=?")
            .bind(i64::from(enabled))
            .bind(now_rfc3339()?)
            .bind(user_id.0.to_string())
            .execute(&self.pool)
            .await
            .map_err(super::team_schema::account_update_error)?;
        anyhow::ensure!(result.rows_affected() == 1, "team.user.not_found");
        Ok(())
    }

    async fn create_project(&self, project: &TeamProject) -> Result<TeamProject> {
        sqlx::query(
            "INSERT INTO team_projects(project_id,name,enabled,created_at) VALUES(?,?,?,?)",
        )
        .bind(project.project_id.0.to_string())
        .bind(&project.name)
        .bind(i64::from(project.enabled))
        .bind(now_rfc3339()?)
        .execute(&self.pool)
        .await
        .map_err(|error| unique_error(error, "team.project.already_exists"))?;
        Ok(project.clone())
    }

    async fn get_project(&self, project_id: &ProjectId) -> Result<Option<TeamProject>> {
        let row =
            sqlx::query("SELECT project_id,name,enabled FROM team_projects WHERE project_id=?")
                .bind(project_id.0.to_string())
                .fetch_optional(&self.read_pool)
                .await?;
        row.as_ref().map(map_project_row).transpose()
    }

    async fn set_project_member(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
        role: ProjectRole,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO team_project_members(project_id,user_id,project_role,created_at) \
             VALUES(?,?,?,?) ON CONFLICT(project_id,user_id) \
             DO UPDATE SET project_role=excluded.project_role",
        )
        .bind(project_id.0.to_string())
        .bind(user_id.0.to_string())
        .bind(role.as_str())
        .bind(now_rfc3339()?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn project_role(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
    ) -> Result<Option<ProjectRole>> {
        let value: Option<String> = sqlx::query_scalar(
            "SELECT project_role FROM team_project_members WHERE project_id=? AND user_id=?",
        )
        .bind(project_id.0.to_string())
        .bind(user_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        value
            .as_deref()
            .map(ProjectRole::from_persistence)
            .transpose()
    }

    async fn remove_project_member(&self, project_id: &ProjectId, user_id: &UserId) -> Result<()> {
        sqlx::query("DELETE FROM team_project_members WHERE project_id=? AND user_id=?")
            .bind(project_id.0.to_string())
            .bind(user_id.0.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl WorkspaceStorePort for SqliteRuntimeStateStore {
    async fn owned_workspace_page(
        &self,
        actor: &zen_agent_domain::ActorContext,
        after: Option<&str>,
        limit: usize,
    ) -> Result<zen_agent_domain::OwnedWorkspacePage> {
        super::team_management::owned_workspaces(self, actor, after, limit).await
    }
    async fn create_owned_workspace(
        &self,
        actor: &zen_agent_domain::ActorContext,
        name: &str,
        project: Option<&ProjectId>,
    ) -> Result<Workspace> {
        super::team_management::create_workspace(self, actor, name, project).await
    }
    async fn ensure_default_workspace(&self, owner_id: &UserId) -> Result<Workspace> {
        let now = now_rfc3339()?;
        sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,name,is_default,created_at,updated_at) VALUES(?,?,?,1,?,?) ON CONFLICT(owner_id) WHERE is_default=1 DO NOTHING")
            .bind(Uuid::new_v4().to_string()).bind(owner_id.0.to_string())
            .bind("Default").bind(&now).bind(&now).execute(&self.pool).await?;
        self.default_workspace_for(owner_id)
            .await?
            .ok_or_else(|| anyhow!("workspace.default_unavailable"))
    }

    async fn create_workspace(&self, workspace: &Workspace) -> Result<Workspace> {
        let now = now_rfc3339()?;
        sqlx::query(
            "INSERT INTO team_workspaces(workspace_id,owner_id,project_id,name,container_image,\
             is_default,archived,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)",
        )
        .bind(&workspace.workspace_id.0)
        .bind(workspace.owner_id.0.to_string())
        .bind(workspace.project_id.map(|id| id.0.to_string()))
        .bind(&workspace.name)
        .bind(&workspace.container_image)
        .bind(i64::from(workspace.is_default))
        .bind(i64::from(workspace.archived))
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|error| {
            if workspace.is_default {
                unique_error(error, "team.workspace.default_already_exists")
            } else {
                unique_error(error, "team.workspace.already_exists")
            }
        })?;
        Ok(workspace.clone())
    }

    async fn get_workspace(
        &self,
        owner_id: &UserId,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<Workspace>> {
        let row = sqlx::query(
            "SELECT workspace_id,owner_id,project_id,name,container_image,is_default,archived \
             FROM team_workspaces WHERE workspace_id=? AND owner_id=?",
        )
        .bind(&workspace_id.0)
        .bind(owner_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.as_ref().map(map_workspace_row).transpose()
    }

    async fn default_workspace_for(&self, owner_id: &UserId) -> Result<Option<Workspace>> {
        let row = sqlx::query(
            "SELECT workspace_id,owner_id,project_id,name,container_image,is_default,archived \
             FROM team_workspaces WHERE owner_id=? AND is_default=1",
        )
        .bind(owner_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.as_ref().map(map_workspace_row).transpose()
    }

    async fn list_workspaces_for(&self, owner_id: &UserId) -> Result<Vec<Workspace>> {
        let rows = sqlx::query(
            "SELECT workspace_id,owner_id,project_id,name,container_image,is_default,archived \
             FROM team_workspaces WHERE owner_id=? ORDER BY created_at,workspace_id",
        )
        .bind(owner_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;
        rows.iter().map(map_workspace_row).collect()
    }
}

fn now_rfc3339() -> Result<String> {
    Ok(OffsetDateTime::now_utc().format(&Rfc3339)?)
}

fn parse_user_id(value: &str) -> Result<UserId> {
    Ok(UserId(Uuid::parse_str(value)?))
}

fn parse_workspace_id(value: &str) -> WorkspaceId {
    WorkspaceId(value.to_owned())
}

fn map_user_row(row: &SqliteRow) -> Result<TeamUser> {
    let org_role: String = row.try_get("org_role")?;
    Ok(TeamUser {
        user_id: parse_user_id(&row.try_get::<String, _>("user_id")?)?,
        display_name: row.try_get("display_name")?,
        org_role: OrgRole::from_persistence(&org_role)?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
    })
}

fn map_project_row(row: &SqliteRow) -> Result<TeamProject> {
    Ok(TeamProject {
        project_id: ProjectId(Uuid::parse_str(&row.try_get::<String, _>("project_id")?)?),
        name: row.try_get("name")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
    })
}

fn map_workspace_row(row: &SqliteRow) -> Result<Workspace> {
    let project_id: Option<String> = row.try_get("project_id")?;
    Ok(Workspace {
        workspace_id: parse_workspace_id(&row.try_get::<String, _>("workspace_id")?),
        owner_id: parse_user_id(&row.try_get::<String, _>("owner_id")?)?,
        project_id: project_id
            .as_deref()
            .map(|value| Ok::<_, anyhow::Error>(ProjectId(Uuid::parse_str(value)?)))
            .transpose()?,
        name: row.try_get("name")?,
        container_image: row.try_get("container_image")?,
        is_default: row.try_get::<i64, _>("is_default")? != 0,
        archived: row.try_get::<i64, _>("archived")? != 0,
    })
}

fn unique_error(error: sqlx::Error, code: &'static str) -> anyhow::Error {
    if is_unique_violation(&error) {
        anyhow!(code)
    } else {
        anyhow::Error::from(error)
    }
}

fn is_unique_violation(error: &sqlx::Error) -> bool {
    if let sqlx::Error::Database(database) = error {
        if matches!(database.code().as_deref(), Some("1555") | Some("2067")) {
            return true;
        }
    }
    error.to_string().contains("UNIQUE constraint failed")
}
