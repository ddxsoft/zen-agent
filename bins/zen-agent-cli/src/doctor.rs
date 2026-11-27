use async_trait::async_trait;
use serde::Serialize;
use std::{env, fs, path::PathBuf};
use zen_agent_client::{
    load_client_profile_config, ClientError, KnowledgeListSnapshot, LocalProfileLayout,
    McpServerOperatorSnapshot, ProviderStatusSnapshot, ReadinessSnapshot, DEFAULT_SERVICE_ENDPOINT,
};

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

fn redact_output_text(value: impl Into<String>) -> String {
    let value = value.into();
    zen_agent_client::redact_sensitive(&value)
}

impl DoctorCheckResult {
    pub fn pass(name: &'static str, message: impl Into<String>) -> Self {
        Self {
            name,
            status: DoctorCheckStatus::Pass,
            message: redact_output_text(message),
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
            message: redact_output_text(message),
            remediation: Some(redact_output_text(remediation)),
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
            message: redact_output_text(message),
            remediation: Some(redact_output_text(remediation)),
        }
    }

    pub fn skipped(name: &'static str, message: impl Into<String>) -> Self {
        Self {
            name,
            status: DoctorCheckStatus::Skipped,
            message: redact_output_text(message),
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
    async fn provider_status(&self, endpoint: &str) -> Result<ProviderStatusSnapshot, ClientError>;
    async fn mcp_servers(
        &self,
        endpoint: &str,
    ) -> Result<Vec<McpServerOperatorSnapshot>, ClientError>;
    async fn knowledge_backends(
        &self,
        endpoint: &str,
    ) -> Result<KnowledgeListSnapshot, ClientError>;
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

/// Single-line summary of the checks that kept the report from passing.
///
/// The report itself is rendered through the success channel only, so the
/// failure path carries the actionable detail in the error message instead.
pub fn render_doctor_failure_summary(report: &DoctorReport) -> String {
    let mut parts = vec!["one or more local doctor checks failed".to_owned()];
    for check in &report.checks {
        if !matches!(
            check.status,
            DoctorCheckStatus::Fail | DoctorCheckStatus::Warn
        ) {
            continue;
        }
        let mut part = format!(
            "{} {}: {}",
            check.name,
            check.status.human_label(),
            check.message
        );
        if let Some(remediation) = &check.remediation {
            part.push_str(&format!(" [remediation: {remediation}]"));
        }
        parts.push(part);
    }
    if parts.len() == 1 {
        parts.push(format!("doctor_exit_code {}", report.exit_code));
    }
    parts.join("; ")
}

/// Machine-readable failure payload attached to the CLI error channel.
pub fn render_doctor_failure_details(report: &DoctorReport) -> serde_json::Value {
    serde_json::to_value(report).unwrap_or(serde_json::Value::Null)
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
fn classify_readiness(snapshot: ReadinessSnapshot) -> DoctorCheckResult {
    if snapshot.summary.blocked_count > 0 || snapshot.overall_state.eq_ignore_ascii_case("blocked")
    {
        let remediation = snapshot
            .next_actions
            .first()
            .cloned()
            .unwrap_or_else(|| "Run `zen readiness` and resolve blocked checks.".to_owned());
        DoctorCheckResult::fail(
            "readiness_summary",
            format!(
                "{} readiness checks are blocked",
                snapshot.summary.blocked_count
            ),
            remediation,
        )
    } else if snapshot.summary.warning_count > 0 {
        DoctorCheckResult::warn(
            "readiness_summary",
            format!(
                "{} readiness checks report warnings",
                snapshot.summary.warning_count
            ),
            "Run `zen readiness` for check-level next actions.",
        )
    } else {
        DoctorCheckResult::pass(
            "readiness_summary",
            format!(
                "{} readiness checks are ready",
                snapshot.summary.ready_count
            ),
        )
    }
}

fn classify_provider_tool_name_policy(
    api_format: &str,
    configured_policy: &str,
    effective_policy: &str,
) -> DoctorCheckResult {
    let message = format!(
        "tool-name policy configured={configured_policy}, effective={effective_policy}, algorithm=provider_safe_v1"
    );
    if matches!(api_format, "openai_compatible" | "anthropic_compatible")
        && effective_policy == "passthrough"
    {
        DoctorCheckResult::warn(
            "provider_tool_name_policy",
            message,
            "Set chat_model.tool_name_policy to auto and restart zen-agent-service.",
        )
    } else {
        DoctorCheckResult::pass("provider_tool_name_policy", message)
    }
}

#[doc(hidden)]
pub fn classify_provider_tool_name_policy_for_test(
    api_format: &str,
    configured_policy: &str,
    effective_policy: &str,
) -> DoctorCheckResult {
    classify_provider_tool_name_policy(api_format, configured_policy, effective_policy)
}

fn classify_mcp_servers(servers: Vec<McpServerOperatorSnapshot>) -> DoctorCheckResult {
    let enabled = servers
        .into_iter()
        .filter(|server| server.enabled)
        .collect::<Vec<_>>();
    if enabled.is_empty() {
        return DoctorCheckResult::pass("mcp_aggregate", "no MCP servers configured or enabled");
    }
    let failed = enabled
        .iter()
        .filter(|server| {
            server
                .latest_check
                .as_ref()
                .is_some_and(|check| !check.runtime_state.eq_ignore_ascii_case("ready"))
        })
        .count();
    if failed == enabled.len() {
        DoctorCheckResult::fail(
            "mcp_aggregate",
            format!("all {failed} enabled MCP servers have failed latest checks"),
            "Inspect each server with `zen mcp inspect <server-id>`.",
        )
    } else if failed > 0 {
        DoctorCheckResult::warn(
            "mcp_aggregate",
            format!(
                "{failed} of {} enabled MCP servers have failed latest checks",
                enabled.len()
            ),
            "Inspect failed servers with `zen mcp inspect <server-id>`.",
        )
    } else {
        DoctorCheckResult::pass(
            "mcp_aggregate",
            format!(
                "{} enabled MCP servers have no failed latest checks",
                enabled.len()
            ),
        )
    }
}

#[doc(hidden)]
pub fn classify_mcp_servers_for_test(servers: Vec<McpServerOperatorSnapshot>) -> DoctorCheckResult {
    classify_mcp_servers(servers)
}

fn classify_knowledge_backends(snapshot: KnowledgeListSnapshot) -> DoctorCheckResult {
    if snapshot.backends.is_empty() && snapshot.validation_errors.is_empty() {
        return DoctorCheckResult::pass("knowledge_aggregate", "no Knowledge backends configured");
    }

    let automatic_required = snapshot.backends.iter().any(|backend| {
        backend.enabled
            && backend.required
            && backend.prompt_retrieval.eq_ignore_ascii_case("automatic")
    });
    if !snapshot.validation_errors.is_empty() {
        if automatic_required {
            return DoctorCheckResult::fail(
                "knowledge_aggregate",
                format!(
                    "{} Knowledge configuration errors affect automatic required retrieval",
                    snapshot.validation_errors.len()
                ),
                "Run `zen knowledge list` and fix invalid Knowledge configuration.",
            );
        }
        return DoctorCheckResult::warn(
            "knowledge_aggregate",
            format!(
                "{} Knowledge configuration errors are blocked if selected",
                snapshot.validation_errors.len()
            ),
            "Run `zen knowledge list` and fix invalid Knowledge configuration.",
        );
    }

    let enabled = snapshot
        .backends
        .iter()
        .filter(|backend| backend.enabled)
        .collect::<Vec<_>>();
    if enabled.is_empty() {
        return DoctorCheckResult::pass(
            "knowledge_aggregate",
            format!(
                "{} Knowledge backends configured and disabled",
                snapshot.backends.len()
            ),
        );
    }
    let failed_required = enabled.iter().filter(|backend| {
        backend.required
            && backend.prompt_retrieval.eq_ignore_ascii_case("automatic")
            && backend.latest_check.as_ref().is_some_and(|check| {
                check.state.eq_ignore_ascii_case("blocked")
                    || check.state.eq_ignore_ascii_case("degraded")
            })
    });
    let failed_required_count = failed_required.count();
    if failed_required_count > 0 {
        return DoctorCheckResult::fail(
            "knowledge_aggregate",
            format!(
                "{failed_required_count} automatic required Knowledge backends are not ready"
            ),
            "Run `zen knowledge inspect <backend-id>`; run `zen knowledge check <backend-id>` only when an active probe is intended.",
        );
    }
    let warning_count = enabled
        .iter()
        .filter(|backend| {
            backend
                .latest_check
                .as_ref()
                .is_none_or(|check| !check.state.eq_ignore_ascii_case("ready"))
        })
        .count();
    if warning_count > 0 {
        DoctorCheckResult::warn(
            "knowledge_aggregate",
            format!("{warning_count} enabled Knowledge backends are not confirmed ready"),
            "Inspect passive evidence with `zen knowledge list`.",
        )
    } else {
        DoctorCheckResult::pass(
            "knowledge_aggregate",
            format!("{} enabled Knowledge backends are ready", enabled.len()),
        )
    }
}

#[doc(hidden)]
pub fn classify_knowledge_backends_for_test(snapshot: KnowledgeListSnapshot) -> DoctorCheckResult {
    classify_knowledge_backends(snapshot)
}

pub struct RealDoctorBackend;

#[async_trait]
impl DoctorBackend for RealDoctorBackend {
    async fn probe(&self, endpoint: &str) -> Result<(), ClientError> {
        zen_agent_client::probe_service(endpoint, std::time::Duration::from_secs(2)).await
    }

    async fn readiness(&self, endpoint: &str) -> Result<ReadinessSnapshot, ClientError> {
        zen_agent_client::get_readiness(endpoint.to_owned(), Default::default()).await
    }

    async fn provider_status(&self, endpoint: &str) -> Result<ProviderStatusSnapshot, ClientError> {
        zen_agent_client::get_provider_status(endpoint.to_owned()).await
    }

    async fn mcp_servers(
        &self,
        endpoint: &str,
    ) -> Result<Vec<McpServerOperatorSnapshot>, ClientError> {
        zen_agent_client::list_mcp_servers(endpoint.to_owned()).await
    }

    async fn knowledge_backends(
        &self,
        endpoint: &str,
    ) -> Result<KnowledgeListSnapshot, ClientError> {
        zen_agent_client::list_knowledge_backends(endpoint.to_owned()).await
    }
}

pub async fn run_doctor_command(options: DoctorOptions) -> DoctorReport {
    run_doctor_with_backend(options, &RealDoctorBackend).await
}

pub async fn run_doctor_with_backend<B: DoctorBackend>(
    options: DoctorOptions,
    backend: &B,
) -> DoctorReport {
    let local = inspect_local_profile(&options);
    let mut checks = Vec::with_capacity(7);

    let Some(endpoint) = local.endpoint.as_deref() else {
        checks.push(DoctorCheckResult::skipped(
            "service_probe",
            "service endpoint is unavailable because client_config.json is invalid",
        ));
        checks.push(DoctorCheckResult::skipped(
            "readiness_summary",
            "service probe did not run",
        ));
        checks.push(DoctorCheckResult::skipped(
            "mcp_aggregate",
            "service probe did not run",
        ));
        checks.push(DoctorCheckResult::skipped(
            "knowledge_aggregate",
            "service probe did not run",
        ));
        checks.push(local.profile_check);
        checks.push(local.config_check);
        checks.push(DoctorCheckResult::skipped(
            "provider_tool_name_policy",
            "service probe did not complete",
        ));
        return DoctorReport::from_checks(checks, false);
    };

    match backend.probe(endpoint).await {
        Ok(()) => checks.push(DoctorCheckResult::pass(
            "service_probe",
            format!("service reachable at {endpoint}"),
        )),
        Err(error @ (ClientError::Unreachable { .. } | ClientError::Timeout { .. })) => {
            checks.push(DoctorCheckResult::fail(
                "service_probe",
                zen_agent_client::format_client_error(&error),
                "Start zen-agent-service and verify `--endpoint` or client_config.json.",
            ));
            checks.push(DoctorCheckResult::skipped(
                "readiness_summary",
                "service is unreachable",
            ));
            checks.push(DoctorCheckResult::skipped(
                "mcp_aggregate",
                "service is unreachable",
            ));
            checks.push(DoctorCheckResult::skipped(
                "knowledge_aggregate",
                "service is unreachable",
            ));
            checks.push(local.profile_check);
            checks.push(local.config_check);
            checks.push(DoctorCheckResult::skipped(
                "provider_tool_name_policy",
                "service is unreachable",
            ));
            return DoctorReport::from_checks(checks, true);
        }
        Err(error) => {
            checks.push(DoctorCheckResult::fail(
                "service_probe",
                zen_agent_client::format_client_error(&error),
                "Verify service compatibility and retry the health check.",
            ));
            checks.push(DoctorCheckResult::skipped(
                "readiness_summary",
                "service probe failed",
            ));
            checks.push(DoctorCheckResult::skipped(
                "mcp_aggregate",
                "service probe failed",
            ));
            checks.push(DoctorCheckResult::skipped(
                "knowledge_aggregate",
                "service probe failed",
            ));
            checks.push(local.profile_check);
            checks.push(local.config_check);
            checks.push(DoctorCheckResult::skipped(
                "provider_tool_name_policy",
                "service probe failed",
            ));
            return DoctorReport::from_checks(checks, false);
        }
    }

    let readiness = match backend.readiness(endpoint).await {
        Ok(snapshot) => classify_readiness(snapshot),
        Err(error) => DoctorCheckResult::fail(
            "readiness_summary",
            zen_agent_client::format_client_error(&error),
            "Run `zen readiness` after restoring service connectivity.",
        ),
    };
    let stop_remote = readiness.status == DoctorCheckStatus::Fail && !options.continue_on_failure;
    checks.push(readiness);

    if stop_remote {
        checks.push(DoctorCheckResult::skipped(
            "knowledge_aggregate",
            "readiness failed; rerun with --continue to inspect Knowledge state",
        ));
        checks.push(DoctorCheckResult::skipped(
            "mcp_aggregate",
            "readiness failed; rerun with --continue to inspect MCP state",
        ));
    } else {
        checks.push(match backend.knowledge_backends(endpoint).await {
            Ok(snapshot) => classify_knowledge_backends(snapshot),
            Err(error) => DoctorCheckResult::fail(
                "knowledge_aggregate",
                zen_agent_client::format_client_error(&error),
                "Run `zen knowledge list` and inspect service diagnostics.",
            ),
        });
        checks.push(match backend.mcp_servers(endpoint).await {
            Ok(servers) => classify_mcp_servers(servers),
            Err(error) => DoctorCheckResult::fail(
                "mcp_aggregate",
                zen_agent_client::format_client_error(&error),
                "Run `zen mcp list` and inspect service diagnostics.",
            ),
        });
    }

    checks.push(local.profile_check);
    checks.push(local.config_check);
    if stop_remote {
        checks.push(DoctorCheckResult::skipped(
            "provider_tool_name_policy",
            "readiness failed; rerun with --continue to inspect provider policy",
        ));
    } else {
        checks.push(match backend.provider_status(endpoint).await {
            Ok(status) => classify_provider_tool_name_policy(
                &status.api_format,
                &status.configured_tool_name_policy,
                &status.effective_tool_name_policy,
            ),
            Err(error) => DoctorCheckResult::fail(
                "provider_tool_name_policy",
                zen_agent_client::format_client_error(&error),
                "Run zen provider status after restoring provider status access.",
            ),
        });
    }
    DoctorReport::from_checks(checks, false)
}
