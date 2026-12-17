#[allow(unused_imports)]
use super::*;
use zen_agent_proto::control::{
    ExportOpsMetricsReply, ExportOpsMetricsRequest, ListProgramRunsRequest, ListProgramRunsResponse,
    ListProgramsRequest, ListProgramsResponse, ManageWebResultCacheReply,
    ManageWebResultCacheRequest, ProgramDiagnostic, ProgramRunSummary, ProgramSummary,
};

#[tonic::async_trait]
impl HealthControl for ControlPlaneGrpc {
    async fn check(
        &self,
        _request: tonic::Request<HealthCheckRequest>,
    ) -> Result<tonic::Response<HealthCheckReply>, tonic::Status> {
        let health = self.shell.health();
        Ok(tonic::Response::new(HealthCheckReply {
            service_name: health.service_name,
            status: health.status,
        }))
    }
}

#[tonic::async_trait]
impl RuntimeControl for ControlPlaneGrpc {
    async fn manage_web_result_cache(
        &self,
        request: tonic::Request<ManageWebResultCacheRequest>,
    ) -> Result<tonic::Response<ManageWebResultCacheReply>, tonic::Status> {
        let scope = super::session_control::grpc_research_scope(
            self,
            &request,
            &request.get_ref().session_id,
        )
        .await?;
        let scope = zen_agent_adapters::WebCacheScope {
            workspace_id: scope.workspace_id,
            owner_id: scope.owner_id,
        };
        let unavailable = || tonic::Status::unavailable("web.cache_unavailable");
        let cache = self.web_result_cache.as_ref().ok_or_else(unavailable)?;
        let removed_entries = if request.get_ref().clear {
            Some(cache.clear(&scope).await.map_err(|_| unavailable())?)
        } else {
            None
        };
        let stats = cache
            .stats(&scope, time::OffsetDateTime::now_utc())
            .await
            .map_err(|_| unavailable())?;
        Ok(tonic::Response::new(ManageWebResultCacheReply {
            workspace_id: scope.workspace_id.0,
            entries: stats.entries,
            bytes: stats.bytes,
            oldest_at_unix: stats.oldest_at,
            newest_at_unix: stats.newest_at,
            removed_entries,
        }))
    }

    async fn get_version(
        &self,
        _request: tonic::Request<GetVersionRequest>,
    ) -> Result<tonic::Response<GetVersionReply>, tonic::Status> {
        let version = self.shell.version();
        Ok(tonic::Response::new(GetVersionReply {
            service_name: version.service_name,
            crate_version: version.crate_version,
            protocol_version: version.protocol_version,
            phase: version.phase,
        }))
    }

    async fn list_managed_runtimes(
        &self,
        request: tonic::Request<ListManagedRuntimesRequest>,
    ) -> Result<tonic::Response<ListManagedRuntimesReply>, tonic::Status> {
        Ok(tonic::Response::new(
            self.list_managed_runtime_statuses_reply(request.into_inner())
                .await?,
        ))
    }

    async fn bootstrap_managed_runtime(
        &self,
        request: tonic::Request<BootstrapManagedRuntimeRequest>,
    ) -> Result<tonic::Response<BootstrapManagedRuntimeReply>, tonic::Status> {
        Ok(tonic::Response::new(
            self.bootstrap_managed_runtime_reply(request.into_inner())
                .await?,
        ))
    }

    async fn list_runtime_source_policies(
        &self,
        _request: tonic::Request<ListRuntimeSourcePoliciesRequest>,
    ) -> Result<tonic::Response<ListRuntimeSourcePoliciesReply>, tonic::Status> {
        Ok(tonic::Response::new(ListRuntimeSourcePoliciesReply {
            policies: vec![map_runtime_source_policy_snapshot(
                "runtime-source-default",
                RuntimeSourcePolicy::default(),
            )],
        }))
    }

    async fn inspect_dependency_preparation(
        &self,
        request: tonic::Request<InspectDependencyPreparationRequest>,
    ) -> Result<tonic::Response<InspectDependencyPreparationReply>, tonic::Status> {
        let declaration = dependency_declaration_from_request(request.into_inner())?;
        let snapshot =
            zen_agent_app::inspect_dependency_preparation(&self.workspace_root, declaration)
                .map_err(internal_error)?;
        Ok(tonic::Response::new(InspectDependencyPreparationReply {
            snapshot: Some(map_dependency_preparation_snapshot(snapshot)),
        }))
    }

    async fn create_dependency_preparation_proposal(
        &self,
        request: tonic::Request<CreateDependencyPreparationProposalRequest>,
    ) -> Result<tonic::Response<CreateDependencyPreparationProposalReply>, tonic::Status> {
        let request = request.into_inner();
        let declaration = dependency_declaration_from_values(
            &request.manager,
            request.manifest_path_label,
            request.lockfile_path_label,
            request.dependency_root_label,
        )?;
        let proposal = zen_agent_app::create_dependency_preparation_proposal(
            &self.workspace_root,
            declaration,
        )
        .map_err(internal_error)?;
        self.dependency_preparation_proposals
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .insert(proposal.proposal_id.clone(), proposal.clone());
        Ok(tonic::Response::new(
            CreateDependencyPreparationProposalReply {
                proposal: Some(map_dependency_preparation_proposal(proposal)),
            },
        ))
    }

    async fn review_dependency_preparation_proposal(
        &self,
        request: tonic::Request<ReviewDependencyPreparationProposalRequest>,
    ) -> Result<tonic::Response<ReviewDependencyPreparationProposalReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = parse_dependency_review_decision(&request.decision)?;
        let proposal = self
            .dependency_preparation_proposals
            .read()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .get(&request.proposal_id)
            .cloned()
            .ok_or_else(|| tonic::Status::not_found("dependency proposal not found"))?;
        let reviewed = zen_agent_app::review_dependency_preparation_proposal(proposal, decision);
        self.dependency_preparation_proposals
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .insert(reviewed.proposal_id.clone(), reviewed.clone());
        Ok(tonic::Response::new(
            ReviewDependencyPreparationProposalReply {
                proposal: Some(map_dependency_preparation_proposal(reviewed)),
            },
        ))
    }

    async fn run_dependency_preparation_proposal(
        &self,
        request: tonic::Request<RunDependencyPreparationProposalRequest>,
    ) -> Result<tonic::Response<RunDependencyPreparationProposalReply>, tonic::Status> {
        let proposal = self
            .dependency_preparation_proposals
            .read()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .get(&request.into_inner().proposal_id)
            .cloned()
            .ok_or_else(|| tonic::Status::not_found("dependency proposal not found"))?;
        let evidence = zen_agent_app::run_dependency_preparation_proposal(&proposal);
        Ok(tonic::Response::new(
            RunDependencyPreparationProposalReply {
                proposal_id: evidence.proposal_id,
                state: evidence.state,
                reason_code: evidence.reason_code,
                message: evidence.message,
            },
        ))
    }

    async fn list_runtime_cache_entries(
        &self,
        request: tonic::Request<ListRuntimeCacheEntriesRequest>,
    ) -> Result<tonic::Response<ListRuntimeCacheEntriesReply>, tonic::Status> {
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.into_inner().cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let entries = zen_agent_app::list_managed_runtime_cache_entries(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheLifecycleInput { config },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(ListRuntimeCacheEntriesReply {
            entries: entries
                .into_iter()
                .map(map_runtime_cache_entry_snapshot)
                .collect(),
        }))
    }

    async fn inspect_runtime_cache_entry(
        &self,
        request: tonic::Request<InspectRuntimeCacheEntryRequest>,
    ) -> Result<tonic::Response<InspectRuntimeCacheEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let entry = zen_agent_app::inspect_managed_runtime_cache_entry(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheEntryInput {
                config,
                cache_key: request.cache_key,
            },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(InspectRuntimeCacheEntryReply {
            entry: Some(map_runtime_cache_entry_snapshot(entry)),
        }))
    }

    async fn verify_runtime_cache_entry(
        &self,
        request: tonic::Request<VerifyRuntimeCacheEntryRequest>,
    ) -> Result<tonic::Response<VerifyRuntimeCacheEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let entry = zen_agent_app::verify_managed_runtime_cache_entry(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheEntryInput {
                config,
                cache_key: request.cache_key,
            },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(VerifyRuntimeCacheEntryReply {
            entry: Some(map_runtime_cache_entry_snapshot(entry)),
        }))
    }

    async fn create_runtime_cache_prune_proposal(
        &self,
        request: tonic::Request<CreateRuntimeCachePruneProposalRequest>,
    ) -> Result<tonic::Response<CreateRuntimeCachePruneProposalReply>, tonic::Status> {
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.into_inner().cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let proposal = zen_agent_app::create_managed_runtime_cache_prune_proposal(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheLifecycleInput { config },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(CreateRuntimeCachePruneProposalReply {
            proposal: Some(map_runtime_cache_prune_proposal(proposal)),
        }))
    }

    async fn apply_runtime_cache_cleanup(
        &self,
        request: tonic::Request<ApplyRuntimeCacheCleanupRequest>,
    ) -> Result<tonic::Response<ApplyRuntimeCacheCleanupReply>, tonic::Status> {
        let request = request.into_inner();
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let proposal = request
            .proposal
            .ok_or_else(|| tonic::Status::invalid_argument("runtime cache proposal required"))
            .and_then(runtime_cache_prune_proposal_from_proto)?;
        let evidence = zen_agent_app::apply_managed_runtime_cache_cleanup(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheCleanupInput {
                config,
                proposal,
                apply: request.apply,
            },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(ApplyRuntimeCacheCleanupReply {
            evidence: Some(map_runtime_cache_cleanup_evidence(evidence)),
        }))
    }

    async fn list_programs(
        &self,
        _request: tonic::Request<ListProgramsRequest>,
    ) -> Result<tonic::Response<ListProgramsResponse>, tonic::Status> {
        if self.team_ingress.team_enforced() {
            return Err(tonic::Status::permission_denied(
                "program.team_edition_denied",
            ));
        }
        let snapshot = self
            .app
            .list_registered_programs()
            .await
            .map_err(internal_error)?;
        let programs = snapshot
            .programs
            .into_values()
            .map(|reg| {
                let mut read_subcommands = Vec::new();
                let mut write_subcommands = Vec::new();
                for (prefix, class) in reg.subcommands {
                    match class {
                        zen_agent_domain::ProgramSubcommandClass::Read => {
                            read_subcommands.push(prefix)
                        }
                        zen_agent_domain::ProgramSubcommandClass::Write => {
                            write_subcommands.push(prefix)
                        }
                    }
                }
                let mut env_names: Vec<String> = reg.env.keys().cloned().collect();
                env_names.sort();
                let mut pass_env_allowlist = reg.pass_env_allowlist;
                pass_env_allowlist.sort();
                let mut secret_names: Vec<String> = reg.secret_env.keys().cloned().collect();
                secret_names.sort();
                let network_mode = if reg.network.is_empty() {
                    "none".to_owned()
                } else {
                    reg.network.join(",")
                };
                let envelope_mode = match reg.contract.envelope_mode {
                    zen_agent_domain::ProgramEnvelopeMode::Raw => "raw",
                    zen_agent_domain::ProgramEnvelopeMode::JsonEnvelope => "json_envelope",
                }
                .to_owned();
                ProgramSummary {
                    program_id: reg.id,
                    display_name: reg.display_name,
                    executable_path: reg.executable,
                    executable_sha256: reg.executable_sha256.as_str().to_owned(),
                    working_dir_mode: reg.cwd_relative,
                    network_mode,
                    write_enabled: false,
                    read_session_grant_allowed: reg.read_session_grant_allowed,
                    read_subcommands,
                    write_subcommands,
                    env_names,
                    secret_names,
                    envelope_mode,
                    max_timeout_secs: reg.timeout_secs,
                    prepend_args: reg.prepend_args,
                    pass_env_allowlist,
                    max_file_size_bytes: reg.max_file_size_bytes,
                }
            })
            .collect();
        let diagnostics = snapshot
            .diagnostics
            .into_iter()
            .map(|diag| ProgramDiagnostic {
                program_id: diag.program_id,
                reason_code: diag.reason_code,
                message: diag.message,
            })
            .collect();
        Ok(tonic::Response::new(ListProgramsResponse {
            registry_digest: snapshot.registry_digest.as_str().to_owned(),
            programs,
            diagnostics,
        }))
    }

    async fn list_program_runs(
        &self,
        request: tonic::Request<ListProgramRunsRequest>,
    ) -> Result<tonic::Response<ListProgramRunsResponse>, tonic::Status> {
        if self.team_ingress.team_enforced() {
            return Err(tonic::Status::permission_denied(
                "program.team_edition_denied",
            ));
        }
        let req = request.into_inner();
        let filter = zen_agent_ports::ProgramRunListFilter {
            workspace_id: req.workspace_id.and_then(optional_non_empty),
            session_id: req.session_id.and_then(optional_non_empty),
            program_id: req.program_id.and_then(optional_non_empty),
            intent_id: req.intent_id.and_then(optional_non_empty),
            limit: req.limit.unwrap_or(50),
        };
        let records = self
            .app
            .list_program_runs(filter)
            .await
            .map_err(internal_error)?;
        let runs = records
            .into_iter()
            .map(|record| {
                let argv = serde_json::from_str::<Vec<String>>(&record.argv_json)
                    .unwrap_or_default();
                ProgramRunSummary {
                    run_id: record.run_id,
                    workspace_id: record.workspace_id,
                    session_id: record.session_id,
                    task_id: record.task_id,
                    program_id: record.program_id,
                    registry_digest: record.registry_digest.as_str().to_owned(),
                    subcommand: record.subcommand,
                    classification: record.classification.as_str().to_owned(),
                    argv,
                    argv_digest: record.argv_digest.as_str().to_owned(),
                    intent_id: record.intent_id,
                    recovery_of: record.recovery_of,
                    state: record.state.as_str().to_owned(),
                    outcome: record.outcome.map(|o| o.as_str().to_owned()),
                    exit_code: record.exit_code,
                    elapsed_ms: record.elapsed_ms,
                    link_json: record.link_json,
                    handle_id: record.handle_id,
                    artifact_refs_json: record.artifact_refs_json,
                    started_at: record.started_at,
                    finished_at: record.finished_at,
                }
            })
            .collect();
        Ok(tonic::Response::new(ListProgramRunsResponse { runs }))
    }

    async fn export_ops_metrics(
        &self,
        request: tonic::Request<ExportOpsMetricsRequest>,
    ) -> Result<tonic::Response<ExportOpsMetricsReply>, tonic::Status> {
        if self.team_ingress.team_enforced() {
            return Err(tonic::Status::permission_denied(
                "ops_metrics.team_edition_denied",
            ));
        }
        let req = request.into_inner();
        let workspace_id = validate_ops_metrics_identifier("workspace_id", req.workspace_id)?;
        let session_id = match validate_ops_metrics_identifier("session_id", req.session_id)? {
            Some(value) => {
                let parsed = uuid::Uuid::parse_str(&value).map_err(|_| {
                    tonic::Status::invalid_argument("session_id must be a UUID")
                })?;
                Some(parsed.to_string())
            }
            None => None,
        };
        let intent_id = validate_ops_metrics_identifier("intent_id", req.intent_id)?;
        let since = validate_ops_metrics_timestamp("since", req.since)?;
        let until = validate_ops_metrics_timestamp("until", req.until)?;
        let lower = since
            .as_deref()
            .map(|value| parse_ops_metrics_timestamp("since", value))
            .transpose()?;
        let upper = until
            .as_deref()
            .map(|value| parse_ops_metrics_timestamp("until", value))
            .transpose()?;
        if let (Some(lower), Some(upper)) = (lower, upper) {
            if lower > upper {
                return Err(tonic::Status::invalid_argument(
                    "since must not be after until",
                ));
            }
        }
        let report = self
            .app
            .export_ops_metrics(zen_agent_domain::OpsMetricsFilter {
                workspace_id,
                session_id,
                intent_id,
                since,
                until,
            })
            .await
            .map_err(internal_error)?;
        let report_json = serde_json::to_string(&report)
            .map_err(|error| tonic::Status::internal(error.to_string()))?;
        Ok(tonic::Response::new(ExportOpsMetricsReply { report_json }))
    }
}

fn validate_ops_metrics_identifier(
    label: &str,
    value: Option<String>,
) -> Result<Option<String>, tonic::Status> {
    let Some(value) = value.and_then(optional_non_empty) else {
        return Ok(None);
    };
    let valid = value.len() <= 128
        && value.trim() == value
        && !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'));
    if !valid {
        return Err(tonic::Status::invalid_argument(format!(
            "{label} must contain 1..=128 bytes of [A-Za-z0-9._:-]"
        )));
    }
    Ok(Some(value))
}

fn validate_ops_metrics_timestamp(
    label: &str,
    value: Option<String>,
) -> Result<Option<String>, tonic::Status> {
    let Some(value) = value.and_then(optional_non_empty) else {
        return Ok(None);
    };
    parse_ops_metrics_timestamp(label, &value)?;
    Ok(Some(value))
}

fn parse_ops_metrics_timestamp(
    label: &str,
    value: &str,
) -> Result<time::OffsetDateTime, tonic::Status> {
    time::OffsetDateTime::parse(
        value,
        &time::format_description::well_known::Rfc3339,
    )
    .map_err(|_| tonic::Status::invalid_argument(format!("{label} must be an RFC3339 timestamp")))
}

#[tonic::async_trait]
impl ExtensionControl for ControlPlaneGrpc {
    async fn list_extensions(
        &self,
        _request: tonic::Request<ListExtensionsRequest>,
    ) -> Result<tonic::Response<ListExtensionsReply>, tonic::Status> {
        let snapshot = self
            .app
            .extensions()
            .list_extensions()
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ListExtensionsReply {
            gateways: snapshot
                .gateways
                .into_iter()
                .map(|gateway| zen_agent_proto::control::GatewayDescriptor {
                    name: gateway.name,
                    description: gateway.description,
                })
                .collect(),
            plugins: snapshot
                .plugins
                .into_iter()
                .map(|plugin| zen_agent_proto::control::PluginDescriptor {
                    name: plugin.name,
                    description: plugin.description,
                    allowed_rpcs: plugin.allowed_rpcs,
                })
                .collect(),
            skills: snapshot
                .skills
                .into_iter()
                .map(|skill| zen_agent_proto::control::SkillDescriptor {
                    name: skill.name,
                    description: skill.description,
                    context_titles: skill.context_titles,
                    source: skill.source,
                    format: skill.format,
                    scan_verdict: skill.scan_verdict,
                    is_attachable: skill.is_attachable,
                    linked_file_count: skill.linked_file_count,
                    required_environment_variables: skill.required_environment_variables,
                    required_config_keys: skill.required_config_keys,
                })
                .collect(),
        }))
    }

    async fn submit_gateway_prompt(
        &self,
        request: tonic::Request<SubmitGatewayPromptRequest>,
    ) -> Result<tonic::Response<SubmitGatewayPromptReply>, tonic::Status> {
        let request = request.into_inner();
        let reply = self
            .app
            .channel()
            .submit_gateway_prompt(
                request.gateway_name,
                request.external_thread_id,
                request.prompt_text,
                request.skill_names,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(map_gateway_submit_reply(reply)))
    }

    async fn list_mcp_servers(
        &self,
        _request: tonic::Request<ListMcpServersRequest>,
    ) -> Result<tonic::Response<ListMcpServersReply>, tonic::Status> {
        let servers = self
            .app
            .extensions()
            .list_mcp_servers_for_operator()
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListMcpServersReply {
            servers: servers
                .into_iter()
                .map(map_mcp_server_operator_snapshot)
                .collect(),
        }))
    }

    async fn inspect_mcp_server(
        &self,
        request: tonic::Request<InspectMcpServerRequest>,
    ) -> Result<tonic::Response<InspectMcpServerReply>, tonic::Status> {
        let server = self
            .app
            .extensions()
            .inspect_mcp_server_for_operator(request.into_inner().server_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(InspectMcpServerReply {
            server: Some(map_mcp_server_operator_snapshot(server)),
        }))
    }

    async fn set_mcp_server_enabled(
        &self,
        request: tonic::Request<SetMcpServerEnabledRequest>,
    ) -> Result<tonic::Response<SetMcpServerEnabledReply>, tonic::Status> {
        let request = request.into_inner();
        let server = if request.enabled {
            self.app
                .extensions()
                .enable_mcp_server_for_operator(request.server_id)
                .await
        } else {
            self.app
                .extensions()
                .disable_mcp_server_for_operator(
                    request.server_id,
                    (!request.reason.is_empty()).then_some(request.reason),
                )
                .await
        }
        .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetMcpServerEnabledReply {
            server: Some(map_mcp_server_operator_snapshot(server)),
        }))
    }

    async fn check_mcp_server(
        &self,
        request: tonic::Request<CheckMcpServerRequest>,
    ) -> Result<tonic::Response<CheckMcpServerReply>, tonic::Status> {
        let evidence = self
            .app
            .diagnostics()
            .check_mcp_server_for_operator(&request.into_inner().server_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(CheckMcpServerReply {
            evidence: Some(map_mcp_server_check_evidence(evidence)),
        }))
    }

    async fn start_mcp_authorization(
        &self,
        request: tonic::Request<StartMcpAuthorizationRequest>,
    ) -> Result<tonic::Response<StartMcpAuthorizationReply>, tonic::Status> {
        let request = request.into_inner();
        let grant_intent = McpAuthorizationGrantIntent::try_from(request.grant_intent)
            .unwrap_or(McpAuthorizationGrantIntent::Unspecified);
        let authorization = match grant_intent {
            McpAuthorizationGrantIntent::AuthorizationCodePkce => map_mcp_pkce_authorization_start(
                self.app
                    .mcp_authorization()
                    .authorize_mcp_server_with_pkce_for_operator(&request.server_id)
                    .await
                    .map_err(map_mcp_authorization_error)?,
            )?,
            _ => map_mcp_authorization_start(
                self.app
                    .mcp_authorization()
                    .authorize_mcp_server_for_operator(&request.server_id)
                    .await
                    .map_err(map_mcp_authorization_error)?,
            )?,
        };
        Ok(tonic::Response::new(StartMcpAuthorizationReply {
            authorization: Some(authorization),
        }))
    }

    async fn complete_mcp_pkce_authorization(
        &self,
        request: tonic::Request<CompleteMcpPkceAuthorizationRequest>,
    ) -> Result<tonic::Response<RevokeMcpAuthorizationReply>, tonic::Status> {
        let request = request.into_inner();
        let job_id = zen_agent_domain::McpOAuthPkceAuthorizationJobId::new(request.job_id)
            .map_err(|_| tonic::Status::invalid_argument("mcp.authorization.job_replayed"))?;
        let completed = self
            .app
            .mcp_authorization()
            .complete_mcp_pkce_authorization_for_operator(
                job_id,
                zen_agent_app::McpPkceCallbackInput {
                    authorization_code: request.authorization_code,
                    state: request.state,
                    redirect_uri: request.redirect_uri,
                },
            )
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(RevokeMcpAuthorizationReply {
            authorization: Some(map_mcp_authorization_revoke(completed)),
        }))
    }

    async fn wait_for_mcp_pkce_callback(
        &self,
        request: tonic::Request<WaitForMcpPkceCallbackRequest>,
    ) -> Result<tonic::Response<RevokeMcpAuthorizationReply>, tonic::Status> {
        let request = request.into_inner();
        let job_id = zen_agent_domain::McpOAuthPkceAuthorizationJobId::new(request.job_id)
            .map_err(|_| tonic::Status::invalid_argument("mcp.authorization.job_replayed"))?;
        let timeout = std::time::Duration::from_millis(request.timeout_millis.min(600_000));
        let completed = self
            .app
            .mcp_authorization()
            .wait_for_mcp_pkce_callback_for_operator(job_id, timeout)
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(RevokeMcpAuthorizationReply {
            authorization: Some(map_mcp_authorization_revoke(completed)),
        }))
    }

    async fn get_mcp_authorization_status(
        &self,
        request: tonic::Request<GetMcpAuthorizationStatusRequest>,
    ) -> Result<tonic::Response<GetMcpAuthorizationStatusReply>, tonic::Status> {
        let status = self
            .app
            .mcp_authorization()
            .mcp_authorization_status_for_operator(&request.into_inner().server_id)
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(GetMcpAuthorizationStatusReply {
            authorization: Some(map_mcp_authorization_status(status)),
        }))
    }

    async fn revoke_mcp_authorization(
        &self,
        request: tonic::Request<RevokeMcpAuthorizationRequest>,
    ) -> Result<tonic::Response<RevokeMcpAuthorizationReply>, tonic::Status> {
        let revoked = self
            .app
            .mcp_authorization()
            .revoke_mcp_authorization_for_operator(&request.into_inner().server_id)
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(RevokeMcpAuthorizationReply {
            authorization: Some(map_mcp_authorization_revoke(revoked)),
        }))
    }

    async fn apply_mcp_registry_draft(
        &self,
        request: tonic::Request<ApplyMcpRegistryDraftRequest>,
    ) -> Result<tonic::Response<ApplyMcpRegistryDraftReply>, tonic::Status> {
        let request = request.into_inner();
        let applied = self
            .app
            .extensions()
            .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
                workspace_id: request.workspace_id,
                candidate_id: request.candidate_id,
                draft_digest: request.draft_digest,
                expected_config_revision: request.expected_config_revision,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ApplyMcpRegistryDraftReply {
            apply: Some(McpRegistryApplySnapshot {
                state: applied.state,
                reason_code: applied.reason_code,
                config_revision: applied.config_revision,
                next_action: applied.next_action,
                redaction_marker: applied.redaction_marker,
            }),
        }))
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        request: tonic::Request<InspectExecutableSourceLifecycleRequest>,
    ) -> Result<tonic::Response<InspectExecutableSourceLifecycleReply>, tonic::Status> {
        let request = request.into_inner();
        let source = self
            .app
            .extensions()
            .inspect_executable_source_lifecycle(request.source_kind, request.source_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(
            InspectExecutableSourceLifecycleReply {
                source: Some(map_executable_source_lifecycle_snapshot(source)),
            },
        ))
    }

    async fn set_executable_source_lifecycle(
        &self,
        request: tonic::Request<SetExecutableSourceLifecycleRequest>,
    ) -> Result<tonic::Response<SetExecutableSourceLifecycleReply>, tonic::Status> {
        let request = request.into_inner();
        let extensions = self.app.extensions();
        let evidence = match request.action.as_str() {
            "enable" => {
                extensions
                    .enable_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                    )
                    .await
            }
            "disable" => {
                extensions
                    .disable_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                        (!request.reason.is_empty()).then_some(request.reason.clone()),
                    )
                    .await
            }
            "degrade" => {
                extensions
                    .degrade_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                        request.reason.clone(),
                    )
                    .await
            }
            "recover" => {
                extensions
                    .recover_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                    )
                    .await
            }
            "record_rollback" | "rollback_evidence" => {
                extensions
                    .record_executable_source_rollback_evidence(
                        zen_agent_app::ExecutableSourceRollbackEvidenceRequest {
                            source_kind: request.source_kind.clone(),
                            source_id: request.source_id.clone(),
                            reason: request.reason.clone(),
                            rollback_posture: request.rollback_posture.clone(),
                            operator_intent_id: (!request.operator_intent_id.is_empty())
                                .then_some(request.operator_intent_id.clone()),
                        },
                    )
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown executable source lifecycle action",
                ));
            }
        }
        .map_err(map_app_service_error)?;
        let source = extensions
            .inspect_executable_source_lifecycle(request.source_kind, request.source_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetExecutableSourceLifecycleReply {
            evidence: Some(map_executable_source_lifecycle_evidence(evidence)),
            source: Some(map_executable_source_lifecycle_snapshot(source)),
        }))
    }

    async fn list_remote_registries(
        &self,
        _request: tonic::Request<ListRemoteRegistriesRequest>,
    ) -> Result<tonic::Response<ListRemoteRegistriesReply>, tonic::Status> {
        let registries = self
            .app
            .extensions()
            .list_remote_registries()
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(ListRemoteRegistriesReply {
            registries: registries
                .into_iter()
                .map(map_remote_registry_source_operator_snapshot)
                .collect(),
        }))
    }

    async fn inspect_remote_registry(
        &self,
        request: tonic::Request<InspectRemoteRegistryRequest>,
    ) -> Result<tonic::Response<InspectRemoteRegistryReply>, tonic::Status> {
        let request = request.into_inner();
        let registry = self
            .app
            .extensions()
            .inspect_remote_registry(request.registry_id)
            .await
            .map_err(map_remote_registry_error)?
            .map(map_remote_registry_source_operator_snapshot);
        Ok(tonic::Response::new(InspectRemoteRegistryReply {
            registry,
        }))
    }

    async fn refresh_remote_registry(
        &self,
        request: tonic::Request<RefreshRemoteRegistryRequest>,
    ) -> Result<tonic::Response<RefreshRemoteRegistryReply>, tonic::Status> {
        let refresh = self
            .app
            .extensions()
            .refresh_remote_registry(request.into_inner().registry_id)
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(RefreshRemoteRegistryReply {
            refresh: Some(map_remote_registry_refresh_snapshot(refresh)),
        }))
    }

    async fn list_remote_catalog_entries(
        &self,
        request: tonic::Request<ListRemoteCatalogEntriesRequest>,
    ) -> Result<tonic::Response<ListRemoteCatalogEntriesReply>, tonic::Status> {
        let entries = self
            .app
            .extensions()
            .list_remote_catalog_entries(request.into_inner().registry_id)
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(ListRemoteCatalogEntriesReply {
            entries: entries
                .into_iter()
                .map(map_remote_catalog_entry_operator_snapshot)
                .collect(),
        }))
    }

    async fn inspect_remote_catalog_entry(
        &self,
        request: tonic::Request<InspectRemoteCatalogEntryRequest>,
    ) -> Result<tonic::Response<InspectRemoteCatalogEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .extensions()
            .inspect_remote_catalog_entry(request.registry_id, request.entry_id)
            .await
            .map_err(map_remote_registry_error)?
            .map(map_remote_catalog_entry_operator_snapshot);
        Ok(tonic::Response::new(InspectRemoteCatalogEntryReply {
            entry,
        }))
    }

    async fn review_remote_catalog_entry(
        &self,
        request: tonic::Request<ReviewRemoteCatalogEntryRequest>,
    ) -> Result<tonic::Response<ReviewRemoteCatalogEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let review = self
            .app
            .extensions()
            .open_remote_registry_install_review(request.registry_id, request.entry_id)
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(ReviewRemoteCatalogEntryReply {
            review: Some(map_remote_registry_install_review_snapshot(review)),
        }))
    }

    async fn approve_remote_registry_review(
        &self,
        request: tonic::Request<ApproveRemoteRegistryReviewRequest>,
    ) -> Result<tonic::Response<RemoteRegistryReviewReply>, tonic::Status> {
        let request = request.into_inner();
        let review = self
            .app
            .extensions()
            .approve_remote_registry_install_review(
                request.review_id,
                request.reviewed_by,
                request.review_note,
            )
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(RemoteRegistryReviewReply {
            review: Some(map_remote_registry_install_review_snapshot(review)),
        }))
    }

    async fn reject_remote_registry_review(
        &self,
        request: tonic::Request<RejectRemoteRegistryReviewRequest>,
    ) -> Result<tonic::Response<RemoteRegistryReviewReply>, tonic::Status> {
        let request = request.into_inner();
        let review = self
            .app
            .extensions()
            .reject_remote_registry_install_review(
                request.review_id,
                request.reviewed_by,
                request.review_note,
            )
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(RemoteRegistryReviewReply {
            review: Some(map_remote_registry_install_review_snapshot(review)),
        }))
    }

    async fn list_remote_registry_staged_proposals(
        &self,
        _request: tonic::Request<ListRemoteRegistryStagedProposalsRequest>,
    ) -> Result<tonic::Response<ListRemoteRegistryStagedProposalsReply>, tonic::Status> {
        let proposals = self
            .app
            .extensions()
            .list_remote_registry_staged_proposals()
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(
            ListRemoteRegistryStagedProposalsReply {
                proposals: proposals
                    .into_iter()
                    .map(map_remote_registry_staged_proposal_snapshot)
                    .collect(),
            },
        ))
    }
}
