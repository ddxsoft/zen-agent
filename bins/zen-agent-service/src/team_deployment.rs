use std::path::PathBuf;

use serde::Serialize;

#[derive(Serialize)]
pub struct DeploymentReport {
    ready: bool,
    checks: Vec<DeploymentCheck>,
}

#[derive(Serialize)]
struct DeploymentCheck {
    name: &'static str,
    #[serde(flatten)]
    outcome: CheckOutcome,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum CheckOutcome {
    Passed,
    Failed {
        code: &'static str,
        action: &'static str,
    },
    #[cfg(target_os = "linux")]
    Skipped {
        code: &'static str,
    },
}

impl DeploymentReport {
    pub fn ready(&self) -> bool {
        self.ready
    }

    fn record(&mut self, name: &'static str, outcome: CheckOutcome) {
        self.ready &= matches!(outcome, CheckOutcome::Passed);
        self.checks.push(DeploymentCheck { name, outcome });
    }

    fn fail(&mut self, name: &'static str, code: &'static str, action: &'static str) {
        self.record(name, CheckOutcome::Failed { code, action });
    }

    #[cfg(target_os = "linux")]
    fn skip(&mut self, name: &'static str, code: &'static str) {
        self.record(name, CheckOutcome::Skipped { code });
    }
}

pub async fn check(profile_dir: PathBuf) -> DeploymentReport {
    let mut report = DeploymentReport {
        ready: true,
        checks: Vec::new(),
    };
    let config = match crate::config::resolve_team_service_config(None, None, Some(profile_dir)) {
        Ok(config) => config,
        Err(_) => {
            report.fail(
                "profile",
                "profile_invalid",
                "Check service.json and load the service account's environment.",
            );
            return report;
        }
    };
    if !matches!(crate::team_auth::team_mode(&config), Ok(true)) {
        report.fail(
            "profile",
            "team_profile_required",
            "Set auth.mode to team_enforced and use loopback service listeners.",
        );
        return report;
    }
    report.record("profile", CheckOutcome::Passed);
    #[cfg(target_os = "linux")]
    {
        linux::check_secret_backend(&mut report, &config);
        linux::check_workspace(&mut report, &config.workspace_root);
        linux::check_workspace_volume(&mut report, &config);
        linux::check_docker(&mut report, &config).await;
    }
    #[cfg(not(target_os = "linux"))]
    report.fail(
        "platform",
        "linux_required",
        "Run the preflight on the Linux Team service host.",
    );
    report
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{CheckOutcome, DeploymentReport};
    use crate::config::ResolvedServiceConfig;
    use std::{
        os::unix::fs::{chown, MetadataExt, PermissionsExt},
        path::Path,
        sync::Arc,
    };
    use zen_agent_adapters::{
        inspect_docker_service_root_policy, reject_hostile_docker_environment,
        verify_cli_authority, verify_cli_file_identity, verify_local_endpoint_identity,
        DockerSessionContainers, ProcessDockerCliTransport,
    };

    const TEAM_WORKSPACE_GID: u32 = 65532;

    pub(super) fn check_secret_backend(
        report: &mut DeploymentReport,
        config: &ResolvedServiceConfig,
    ) {
        use zen_agent_adapters::{EncryptedFileSecretBackend, SecretBackendPreflightError};

        let secret_config =
            crate::secret_backend::encrypted_config_for_profile_dir(&config.profile_dir);
        let backend = EncryptedFileSecretBackend::new(secret_config);
        match backend.preflight() {
            Ok(()) => report.record("secret_backend", CheckOutcome::Passed),
            Err(error) => {
                let action = match error {
                    SecretBackendPreflightError::KekUnavailable => {
                        "Provision a 32-byte KEK via systemd LoadCredentialEncrypted=zen-secret-kek or a 0600 file at <profile_dir>/secret.kek or /etc/zen-agent/secret.kek."
                    }
                    SecretBackendPreflightError::KekInsecureOwner => {
                        "Change the KEK file owner to the zen-agent service account UID."
                    }
                    SecretBackendPreflightError::KekInsecurePermissions => {
                        "Restrict KEK file permissions to 0600 (no group/other bits) and ensure it is a regular file."
                    }
                    SecretBackendPreflightError::KekInvalidFormat => {
                        "Provide a valid 32-byte raw, 64-char hex, or base64-encoded 32-byte KEK."
                    }
                    SecretBackendPreflightError::StoreInsecurePermissions => {
                        "Restrict secrets.enc.json permissions to 0600 and ensure it is not a symlink."
                    }
                    SecretBackendPreflightError::StoreUnwritable => {
                        "Ensure the encrypted secret store parent directory exists and is writable by the service account."
                    }
                };
                report.fail("secret_backend", error.code(), action);
            }
        }
    }

    pub(super) fn check_workspace(report: &mut DeploymentReport, root: &Path) {
        let probe = std::fs::canonicalize(root).and_then(|root| {
            tempfile::Builder::new()
                .prefix(".zen-team-preflight-")
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir_in(root)
        });
        let Ok(probe) = probe else {
            report.fail(
                "workspace",
                "workspace_unwritable",
                "Provision the Workspace root and grant the service account write and traversal access.",
            );
            report.skip("workspace_gid", "workspace_unavailable");
            return;
        };
        report.record("workspace", CheckOutcome::Passed);
        let group = std::fs::set_permissions(probe.path(), std::fs::Permissions::from_mode(0o770))
            .and_then(|()| chown(probe.path(), None, Some(TEAM_WORKSPACE_GID)))
            .and_then(|()| std::fs::symlink_metadata(probe.path()));
        if group.is_ok_and(|metadata| metadata.gid() == TEAM_WORKSPACE_GID) {
            report.record("workspace_gid", CheckOutcome::Passed);
        } else {
            report.fail(
                "workspace_gid",
                "workspace_gid_unavailable",
                "Grant the service account membership in GID 65532 and run again under its updated groups.",
            );
        }
        if probe.close().is_err() {
            report.fail(
                "workspace_cleanup",
                "workspace_cleanup_failed",
                "Check permissions on the Workspace root and its .zen-team-preflight-* directory.",
            );
        }
    }

    // Require a different filesystem, rather than a bind mount of the data disk.
    // The deployment runbook provisions the workspace filesystem at a fixed size.
    pub(super) fn check_workspace_volume(
        report: &mut DeploymentReport,
        config: &ResolvedServiceConfig,
    ) {
        let result = (|| -> anyhow::Result<bool> {
            let root = config.workspace_root.canonicalize()?;
            let workspace_device = std::fs::metadata(&root)?.dev();
            let parent = root
                .parent()
                .ok_or_else(|| anyhow::anyhow!("workspace filesystem root"))?;
            let database = crate::grpc::sqlite_database_path(&config.database_url)?;
            let database_parent = database
                .parent()
                .ok_or_else(|| anyhow::anyhow!("database parent missing"))?;
            let mut protected = vec![config.profile_dir.as_path(), database_parent];
            if database.exists() {
                protected.push(database.as_path());
            }
            if let Some(mobile) = &config.mobile_http {
                if mobile.access_database_path.exists() {
                    protected.push(mobile.access_database_path.as_path());
                }
                if let Some(parent) = mobile.access_database_path.parent() {
                    protected.push(parent);
                }
            }
            Ok(std::fs::metadata(parent)?.dev() != workspace_device
                && protected.iter().all(|path| {
                    std::fs::metadata(path).is_ok_and(|metadata| metadata.dev() != workspace_device)
                }))
        })();
        if matches!(result, Ok(true)) {
            report.record("workspace_volume", CheckOutcome::Passed);
        } else {
            report.fail(
                "workspace_volume",
                "workspace_volume_not_isolated",
                "Mount a fixed-capacity filesystem at workspace_root and keep the profile and SQLite databases on separate storage.",
            );
        }
    }

    pub(super) async fn check_docker(
        report: &mut DeploymentReport,
        config: &ResolvedServiceConfig,
    ) {
        let Some(docker) = config
            .sandbox
            .as_ref()
            .filter(|sandbox| sandbox.enabled)
            .and_then(|sandbox| sandbox.docker.as_ref())
            .filter(|docker| docker.enabled)
        else {
            report.fail(
                "docker_profile",
                "docker_not_configured",
                "Enable the pinned Docker Session image in sandbox.docker.",
            );
            return;
        };

        let cli_ok = if verify_cli_authority(docker)
            .and_then(|_| verify_cli_file_identity(docker))
            .is_err()
        {
            report.fail(
                "docker_cli",
                "docker_cli_invalid",
                "Check the configured Docker CLI path, file permissions and optional SHA-256 digest.",
            );
            false
        } else if reject_hostile_docker_environment(&std::env::vars().collect()).is_err() {
            report.fail(
                "docker_cli",
                "docker_environment_rejected",
                "Remove Docker host, context, TLS and proxy overrides from the service environment.",
            );
            false
        } else {
            report.record("docker_cli", CheckOutcome::Passed);
            true
        };
        let socket_ok = verify_local_endpoint_identity(docker).is_ok();
        if socket_ok {
            report.record("docker_socket", CheckOutcome::Passed);
        } else {
            report.fail(
                "docker_socket",
                "docker_socket_invalid",
                "Check the canonical local socket and its UID:GID:mode allowlist.",
            );
        }
        if !cli_ok || !socket_ok {
            report.skip("docker_daemon", "docker_control_unavailable");
            report.skip("docker_image", "docker_control_unavailable");
            return;
        }

        let root = config.profile_dir.join("sandbox-runtime");
        let containers = std::fs::symlink_metadata(&root)
            .ok()
            .filter(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
            .and_then(|_| inspect_docker_service_root_policy(&root).ok())
            .and_then(|policy| {
                DockerSessionContainers::new(
                    docker.clone(),
                    policy,
                    Arc::new(ProcessDockerCliTransport),
                )
                .ok()
            });
        let Some(containers) = containers else {
            report.fail(
                "docker_profile",
                "docker_runtime_policy_invalid",
                "Check the private sandbox-runtime directory, image metadata path and Session UID/GID 65532.",
            );
            report.skip("docker_daemon", "docker_runtime_policy_invalid");
            report.skip("docker_image", "docker_runtime_policy_invalid");
            return;
        };
        report.record("docker_profile", CheckOutcome::Passed);
        if containers.check_deployment_engine().await.is_err() {
            report.fail(
                "docker_daemon",
                "docker_daemon_unavailable",
                "Check service-account socket access, CLI authority, supported engine version/storage driver and platform.",
            );
            report.skip("docker_image", "docker_daemon_unavailable");
            return;
        }
        report.record("docker_daemon", CheckOutcome::Passed);
        match containers.check_deployment_image().await {
            Ok(()) => report.record("docker_image", CheckOutcome::Passed),
            Err(error) => report.fail(
                "docker_image",
                error
                    .downcast_ref::<zen_agent_domain::SandboxRuntimeError>()
                    .map_or("docker_image_invalid", |error| error.code().as_str()),
                "Provision the digest-pinned image locally and verify its platform, digests and metadata SHA-256.",
            ),
        }
    }
}
