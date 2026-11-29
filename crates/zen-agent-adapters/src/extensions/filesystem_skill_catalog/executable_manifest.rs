use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct SkillExecutableDeclarationFile {
    #[serde(default)]
    pub(super) tools: Vec<SkillExecutableToolDeclaration>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SkillExecutableToolDeclaration {
    pub(super) stable_id: Option<String>,
    pub(super) display_name: Option<String>,
    pub(super) normalized_tool_name: Option<String>,
    pub(super) command: Option<String>,
    pub(super) runtime_kind: Option<String>,
    pub(super) script_entrypoint: Option<String>,
    #[serde(default)]
    pub(super) args: Vec<String>,
    pub(super) working_dir_ref: Option<String>,
    pub(super) input_schema_version: Option<String>,
    pub(super) output_contract_version: Option<String>,
    pub(super) permission_level: Option<String>,
    pub(super) toolset: Option<String>,
    #[serde(default)]
    pub(super) required_sandbox_capabilities: Vec<String>,
    #[serde(default)]
    pub(super) requires_approval_hint: bool,
    pub(super) max_result_bytes: Option<usize>,
    pub(super) timeout_ms: Option<u64>,
    pub(super) default_compaction_rule: Option<String>,
    #[serde(default = "default_concurrency_safe")]
    pub(super) concurrency_safe: bool,
    #[serde(default)]
    pub(super) required_env_names: Vec<String>,
    #[serde(default)]
    pub(super) required_config_keys: Vec<String>,
    pub(super) trust_policy_ref: Option<String>,
    pub(super) redaction_marker: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RuntimeCacheManifestFile {
    pub(super) executable_relative_path: String,
}

pub(super) fn default_concurrency_safe() -> bool {
    true
}

impl FilesystemSkillCatalog {
    pub(super) fn permission_level_from_manifest(raw: &str) -> Option<ToolPermissionLevel> {
        match raw {
            "none" => Some(ToolPermissionLevel::None),
            "read" => Some(ToolPermissionLevel::Read),
            "write" => Some(ToolPermissionLevel::Write),
            "execute" => Some(ToolPermissionLevel::Execute),
            "dangerous" => Some(ToolPermissionLevel::Dangerous),
            _ => None,
        }
    }

    pub(super) fn parse_runtime_kind(raw: &str) -> Result<ManagedRuntimeKind> {
        match raw {
            "node" => Ok(ManagedRuntimeKind::Node),
            "python" => Ok(ManagedRuntimeKind::Python),
            _ => Err(anyhow!("unsupported managed runtime kind: {raw}")),
        }
    }

    pub(super) fn validate_executable_command_path(
        package_dir: &Path,
        command: &str,
    ) -> Result<String> {
        let relative = Self::validate_view_relative_path(command)?;
        let package_root = package_dir.canonicalize()?;
        let command_path = package_dir.join(&relative);
        let command_canonical = command_path.canonicalize()?;
        if !command_canonical.starts_with(&package_root) {
            return Err(anyhow!("skill executable command escapes package root"));
        }
        if !command_canonical.is_file() {
            return Err(anyhow!("skill executable command is not a file"));
        }
        Ok(Self::slash_path(&relative))
    }

    pub(super) fn validate_script_entrypoint_path(
        package_dir: &Path,
        script_entrypoint: &str,
    ) -> Result<String> {
        Self::validate_executable_command_path(package_dir, script_entrypoint)
    }

    pub(super) fn executable_source_for_package(
        &self,
        package: &SkillPackageDescriptor,
        budget: &mut SkillScanBudget,
    ) -> Result<Option<LocalExecutableSourceSnapshot>> {
        if package.format != SkillPackageFormat::DirectorySkillPackage || !package.is_attachable {
            return Ok(None);
        }
        let Some(package_dir) = self.package_dir_for_view(package)? else {
            return Ok(None);
        };
        let manifest_path = package_dir.join("EXECUTABLES.json");
        if !manifest_path.is_file() {
            return Ok(None);
        }

        let source_id = package.metadata.name.clone();
        let source_version = package.metadata.version.clone();
        let display_name = package.metadata.description.clone();
        let invalid_source = |reason_code: ExecutableSourceReasonCode,
                              next_action: &str|
         -> LocalExecutableSourceSnapshot {
            LocalExecutableSourceSnapshot {
                source_kind: ExecutableSourceKind::SkillPackageLocal,
                source_id: source_id.clone(),
                source_version: source_version.clone(),
                display_name: display_name.clone(),
                enabled: false,
                state: ExecutableSourceState::InvalidManifest,
                reason_code,
                trust_policy_ref: None,
                required_sandbox_capabilities: Vec::new(),
                requires_approval_count: 0,
                tool_count: 0,
                tools: Vec::new(),
                next_action: Some(next_action.to_owned()),
            }
        };

        let manifest_bytes = match read_budgeted_skill_file(
            &manifest_path,
            &package_dir,
            MAX_SKILL_FILE_BYTES,
            budget,
        ) {
            Err(SkillIoError::Budget(error)) => return Err(error.into()),
            result => result,
        };
        let declaration: SkillExecutableDeclarationFile = match manifest_bytes
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        {
            Some(declaration) => declaration,
            None => {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestInvalidShape,
                    "Fix EXECUTABLES.json shape before enabling skill executable tools.",
                )));
            }
        };
        if declaration.tools.is_empty() {
            return Ok(Some(invalid_source(
                ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                "Declare at least one executable tool.",
            )));
        }

        let mut tools = Vec::new();
        for tool in declaration.tools {
            let Some(stable_id) = tool.stable_id.filter(|value| !value.trim().is_empty()) else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Add stable_id to every executable tool declaration.",
                )));
            };
            let Some(display_name) = tool.display_name.filter(|value| !value.trim().is_empty())
            else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Add display_name to every executable tool declaration.",
                )));
            };
            let Some(normalized_tool_name) = tool
                .normalized_tool_name
                .filter(|value| !value.trim().is_empty())
            else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Add normalized_tool_name to every executable tool declaration.",
                )));
            };
            let runtime_kind = match tool.runtime_kind.as_deref().map(str::trim) {
                Some("") | None => None,
                Some(raw) => match Self::parse_runtime_kind(raw) {
                    Ok(kind) => Some(kind),
                    Err(_) => {
                        return Ok(Some(invalid_source(
                            ExecutableSourceReasonCode::ManifestInvalidShape,
                            "Use a supported runtime_kind: node or python.",
                        )));
                    }
                },
            };
            let (command, script_entrypoint) = if runtime_kind.is_some() {
                let Some(script_entrypoint) = tool
                    .script_entrypoint
                    .filter(|value| !value.trim().is_empty())
                else {
                    return Ok(Some(invalid_source(
                        ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                        "Add script_entrypoint to every runtime-declared executable tool.",
                    )));
                };
                let script_entrypoint =
                    match Self::validate_script_entrypoint_path(&package_dir, &script_entrypoint) {
                        Ok(script_entrypoint) => script_entrypoint,
                        Err(_) => {
                            return Ok(Some(invalid_source(
                                ExecutableSourceReasonCode::ManifestInvalidShape,
                                "Use a relative script_entrypoint path inside the skill package.",
                            )));
                        }
                    };
                (String::new(), Some(script_entrypoint))
            } else {
                let Some(command) = tool.command.filter(|value| !value.trim().is_empty()) else {
                    return Ok(Some(invalid_source(
                        ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                        "Add command to every executable tool declaration.",
                    )));
                };
                let command = match Self::validate_executable_command_path(&package_dir, &command) {
                    Ok(command) => command,
                    Err(_) => {
                        return Ok(Some(invalid_source(
                            ExecutableSourceReasonCode::ManifestInvalidShape,
                            "Use a relative command path inside the skill package.",
                        )));
                    }
                };
                (command, None)
            };
            if tool.args.iter().any(|arg| {
                arg.contains("$(") || arg.contains("${") || arg.contains('%') || arg.contains('`')
            }) {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestInvalidShape,
                    "Use structured literal args without shell interpolation.",
                )));
            }
            if tool
                .required_env_names
                .iter()
                .chain(tool.required_config_keys.iter())
                .any(|value| value.contains('=') || value.contains(':'))
            {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestInvalidShape,
                    "Executable declarations may list env/config names only, not values.",
                )));
            }

            let Some(permission_level) = tool
                .permission_level
                .as_deref()
                .and_then(Self::permission_level_from_manifest)
            else {
                return Ok(Some(invalid_source(
                    ExecutableSourceReasonCode::ManifestMissingToolMetadata,
                    "Use a valid permission_level for every executable tool declaration.",
                )));
            };

            tools.push(LocalExecutableToolManifestSnapshot {
                source_kind: ExecutableSourceKind::SkillPackageLocal,
                source_id: source_id.clone(),
                source_version: source_version.clone(),
                tool_stable_id: stable_id,
                display_name,
                normalized_tool_name,
                source: ToolSource::SkillPackage,
                entrypoint: LocalExecutableEntrypointRef {
                    command,
                    args: tool.args,
                    working_dir_ref: tool.working_dir_ref,
                    runtime_kind,
                    script_entrypoint,
                    resolved_runtime_executable_path: None,
                },
                input_schema_version: tool
                    .input_schema_version
                    .unwrap_or_else(|| "local_executable.input.v1".to_owned()),
                output_contract_version: tool
                    .output_contract_version
                    .unwrap_or_else(|| "local_executable.output.v1".to_owned()),
                permission_level,
                toolset: tool
                    .toolset
                    .unwrap_or_else(|| "skill.local_executable".to_owned()),
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                requires_approval_hint: tool.requires_approval_hint,
                max_result_bytes: tool.max_result_bytes.or(Some(8192)),
                timeout_ms: tool.timeout_ms.unwrap_or(3_000),
                default_compaction_rule: tool
                    .default_compaction_rule
                    .unwrap_or_else(|| "local_executable_summary".to_owned()),
                concurrency_safe: tool.concurrency_safe,
                required_env_names: tool.required_env_names,
                required_config_keys: tool.required_config_keys,
                trust_policy_ref: tool.trust_policy_ref,
                state: ExecutableSourceState::CatalogVisible,
                reason_code: ExecutableSourceReasonCode::CatalogVisible,
                redaction_marker: tool
                    .redaction_marker
                    .unwrap_or_else(|| format!("[REDACTED:{}]", source_id)),
                runtime_resolution: None,
            });
        }

        let required_sandbox_capabilities = tools
            .iter()
            .flat_map(|tool| tool.required_sandbox_capabilities.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let requires_approval_count = tools
            .iter()
            .filter(|tool| tool.requires_approval_hint)
            .count();
        let trust_policy_ref = tools.iter().find_map(|tool| tool.trust_policy_ref.clone());
        Ok(Some(LocalExecutableSourceSnapshot {
            source_kind: ExecutableSourceKind::SkillPackageLocal,
            source_id,
            source_version,
            display_name,
            enabled: true,
            state: ExecutableSourceState::CatalogVisible,
            reason_code: ExecutableSourceReasonCode::CatalogVisible,
            trust_policy_ref,
            required_sandbox_capabilities,
            requires_approval_count,
            tool_count: tools.len(),
            tools,
            next_action: None,
        }))
    }

    pub(super) async fn resolve_runtime_for_source(
        &self,
        mut source: LocalExecutableSourceSnapshot,
    ) -> Result<LocalExecutableSourceSnapshot> {
        let Some(resolver) = &self.runtime_resolver else {
            return Ok(source);
        };
        let Some(config) = &self.runtime_config else {
            return Ok(source);
        };

        let mut source_setup_needed = false;
        for tool in &mut source.tools {
            let Some(runtime_kind) = tool.entrypoint.runtime_kind else {
                continue;
            };
            let evidence = resolver
                .resolve_runtime(RuntimeResolveRequest {
                    kind: runtime_kind,
                    config: config.clone(),
                })
                .await?;
            let ready = evidence.state == RuntimeResolutionState::Ready;
            let runtime_executable_path = if ready {
                Self::runtime_executable_path(config, &evidence)?
            } else {
                None
            };
            tool.runtime_resolution = Some(evidence);
            tool.entrypoint.resolved_runtime_executable_path = runtime_executable_path;
            if !ready {
                tool.state = ExecutableSourceState::SetupNeeded;
                tool.reason_code = ExecutableSourceReasonCode::RuntimeSetupNeeded;
                source_setup_needed = true;
            }
        }

        if source_setup_needed {
            source.state = ExecutableSourceState::SetupNeeded;
            source.reason_code = ExecutableSourceReasonCode::RuntimeSetupNeeded;
            source.next_action = Some(
                "Resolve the declared managed runtime before enabling this executable source."
                    .to_owned(),
            );
        }

        Ok(source)
    }

    pub(super) fn runtime_executable_path(
        config: &zen_agent_domain::ManagedRuntimeConfig,
        evidence: &zen_agent_domain::RuntimeResolutionEvidence,
    ) -> Result<Option<String>> {
        match evidence.source {
            zen_agent_domain::RuntimeResolutionSource::ManualPath => {
                Ok(match evidence.runtime_kind {
                    ManagedRuntimeKind::Node => config.node.manual_path.clone(),
                    ManagedRuntimeKind::Python => config.python.manual_path.clone(),
                })
            }
            zen_agent_domain::RuntimeResolutionSource::SystemPath => Ok(evidence
                .path_label
                .as_deref()
                .and_then(|label| label.strip_prefix("system:"))
                .map(str::to_owned)),
            zen_agent_domain::RuntimeResolutionSource::ManagedCache => {
                let Some(cache_dir) = config.cache_dir.as_deref() else {
                    return Ok(None);
                };
                let Some(cache_key) = evidence.cache_key.as_deref() else {
                    return Ok(None);
                };
                let manifest_path = Path::new(cache_dir).join(cache_key).join("manifest.json");
                if !manifest_path.is_file() {
                    return Ok(None);
                }
                let manifest: RuntimeCacheManifestFile =
                    serde_json::from_str(&std::fs::read_to_string(manifest_path)?)?;
                if manifest.executable_relative_path.trim().is_empty()
                    || manifest.executable_relative_path.contains('\\')
                    || manifest.executable_relative_path.contains(':')
                {
                    return Ok(None);
                }
                let relative_path = Path::new(&manifest.executable_relative_path);
                if relative_path.is_absolute()
                    || relative_path
                        .components()
                        .any(|component| !matches!(component, Component::Normal(_)))
                {
                    return Ok(None);
                }
                Ok(Some(
                    Path::new(cache_dir)
                        .join(cache_key)
                        .join(relative_path)
                        .to_string_lossy()
                        .to_string(),
                ))
            }
            _ => Ok(None),
        }
    }
}
