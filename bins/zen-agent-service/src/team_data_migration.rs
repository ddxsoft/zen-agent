//! Explicit host maintenance. Scan is read-only; confirmation mode has no Runtime.
use anyhow::{ensure, Context, Result};
use clap::Subcommand;
use std::path::PathBuf;
use std::{path::Path, sync::Arc};
use zen_agent_adapters::{scan_team_data, TeamDataScanSources};
use zen_agent_ports::{TeamIdentityStorePort, TeamLoginStorePort};

#[derive(Debug, Subcommand)]
pub enum TeamDataCommand {
    /// Read-only inventory of the explicit deployment configuration and retained data.
    Scan {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        output: PathBuf,
        /// Original upgrade root retained in backup Session path fields.
        #[arg(long, requires = "backup_root")]
        backup_of_root: Option<PathBuf>,
        #[arg(long, requires = "backup_of_root")]
        backup_root: Option<PathBuf>,
    },
    /// Stage hash-bound proposals as the currently authenticated administrator.
    Propose {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        report: PathBuf,
        #[arg(long)]
        mapping: PathBuf,
        /// env:NAME holding an existing administrator Zen token; never a raw token.
        #[arg(long)]
        admin_token_ref: String,
    },
    /// Expose only the original login flow and target-user confirmation routes.
    ServeConfirmations {
        #[arg(long)]
        config: PathBuf,
    },
    /// Apply approved ownership changes only to a stopped independent copy.
    Apply {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        report: PathBuf,
        #[arg(long)]
        upgrade_root: PathBuf,
        #[arg(long)]
        backup_root: PathBuf,
        #[arg(long)]
        backup_config: PathBuf,
        #[arg(long)]
        backup_report: PathBuf,
    },
}

fn load_sources(
    config: PathBuf,
) -> Result<(
    zen_agent_core::ServiceProfileConfig,
    PathBuf,
    TeamDataScanSources,
)> {
    // Source selection must not silently diverge from the maintenance manifest.
    for key in [
        "ZEN_AGENT_DATABASE_URL",
        "ZEN_AGENT_WORKSPACE_ROOT",
        "ZEN_AGENT_PROFILE_DIR",
    ] {
        ensure!(
            std::env::var_os(key).is_none(),
            "team.data.explicit_config_requires_no_path_overrides"
        );
    }
    let config = std::fs::canonicalize(config)?;
    let profile = zen_agent_core::load_service_profile_config(&config)?
        .context("team.data.config_missing")?;
    let original_profile = profile.clone();
    let profile_dir = config.parent().context("team.data.config_invalid")?;
    let layout = zen_agent_core::LocalProfileLayout::from_profile_dir(profile_dir);
    let database = crate::grpc::sqlite_database_path(
        &profile
            .database_url
            .unwrap_or_else(|| layout.database_url()),
    )?;
    // Matches normal service path semantics: workspace_root is CWD-relative,
    // mobile access paths are profile-relative. Formal deployment uses absolute paths.
    let workspace = profile
        .workspace_root
        .map(PathBuf::from)
        .unwrap_or_else(|| profile_dir.parent().unwrap_or(profile_dir).to_path_buf());
    let workspace = if workspace.is_absolute() {
        workspace
    } else {
        std::env::current_dir()?.join(workspace)
    };
    let access = profile
        .mobile_http
        .map(|mobile| {
            if mobile.access_database_path.is_absolute() {
                mobile.access_database_path
            } else {
                profile_dir.join(mobile.access_database_path)
            }
        })
        .or_else(|| {
            let retained = profile_dir.join("access.sqlite3");
            retained.is_file().then_some(retained)
        });
    let mut roots = vec![
        workspace.join("file-bytes"),
        workspace.join("repository-jobs"),
    ];
    if database.is_dir() {
        roots.push(database.clone());
    }
    if workspace.is_dir() {
        for entry in std::fs::read_dir(&workspace)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok()
            {
                roots.push(entry.path());
            }
        }
    }
    if let Some(semantic) = profile.semantic_memory {
        if !semantic.artifact_dir.as_os_str().is_empty() {
            roots.push(semantic.artifact_dir);
        }
        if !semantic.identity_manifest.as_os_str().is_empty() {
            roots.push(semantic.identity_manifest);
        }
    }
    let sources = TeamDataScanSources {
        runtime_database: database,
        access_database: access,
        file_roots: roots,
    };
    Ok((original_profile, profile_dir.to_path_buf(), sources))
}

fn load_json<T: serde::de::DeserializeOwned>(path: &Path, maximum: u64) -> Result<T> {
    ensure!(
        std::fs::metadata(path)?.len() <= maximum,
        "team.data.input_too_large"
    );
    serde_json::from_slice(&std::fs::read(path)?)
        .map_err(|_| anyhow::anyhow!("team.data.invalid_input_file"))
}
fn require_team(
    profile: &zen_agent_core::ServiceProfileConfig,
) -> Result<&zen_agent_core::AuthProfileConfig> {
    let auth = profile
        .auth
        .as_ref()
        .context("team.data.team_mode_required")?;
    ensure!(
        auth.mode == zen_agent_core::AuthMode::TeamEnforced,
        "team.data.team_mode_required"
    );
    Ok(auth)
}

pub async fn run(command: TeamDataCommand) -> Result<()> {
    match command {
        TeamDataCommand::Scan {
            config,
            output,
            backup_of_root,
            backup_root,
        } => {
            ensure!(!output.try_exists()?, "team.data.output_already_exists");
            let (_, _, sources) = load_sources(config)?;
            let report = match (backup_of_root, backup_root) {
                (Some(upgrade), Some(backup)) => {
                    zen_agent_adapters::scan_team_data_backup(&sources, &upgrade, &backup).await?
                }
                (None, None) => scan_team_data(&sources).await?,
                _ => anyhow::bail!("team.data.backup_roots_required"),
            };
            report.write_new(&output)?;
            // Keep old identities and paths in the protected report, never stdout/logs.
            println!(
                "team.data.scan_complete: databases={}, items={}, issues={}",
                report.databases.len(),
                report.items.len(),
                report.issues.len()
            );
            Ok(())
        }
        TeamDataCommand::Propose {
            config,
            report,
            mapping,
            admin_token_ref,
        } => {
            zen_agent_core::validate_env_secret_ref("admin_token_ref", &admin_token_ref)?;
            let (profile, profile_dir, sources) = load_sources(config)?;
            require_team(&profile)?;
            let _owner = crate::mobile::ProfileOwner::acquire(&profile_dir)?;
            let report: zen_agent_adapters::TeamDataScanReport =
                load_json(&report, 64 * 1024 * 1024)?;
            let mapping: zen_agent_adapters::TeamDataMapping = load_json(&mapping, 1024 * 1024)?;
            let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_team_data_maintenance(
                &sources.runtime_database,
            )
            .await?;
            let token = crate::config::resolve_feishu_secret(&admin_token_ref)?;
            ensure!(
                token.starts_with("zen_")
                    && token.len() == 68
                    && token[4..].bytes().all(|c| c.is_ascii_hexdigit()),
                "team.data.admin_token_invalid"
            );
            let user_id = store
                .token_user(
                    &zen_agent_app::team_auth::credential_hash(&token),
                    time::OffsetDateTime::now_utc().unix_timestamp(),
                )
                .await?
                .context("team.data.admin_token_invalid")?;
            drop(token);
            let user = store
                .get_user(&user_id)
                .await?
                .filter(|u| u.enabled && u.org_role == zen_agent_domain::OrgRole::Admin)
                .context("team.data.admin_required")?;
            let actor = zen_agent_domain::ActorContext::from_verified(
                &user,
                zen_agent_domain::ExecutionOrigin::LocalInteractive,
            );
            store
                .stage_team_data_proposals(&actor, &sources, &report, &mapping)
                .await?;
            println!("team.data.proposals_staged");
            Ok(())
        }
        TeamDataCommand::ServeConfirmations { config } => {
            let (profile, profile_dir, sources) = load_sources(config)?;
            let auth = require_team(&profile)?;
            let address: std::net::SocketAddr = auth
                .listen_address
                .parse()
                .context("team.data.invalid_auth_listener")?;
            ensure!(
                address.ip().is_loopback(),
                "team.data.protected_loopback_required"
            );
            let _owner = crate::mobile::ProfileOwner::acquire(&profile_dir)?;
            let store = Arc::new(
                zen_agent_adapters::SqliteRuntimeStateStore::connect_team_data_maintenance(
                    &sources.runtime_database,
                )
                .await?,
            );
            let ingress = crate::team_auth::TeamIngress::authentication_only(
                profile.feishu.as_ref(),
                store,
                None,
            )
            .await?;
            let listener = tokio::net::TcpListener::bind(address).await?;
            axum::serve(listener, crate::team_auth::confirmations_router(ingress))
                .with_graceful_shutdown(crate::mobile::shutdown_signal())
                .await?;
            Ok(())
        }
        TeamDataCommand::Apply {
            config,
            report,
            upgrade_root,
            backup_root,
            backup_config,
            backup_report,
        } => {
            let (profile, profile_dir, sources) = load_sources(config)?;
            require_team(&profile)?;
            let (_, backup_profile_dir, backup_sources) = load_sources(backup_config)?;
            let upgrade = std::fs::canonicalize(&upgrade_root)?;
            let backup = std::fs::canonicalize(&backup_root)?;
            ensure!(
                !upgrade.starts_with(&backup) && !backup.starts_with(&upgrade),
                "team.data.independent_backup_required"
            );
            ensure!(
                profile_dir.starts_with(&upgrade) && backup_profile_dir.starts_with(&backup),
                "team.data.profile_not_copied"
            );
            // The ordinary service and confirmation listener use the same lock.
            // Also exclude a service opening the backup while it is verified.
            let _owner = crate::mobile::ProfileOwner::acquire(&profile_dir)?;
            let _backup_owner = crate::mobile::ProfileOwner::acquire(&backup_profile_dir)?;
            let report: zen_agent_adapters::TeamDataScanReport =
                load_json(&report, 64 * 1024 * 1024)?;
            let backup_report = load_json(&backup_report, 64 * 1024 * 1024)?;
            let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_team_data_maintenance(
                &sources.runtime_database,
            )
            .await?;
            store
                .apply_team_data(
                    &sources,
                    &report,
                    &zen_agent_adapters::TeamDataApplyGuard {
                        upgrade_root: upgrade,
                        backup_root: backup,
                        backup_sources,
                        backup_report,
                    },
                )
                .await?;
            println!(
                "team.data.apply_complete: source_items={}",
                report.items.len()
            );
            Ok(())
        }
    }
}
