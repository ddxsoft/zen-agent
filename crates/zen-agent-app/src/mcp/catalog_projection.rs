use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use zen_agent_adapters::{normalize_mcp_catalog, McpCatalogInput};
use zen_agent_domain::{
    McpToolGrant, McpToolRiskClass, ToolAvailability, ToolBackend, ToolPermissionLevel,
    ToolRiskClass, ToolScope, ToolSpec,
};
use zen_agent_ports::{McpToolDescriptor, ToolRegistryConflict};

use super::operator::McpOperatorConfigInput;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum McpMutationScopeTarget<'a> {
    None,
    Workspace(&'a str),
    Network(&'a str),
}

pub(crate) struct McpSnapshotRegistryProjection {
    pub tools: Vec<ToolSpec>,
    pub conflicts: Vec<ToolRegistryConflict>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project_snapshot_tools_for_config(
    config: &McpOperatorConfigInput,
    snapshot_tools: &[zen_agent_domain::McpCatalogSanitizedToolDescriptor],
    trust_state: Option<&str>,
    active_grants: &[McpToolGrant],
    now: time::OffsetDateTime,
    expected_config_digest: &str,
    expected_scope: McpMutationScopeTarget<'_>,
) -> Result<(Vec<ToolSpec>, Vec<String>)> {
    if trust_state != Some("trusted") {
        return Ok((Vec::new(), Vec::new()));
    }
    let allowed = config
        .allowed_tool_names
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let allowed_mutation = config
        .allowed_mutation_tools
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let mut conflicts = Vec::new();
    let mut remote_grant_output_caps = HashMap::<String, usize>::new();
    let tools = snapshot_tools
        .iter()
        .filter_map(|tool| {
            if !allowed.contains(tool.name.as_str())
                || matches!(tool.name.as_str(), "__connect" | "__disconnect")
            {
                return None;
            }
            if config.read_only {
                let attest_applies =
                    config.operator_attest_read_only && tool.read_only_hint.is_none();
                if !(tool.read_only || attest_applies) {
                    return None;
                }
                return Some(McpToolDescriptor {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    input_schema_json: tool.input_schema_json.clone(),
                    read_only: tool.read_only || attest_applies,
                    read_only_hint: if attest_applies {
                        Some(true)
                    } else {
                        tool.read_only_hint
                    },
                });
            }
            if tool.read_only {
                return Some(McpToolDescriptor {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    input_schema_json: tool.input_schema_json.clone(),
                    read_only: true,
                    read_only_hint: tool.read_only_hint,
                });
            }
            if !allowed_mutation.contains(tool.name.as_str()) {
                return None;
            }
            if tool.read_only_hint == Some(true) {
                conflicts.push(tool.name.clone());
                return None;
            }
            let normalized = format!("mcp.{}.{}", config.server_id, tool.name);
            let matching_grant = match expected_scope {
                McpMutationScopeTarget::Workspace(scope) => active_grants.iter().find(|grant| {
                    grant.risk_class() == McpToolRiskClass::WriteWorkspace
                        && grant.normalized_tool_name() == normalized
                        && grant.is_active_for(now, expected_config_digest, scope)
                }),
                McpMutationScopeTarget::Network(origin) => {
                    let expected_risk = match config.mutation_risk_class.as_deref() {
                        Some("write_external") => Some(McpToolRiskClass::WriteExternal),
                        Some("vcs_mutation") => Some(McpToolRiskClass::VcsMutation),
                        _ => None,
                    };
                    expected_risk.and_then(|risk| {
                        active_grants.iter().find(|grant| {
                            grant.risk_class() == risk
                                && grant.normalized_tool_name() == normalized
                                && grant.is_active_for_remote(now, expected_config_digest, origin)
                        })
                    })
                }
                McpMutationScopeTarget::None => None,
            };
            let Some(grant) = matching_grant else {
                return None;
            };
            if matches!(expected_scope, McpMutationScopeTarget::Network(_)) {
                let grant_cap = grant
                    .max_output_bytes()
                    .unwrap_or(config.mutation_max_output_bytes as usize);
                remote_grant_output_caps.insert(normalized, grant_cap);
            }
            Some(McpToolDescriptor {
                name: tool.name.clone(),
                description: tool.description.clone(),
                input_schema_json: tool.input_schema_json.clone(),
                read_only: false,
                read_only_hint: tool.read_only_hint,
            })
        })
        .collect::<Vec<_>>();
    conflicts.sort();
    conflicts.dedup();
    if tools.is_empty() {
        return Ok((Vec::new(), conflicts));
    }
    let catalog = normalize_mcp_catalog(McpCatalogInput {
        server_id: config.server_id.clone(),
        display_name: config.display_name.clone(),
        transport: config.transport.clone(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: trust_state.map(str::to_owned),
        credential_refs: Vec::new(),
        tools,
        resources: Vec::new(),
    })?;
    let mut projected = catalog.source.tools;
    if config.transport == "stdio" {
        crate::app::mcp_stdio_admission::promote_granted_stdio_write_tools(&mut projected);
    } else if matches!(config.transport.as_str(), "http" | "sse") && !config.read_only {
        for tool in &mut projected {
            if tool.permission_level == ToolPermissionLevel::Read {
                continue;
            }
            if let Some(&grant_cap) = remote_grant_output_caps.get(&tool.name) {
                tool.scope = ToolScope::ModelVisible;
                tool.availability = ToolAvailability::Available;
                tool.permission_level = ToolPermissionLevel::Write;
                tool.risk_class = Some(ToolRiskClass::ExternalMutation);
                tool.backend = ToolBackend::Mcp;
                tool.requires_approval_hint = true;
                tool.concurrency_safe = false;
                let existing_cap = tool.max_result_bytes.unwrap_or(usize::MAX);
                let config_cap = config.max_response_bytes as usize;
                tool.max_result_bytes = Some(existing_cap.min(config_cap).min(grant_cap));
            }
        }
    }
    Ok((projected, conflicts))
}

pub(crate) fn read_only_source_label(
    config: &McpOperatorConfigInput,
    snapshot_tools: &[zen_agent_domain::McpCatalogSanitizedToolDescriptor],
) -> String {
    let allowed = config
        .allowed_tool_names
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let relevant = snapshot_tools
        .iter()
        .filter(|tool| allowed.contains(tool.name.as_str()))
        .collect::<Vec<_>>();
    if relevant.is_empty() {
        return "none".to_owned();
    }
    let remote_hint_count = relevant.iter().filter(|tool| tool.read_only).count();
    let explicit_write_count = relevant
        .iter()
        .filter(|tool| !tool.read_only && tool.read_only_hint == Some(false))
        .count();
    let missing_hint_count = relevant
        .len()
        .saturating_sub(remote_hint_count)
        .saturating_sub(explicit_write_count);
    let attested_count = if config.read_only && config.operator_attest_read_only {
        missing_hint_count
    } else {
        0
    };
    if remote_hint_count > 0 && missing_hint_count == 0 && explicit_write_count == 0 {
        "remote_hint".to_owned()
    } else if remote_hint_count == 0 && missing_hint_count == 0 && explicit_write_count > 0 {
        "remote_explicit_write".to_owned()
    } else if remote_hint_count == 0 && attested_count > 0 && explicit_write_count == 0 {
        "operator_attested".to_owned()
    } else if remote_hint_count > 0 || attested_count > 0 {
        "mixed".to_owned()
    } else {
        "none".to_owned()
    }
}

pub(crate) fn resolve_snapshot_projection_conflicts(
    tools: Vec<ToolSpec>,
    owners_by_tool: BTreeMap<String, Vec<String>>,
) -> McpSnapshotRegistryProjection {
    let conflicted_names = owners_by_tool
        .iter()
        .filter_map(|(tool_name, owners)| {
            if owners.len() > 1 {
                Some(tool_name.clone())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let conflicts = conflicted_names
        .iter()
        .map(|tool_name| ToolRegistryConflict {
            tool_name: tool_name.clone(),
            source_names: owners_by_tool
                .get(tool_name)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|server_id| format!("mcp:{server_id}"))
                .collect(),
            reason: "mcp.catalog.conflict".to_owned(),
        })
        .collect::<Vec<_>>();
    let tools = tools
        .into_iter()
        .filter(|tool| !conflicted_names.contains(&tool.name))
        .collect();
    McpSnapshotRegistryProjection { tools, conflicts }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{ToolAvailability, ToolPermissionLevel, ToolScope};

    fn project_snapshot_tools_for_config(
        config: &McpOperatorConfigInput,
        snapshot_tools: &[zen_agent_domain::McpCatalogSanitizedToolDescriptor],
        trust_state: Option<&str>,
    ) -> Result<Vec<ToolSpec>> {
        super::project_snapshot_tools_for_config(
            config,
            snapshot_tools,
            trust_state,
            &[],
            time::OffsetDateTime::now_utc(),
            "",
            super::McpMutationScopeTarget::None,
        )
        .map(|(tools, _)| tools)
    }

    fn base_config(server_id: &str) -> McpOperatorConfigInput {
        McpOperatorConfigInput {
            server_id: server_id.to_owned(),
            display_name: server_id.to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: None,
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: vec![],
            working_dir: None,
            env_keys: vec![],
            credential_ref: None,
            header_ref_names: vec![],
            credential_env_keys: vec![],
            timeout_secs: 1,
            connect_timeout_secs: 1,
            request_timeout_secs: 1,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 1024,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: vec![],
            allowed_tool_names: vec!["tavily_search".to_owned()],
            allowed_resource_uri_prefixes: vec![],
            read_only: true,
            operator_attest_read_only: false,
            trust_state: None,
            oauth_registration: None,
            ..Default::default()
        }
    }

    fn sanitized_tool(
        name: &str,
        read_only: bool,
    ) -> zen_agent_domain::McpCatalogSanitizedToolDescriptor {
        zen_agent_domain::McpCatalogSanitizedToolDescriptor {
            name: name.to_owned(),
            description: "tool".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only,
            read_only_hint: if read_only { Some(true) } else { None },
        }
    }

    #[test]
    fn attest_never_overrides_an_explicit_write_hint() {
        let mut config = base_config("animation");
        config.transport = "http".to_owned();
        config.operator_attest_read_only = true;
        config.allowed_tool_names = vec!["animation_run_show".to_owned()];
        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "animation_run_show".to_owned(),
                description: "run".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(false),
            }],
            Some("trusted"),
        )
        .expect("project");
        assert!(tools.is_empty());
        assert_eq!(
            read_only_source_label(
                &config,
                &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                    name: "animation_run_show".to_owned(),
                    description: "run".to_owned(),
                    input_schema_json: r#"{"type":"object"}"#.to_owned(),
                    read_only: false,
                    read_only_hint: Some(false),
                }]
            ),
            "remote_explicit_write"
        );
    }

    #[test]
    fn attest_still_covers_a_missing_hint() {
        let mut config = base_config("animation");
        config.operator_attest_read_only = true;
        config.allowed_tool_names = vec!["animation_project_inspect".to_owned()];
        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "animation_project_inspect".to_owned(),
                description: "project".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            }],
            Some("trusted"),
        )
        .expect("project");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].permission_level, ToolPermissionLevel::Read);
    }

    #[test]
    fn attest_does_not_apply_when_config_read_only_is_false() {
        let mut config = base_config("animation");
        config.transport = "http".to_owned();
        config.read_only = false;
        config.operator_attest_read_only = true;
        config.allowed_tool_names = vec!["animation_project_inspect".to_owned()];
        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "animation_project_inspect".to_owned(),
                description: "project".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            }],
            Some("trusted"),
        )
        .expect("project");
        assert!(tools.is_empty());
        assert_eq!(
            read_only_source_label(
                &config,
                &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                    name: "animation_project_inspect".to_owned(),
                    description: "project".to_owned(),
                    input_schema_json: r#"{"type":"object"}"#.to_owned(),
                    read_only: false,
                    read_only_hint: None,
                }]
            ),
            "none"
        );
    }

    #[test]
    fn read_only_source_label_reports_mixed_when_read_only_and_explicit_write_coexist() {
        let mut config = base_config("animation");
        config.transport = "http".to_owned();
        config.allowed_tool_names = vec![
            "animation_project_inspect".to_owned(),
            "animation_shot_generate".to_owned(),
        ];
        let explicit_write = zen_agent_domain::McpCatalogSanitizedToolDescriptor {
            name: "animation_shot_generate".to_owned(),
            description: "generate".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only: false,
            read_only_hint: Some(false),
        };
        let remote_read = zen_agent_domain::McpCatalogSanitizedToolDescriptor {
            name: "animation_project_inspect".to_owned(),
            description: "inspect".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only: true,
            read_only_hint: Some(true),
        };
        assert_eq!(
            read_only_source_label(&config, &[remote_read, explicit_write.clone()]),
            "mixed"
        );

        config.operator_attest_read_only = true;
        let missing_hint = zen_agent_domain::McpCatalogSanitizedToolDescriptor {
            name: "animation_project_inspect".to_owned(),
            description: "inspect".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only: false,
            read_only_hint: None,
        };
        assert_eq!(
            read_only_source_label(&config, &[missing_hint, explicit_write]),
            "mixed"
        );
    }

    #[test]
    fn http_and_sse_attest_admit_only_exact_allowlisted_tools() {
        for transport in ["http", "sse"] {
            let mut config = base_config("tavily");
            config.transport = transport.into();
            config.operator_attest_read_only = true;
            let tools = project_snapshot_tools_for_config(
                &config,
                &[
                    sanitized_tool("tavily_search", false),
                    sanitized_tool("not_allowed", true),
                ],
                Some("trusted"),
            )
            .expect("project");
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0].scope, ToolScope::ModelVisible);
            config.operator_attest_read_only = false;
            assert!(project_snapshot_tools_for_config(
                &config,
                &[sanitized_tool("tavily_search", false)],
                Some("trusted")
            )
            .expect("project")
            .is_empty());
        }
    }

    #[test]
    fn attest_projects_allowlisted_tool_missing_remote_hint_as_read_only() {
        let mut config = base_config("tavily");
        config.operator_attest_read_only = true;
        let tools = project_snapshot_tools_for_config(
            &config,
            &[sanitized_tool("tavily_search", false)],
            Some("trusted"),
        )
        .expect("project");
        let tool = tools
            .iter()
            .find(|tool| tool.name == "mcp.tavily.tavily_search")
            .expect("projected");
        assert_eq!(tool.permission_level, ToolPermissionLevel::Read);
        assert_eq!(tool.scope, ToolScope::ModelVisible);
        assert_eq!(tool.availability, ToolAvailability::Available);
    }

    #[test]
    fn without_attest_missing_hint_is_dropped_in_read_only_mode() {
        let config = base_config("tavily");
        let tools = project_snapshot_tools_for_config(
            &config,
            &[sanitized_tool("tavily_search", false)],
            Some("trusted"),
        )
        .expect("project");
        assert!(tools.is_empty());
    }

    #[test]
    fn stdio_write_projection_requires_active_grant_and_reports_hint_conflicts() -> Result<()> {
        let mut config = base_config("docs");
        config.read_only = false;
        config.allowed_tool_names = vec![
            "read_doc".to_owned(),
            "write_doc".to_owned(),
            "conflict_doc".to_owned(),
            "unlisted_doc".to_owned(),
        ];
        config.allowed_mutation_tools = vec!["write_doc".to_owned(), "conflict_doc".to_owned()];
        config.mutation_risk_class = Some("write_workspace".to_owned());
        config.mutation_scope = Some("docs/out".to_owned());
        config
            .allowed_resource_uri_prefixes
            .clear();
        let digest =
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let now = time::OffsetDateTime::parse(
            "2029-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )?;
        let grant = zen_agent_domain::McpToolGrant::mutation(
            zen_agent_domain::McpServerId::new("docs")?,
            "mcp.docs.write_doc".to_owned(),
            zen_agent_domain::McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?
        .with_config_digest(digest)?;
        let snapshot = vec![
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "read_doc".to_owned(),
                description: "read".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: Some(true),
            },
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "write_doc".to_owned(),
                description: "write".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            },
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "conflict_doc".to_owned(),
                description: "conflict".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(true),
            },
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "unlisted_doc".to_owned(),
                description: "unlisted".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            },
        ];

        let (tools, conflicts) = super::project_snapshot_tools_for_config(
            &config,
            &snapshot,
            Some("trusted"),
            std::slice::from_ref(&grant),
            now,
            digest,
            super::McpMutationScopeTarget::Workspace("docs/out"),
        )?;
        assert_eq!(
            tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc", "mcp.docs.write_doc"]
        );
        assert_eq!(conflicts, vec!["conflict_doc".to_owned()]);
        let write_tool = tools
            .iter()
            .find(|tool| tool.name == "mcp.docs.write_doc")
            .expect("write tool");
        assert_eq!(write_tool.permission_level, ToolPermissionLevel::Write);
        assert_eq!(
            write_tool.risk_class,
            Some(zen_agent_domain::ToolRiskClass::WriteWorkspace)
        );
        assert!(write_tool.requires_approval_hint);
        assert!(!write_tool.concurrency_safe);
        assert_eq!(write_tool.scope, ToolScope::ModelVisible);
        assert_eq!(write_tool.availability, ToolAvailability::Available);

        let (without_grant, conflicts) = super::project_snapshot_tools_for_config(
            &config,
            &snapshot,
            Some("trusted"),
            &[],
            now,
            digest,
            super::McpMutationScopeTarget::Workspace("docs/out"),
        )?;
        assert_eq!(
            without_grant
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc"]
        );
        assert_eq!(conflicts, vec!["conflict_doc".to_owned()]);

        let mut stale_digest_grant = grant;
        stale_digest_grant = stale_digest_grant.with_config_digest(
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        )?;
        let (stale, _) = super::project_snapshot_tools_for_config(
            &config,
            &snapshot,
            Some("trusted"),
            &[stale_digest_grant],
            now,
            digest,
            super::McpMutationScopeTarget::Workspace("docs/out"),
        )?;
        assert_eq!(
            stale
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc"]
        );

        config.read_only = true;
        let (read_only, conflicts) = super::project_snapshot_tools_for_config(
            &config,
            &snapshot,
            Some("trusted"),
            &[],
            now,
            digest,
            super::McpMutationScopeTarget::Workspace("docs/out"),
        )?;
        assert_eq!(
            read_only
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc"]
        );
        assert!(conflicts.is_empty());
        Ok(())
    }

    #[test]
    fn read_only_source_label_reports_operator_attested_when_hints_missing() {
        let mut config = base_config("tavily");
        config.operator_attest_read_only = true;
        assert_eq!(
            read_only_source_label(&config, &[sanitized_tool("tavily_search", false)]),
            "operator_attested"
        );
        assert_eq!(
            read_only_source_label(&config, &[sanitized_tool("tavily_search", true)]),
            "remote_hint"
        );
    }

    #[test]
    fn exact_allowlist_required_for_projection() -> Result<()> {
        let config = McpOperatorConfigInput {
            server_id: "docs".to_owned(),
            display_name: "Docs".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: None,
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: vec![],
            working_dir: None,
            env_keys: vec![],
            credential_ref: None,
            header_ref_names: vec![],
            credential_env_keys: vec![],
            timeout_secs: 1,
            connect_timeout_secs: 1,
            request_timeout_secs: 1,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 1024,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: vec!["search".to_owned()],
            allowed_tool_names: vec!["search_docs".to_owned()],
            allowed_resource_uri_prefixes: vec![],
            read_only: true,
            operator_attest_read_only: false,
            trust_state: None,
            oauth_registration: None,
            ..Default::default()
        };
        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "search_docs".to_owned(),
                description: "Search".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: None,
            }],
            None,
        )?;
        assert!(tools.is_empty());

        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "search_docs".to_owned(),
                description: "Search".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: None,
            }],
            Some("trusted"),
        )?;
        assert_eq!(tools[0].name, "mcp.docs.search_docs");

        let prefix_only = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "search_other".to_owned(),
                description: "Search".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: None,
            }],
            Some("trusted"),
        )?;
        assert!(prefix_only.is_empty());
        Ok(())
    }

    #[test]
    fn remote_write_snapshot_tools_promote_to_model_visible_write_external_mutation_and_cap_output()
    -> Result<()> {
        let mut config = base_config("github_remote");
        config.transport = "http".to_owned();
        config.endpoint_url = Some("https://mcp.example.com/rpc".to_owned());
        config.read_only = false;
        config.max_response_bytes = 65_536;
        config.allowed_tool_names = vec![
            "list_issues".to_owned(),
            "create_issue".to_owned(),
            "conflict_issue".to_owned(),
        ];
        config.allowed_mutation_tools = vec![
            "create_issue".to_owned(),
            "conflict_issue".to_owned(),
        ];
        config.mutation_risk_class = Some("write_external".to_owned());
        config.mutation_scope = None;

        let digest = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let now = time::OffsetDateTime::parse(
            "2029-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )?;
        let grant = McpToolGrant::remote_mutation(
            zen_agent_domain::McpServerId::new("github_remote")?,
            "mcp.github_remote.create_issue".to_owned(),
            McpToolRiskClass::WriteExternal,
            "https://mcp.example.com",
            65_536,
            4096,
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.34.0-mcp-remote-write",
        )?
        .with_config_digest(digest)?;

        let snapshot = vec![
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "list_issues".to_owned(),
                description: "List issues".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: Some(true),
            },
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "create_issue".to_owned(),
                description: "Create issue".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(false),
            },
            zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "conflict_issue".to_owned(),
                description: "Conflict issue".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(true),
            },
        ];

        let (tools, conflicts) = super::project_snapshot_tools_for_config(
            &config,
            &snapshot,
            Some("trusted"),
            std::slice::from_ref(&grant),
            now,
            digest,
            super::McpMutationScopeTarget::Network("https://mcp.example.com"),
        )?;
        assert_eq!(conflicts, vec!["conflict_issue".to_owned()]);
        assert_eq!(
            tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            vec!["mcp.github_remote.list_issues", "mcp.github_remote.create_issue"]
        );
        let write_tool = tools
            .iter()
            .find(|t| t.name == "mcp.github_remote.create_issue")
            .expect("promoted remote write tool");
        assert_eq!(write_tool.scope, ToolScope::ModelVisible);
        assert_eq!(write_tool.availability, ToolAvailability::Available);
        assert_eq!(write_tool.permission_level, ToolPermissionLevel::Write);
        assert_eq!(
            write_tool.risk_class,
            Some(zen_agent_domain::ToolRiskClass::ExternalMutation)
        );
        assert_eq!(write_tool.backend, zen_agent_domain::ToolBackend::Mcp);
        assert!(!write_tool.concurrency_safe);
        assert!(write_tool.requires_approval_hint);
        assert_eq!(write_tool.max_result_bytes, Some(4096));

        let visible = crate::task::workflow::visible_tools::resolve_visible_tools(
            tools,
            crate::task::workflow::visible_tools::VisibleToolResolverContext {
                sandbox_capabilities:
                    crate::task::workflow::visible_tools::runtime_visible_tool_sandbox_capabilities(),
                ..Default::default()
            },
        );
        assert!(
            visible
                .visible_tools
                .iter()
                .any(|t| t.name == "mcp.github_remote.create_issue"),
            "promoted remote write tool must pass visible_tools filter"
        );
        Ok(())
    }
}
