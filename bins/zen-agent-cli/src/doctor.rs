use async_trait::async_trait;
use serde::Serialize;
use std::path::PathBuf;
use zen_agent_client::{ClientError, McpServerOperatorSnapshot, ReadinessSnapshot};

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