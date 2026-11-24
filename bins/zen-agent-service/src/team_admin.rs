use anyhow::Result;
use clap::Subcommand;
use std::sync::Arc;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::team_auth::TeamAuthService;
use zen_agent_app::team_iam::TeamIdentityService;
use zen_agent_domain::{
    ExternalIdentity, OrgRole, ProjectId, ProjectRole, TeamProject, TeamUser, UserId,
};
use zen_agent_ports::TeamIdentityStorePort;

/// Host-only account/project bootstrap. It opens the SQLite file directly and
/// never starts a listener, so it cannot become a remote admin surface.
#[derive(Debug, Subcommand)]
pub enum TeamAdminCommand {
    CreateUser {
        #[arg(long)]
        display_name: String,
        #[arg(long, default_value = "member")]
        org_role: String,
        /// Stable id for re-running the same bootstrap; a new UUID otherwise.
        #[arg(long)]
        user_id: Option<String>,
    },
    /// Link a known Feishu identity to an existing team member.
    LinkFeishuIdentity {
        #[arg(long)]
        user_id: String,
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        tenant_key: String,
        #[arg(long)]
        open_id: String,
    },
    ListUsers,
    DisableUser {
        #[arg(long)]
        user_id: String,
    },
    /// Recover an existing account from the host. The user must log in again.
    EnableUser {
        #[arg(long)]
        user_id: String,
    },
    CreateProject {
        #[arg(long)]
        name: String,
        #[arg(long)]
        project_id: Option<String>,
    },
    AddMember {
        #[arg(long)]
        project_id: String,
        #[arg(long)]
        user_id: String,
        #[arg(long, default_value = "developer")]
        role: String,
    },
    /// Issue a short-lived one-time pairing code for host bootstrap or recovery.
    IssuePairingCode {
        #[arg(long)]
        user_id: String,
        #[arg(long)]
        device_kind: Option<String>,
        #[arg(long, default_value = "")]
        label: String,
        #[arg(long, default_value_t = 600)]
        ttl_secs: u32,
    },
    /// Revoke an unredeemed one-time pairing code.
    RevokePairingCode {
        #[arg(long)]
        pairing_id: String,
    },
}

pub async fn run(database_url: &str, command: TeamAdminCommand) -> Result<()> {
    let store = if crate::grpc::sqlite_database_path(database_url).is_ok_and(|path| path.is_dir()) {
        // Accept the configured fenced directory as well as a legacy/bootstrap file.
        let report = crate::inspect_team_open_gate(database_url).await?;
        let runtime_url = format!(
            "sqlite://{}",
            report.database_path.to_string_lossy().replace('\\', "/")
        );
        SqliteRuntimeStateStore::connect(&runtime_url).await?
    } else {
        SqliteRuntimeStateStore::connect(database_url).await?
    };
    match command {
        TeamAdminCommand::CreateUser {
            display_name,
            org_role,
            user_id,
        } => {
            let org_role = OrgRole::parse(&org_role)
                .ok_or_else(|| anyhow::anyhow!("team.user.unknown_org_role"))?;
            let user = TeamUser {
                user_id: UserId(parse_uuid(user_id.as_deref())?),
                display_name,
                org_role,
                enabled: true,
            };
            let stored = store.create_user(&user).await?;
            println!("user_id: {}", stored.user_id.0);
            println!("org_role: {}", stored.org_role.as_str());
        }
        TeamAdminCommand::LinkFeishuIdentity {
            user_id,
            app_id,
            tenant_key,
            open_id,
        } => {
            let user_id = UserId(parse_uuid(Some(&user_id))?);
            let identity = ExternalIdentity::feishu(&app_id, &tenant_key, &open_id)?;
            let service = TeamIdentityService::new(Arc::new(store));
            service.link_registered(&user_id, &identity).await?;
            println!(
                "user_id: {} identity_provider: feishu linked: true",
                user_id.0
            );
        }
        TeamAdminCommand::ListUsers => {
            for user in store.list_users().await? {
                println!(
                    "user_id: {} display_name: {} org_role: {} enabled: {}",
                    user.user_id.0,
                    user.display_name,
                    user.org_role.as_str(),
                    user.enabled
                );
            }
        }
        TeamAdminCommand::DisableUser { user_id } => {
            let user_id = UserId(parse_uuid(Some(&user_id))?);
            store.set_user_enabled(&user_id, false).await?;
            println!("user_id: {} enabled: false", user_id.0);
        }
        TeamAdminCommand::EnableUser { user_id } => {
            let user_id = UserId(parse_uuid(Some(&user_id))?);
            store.set_user_enabled(&user_id, true).await?;
            println!("user_id: {} enabled: true", user_id.0);
        }
        TeamAdminCommand::CreateProject { name, project_id } => {
            let project = TeamProject {
                project_id: ProjectId(parse_uuid(project_id.as_deref())?),
                name,
                enabled: true,
            };
            let stored = store.create_project(&project).await?;
            println!("project_id: {}", stored.project_id.0);
        }
        TeamAdminCommand::AddMember {
            project_id,
            user_id,
            role,
        } => {
            let project_id = ProjectId(parse_uuid(Some(&project_id))?);
            let user_id = UserId(parse_uuid(Some(&user_id))?);
            let role = ProjectRole::parse(&role)
                .ok_or_else(|| anyhow::anyhow!("team.project.unknown_role"))?;
            store
                .set_project_member(&project_id, &user_id, role)
                .await?;
            println!(
                "project_id: {} user_id: {} role: {}",
                project_id.0,
                user_id.0,
                role.as_str()
            );
        }
        TeamAdminCommand::IssuePairingCode {
            user_id,
            device_kind,
            label,
            ttl_secs,
        } => {
            let user_id = UserId(parse_uuid(Some(&user_id))?);
            let store = Arc::new(store);
            let auth = TeamAuthService::for_pairing_admin(store.clone(), store);
            let issued = auth
                .issue_pairing_code(
                    user_id,
                    None,
                    device_kind.as_deref(),
                    &label,
                    Some(ttl_secs),
                )
                .await?;
            println!("pairing_id: {}", issued.pairing_id);
            println!("user_id: {}", issued.user_id.0);
            println!("pairing_code: {}", issued.pairing_code);
            println!(
                "allowed_device_kind: {}",
                issued.allowed_device_kind.as_deref().unwrap_or("any")
            );
            println!("expires_at: {}", issued.expires_at);
            println!("expires_in: {}", issued.expires_in);
        }
        TeamAdminCommand::RevokePairingCode { pairing_id } => {
            let store = Arc::new(store);
            let auth = TeamAuthService::for_pairing_admin(store.clone(), store);
            let revoked = auth.revoke_pairing_code(&pairing_id, None).await?;
            println!("pairing_id: {} revoked: {}", pairing_id, revoked);
        }
    }
    Ok(())
}

fn parse_uuid(value: Option<&str>) -> Result<Uuid> {
    match value {
        Some(value) => Ok(Uuid::parse_str(value)?),
        None => Ok(Uuid::new_v4()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{Command, FromArgMatches};

    #[test]
    fn link_feishu_identity_arguments() -> Result<()> {
        let args = [
            "team-admin",
            "link-feishu-identity",
            "--user-id",
            "00000000-0000-0000-0000-000000000001",
            "--app-id",
            "cli_app",
            "--tenant-key",
            "tenant-a",
            "--open-id",
            "ou_member",
        ];
        let matches = TeamAdminCommand::augment_subcommands(Command::new("team-admin"))
            .try_get_matches_from(args)?;
        assert!(matches!(TeamAdminCommand::from_arg_matches(&matches)?,
            TeamAdminCommand::LinkFeishuIdentity { user_id, app_id, tenant_key, open_id }
                if user_id == args[3] && app_id == args[5] && tenant_key == args[7] && open_id == args[9]));
        for missing in ["--user-id", "--app-id", "--tenant-key", "--open-id"] {
            let filtered: Vec<&str> = args
                .iter()
                .enumerate()
                .filter(|(index, arg)| {
                    **arg != missing && (*index == 0 || args[*index - 1] != missing)
                })
                .map(|(_, arg)| *arg)
                .collect();
            assert!(
                TeamAdminCommand::augment_subcommands(Command::new("team-admin"))
                    .try_get_matches_from(filtered)
                    .is_err(),
                "{missing} must be required"
            );
        }
        Ok(())
    }
}
