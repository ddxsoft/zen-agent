use anyhow::Result;
use clap::Subcommand;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{OrgRole, ProjectId, ProjectRole, TeamProject, TeamUser, UserId};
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
    ListUsers,
    DisableUser {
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
}

pub async fn run(database_url: &str, command: TeamAdminCommand) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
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
    }
    Ok(())
}

fn parse_uuid(value: Option<&str>) -> Result<Uuid> {
    match value {
        Some(value) => Ok(Uuid::parse_str(value)?),
        None => Ok(Uuid::new_v4()),
    }
}
