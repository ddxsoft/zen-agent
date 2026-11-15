//! Host-only maintenance commands. No Runtime, writable store, listener or Secret resolution.
use anyhow::{ensure, Context, Result};
use clap::Subcommand;
use std::path::PathBuf;
use zen_agent_adapters::{scan_team_data, TeamDataScanSources};

#[derive(Debug, Subcommand)]
pub enum TeamDataCommand {
    /// Read-only inventory of the explicit deployment configuration and retained data.
    Scan {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
}

pub async fn run(command: TeamDataCommand) -> Result<()> {
    match command {
        TeamDataCommand::Scan { config, output } => {
            ensure!(!output.try_exists()?, "team.data.output_already_exists");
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
            let report = scan_team_data(&sources).await?;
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
    }
}
