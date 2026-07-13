use async_trait::async_trait;
use serde::Serialize;
use std::{env, fs, path::PathBuf};
use zen_agent_client::{
    ClientError, McpServerOperatorSnapshot, ReadinessSnapshot, DEFAULT_SERVICE_ENDPOINT,
};
use zen_agent_core::{load_client_profile_config, LocalProfileLayout};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DoctorCheckStatus {
    Pass,
    Warn,
    Fail,
    Skipped,
}

impl DoctorCheckStatus {
    fn human_label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
            Self::Skipped => "SKIP",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorCheckResult {
    pub name: &'static str,
    pub status: DoctorCheckStatus,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
}

impl DoctorCheckResult {
    pub fn pass(name: &'static str, message: impl Into<String>) -> Self {
        Self {
            name,
            status: DoctorCheckStatus::Pass,
            message: message.into(),
            remediation: None,
        }
    }

    pub fn warn(
        name: &'static str,
        message: impl Into<String>,
        remediation: impl Into<String>,
    ) -> Self {
        Self {
            name,
            status: DoctorCheckStatus::Warn,
            message: message.into(),
            remediation: Some(remediation.into()),
        }
    }

    pub fn fail(
        name: &'static str,
        message: impl Into<String>,
        remediation: impl Into<String>,
    ) -> Self {
        Self {
            name,
            status: DoctorCheckStatus::Fail,
            message: message.into(),
            remediation: Some(remediation.into()),
        }
    }

    pub fn skipped(name: &'static str, message: impl Into<String>) -> Self {
        Self {
            name,
            status: DoctorCheckStatus::Skipped,
            message: message.into(),
            remediation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub checks: Vec<DoctorCheckResult>,
    pub exit_code: i32,
}

impl DoctorReport {
    pub fn from_checks(checks: Vec<DoctorCheckResult>, service_unreachable: bool) -> Self {
        let has_failure = checks
            .iter()
            .any(|check| check.status == DoctorCheckStatus::Fail);
        let exit_code = if service_unreachable {
            2
        } else if has_failure {
            1
        } else {
            0
        };
        Self {
            ok: !has_failure,
            checks,
            exit_code,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorOptions {
    pub endpoint: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub continue_on_failure: bool,
}

#[async_trait]
pub trait DoctorBackend: Send + Sync {
    async fn probe(&self, endpoint: &str) -> Result<(), ClientError>;
    async fn readiness(&self, endpoint: &str) -> Result<ReadinessSnapshot, ClientError>;
    async fn mcp_servers(
        &self,
        endpoint: &str,
    ) -> Result<Vec<McpServerOperatorSnapshot>, ClientError>;
}

pub fn render_doctor_human(report: &DoctorReport) -> String {
    let mut lines = Vec::new();
    for check in &report.checks {
        lines.push(format!(
            "[{}] {}: {}",
            check.status.human_label(),
            check.name,
            check.message
        ));
        if let Some(remediation) = &check.remediation {
            lines.push(format!("  remediation: {remediation}"));
        }
    }
    lines.push(format!("doctor_exit_code: {}", report.exit_code));
    format!("{}\n", lines.join("\n"))
}

pub fn render_doctor_json(report: &DoctorReport) -> anyhow::Result<String> {
    Ok(format!("{}\n", serde_json::to_string_pretty(report)?))
}
struct DoctorLocalPreflight {
    endpoint: Option<String>,
    profile_check: DoctorCheckResult,
    config_check: DoctorCheckResult,
}

fn inspect_local_profile(options: &DoctorOptions) -> DoctorLocalPreflight {
    let profile_dir = options
        .profile_dir
        .clone()
        .unwrap_or_else(zen_agent_client::default_profile_dir);
    let layout = LocalProfileLayout::from_profile_dir(&profile_dir);
    let profile_check = match fs::read_dir(&layout.profile_dir) {
        Ok(_) => DoctorCheckResult::pass(
            "profile_dir",
            format!(
                "profile directory is readable: {}",
                layout.profile_dir.display()
            ),
        ),
        Err(error) => DoctorCheckResult::fail(
            "profile_dir",
            format!(
                "profile directory is not readable: {}",
                zen_agent_client::redact_sensitive(&error.to_string())
            ),
            format!(
                "Create the directory and grant read access: {}",
                layout.profile_dir.display()
            ),
        ),
    };

    let loaded_config = load_client_profile_config(&layout.client_config_path);
    let config_check = match &loaded_config {
        Ok(Some(_)) => DoctorCheckResult::pass("client_config", "client_config.json is valid"),
        Ok(None) => DoctorCheckResult::pass(
            "client_config",
            "client_config.json is absent; default or explicit endpoint applies",
        ),
        Err(error) => DoctorCheckResult::fail(
            "client_config",
            format!(
                "client_config.json is invalid: {}",
                zen_agent_client::redact_sensitive(&error.to_string())
            ),
            "Fix the JSON syntax or remove the file to use the default endpoint.",
        ),
    };

    let endpoint = options
        .endpoint
        .clone()
        .or_else(|| env::var("ZEN_AGENT_ENDPOINT").ok())
        .or_else(|| {
            loaded_config
                .ok()
                .flatten()
                .map(|config| config.service_endpoint)
        })
        .or_else(|| {
            if config_check.status == DoctorCheckStatus::Fail {
                None
            } else {
                Some(DEFAULT_SERVICE_ENDPOINT.to_owned())
            }
        });

    DoctorLocalPreflight {
        endpoint,
        profile_check,
        config_check,
    }
}

#[doc(hidden)]
pub fn inspect_local_checks_for_test(
    profile_dir: PathBuf,
    endpoint: Option<String>,
) -> Vec<DoctorCheckResult> {
    let preflight = inspect_local_profile(&DoctorOptions {
        endpoint,
        profile_dir: Some(profile_dir),
        continue_on_failure: false,
    });
    vec![preflight.profile_check, preflight.config_check]
}

#[doc(hidden)]
pub fn resolve_doctor_endpoint_for_test(
    endpoint: Option<String>,
    profile_dir: PathBuf,
) -> Option<String> {
    inspect_local_profile(&DoctorOptions {
        endpoint,
        profile_dir: Some(profile_dir),
        continue_on_failure: false,
    })
    .endpoint
}