use crate::mcp::operator::{digest_mcp_config, McpOperatorConfigInput};
use anyhow::{anyhow, ensure, Result};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, path::{Path, PathBuf}, sync::Arc};
use zen_agent_domain::*;

// Docker seals the bundle against the same input budget carried by the plan.
const STDIO_PLAN_INPUT_BYTES: u64 = 1024 * 1024;

pub(crate) fn stdio_snapshot_digest(root: &Path) -> Result<SecurityDigest> {
    zen_agent_adapters::bounded_snapshot_digest(root, STDIO_PLAN_INPUT_BYTES)
        .map_err(|_| anyhow!("mcp.stdio.bundle_setup_needed"))?
        .ok_or_else(|| anyhow!("mcp.stdio.snapshot_too_large"))
}

pub(crate) fn connection_tool(config: &McpOperatorConfigInput, close: bool) -> ToolSpec {
    ToolSpec {
        name: format!(
            "mcp.{}.{}",
            config.server_id,
            if close { "__disconnect" } else { "__connect" }
        ),
        description: if close {
            "Close this application's approved MCP connection"
        } else {
            "Request approval to connect this application's MCP server"
        }
        .into(),
        execution_mode: ToolExecutionMode::Native,
        backend: ToolBackend::McpStdio,
        risk_class: Some(ToolRiskClass::ExecuteProcess),
        input_schema: ToolInputSchema::object(vec![]),
        is_high_frequency: false,
        category: ToolCategory::Integration,
        scope: ToolScope::CliRpcOnly,
        permission_level: ToolPermissionLevel::Read,
        toolset: format!("mcp:{}", config.server_id),
        required_sandbox_capabilities: vec!["local_process".into()],
        requires_approval_hint: !close,
        max_result_bytes: Some(config.max_response_bytes as usize),
        default_compaction_rule: "bounded_mcp_result".into(),
        concurrency_safe: false,
        source: ToolSource::Mcp,
        availability: ToolAvailability::Available,
    }
}

pub(crate) fn retain_stdio_catalog_descriptors(
    config: &crate::mcp::operator::McpOperatorConfigInput,
    descriptors: &mut Vec<zen_agent_ports::McpToolDescriptor>,
    active_grants: &[McpToolGrant],
    now: time::OffsetDateTime,
    expected_config_digest: &str,
    expected_scope: &str,
) -> Vec<String> {
    if config.read_only {
        descriptors.retain(|tool| {
            config.allowed_tool_names.contains(&tool.name)
                && !matches!(tool.name.as_str(), "__connect" | "__disconnect")
                && (tool.read_only
                    || (config.operator_attest_read_only && tool.read_only_hint.is_none()))
        });
        for tool in descriptors {
            if config.operator_attest_read_only && tool.read_only_hint.is_none() {
                tool.read_only = true;
                tool.read_only_hint = Some(true);
            }
        }
        return Vec::new();
    }

    let allowed = config
        .allowed_tool_names
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let allowed_mutation = config
        .allowed_mutation_tools
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut conflicts = Vec::new();
    descriptors.retain(|tool| {
        if !allowed.contains(tool.name.as_str())
            || matches!(tool.name.as_str(), "__connect" | "__disconnect")
        {
            return false;
        }
        if allowed_mutation.contains(tool.name.as_str()) && tool.read_only_hint == Some(true) {
            conflicts.push(tool.name.clone());
            return false;
        }
        if tool.read_only {
            return true;
        }
        if !allowed_mutation.contains(tool.name.as_str()) {
            return false;
        }
        let normalized = format!("mcp.{}.{}", config.server_id, tool.name);
        active_grants.iter().any(|grant| {
            grant.risk_class() == McpToolRiskClass::WriteWorkspace
                && grant.normalized_tool_name() == normalized
                && grant.is_active_for(now, expected_config_digest, expected_scope)
        })
    });
    conflicts.sort();
    conflicts.dedup();
    conflicts
}

pub(crate) fn promote_granted_stdio_write_tools(tools: &mut [ToolSpec]) {
    for tool in tools {
        if tool.source == ToolSource::Mcp
            && tool.permission_level != ToolPermissionLevel::Read
        {
            tool.scope = ToolScope::ModelVisible;
            tool.availability = ToolAvailability::Available;
        }
    }
}

enum StdioDescriptorMode {
    ReadOnly {
        root: ResourceBinding,
    },
    Write {
        workspace_root: ResourceBinding,
        working_directory: ResourceBinding,
        bundle: ResourceBinding,
        mutation_scope: String,
        mount_target: String,
        max_bytes: u64,
        max_files: u32,
    },
}

pub(crate) struct StdioDescriptor {
    pub digest: SecurityDigest,
    mode: StdioDescriptorMode,
    executable: ResourceBinding,
    argv: Vec<String>,
}

fn snapshot_binding(path: &Path, digest: SecurityDigest) -> Result<ResourceBinding> {
    ResourceBinding::new(
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/"),
        ResourceIdentity::snapshot(digest)?,
    )
}

fn write_path_binding(path: &Path) -> Result<ResourceBinding> {
    let canonical = std::fs::canonicalize(path)?;
    let display = canonical
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let digest = SecurityDigest::parse(format!(
        "sha256:{:x}",
        Sha256::digest(format!("zen-agent/mcp-write-bind/v1\0{display}").as_bytes())
    ))?;
    ResourceBinding::new(display, ResourceIdentity::snapshot(digest)?)
}

fn resolve_write_scope_on_disk(workspace: &Path, scope: &str) -> Result<PathBuf> {
    let invalid = || anyhow!("mcp.config.invalid_mutation_scope");
    let root = std::fs::canonicalize(workspace).map_err(|_| invalid())?;
    if !root.is_dir() {
        return Err(invalid());
    }
    let mut current = root.clone();
    for component in scope.split('/') {
        current.push(component);
        let metadata = std::fs::symlink_metadata(&current).map_err(|_| invalid())?;
        if !metadata.is_dir()
            || metadata.file_type().is_symlink()
            || super::sandbox_process_bootstrap::is_windows_reparse(&metadata)
        {
            return Err(invalid());
        }
        let canonical = std::fs::canonicalize(&current).map_err(|_| invalid())?;
        if canonical == root || !canonical.starts_with(&root) {
            return Err(invalid());
        }
        current = canonical;
    }
    Ok(current)
}

pub(crate) fn descriptor(
    config: &McpOperatorConfigInput,
    trust_digest: &str,
    workspace: &Path,
) -> Result<StdioDescriptor> {
    ensure!(config.transport == "stdio", "mcp.stdio.config_invalid");
    let workspace = std::fs::canonicalize(workspace)?;
    ensure!(workspace.is_dir(), "mcp.stdio.config_invalid");
    let command = config
        .command
        .as_deref()
        .ok_or_else(|| anyhow!("mcp.stdio.bundle_setup_needed"))?;
    let executable = workspace.join(command);
    let executable =
        std::fs::canonicalize(executable).map_err(|_| anyhow!("mcp.stdio.bundle_setup_needed"))?;
    ensure!(
        executable.starts_with(&workspace),
        "mcp.stdio.executable_out_of_scope"
    );
    let metadata = std::fs::symlink_metadata(&executable)?;
    ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && !super::sandbox_process_bootstrap::is_windows_reparse(&metadata),
        "mcp.stdio.bundle_setup_needed"
    );
    let bundle = executable
        .parent()
        .ok_or_else(|| anyhow!("mcp.stdio.bundle_setup_needed"))?
        .to_path_buf();
    let manifest = zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
        &bundle,
        "linux/amd64",
    )
    .map_err(|_| anyhow!("mcp.stdio.bundle_setup_needed"))?;
    ensure!(
        executable.file_name().and_then(|value| value.to_str()) == Some(manifest.entry.as_str()),
        "mcp.stdio.bundle_setup_needed"
    );
    let executable_digest = SecurityDigest::parse(format!(
        "sha256:{:x}",
        Sha256::digest(std::fs::read(&executable)?)
    ))?;
    let mut argv = vec![format!("/.zen-bundle/{}", manifest.entry)];
    argv.extend(config.args.clone());

    if config.read_only {
        let root = match &config.working_dir {
            Some(path) => std::fs::canonicalize(workspace.join(path))?,
            None => bundle.clone(),
        };
        ensure!(
            root.starts_with(&workspace) && executable.starts_with(&root),
            "mcp.stdio.executable_out_of_scope"
        );
        let tree = stdio_snapshot_digest(&root)?;
        let digest = SecurityDigest::parse(format!(
            "sha256:{:x}",
            Sha256::digest(format!(
                "{}\0{}\0{}\0{}",
                digest_mcp_config(config),
                trust_digest,
                tree.as_str(),
                executable_digest.as_str()
            ))
        ))?;
        return Ok(StdioDescriptor {
            digest,
            mode: StdioDescriptorMode::ReadOnly {
                root: snapshot_binding(&root, tree)?,
            },
            executable: snapshot_binding(&executable, executable_digest)?,
            argv,
        });
    }

    ensure!(
        config.mutation_risk_class.as_deref() == Some("write_workspace"),
        "mcp.config.unsupported_mutation_risk_class"
    );
    ensure!(
        !config.allowed_mutation_tools.is_empty(),
        "mcp.config.mutation_tools_required"
    );
    ensure!(
        config
            .allowed_mutation_tools
            .iter()
            .all(|tool| config.allowed_tool_names.contains(tool)),
        "mcp.config.mutation_tools_not_in_allowlist"
    );
    ensure!(
        config.mutation_max_input_bytes > 0 && config.mutation_max_output_bytes > 0,
        "mcp.config.invalid_mutation_budget"
    );
    let mutation_scope = config
        .mutation_scope
        .as_deref()
        .ok_or_else(|| anyhow!("mcp.config.invalid_mutation_scope"))?;
    let mutation_scope = normalize_mcp_mutation_scope(mutation_scope)
        .map_err(|_| anyhow!("mcp.config.invalid_mutation_scope"))?;
    let bundle_relative = bundle
        .strip_prefix(&workspace)
        .map_err(|_| anyhow!("mcp.stdio.executable_out_of_scope"))?
        .to_string_lossy()
        .replace('\\', "/");
    ensure!(
        !bundle_relative.is_empty()
            && normalize_mcp_mutation_scope(&bundle_relative)
                .ok()
                .as_deref()
                == Some(bundle_relative.as_str()),
        "mcp.stdio.executable_out_of_scope"
    );
    let scope_host = resolve_write_scope_on_disk(&workspace, &mutation_scope)?;
    ensure!(
        !bundle.starts_with(&scope_host) && !scope_host.starts_with(&bundle),
        "mcp.config.invalid_mutation_scope"
    );
    let tree = stdio_snapshot_digest(&bundle)?;
    let digest = SecurityDigest::parse(format!(
        "sha256:{:x}",
        Sha256::digest(format!(
            "{}\0{}\0{}\0{}\0{}",
            digest_mcp_config(config),
            trust_digest,
            tree.as_str(),
            executable_digest.as_str(),
            mutation_scope.as_str()
        ))
    ))?;
    let max_bytes = config
        .mutation_max_input_bytes
        .max(config.mutation_max_output_bytes);
    Ok(StdioDescriptor {
        digest,
        mode: StdioDescriptorMode::Write {
            workspace_root: write_path_binding(&workspace)?,
            working_directory: write_path_binding(&scope_host)?,
            bundle: snapshot_binding(&bundle, tree)?,
            mount_target: format!("/workspace/{mutation_scope}"),
            mutation_scope,
            max_bytes,
            max_files: 1_024,
        },
        executable: snapshot_binding(&executable, executable_digest)?,
        argv,
    })
}

pub(crate) fn prepare(
    config: &McpOperatorConfigInput,
    descriptor: StdioDescriptor,
    workspace_id: String,
    session_id: String,
    task_id: String,
    origin: ExecutionOrigin,
    attestation: SandboxAttestation,
) -> Result<(Arc<SandboxExecutionPlan>, SandboxExecRequest)> {
    ensure!(
        attestation.backend() == BackendKind::Docker,
        "mcp.stdio.docker_required"
    );
    let resources = ResourceLimits::new(
        1000,
        256 * 1024 * 1024,
        32,
        16 * 1024 * 1024,
        16 * 1024 * 1024,
        16 * 1024 * 1024,
        16 * 1024 * 1024,
        300_000,
        STDIO_PLAN_INPUT_BYTES,
        config.max_response_bytes.min(128 * 1024) as u64,
    )?;
    let exec = SandboxExecRequest::new(
        descriptor.argv.clone(),
        Vec::new(),
        resources.max_output_bytes(),
    )?;
    let descriptor_digest = descriptor.digest.clone();
    let executable = descriptor.executable;
    let argv = descriptor.argv;
    let request_identity = SandboxRequestIdentity::from_normalized(
        &argv,
        SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest([])))?,
        0,
    )?;
    let (
        authorization_root,
        working_directory,
        inputs,
        mounts,
        risk_classes,
        risk_reason,
    ) = match descriptor.mode {
        StdioDescriptorMode::ReadOnly { root } => (
            root.clone(),
            root.clone(),
            Vec::new(),
            vec![MountRule::new(
                root,
                "/workspace",
                MountAccess::ReadOnly,
                None,
                None,
            )?],
            vec![RiskClass::Read, RiskClass::ProcessExecute],
            "mcp.stdio.connect",
        ),
        StdioDescriptorMode::Write {
            workspace_root,
            working_directory,
            bundle,
            mutation_scope,
            mount_target,
            max_bytes,
            max_files,
        } => {
            ensure!(
                mount_target == format!("/workspace/{mutation_scope}"),
                "mcp.config.invalid_mutation_scope"
            );
            (
                workspace_root,
                working_directory.clone(),
                vec![bundle],
                vec![MountRule::new(
                    working_directory,
                    mount_target,
                    MountAccess::ReadWrite,
                    Some(max_bytes),
                    Some(max_files),
                )?],
                vec![RiskClass::WorkspaceWrite, RiskClass::ProcessExecute],
                "mcp.stdio.write_connect",
            )
        }
    };
    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "mcp-stdio-once-v1".into(),
        workspace_id,
        session_id,
        task_id,
        origin,
        tool_name: connection_tool(config, false).name,
        tool_descriptor_digest: descriptor_digest.clone(),
        backend: BackendKind::Docker,
        backend_version: attestation.backend_version().into(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root,
        working_directory,
        executable,
        inputs,
        request_identity,
        mounts,
        network: NetworkMode::None,
        environment: EnvironmentPolicy::new([], config.env_keys.clone())?,
        environment_values: BTreeMap::new(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::McpStdioServer,
            mode: ExecutionMode::ProcessSession,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: Some(300),
        normalized_action_digest: descriptor_digest,
        risk: RiskAssessment::new(risk_classes, [risk_reason])?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: attestation.supported_controls().clone(),
    })?);
    attestation.verify_plan(&plan)?;
    Ok((plan, exec))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog_tool(
        name: &str,
        read_only: bool,
        read_only_hint: Option<bool>,
    ) -> zen_agent_ports::McpToolDescriptor {
        zen_agent_ports::McpToolDescriptor {
            name: name.to_owned(),
            description: name.to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only,
            read_only_hint,
        }
    }

    fn attested_config(name: &str) -> McpOperatorConfigInput {
        let mut config = crate::app::sandbox_process_bridge_tests::stdio_test_config();
        config.allowed_tool_names = vec![name.to_owned()];
        config.operator_attest_read_only = true;
        config
    }

    fn retain_read_only(
        config: &McpOperatorConfigInput,
        descriptors: &mut Vec<zen_agent_ports::McpToolDescriptor>,
    ) {
        let _ = retain_stdio_catalog_descriptors(
            config,
            descriptors,
            &[],
            time::OffsetDateTime::now_utc(),
            "",
            "",
        );
    }

    fn write_config() -> McpOperatorConfigInput {
        let mut config = crate::app::sandbox_process_bridge_tests::stdio_test_config();
        config.read_only = false;
        config.allowed_tool_names = vec![
            "read_doc".to_owned(),
            "write_doc".to_owned(),
            "conflict_doc".to_owned(),
            "unlisted_doc".to_owned(),
            "other_doc".to_owned(),
        ];
        config.allowed_mutation_tools = vec!["write_doc".to_owned(), "conflict_doc".to_owned()];
        config.mutation_risk_class = Some("write_workspace".to_owned());
        config.mutation_scope = Some("docs/out".to_owned());
        config
    }

    fn write_grant(tool: &str, expires_at: &str) -> McpToolGrant {
        McpToolGrant::mutation(
            McpServerId::new("docs").expect("server id"),
            format!("mcp.docs.{tool}"),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some(expires_at.to_owned()),
            "v0.32.0-mcp-stdio-write",
        )
        .expect("grant")
        .with_config_digest(TEST_DIGEST)
        .expect("digest")
    }

    const TEST_DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn stdio_catalog_drops_an_explicit_write_hint_even_with_attest() {
        let config = attested_config("write_docs");
        let mut descriptors = vec![catalog_tool("write_docs", false, Some(false))];
        retain_read_only(&config, &mut descriptors);
        assert!(descriptors.is_empty());
    }

    #[test]
    fn stdio_catalog_drops_write_tools_in_read_only_mode_without_attest() {
        let mut config = attested_config("write_docs");
        config.operator_attest_read_only = false;
        let mut descriptors = vec![catalog_tool("write_docs", false, None)];
        retain_read_only(&config, &mut descriptors);
        assert!(descriptors.is_empty());
    }

    #[test]
    fn stdio_catalog_keeps_a_missing_hint_and_forces_it_read_only() {
        let config = attested_config("project_inspect");
        let mut descriptors = vec![catalog_tool("project_inspect", false, None)];
        retain_read_only(&config, &mut descriptors);
        assert_eq!(descriptors.len(), 1);
        assert!(descriptors[0].read_only);
        assert_eq!(descriptors[0].read_only_hint, Some(true));
    }

    #[test]
    fn stdio_catalog_keeps_a_tool_that_is_already_read_only() {
        let mut config = attested_config("search_docs");
        config.operator_attest_read_only = false;
        let mut descriptors = vec![catalog_tool("search_docs", true, None)];
        retain_read_only(&config, &mut descriptors);
        assert_eq!(descriptors.len(), 1);
        assert!(descriptors[0].read_only);
        assert_eq!(descriptors[0].read_only_hint, None);
    }

    #[test]
    fn stdio_write_catalog_requires_active_grant_and_reports_hint_conflicts() {
        let config = write_config();
        let now =
            time::OffsetDateTime::parse("2029-01-01T00:00:00Z", &time::format_description::well_known::Rfc3339)
                .expect("now");
        let descriptors_for_test = || {
            vec![
                catalog_tool("read_doc", true, None),
                catalog_tool("write_doc", false, None),
                catalog_tool("conflict_doc", false, Some(true)),
                catalog_tool("unlisted_doc", false, None),
                catalog_tool("other_doc", false, None),
            ]
        };

        let grants = vec![write_grant("write_doc", "2030-01-01T00:00:00Z")];
        let mut descriptors = descriptors_for_test();
        let conflicts = retain_stdio_catalog_descriptors(
            &config,
            &mut descriptors,
            &grants,
            now,
            TEST_DIGEST,
            "docs/out",
        );
        assert_eq!(
            descriptors
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_doc", "write_doc"]
        );
        assert!(!descriptors[1].read_only);
        assert_eq!(conflicts, vec!["conflict_doc".to_owned()]);

        let mut descriptors = descriptors_for_test();
        let _ = retain_stdio_catalog_descriptors(
            &config,
            &mut descriptors,
            &[],
            now,
            TEST_DIGEST,
            "docs/out",
        );
        assert_eq!(
            descriptors
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_doc"]
        );

        let expired = vec![write_grant("write_doc", "2028-01-01T00:00:00Z")];
        let mut descriptors = descriptors_for_test();
        let _ = retain_stdio_catalog_descriptors(
            &config,
            &mut descriptors,
            &expired,
            now,
            TEST_DIGEST,
            "docs/out",
        );
        assert_eq!(
            descriptors
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_doc"]
        );

        let mut descriptors = descriptors_for_test();
        let _ = retain_stdio_catalog_descriptors(
            &config,
            &mut descriptors,
            &grants,
            now,
            TEST_DIGEST,
            "docs/other",
        );
        assert_eq!(
            descriptors
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_doc"]
        );
    }

    #[test]
    fn bundle_descriptor_binds_configuration_trust_and_snapshot_and_rejects_host_fallback() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().join("bundle");
        std::fs::create_dir(&root).unwrap();
        let mut elf = vec![0_u8; 120];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..18].copy_from_slice(&2_u16.to_le_bytes());
        elf[18..20].copy_from_slice(&62_u16.to_le_bytes());
        elf[20..24].copy_from_slice(&1_u32.to_le_bytes());
        elf[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[32..40].copy_from_slice(&64_u64.to_le_bytes());
        elf[52..54].copy_from_slice(&64_u16.to_le_bytes());
        elf[54..56].copy_from_slice(&56_u16.to_le_bytes());
        elf[56..58].copy_from_slice(&1_u16.to_le_bytes());
        elf[64..68].copy_from_slice(&1_u32.to_le_bytes());
        elf[68..72].copy_from_slice(&5_u32.to_le_bytes());
        elf[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[96..104].copy_from_slice(&120_u64.to_le_bytes());
        elf[104..112].copy_from_slice(&120_u64.to_le_bytes());
        elf[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
        std::fs::write(root.join("server"), &elf).unwrap();
        std::fs::write(root.join("manifest.json"), serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1", "platform":"linux", "entry":"server",
            "entry_sha256":format!("sha256:{:x}", Sha256::digest(&elf)), "interpreter":null, "dependencies":[]
        })).unwrap()).unwrap();
        let mut config = crate::app::sandbox_process_bridge_tests::stdio_test_config();
        config.command = Some("bundle/server".into());
        config.args = vec!["--stdio".into()];
        let original = descriptor(&config, "trust-1", workspace.path()).unwrap();
        assert_eq!(original.argv, ["/.zen-bundle/server", "--stdio"]);
        assert_ne!(
            original.digest,
            descriptor(&config, "trust-2", workspace.path())
                .unwrap()
                .digest
        );
        config.args.push("--other".into());
        assert_ne!(
            original.digest,
            descriptor(&config, "trust-1", workspace.path())
                .unwrap()
                .digest
        );
        config.args.pop();
        std::fs::write(root.join("settings.json"), b"{}").unwrap();
        assert_ne!(
            original.digest,
            descriptor(&config, "trust-1", workspace.path())
                .unwrap()
                .digest
        );
        std::fs::write(root.join("settings.json"), vec![0; STDIO_PLAN_INPUT_BYTES as usize]).unwrap();
        assert_eq!(
            descriptor(&config, "trust-1", workspace.path()).err().unwrap().to_string(),
            "mcp.stdio.snapshot_too_large"
        );
        config.command = Some("node".into());
        assert_eq!(
            descriptor(&config, "trust-1", workspace.path())
                .err()
                .unwrap()
                .to_string(),
            "mcp.stdio.bundle_setup_needed"
        );
        config.command = Some(
            workspace
                .path()
                .parent()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        assert!(descriptor(&config, "trust-1", workspace.path()).is_err());
    }

    fn mcp_write_elf() -> Vec<u8> {
        let mut elf = vec![0_u8; 120];
        let size = elf.len() as u64;
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..18].copy_from_slice(&2_u16.to_le_bytes());
        elf[18..20].copy_from_slice(&62_u16.to_le_bytes());
        elf[20..24].copy_from_slice(&1_u32.to_le_bytes());
        elf[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[32..40].copy_from_slice(&64_u64.to_le_bytes());
        elf[52..54].copy_from_slice(&64_u16.to_le_bytes());
        elf[54..56].copy_from_slice(&56_u16.to_le_bytes());
        elf[56..58].copy_from_slice(&1_u16.to_le_bytes());
        elf[64..68].copy_from_slice(&1_u32.to_le_bytes());
        elf[68..72].copy_from_slice(&5_u32.to_le_bytes());
        elf[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[96..104].copy_from_slice(&size.to_le_bytes());
        elf[104..112].copy_from_slice(&size.to_le_bytes());
        elf[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
        elf
    }

    fn write_mcp_bundle(bundle: &Path) {
        std::fs::create_dir_all(bundle).unwrap();
        let elf = mcp_write_elf();
        std::fs::write(bundle.join("server"), &elf).unwrap();
        std::fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "schema_revision": "v0.20.0-workload-bundle-v1",
                "platform": "linux",
                "entry": "server",
                "entry_sha256": format!("sha256:{:x}", Sha256::digest(&elf)),
                "interpreter": null,
                "dependencies": []
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn docker_controls() -> CapabilitySet {
        CapabilitySet::new([
            SandboxControl::ReadOnlyRoot,
            SandboxControl::FilesystemPolicy,
            SandboxControl::NetworkIsolation,
            SandboxControl::EnvironmentAllowlist,
            SandboxControl::SuspendedStart,
            SandboxControl::ProcessTreeContainment,
            SandboxControl::CpuLimit,
            SandboxControl::MemoryLimit,
            SandboxControl::PidsLimit,
            SandboxControl::DiskLimit,
            SandboxControl::WritableLayerLimit,
            SandboxControl::ScratchLimit,
            SandboxControl::WallClockLimit,
            SandboxControl::InputLimit,
            SandboxControl::OutputLimit,
            SandboxControl::ResourceIdentity,
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ])
    }

    fn docker_attestation() -> SandboxAttestation {
        SandboxAttestation::new(
            BackendKind::Docker,
            "docker-27.3.1".to_owned(),
            docker_controls(),
            None,
            BackendGeneration::new(1).unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    fn native_attestation() -> SandboxAttestation {
        SandboxAttestation::new(
            BackendKind::WindowsNative,
            "native-local-v1".to_owned(),
            CapabilitySet::new(std::iter::empty::<SandboxControl>()),
            None,
            BackendGeneration::new(1).unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    #[test]
    fn write_descriptor_binds_scope_and_prepares_closed_rw_plan() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        write_mcp_bundle(&workspace.path().join("bundle"));
        std::fs::create_dir_all(workspace.path().join("docs/out"))?;
        std::fs::create_dir_all(workspace.path().join("docs/other"))?;
        let mut config = write_config();
        config.command = Some("bundle/server".into());
        config.args = vec!["--stdio".into()];
        let first = descriptor(&config, "trust-1", workspace.path())?;
        config.mutation_scope = Some("docs/other".into());
        let second = descriptor(&config, "trust-1", workspace.path())?;
        assert_ne!(first.digest, second.digest);
        config.mutation_scope = Some("docs/out".into());

        let (plan, exec) = prepare(
            &config,
            descriptor(&config, "trust-1", workspace.path())?,
            "workspace-1".into(),
            "session-1".into(),
            "task-1".into(),
            ExecutionOrigin::LocalInteractive,
            docker_attestation(),
        )?;
        assert_eq!(plan.process().operation, ProcessOperationKind::McpStdioServer);
        assert_eq!(plan.network(), NetworkMode::None);
        assert_eq!(plan.mounts().len(), 1);
        let mount = &plan.mounts()[0];
        assert_eq!(mount.target(), "/workspace/docs/out");
        assert_eq!(mount.access(), MountAccess::ReadWrite);
        assert!(mount.max_bytes().is_some_and(|value| value > 0));
        assert!(mount.max_files().is_some_and(|value| value > 0));
        assert_eq!(plan.inputs().len(), 1);
        assert!(plan.risk().classes().contains(&RiskClass::WorkspaceWrite));
        assert!(plan.risk().classes().contains(&RiskClass::ProcessExecute));
        assert_eq!(
            plan.working_directory().display_path(),
            mount.source().display_path()
        );
        assert_eq!(exec.argv(), &["/.zen-bundle/server", "--stdio"]);

        let error = prepare(
            &config,
            descriptor(&config, "trust-1", workspace.path())?,
            "workspace-1".into(),
            "session-1".into(),
            "task-1".into(),
            ExecutionOrigin::LocalInteractive,
            native_attestation(),
        )
        .err()
        .expect("non-Docker backend must be rejected");
        assert!(error.to_string().contains("mcp.stdio.docker_required"));

        let mut nested = config.clone();
        write_mcp_bundle(&workspace.path().join("docs/out/bundle"));
        nested.command = Some("docs/out/bundle/server".into());
        let error = descriptor(&nested, "trust-1", workspace.path())
            .err()
            .expect("bundle inside mutation scope must be rejected");
        assert!(error.to_string().contains("mcp.config.invalid_mutation_scope"));

        let mut sensitive_bundle = config.clone();
        write_mcp_bundle(&workspace.path().join(".git/bundle"));
        sensitive_bundle.command = Some(".git/bundle/server".into());
        let error = descriptor(&sensitive_bundle, "trust-1", workspace.path())
            .err()
            .expect("bundle under a sensitive path must be rejected");
        assert!(error.to_string().contains("mcp.stdio.executable_out_of_scope"));
        Ok(())
    }

    #[test]
    fn write_descriptor_rejects_symlinked_mutation_scope() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        write_mcp_bundle(&workspace.path().join("bundle"));
        std::fs::create_dir_all(workspace.path().join("real"))?;
        std::fs::create_dir_all(workspace.path().join("docs"))?;
        let link = workspace.path().join("docs/linked");
        #[cfg(unix)]
        std::os::unix::fs::symlink(workspace.path().join("real"), &link)?;
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(workspace.path().join("real"), &link).is_err() {
            return Ok(());
        }
        let mut config = write_config();
        config.command = Some("bundle/server".into());
        config.mutation_scope = Some("docs/linked".into());
        let error = descriptor(&config, "trust-1", workspace.path())
            .err()
            .expect("symlinked mutation scope must be rejected");
        assert!(error.to_string().contains("mcp.config.invalid_mutation_scope"));
        Ok(())
    }
}
