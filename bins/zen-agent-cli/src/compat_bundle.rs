//! Redacted compatibility bundle collection for `zen ops compat-bundle`.

use anyhow::Result;
use zen_agent_client::{
    ControlPlaneStatusSnapshot, McpServerOperatorSnapshot, ProgramListSnapshot,
    SkillPackageSummarySnapshot,
};

pub const COMPAT_BUNDLE_SCHEMA_VERSION: &str = "zen.compat.bundle/v1";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompatBundleReport {
    pub schema_version: String,
    pub platform: String,
    pub zen_cli_version: String,
    pub zen_runtime_version: String,
    pub programs: Vec<CompatProgramEntry>,
    pub mcp_servers: Vec<CompatMcpServerEntry>,
    pub skills: Vec<CompatSkillEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompatProgramEntry {
    pub program_id: String,
    pub registry_digest: String,
    pub executable_sha256: String,
    pub subcommand_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompatMcpServerEntry {
    pub server_id: String,
    pub transport: String,
    pub trust_state: String,
    pub config_digest: String,
    pub catalog_digest: String,
    pub tool_count: Option<u32>,
    pub read_only_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompatSkillEntry {
    pub name: String,
    pub version: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub manifest_sha256: String,
    pub linked_file_count: u32,
}

pub fn platform_label() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub fn build_compat_bundle_report(
    platform: impl Into<String>,
    zen_cli_version: impl Into<String>,
    zen_runtime_version: impl Into<String>,
    programs: Vec<CompatProgramEntry>,
    mcp_servers: Vec<CompatMcpServerEntry>,
    skills: Vec<CompatSkillEntry>,
) -> CompatBundleReport {
    CompatBundleReport {
        schema_version: COMPAT_BUNDLE_SCHEMA_VERSION.to_owned(),
        platform: platform.into(),
        zen_cli_version: zen_cli_version.into(),
        zen_runtime_version: zen_runtime_version.into(),
        programs,
        mcp_servers,
        skills,
    }
}

pub fn program_entries_from_snapshot(
    snapshot: &ProgramListSnapshot,
    program_filter: Option<&str>,
) -> Vec<CompatProgramEntry> {
    let mut programs = snapshot
        .programs
        .iter()
        .filter(|program| {
            program_filter.is_none_or(|filter| program.program_id == filter)
        })
        .map(|program| CompatProgramEntry {
            program_id: program.program_id.clone(),
            registry_digest: snapshot.registry_digest.clone(),
            executable_sha256: program.executable_sha256.clone(),
            subcommand_count: (program.read_subcommands.len() + program.write_subcommands.len())
                as u32,
        })
        .collect::<Vec<_>>();
    programs.sort_by(|left, right| left.program_id.cmp(&right.program_id));
    programs
}

pub fn mcp_entries_from_snapshot(
    servers: &[McpServerOperatorSnapshot],
) -> Vec<CompatMcpServerEntry> {
    let mut entries = servers
        .iter()
        .map(|server| CompatMcpServerEntry {
            server_id: server.server_id.clone(),
            transport: server.transport.clone(),
            trust_state: server.trust_state.clone(),
            config_digest: server.config_digest.clone(),
            catalog_digest: server.catalog_digest.clone(),
            tool_count: server.latest_check.as_ref().map(|check| check.tool_count),
            read_only_source: server.read_only_source.clone(),
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.server_id.cmp(&right.server_id));
    entries
}

pub fn skill_entries_from_packages(
    packages: &[SkillPackageSummarySnapshot],
    skill_filter: Option<&str>,
) -> Vec<CompatSkillEntry> {
    let mut entries = Vec::new();
    for package in packages {
        if skill_filter.is_some_and(|filter| package.name != filter) {
            continue;
        }
        let manifest_sha256 = package
            .manifest_sha256
            .as_ref()
            .filter(|digest| {
                digest.strip_prefix("sha256:").is_some_and(|hex| {
                    hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            })
            .cloned()
            .unwrap_or_else(|| "sha256:unavailable".to_owned());
        entries.push(CompatSkillEntry {
            name: package.name.clone(),
            version: package.version.clone(),
            scan_verdict: package.scan_verdict.clone(),
            is_attachable: package.is_attachable,
            manifest_sha256,
            linked_file_count: package.linked_file_count,
        });
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries
}

pub async fn collect_compat_bundle(
    endpoint: String,
    program_filter: Option<&str>,
    skill_filter: Option<&str>,
) -> Result<CompatBundleReport> {
    let status = crate::client::fetch_status_snapshot(endpoint.clone()).await?;
    let programs_snapshot = crate::client::list_programs(endpoint.clone()).await?;
    let mcp_servers = crate::client::list_mcp_servers(endpoint.clone()).await?;
    let skill_packages = crate::client::list_skill_packages(endpoint).await?;
    Ok(build_compat_bundle_from_snapshots(
        &status,
        &programs_snapshot,
        &mcp_servers,
        &skill_packages,
        program_filter,
        skill_filter,
    ))
}

pub fn build_compat_bundle_from_snapshots(
    status: &ControlPlaneStatusSnapshot,
    programs_snapshot: &ProgramListSnapshot,
    mcp_servers: &[McpServerOperatorSnapshot],
    skill_packages: &[SkillPackageSummarySnapshot],
    program_filter: Option<&str>,
    skill_filter: Option<&str>,
) -> CompatBundleReport {
    build_compat_bundle_report(
        platform_label(),
        env!("CARGO_PKG_VERSION"),
        &status.crate_version,
        program_entries_from_snapshot(programs_snapshot, program_filter),
        mcp_entries_from_snapshot(mcp_servers),
        skill_entries_from_packages(skill_packages, skill_filter),
    )
}

pub fn render_compat_bundle_human(report: &CompatBundleReport) -> String {
    let mut output = format!(
        "schema_version: {}\nplatform: {}\nzen_cli_version: {}\nzen_runtime_version: {}\nprograms: {}\nmcp_servers: {}\nskills: {}\n",
        report.schema_version,
        report.platform,
        report.zen_cli_version,
        report.zen_runtime_version,
        report.programs.len(),
        report.mcp_servers.len(),
        report.skills.len(),
    );
    for program in &report.programs {
        output.push_str(&format!(
            "program: {} registry_digest={} executable_sha256={} subcommand_count={}\n",
            program.program_id,
            program.registry_digest,
            program.executable_sha256,
            program.subcommand_count,
        ));
    }
    for server in &report.mcp_servers {
        output.push_str(&format!(
            "mcp_server: {} transport={} trust_state={} config_digest={} catalog_digest={} tool_count={} read_only_source={}\n",
            server.server_id,
            server.transport,
            server.trust_state,
            server.config_digest,
            server.catalog_digest,
            server
                .tool_count
                .map(|count| count.to_string())
                .unwrap_or_else(|| "none".to_owned()),
            server.read_only_source,
        ));
    }
    for skill in &report.skills {
        output.push_str(&format!(
            "skill: {} version={} scan_verdict={} is_attachable={} manifest_sha256={} linked_file_count={}\n",
            skill.name,
            skill.version,
            skill.scan_verdict,
            skill.is_attachable,
            skill.manifest_sha256,
            skill.linked_file_count,
        ));
    }
    output
}

pub fn render_compat_bundle_json(report: &CompatBundleReport) -> Result<String> {
    crate::output::success_envelope(serde_json::to_value(report)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_client::{ProgramListSnapshot, ProgramSummarySnapshot};

    #[test]
    fn compat_bundle_uses_server_manifest_and_omits_secrets() -> Result<()> {
        let expected_hash = format!("sha256:{}", "ab".repeat(32));
        let mut skill = SkillPackageSummarySnapshot {
            manifest_sha256: Some(expected_hash.clone()),
            name: "demo-skill".to_owned(),
            description: "Common reference body".to_owned(),
            version: "1.0.0".to_owned(),
            category: "test".to_owned(),
            tags: vec![],
            source: "Workspace".to_owned(),
            format: "DirectorySkillPackage".to_owned(),
            runtime_state: "enabled".to_owned(),
            disabled_reason: String::new(),
            scan_verdict: "Allow".to_owned(),
            is_attachable: true,
            readiness_state: "ready".to_owned(),
            linked_file_count: 1,
            latest_evidence_kind: String::new(),
            latest_evidence_reason_code: String::new(),
            latest_evidence_reason: String::new(),
            reason_code: String::new(),
            attach_decision: "attachable".to_owned(),
            script_warning_count: 0,
            unsafe_linked_file_count: 0,
            oversized_linked_file_count: 0,
            redaction_marker: "names_only".to_owned(),
            authoring_status: "clean".to_owned(),
            authoring_issue_count: 0,
            authoring_error_count: 0,
            authoring_warning_count: 0,
        };
        let skills = skill_entries_from_packages(std::slice::from_ref(&skill), None);
        skill.manifest_sha256 = None;
        let old_service = skill_entries_from_packages(&[skill], None);
        assert_eq!(old_service[0].manifest_sha256, "sha256:unavailable");

        let program_snapshot = ProgramListSnapshot {
            registry_digest: "sha256:registry".to_owned(),
            programs: vec![ProgramSummarySnapshot {
                program_id: "demo".to_owned(),
                display_name: "Demo".to_owned(),
                executable_path: "/opt/demo/bin".to_owned(),
                executable_sha256: "sha256:executable".to_owned(),
                working_dir_mode: "workspace".to_owned(),
                network_mode: "none".to_owned(),
                write_enabled: true,
                read_session_grant_allowed: true,
                read_subcommands: vec!["status".to_owned()],
                write_subcommands: vec!["run".to_owned()],
                env_names: vec!["SECRET_TOKEN_ENV".to_owned()],
                secret_names: vec!["sentinel-secret-value".to_owned()],
                envelope_mode: "json_envelope".to_owned(),
                max_timeout_secs: 30,
                prepend_args: vec!["--json".to_owned()],
                pass_env_allowlist: vec!["HTTPS_PROXY".to_owned()],
                max_file_size_bytes: 1024,
            }],
            diagnostics: Vec::new(),
        };
        let report = build_compat_bundle_report(
            "windows-x86_64",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_VERSION"),
            program_entries_from_snapshot(&program_snapshot, None),
            vec![CompatMcpServerEntry {
                server_id: "demo_mcp".to_owned(),
                transport: "http".to_owned(),
                trust_state: "trusted".to_owned(),
                config_digest: "sha256:config".to_owned(),
                catalog_digest: "sha256:catalog".to_owned(),
                tool_count: Some(3),
                read_only_source: "remote_hint".to_owned(),
            }],
            skills,
        );
        let value = serde_json::to_value(&report)?;
        let object = value.as_object().expect("bundle object");
        let keys = object.keys().map(String::as_str).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            keys,
            std::collections::BTreeSet::from([
                "schema_version",
                "platform",
                "zen_cli_version",
                "zen_runtime_version",
                "programs",
                "mcp_servers",
                "skills",
            ])
        );
        assert_eq!(value["schema_version"], "zen.compat.bundle/v1");
        assert_eq!(value["programs"][0]["program_id"], "demo");
        assert_eq!(value["programs"][0]["subcommand_count"], 2);
        assert_eq!(value["skills"][0]["manifest_sha256"], expected_hash);
        let rendered = serde_json::to_string(&value)?;
        assert!(!rendered.contains("sentinel-secret-value"));
        assert!(!rendered.contains("SECRET_TOKEN_ENV"));
        assert!(!rendered.contains("Common reference body"));
        let empty_tool_count = serde_json::to_value(CompatMcpServerEntry {
            server_id: "demo_mcp".to_owned(),
            transport: "http".to_owned(),
            trust_state: "trusted".to_owned(),
            config_digest: String::new(),
            catalog_digest: String::new(),
            tool_count: None,
            read_only_source: "none".to_owned(),
        })?;
        assert!(empty_tool_count
            .as_object()
            .is_some_and(|object| object.contains_key("tool_count")));
        assert!(empty_tool_count["tool_count"].is_null());
        Ok(())
    }
}
