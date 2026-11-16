#[allow(unused_imports)]
use super::*;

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
}

#[tonic::async_trait]
impl ExtensionControl for ControlPlaneGrpc {
    async fn prepare_skill_use(
        &self,
        request: tonic::Request<zen_agent_proto::control::PrepareSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PrepareSkillUseReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .prepare_skill_use(zen_agent_app::PrepareSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PrepareSkillUseReply {
                snapshot: Some(skill_usage::map_skill_use_review_snapshot(&snapshot)),
            },
        ))
    }
    async fn confirm_skill_use(
        &self,
        request: tonic::Request<zen_agent_proto::control::ConfirmSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ConfirmSkillUseReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .confirm_skill_use(zen_agent_app::ConfirmSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                proposal_id: request.proposal_id,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ConfirmSkillUseReply {
                snapshot: Some(skill_usage::map_skill_use_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn get_session_skill_usage(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSessionSkillUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillUsageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .get_session_skill_usage(zen_agent_app::GetSessionSkillUsageRequest {
                session_id: request.session_id,
                page_size: request.page_size,
                page_token: request.page_token,
                refresh: request.refresh,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSessionSkillUsageReply {
                snapshot: Some(skill_usage::map_session_skill_usage_snapshot(&snapshot)),
            },
        ))
    }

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

    async fn list_skill_packages(
        &self,
        _request: tonic::Request<ListSkillPackagesRequest>,
    ) -> Result<tonic::Response<ListSkillPackagesReply>, tonic::Status> {
        let packages = self
            .app
            .extensions()
            .list_skill_packages()
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ListSkillPackagesReply {
            packages: packages
                .into_iter()
                .map(|package| SkillPackageSummary {
                    name: package.name,
                    description: package.description,
                    version: package.version,
                    category: package.category,
                    tags: package.tags,
                    source: package.source,
                    format: package.format,
                    runtime_state: package.runtime_state,
                    disabled_reason: package.disabled_reason.unwrap_or_default(),
                    scan_verdict: package.scan_verdict,
                    is_attachable: package.is_attachable,
                    readiness_state: package.readiness_state,
                    linked_file_count: package.linked_file_count,
                    latest_evidence_kind: package.latest_evidence_kind.unwrap_or_default(),
                    latest_evidence_reason_code: package
                        .latest_evidence_reason_code
                        .unwrap_or_default(),
                    latest_evidence_reason: package.latest_evidence_reason.unwrap_or_default(),
                    reason_code: package.reason_code,
                    attach_decision: package.attach_decision,
                    script_warning_count: package.script_warning_count,
                    unsafe_linked_file_count: package.unsafe_linked_file_count,
                    oversized_linked_file_count: package.oversized_linked_file_count,
                    redaction_marker: package.redaction_marker,
                    authoring_status: package.authoring_status,
                    authoring_issue_count: package.authoring_issue_count as u32,
                    authoring_error_count: package.authoring_error_count as u32,
                    authoring_warning_count: package.authoring_warning_count as u32,
                })
                .collect(),
        }))
    }

    async fn inspect_skill_package(
        &self,
        request: tonic::Request<InspectSkillPackageRequest>,
    ) -> Result<tonic::Response<InspectSkillPackageReply>, tonic::Status> {
        let package = self
            .app
            .extensions()
            .inspect_skill_package(request.into_inner().skill_name)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(InspectSkillPackageReply {
            package: Some(SkillPackageInspectSnapshot {
                name: package.name,
                description: package.description,
                version: package.version,
                category: package.category,
                tags: package.tags,
                source: package.source,
                format: package.format,
                runtime_state: package.runtime_state,
                disabled_reason: package.disabled_reason.unwrap_or_default(),
                platforms: package.platforms,
                requires_toolsets: package.requires_toolsets,
                fallback_for_toolsets: package.fallback_for_toolsets,
                requires_tools: package.requires_tools,
                fallback_for_tools: package.fallback_for_tools,
                required_environment_variables: package.required_environment_variables,
                required_config_keys: package.required_config_keys,
                scan_verdict: package.scan_verdict,
                scan_reasons: package.scan_reasons,
                is_attachable: package.is_attachable,
                linked_files: package
                    .linked_files
                    .into_iter()
                    .map(|file| SkillPackageLinkedFile {
                        relative_path: file.relative_path,
                        kind: file.kind,
                        size_bytes: file.size_bytes,
                        scan_state: file.scan_state,
                        reasons: file.reasons,
                    })
                    .collect(),
                latest_evidence_kind: package.latest_evidence_kind.unwrap_or_default(),
                latest_evidence_reason_code: package
                    .latest_evidence_reason_code
                    .unwrap_or_default(),
                latest_evidence_reason: package.latest_evidence_reason.unwrap_or_default(),
                reason_code: package.reason_code,
                attach_decision: package.attach_decision,
                script_warning_count: package.script_warning_count,
                unsafe_linked_file_count: package.unsafe_linked_file_count,
                oversized_linked_file_count: package.oversized_linked_file_count,
                redaction_marker: package.redaction_marker,
                authoring_diagnostics: package.authoring_diagnostics.map(|diagnostics| {
                    SkillAuthoringDiagnostics {
                        skill_name: diagnostics.skill_name,
                        package_path: diagnostics.package_path,
                        status: diagnostics.status,
                        issue_count: diagnostics.issue_count as u32,
                        issues: diagnostics
                            .issues
                            .into_iter()
                            .map(|issue| SkillAuthoringDiagnosticIssue {
                                severity: issue.severity,
                                reason_code: issue.reason_code,
                                source: issue.source.unwrap_or_default(),
                                message: issue.message,
                                next_action: issue.next_action,
                            })
                            .collect(),
                    }
                }),
            }),
        }))
    }

    async fn view_skill_package_file(
        &self,
        request: tonic::Request<ViewSkillPackageFileRequest>,
    ) -> Result<tonic::Response<ViewSkillPackageFileReply>, tonic::Status> {
        let request = request.into_inner();
        let view = self
            .app
            .extensions()
            .view_skill_package_file(request.skill_name, request.relative_path)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ViewSkillPackageFileReply {
            skill_name: view.skill_name,
            relative_path: view.relative_path,
            content: view.content,
            size_bytes: view.size_bytes,
            truncated: view.truncated,
        }))
    }

    async fn set_skill_package_state(
        &self,
        request: tonic::Request<SetSkillPackageStateRequest>,
    ) -> Result<tonic::Response<SetSkillPackageStateReply>, tonic::Status> {
        let request = request.into_inner();
        let state = match request.runtime_state.as_str() {
            "enabled" | "ENABLED" => {
                self.app
                    .extensions()
                    .enable_skill_package(request.skill_name)
                    .await
            }
            "disabled" | "DISABLED" => {
                self.app
                    .extensions()
                    .disable_skill_package(
                        request.skill_name,
                        (!request.disabled_reason.is_empty()).then_some(request.disabled_reason),
                    )
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown skill package state",
                ));
            }
        }
        .map_err(map_skill_package_error)?;

        Ok(tonic::Response::new(SetSkillPackageStateReply {
            skill_name: state.skill_name,
            runtime_state: state.runtime_state,
            disabled_reason: state.disabled_reason.unwrap_or_default(),
            updated_at: state.updated_at.unwrap_or_default(),
        }))
    }

    async fn explain_skill_package(
        &self,
        request: tonic::Request<ExplainSkillPackageRequest>,
    ) -> Result<tonic::Response<ExplainSkillPackageReply>, tonic::Status> {
        let explanation = self
            .app
            .extensions()
            .explain_skill_package(request.into_inner().skill_name)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ExplainSkillPackageReply {
            skill_name: explanation.skill_name,
            runtime_state: explanation.runtime_state,
            attach_decision: explanation.attach_decision,
            reason_code: explanation.reason_code,
            reason: explanation.reason,
            scan_verdict: explanation.scan_verdict,
            disabled_reason: explanation.disabled_reason.unwrap_or_default(),
            latest_evidence_kind: explanation.latest_evidence_kind.unwrap_or_default(),
            latest_evidence_reason_code: explanation
                .latest_evidence_reason_code
                .unwrap_or_default(),
            latest_evidence_reason: explanation.latest_evidence_reason.unwrap_or_default(),
        }))
    }

    async fn list_skill_catalog(
        &self,
        request: tonic::Request<zen_agent_proto::control::ListSkillCatalogRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListSkillCatalogReply>, tonic::Status>
    {
        let request = request.into_inner();
        let projection = self
            .app
            .extensions()
            .list_skill_catalog(zen_agent_app::ListSkillCatalogRequest {
                refresh: request.refresh,
            })
            .await
            .map_err(map_skill_catalog_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ListSkillCatalogReply {
                projection: Some(map_skill_catalog_projection(projection)?),
            },
        ))
    }

    async fn explain_skill_catalog(
        &self,
        request: tonic::Request<zen_agent_proto::control::ExplainSkillCatalogRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ExplainSkillCatalogReply>, tonic::Status>
    {
        let request = request.into_inner();
        let explained = self
            .app
            .extensions()
            .explain_skill_catalog(zen_agent_app::ExplainSkillCatalogRequest {
                skill_name: request.skill_name,
                refresh: request.refresh,
            })
            .await
            .map_err(map_skill_catalog_error)?;
        let generated_at = explained
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!("skill catalog timestamp format failed: {error}"))
            })?;
        let scope = explained.scope().to_metadata();
        Ok(tonic::Response::new(
            zen_agent_proto::control::ExplainSkillCatalogReply {
                entry: Some(map_skill_catalog_entry(explained.entry())),
                scope: Some(map_skill_catalog_scope_metadata(&scope)),
                generated_at,
            },
        ))
    }

    async fn recommend_skills(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecommendSkillsRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RecommendSkillsReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .recommend_skills(zen_agent_app::RecommendSkillsRequest {
                prompt_preview: request.prompt_preview,
                session_id: request.session_id,
                active_skill_names: request.active_skill_names,
                limit: request.limit,
            })
            .await
            .map_err(map_skill_recommendation_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RecommendSkillsReply {
                snapshot: Some(map_skill_recommendation_snapshot(&snapshot)?),
            },
        ))
    }
    async fn preview_skill_for_session(
        &self,
        request: tonic::Request<zen_agent_proto::control::PreviewSkillForSessionRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PreviewSkillForSessionReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .preview_skill_for_session(zen_agent_app::PreviewSkillForSessionRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                intent_summary: request.intent_summary,
            })
            .await
            .map_err(map_skill_preview_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PreviewSkillForSessionReply {
                snapshot: Some(map_skill_preview_snapshot(&snapshot)?),
            },
        ))
    }
    async fn resolve_skill_attachment_proposal(
        &self,
        request: tonic::Request<zen_agent_proto::control::ResolveSkillAttachmentProposalRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ResolveSkillAttachmentProposalReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .resolve_skill_attachment_proposal(
                zen_agent_app::ResolveSkillAttachmentProposalRequest {
                    session_id: request.session_id,
                    proposal_id: request.proposal_id,
                    decision: parse_session_skill_decision(&request.decision)?,
                    expected_revision: request.expected_revision,
                    operator_source: parse_session_skill_operator_source(&request.operator_source)?,
                },
            )
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ResolveSkillAttachmentProposalReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn attach_session_skill(
        &self,
        request: tonic::Request<zen_agent_proto::control::AttachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::AttachSessionSkillReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .attach_session_skill_direct(zen_agent_app::AttachSessionSkillDirectRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::AttachSessionSkillReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn detach_session_skill(
        &self,
        request: tonic::Request<zen_agent_proto::control::DetachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DetachSessionSkillReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .detach_session_skill(zen_agent_app::DetachSessionSkillRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::DetachSessionSkillReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn get_session_skill_state(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSessionSkillStateRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillStateReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .get_session_skill_state(zen_agent_app::GetSessionSkillStateRequest {
                session_id: request.session_id,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSessionSkillStateReply {
                snapshot: Some(map_session_skill_state_snapshot(&snapshot)),
            },
        ))
    }
    async fn preview_skill_daily_plan(
        &self,
        request: tonic::Request<zen_agent_proto::control::PreviewSkillDailyPlanRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PreviewSkillDailyPlanReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .preview_skill_daily_plan(zen_agent_app::PreviewSkillDailyPlanRequest {
                workspace_id: request.workspace_id,
                focus_skill_name: request.focus_skill_name,
                prompt_preview: request.prompt_preview,
                active_skill_names: request.active_skill_names,
                limit: request.limit,
            })
            .await
            .map_err(map_skill_daily_plan_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PreviewSkillDailyPlanReply {
                snapshot: Some(map_skill_daily_plan_snapshot(&snapshot)?),
            },
        ))
    }
    async fn record_explicit_skill_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordExplicitSkillFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordExplicitSkillFeedbackReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let choice = match request.choice.as_str() {
            "skill.feedback.operator_helpful" => {
                zen_agent_app::ExplicitSkillFeedbackChoice::Helpful
            }
            "skill.feedback.operator_unhelpful" => {
                zen_agent_app::ExplicitSkillFeedbackChoice::Unhelpful
            }
            "skill.feedback.operator_needs_review" => {
                zen_agent_app::ExplicitSkillFeedbackChoice::NeedsReview
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown explicit feedback choice",
                ))
            }
        };
        let occurred_at = OffsetDateTime::parse(
            &request.occurred_at,
            &time::format_description::well_known::Rfc3339,
        )
        .map_err(|_| tonic::Status::invalid_argument("invalid explicit feedback occurred_at"))?;
        let result = self
            .app
            .learning()
            .record_explicit_skill_feedback(zen_agent_app::ExplicitSkillFeedbackRequest {
                workspace_id: request.workspace_id,
                request_id: request.request_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                session_id: request.session_id,
                task_id: request.task_id,
                choice,
                occurred_at,
            })
            .await
            .map_err(map_explicit_skill_feedback_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RecordExplicitSkillFeedbackReply {
                status: match result.status {
                    zen_agent_ports::SkillFeedbackApplyStatus::Applied => {
                        "skill.feedback.applied".to_owned()
                    }
                    zen_agent_ports::SkillFeedbackApplyStatus::Duplicate => {
                        "skill.feedback.duplicate".to_owned()
                    }
                },
                stable_snapshot: Some(map_skill_effectiveness_feedback_snapshot(
                    &result.stable_snapshot,
                )),
                version_snapshot: result
                    .version_snapshot
                    .as_ref()
                    .map(map_skill_effectiveness_feedback_snapshot),
            },
        ))
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSkillEffectivenessFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::GetSkillEffectivenessFeedbackReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .learning()
            .get_skill_effectiveness_feedback(zen_agent_app::GetSkillEffectivenessFeedbackRequest {
                workspace_id: request.workspace_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                generated_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(map_skill_effectiveness_read_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSkillEffectivenessFeedbackReply {
                snapshot: Some(map_skill_effectiveness_feedback_snapshot(&snapshot)),
            },
        ))
    }
    async fn create_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::CreateSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CreateSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .create_skill_package(zen_agent_app::CreateSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
                description: request.description,
                category: request.category,
                tags: request.tags,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::CreateSkillPackageReply {
                snapshot: Some(map_skill_authoring_create_snapshot(&snapshot)),
            },
        ))
    }

    async fn check_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::CheckSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CheckSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .check_skill_package(zen_agent_app::CheckSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::CheckSkillPackageReply {
                snapshot: Some(map_skill_authoring_check_snapshot(&snapshot)),
            },
        ))
    }

    async fn dry_run_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::DryRunSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DryRunSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .dry_run_skill_package(zen_agent_app::DryRunSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
                fixture_prompt: request.fixture_prompt,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::DryRunSkillPackageReply {
                snapshot: Some(map_skill_authoring_dry_run_snapshot(&snapshot)),
            },
        ))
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

