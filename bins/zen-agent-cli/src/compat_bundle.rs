//! Redacted compatibility bundle collection for `zen ops compat-bundle`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, ensure, Result};
use sha2::{Digest, Sha256};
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
    profile_dir: &Path,
) -> Result<Vec<CompatSkillEntry>> {
    let mut entries = Vec::new();
    for package in packages {
        if skill_filter.is_some_and(|filter| package.name != filter) {
            continue;
        }
        let manifest_sha256 = match resolve_skill_directory(profile_dir, &package.name) {
            Some(dir) => skill_manifest_sha256(&dir)?.0,
            None => "sha256:unavailable".to_owned(),
        };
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
    Ok(entries)
}

fn resolve_skill_directory(profile_dir: &Path, name: &str) -> Option<PathBuf> {
    let mut candidates = vec![
        profile_dir.join("skills").join(name),
        profile_dir.join(".zen-agent").join("skills").join(name),
    ];
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("skills").join(name));
        candidates.push(cwd.join(".zen-agent").join("skills").join(name));
    }
    candidates.into_iter().find(|candidate| candidate.is_dir())
}

pub fn skill_manifest_sha256(skill_dir: &Path) -> Result<(String, usize)> {
    let meta = std::fs::symlink_metadata(skill_dir)?;
    ensure!(
        meta.is_dir() && !is_symlink_or_reparse(&meta),
        "skill manifest directory is invalid"
    );
    let mut files = BTreeMap::<String, PathBuf>::new();
    collect_manifest_files(skill_dir, skill_dir, &mut files)?;
    let mut manifest = String::new();
    for (relative, path) in &files {
        let bytes = std::fs::read(path)?;
        let hex = format!("{:x}", Sha256::digest(&bytes));
        manifest.push_str(&hex);
        manifest.push_str("  ");
        manifest.push_str(relative);
        manifest.push('\n');
    }
    let digest = format!("sha256:{:x}", Sha256::digest(manifest.as_bytes()));
    Ok((digest, files.len()))
}

fn collect_manifest_files(
    root: &Path,
    current: &Path,
    files: &mut BTreeMap<String, PathBuf>,
) -> Result<()> {
    let mut entries = std::fs::read_dir(current)?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        let relative = path
            .strip_prefix(root)?
            .components()
            .map(|component| {
                component
                    .as_os_str()
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow!("skill manifest requires UTF-8 relative paths"))
            })
            .collect::<Result<Vec<_>>>()?
            .join("/");
        if is_symlink_or_reparse(&meta) {
            return Err(anyhow!("skill manifest rejected symlink: {relative}"));
        }
        if meta.is_dir() {
            collect_manifest_files(root, &path, files)?;
        } else if meta.is_file() {
            files.insert(relative, path);
        } else {
            return Err(anyhow!(
                "skill manifest rejected unsupported entry: {relative}"
            ));
        }
    }
    Ok(())
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & 0x0400) != 0 {
            return true;
        }
    }
    false
}

pub async fn collect_compat_bundle(
    endpoint: String,
    profile_dir: &Path,
    program_filter: Option<&str>,
    skill_filter: Option<&str>,
) -> Result<CompatBundleReport> {
    let status = crate::client::fetch_status_snapshot(endpoint.clone()).await?;
    let programs_snapshot = crate::client::list_programs(endpoint.clone()).await?;
    let mcp_servers = crate::client::list_mcp_servers(endpoint.clone()).await?;
    let skill_packages = crate::client::list_skill_packages(endpoint).await?;
    build_compat_bundle_from_snapshots(
        &status,
        &programs_snapshot,
        &mcp_servers,
        &skill_packages,
        profile_dir,
        program_filter,
        skill_filter,
    )
}

pub fn build_compat_bundle_from_snapshots(
    status: &ControlPlaneStatusSnapshot,
    programs_snapshot: &ProgramListSnapshot,
    mcp_servers: &[McpServerOperatorSnapshot],
    skill_packages: &[SkillPackageSummarySnapshot],
    profile_dir: &Path,
    program_filter: Option<&str>,
    skill_filter: Option<&str>,
) -> Result<CompatBundleReport> {
    Ok(build_compat_bundle_report(
        platform_label(),
        env!("CARGO_PKG_VERSION"),
        &status.crate_version,
        program_entries_from_snapshot(programs_snapshot, program_filter),
        mcp_entries_from_snapshot(mcp_servers),
        skill_entries_from_packages(skill_packages, skill_filter, profile_dir)?,
    ))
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
    fn compat_bundle_computes_deterministic_skill_manifest_and_omits_secrets() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let skill_dir = dir.path().join("demo-skill");
        std::fs::create_dir_all(skill_dir.join("references"))?;
        let skill_md = b"---\nname: demo-skill\ndescription: Demo\nversion: 1.0.0\ncategory: test\n---\nBody\n";
        let common = b"Common reference body\n";
        std::fs::write(skill_dir.join("SKILL.md"), skill_md)?;
        std::fs::write(skill_dir.join("references/common.md"), common)?;

        let expected_manifest = format!(
            "{:x}  SKILL.md\n{:x}  references/common.md\n",
            Sha256::digest(skill_md),
            Sha256::digest(common)
        );
        let expected_hash = format!(
            "sha256:{:x}",
            Sha256::digest(expected_manifest.as_bytes())
        );
        let (manifest_hash, file_count) = skill_manifest_sha256(&skill_dir)?;
        assert_eq!(manifest_hash, expected_hash);
        assert_eq!(file_count, 2);
        assert_eq!(skill_manifest_sha256(&skill_dir)?, (manifest_hash.clone(), 2));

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
            "0.26.0-rc.1",
            "0.26.0-rc.1",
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
            vec![CompatSkillEntry {
                name: "demo-skill".to_owned(),
                version: "1.0.0".to_owned(),
                scan_verdict: "Allow".to_owned(),
                is_attachable: true,
                manifest_sha256: manifest_hash,
                linked_file_count: 1,
            }],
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
