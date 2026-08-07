use anyhow::Result;
use clap::Parser;

pub(crate) use zen_agent_cli::args::*;

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Command::Completions { shell } = &cli.command {
        let stdout = std::io::stdout();
        completions::write_completions(*shell, &mut stdout.lock())?;
        return Ok(());
    }
    let handle = std::thread::Builder::new()
        .name("zen-cli-runtime".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?;
            let result = runtime.block_on(run_cli(cli));
            runtime.shutdown_timeout(std::time::Duration::from_millis(100));
            result
        })?;

    match handle.join() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            eprint!("{}", format_cli_error(&error));
            std::process::exit(1);
        }
        Err(_) => {
            eprint!("category: runtime\nerror: zen cli runtime thread panicked\n");
            std::process::exit(1);
        }
    }
}

fn format_cli_error(error: &anyhow::Error) -> String {
    let message = error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(zen_agent_client::format_client_error)
        .unwrap_or_else(|| format!("{error:?}"));
    zen_agent_cli::format_operator_error(&message)
}

async fn print_json_command_result<F>(future: F) -> Result<()>
where
    F: std::future::Future<Output = Result<String>>,
{
    match future.await {
        Ok(output) => {
            print!("{output}");
            Ok(())
        }
        Err(error) => {
            let (code, message) = json_cli_error(&error);
            print!(
                "{}",
                zen_agent_cli::json_output::error_envelope(&code, &message)?
            );
            std::process::exit(1);
        }
    }
}

fn json_cli_error(error: &anyhow::Error) -> (String, String) {
    if let Some(client_error) = error.downcast_ref::<zen_agent_client::ClientError>() {
        let code = match client_error {
            zen_agent_client::ClientError::Unreachable { .. } => "UNREACHABLE".to_owned(),
            zen_agent_client::ClientError::InvalidEndpoint { .. } => "INVALID_ENDPOINT".to_owned(),
            zen_agent_client::ClientError::Timeout { .. } => "TIMEOUT".to_owned(),
            zen_agent_client::ClientError::RpcFailed { code, .. } => code.clone(),
            zen_agent_client::ClientError::InvalidResponse { .. } => "INVALID_RESPONSE".to_owned(),
        };
        return (code, zen_agent_client::format_client_error(client_error));
    }

    (
        "CLI_ERROR".to_owned(),
        zen_agent_client::redact_sensitive(&format!("{error:?}")),
    )
}

async fn run_cli(cli: Cli) -> Result<()> {
    let Cli {
        endpoint,
        profile_dir,
        command,
    } = cli;

    match command {
        Command::Completions { .. } => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
        Command::Call { method, params } => {
            let endpoint =
                match zen_agent_cli::config::service_endpoint_with_profile(endpoint, profile_dir) {
                    Ok(endpoint) => endpoint,
                    Err(error) => {
                        let error = anyhow::Error::new(error);
                        let (code, message) = json_cli_error(&error);
                        print!(
                            "{}",
                            zen_agent_cli::json_output::error_envelope(&code, &message)?
                        );
                        std::process::exit(1);
                    }
                };
            print_json_command_result(zen_agent_cli::run_call_command(endpoint, method, params))
                .await?;
            Ok(())
        }
        Command::Doctor {
            json,
            continue_on_failure,
        } => {
            let report =
                zen_agent_cli::doctor::run_doctor_command(zen_agent_cli::doctor::DoctorOptions {
                    endpoint,
                    profile_dir,
                    continue_on_failure,
                })
                .await;
            let rendered = if json {
                zen_agent_cli::doctor::render_doctor_json(&report)?
            } else {
                zen_agent_cli::doctor::render_doctor_human(&report)
            };
            print!("{rendered}");
            if report.exit_code != 0 {
                std::process::exit(report.exit_code);
            }
            Ok(())
        }
        command => {
            let endpoint =
                zen_agent_cli::config::service_endpoint_with_profile(endpoint, profile_dir)?;
            run_cli_command(endpoint, command).await
        }
    }
}

async fn run_cli_command(endpoint: String, command: Command) -> Result<()> {
    match command {
        Command::Completions { .. } => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
        Command::Status { json } => {
            if json {
                print_json_command_result(zen_agent_cli::run_status_json_command(endpoint)).await?;
            } else {
                print!("{}", zen_agent_cli::run_status_command(endpoint).await?);
            }
        }
        Command::Call { .. } => unreachable!("call command is handled before endpoint resolution"),
        Command::Doctor { .. } => {
            unreachable!("doctor is handled before endpoint resolution")
        }
        Command::StartSession => {
            print!(
                "{}",
                zen_agent_cli::run_start_session_command(endpoint).await?
            );
        }
        Command::Prompt {
            session_id,
            prompt_text,
            skill_names,
            stream,
            stream_limit,
        } => {
            let output = if stream {
                zen_agent_cli::run_streaming_prompt_command_with_skills(
                    endpoint,
                    session_id,
                    prompt_text,
                    skill_names,
                    stream_limit,
                )
                .await?
            } else {
                zen_agent_cli::run_prompt_command_with_skills(
                    endpoint,
                    session_id,
                    prompt_text,
                    skill_names,
                )
                .await?
            };
            print!("{output}");
        }
        Command::Chat {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
        } => {
            let args = zen_agent_cli::chat_repl::ChatCommandArgs {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
            };
            zen_agent_cli::chat_repl::run_chat_command(endpoint, args).await?;
        }
        Command::Approve {
            approval_request_id,
            note,
            remember,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_approve_command_with_remember(
                    endpoint,
                    approval_request_id,
                    note,
                    remember,
                )
                .await?
            );
        }
        Command::Deny {
            approval_request_id,
            note,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_deny_command(endpoint, approval_request_id, note).await?
            );
        }
        Command::Extensions => {
            print!("{}", zen_agent_cli::run_extensions_command(endpoint).await?);
        }
        Command::Mcp { command } => match command {
            McpCommand::List => {
                print!("{}", zen_agent_cli::run_mcp_list_command(endpoint).await?);
            }
            McpCommand::Inspect { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_inspect_command(endpoint, server_id).await?
                );
            }
            McpCommand::Enable { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_set_enabled_command(
                        endpoint,
                        server_id,
                        true,
                        "operator enabled".to_owned(),
                    )
                    .await?
                );
            }
            McpCommand::Disable { server_id, reason } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_set_enabled_command(endpoint, server_id, false, reason)
                        .await?
                );
            }
            McpCommand::Check { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_check_command(endpoint, server_id).await?
                );
            }
            McpCommand::Authorize { pkce, server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_authorize_command(endpoint, server_id, pkce).await?
                );
            }
            McpCommand::AuthorizationStatus { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_authorization_status_command(endpoint, server_id)
                        .await?
                );
            }
            McpCommand::RevokeAuthorization { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_revoke_authorization_command(endpoint, server_id)
                        .await?
                );
            }
            McpCommand::RegistryApply {
                workspace_id,
                candidate_id,
                draft_digest,
                expected_config_revision,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_registry_apply_command(
                        endpoint,
                        workspace_id,
                        candidate_id,
                        draft_digest,
                        expected_config_revision
                    )
                    .await?
                );
            }
        },
        Command::Registry { command } => match command {
            RegistryCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_list_command(endpoint).await?
                );
            }
            RegistryCommand::Inspect { registry_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_inspect_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Refresh { registry_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_refresh_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Catalog { registry_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_catalog_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Entry {
                registry_id,
                entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_entry_command(endpoint, registry_id, entry_id)
                        .await?
                );
            }
            RegistryCommand::Review {
                registry_id,
                entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_review_command(endpoint, registry_id, entry_id)
                        .await?
                );
            }
            RegistryCommand::ApproveReview {
                review_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_approve_review_command(
                        endpoint,
                        review_id,
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            RegistryCommand::RejectReview {
                review_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_reject_review_command(
                        endpoint,
                        review_id,
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            RegistryCommand::Proposals => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_proposals_command(endpoint).await?
                );
            }
        },
        Command::ExecutableSource { command } => match command {
            ExecutableSourceCommand::Inspect {
                source_kind,
                source_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_inspect_command(
                        endpoint,
                        source_kind,
                        source_id,
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Enable {
                source_kind,
                source_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "enable".to_owned(),
                        "operator enabled".to_owned(),
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Disable {
                source_kind,
                source_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "disable".to_owned(),
                        reason,
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Degrade {
                source_kind,
                source_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "degrade".to_owned(),
                        reason,
                        "evidence_only".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Recover {
                source_kind,
                source_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "recover".to_owned(),
                        "operator recovered".to_owned(),
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::RollbackEvidence {
                source_kind,
                source_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "rollback_evidence".to_owned(),
                        reason,
                        "evidence_only".to_owned(),
                    )
                    .await?
                );
            }
        },
        Command::SessionSkills { command } => match command {
            SessionSkillsCommand::Attach {
                session_id,
                skill_name,
                json,
            } => print!(
                "{}",
                zen_agent_cli::run_session_skill_attach_command(
                    endpoint, session_id, skill_name, json
                )
                .await?
            ),
            SessionSkillsCommand::Detach {
                session_id,
                skill_name,
                json,
            } => print!(
                "{}",
                zen_agent_cli::run_session_skill_detach_command(
                    endpoint, session_id, skill_name, json
                )
                .await?
            ),
            SessionSkillsCommand::Status { session_id, json } => print!(
                "{}",
                zen_agent_cli::run_session_skill_status_command(endpoint, session_id, json).await?
            ),
        },
        Command::Skills { command } => match command {
            SkillsCommand::List { refresh, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_list_json_command(endpoint, refresh).await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_list_command(endpoint, refresh).await?
                    );
                }
            }
            SkillsCommand::Explain {
                skill_name,
                refresh,
                json,
            } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_explain_json_command(
                            endpoint, skill_name, refresh
                        )
                        .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_explain_command(endpoint, skill_name, refresh)
                            .await?
                    );
                }
            }
            SkillsCommand::Recommend {
                prompt,
                active_skills,
                limit,
                json,
            } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_recommend_json_command(
                            endpoint,
                            prompt,
                            active_skills,
                            limit
                        )
                        .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_recommend_command(
                            endpoint,
                            prompt,
                            active_skills,
                            limit
                        )
                        .await?
                    );
                }
            }
            SkillsCommand::Create {
                name,
                description,
                category,
                tags,
                json,
            } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_create_json_command(
                            endpoint,
                            name,
                            description,
                            category,
                            tags
                        )
                        .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_create_command(
                            endpoint,
                            name,
                            description,
                            category,
                            tags
                        )
                        .await?
                    );
                }
            }
            SkillsCommand::Check { name, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_check_json_command(endpoint, name).await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_check_command(endpoint, name).await?
                    );
                }
            }
            SkillsCommand::DryRun { name, prompt, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_dry_run_json_command(endpoint, name, prompt)
                            .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_dry_run_command(endpoint, name, prompt).await?
                    );
                }
            }
            SkillsCommand::FeedbackSummary { name, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skill_feedback_summary_json_command(endpoint, name)
                            .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skill_feedback_summary_command(endpoint, name).await?
                    );
                }
            }
            SkillsCommand::Feedback { name, choice, json } => {
                let request = zen_agent_cli::build_explicit_skill_feedback_request(
                    name,
                    None,
                    choice.choice(),
                )?;
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_record_skill_feedback_json_command(endpoint, request)
                            .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_record_skill_feedback_command(endpoint, request).await?
                    );
                }
            }
        },
        Command::SkillPackages { command } => match command {
            SkillPackageCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_list_command(endpoint).await?
                );
            }
            SkillPackageCommand::Inspect { skill_name } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_inspect_command(endpoint, skill_name).await?
                );
            }
            SkillPackageCommand::View {
                skill_name,
                relative_path,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_view_command(
                        endpoint,
                        skill_name,
                        relative_path
                    )
                    .await?
                );
            }
            SkillPackageCommand::Disable { skill_name, reason } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_disable_command(endpoint, skill_name, reason)
                        .await?
                );
            }
            SkillPackageCommand::Enable { skill_name } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_enable_command(endpoint, skill_name).await?
                );
            }
            SkillPackageCommand::Explain { skill_name } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_explain_command(endpoint, skill_name).await?
                );
            }
        },
        Command::Compatibility => {
            print!(
                "{}",
                zen_agent_cli::run_compatibility_command(endpoint).await?
            );
        }
        Command::Models => {
            print!("{}", zen_agent_cli::run_models_command(endpoint).await?);
        }
        Command::ProviderStatus => {
            print!(
                "{}",
                zen_agent_cli::run_provider_status_command(endpoint).await?
            );
        }
        Command::ProviderProfiles => {
            print!(
                "{}",
                zen_agent_cli::run_provider_profiles_command(endpoint).await?
            );
        }
        Command::ProviderCheck { profile_name } => {
            print!(
                "{}",
                zen_agent_cli::run_provider_check_command(endpoint, profile_name).await?
            );
        }
        Command::Runtime { command } => match command {
            RuntimeCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_runtime_list_command(endpoint).await?
                );
            }
            RuntimeCommand::SourcePolicy { command } => match command {
                RuntimeSourcePolicyCommand::List => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_source_policy_list_command(endpoint).await?
                    );
                }
            },
            RuntimeCommand::Cache { command } => match command {
                RuntimeCacheCommand::List { cache_dir } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_list_command(endpoint, cache_dir).await?
                    );
                }
                RuntimeCacheCommand::Inspect {
                    cache_dir,
                    cache_key,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_inspect_command(
                            endpoint, cache_dir, cache_key,
                        )
                        .await?
                    );
                }
                RuntimeCacheCommand::Verify {
                    cache_dir,
                    cache_key,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_verify_command(
                            endpoint, cache_dir, cache_key,
                        )
                        .await?
                    );
                }
                RuntimeCacheCommand::Prune { cache_dir } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_prune_command(endpoint, cache_dir).await?
                    );
                }
                RuntimeCacheCommand::Cleanup { cache_dir, apply } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_cleanup_command(
                            endpoint, cache_dir, apply,
                        )
                        .await?
                    );
                }
            },
            RuntimeCommand::Bootstrap {
                runtime_kind,
                download_source,
                checksum,
                cache_dir,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_runtime_bootstrap_command(
                        endpoint,
                        runtime_kind,
                        download_source,
                        checksum,
                        cache_dir,
                    )
                    .await?
                );
            }
        },
        Command::Dependency { command } => match command {
            DependencyCommand::Inspect {
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            } => print!(
                "{}",
                zen_agent_cli::run_dependency_inspect_command(
                    endpoint,
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                )
                .await?
            ),
            DependencyCommand::Prepare {
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            } => print!(
                "{}",
                zen_agent_cli::run_dependency_prepare_command(
                    endpoint,
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                )
                .await?
            ),
            DependencyCommand::Review {
                proposal_id,
                decision,
            } => print!(
                "{}",
                zen_agent_cli::run_dependency_review_command(endpoint, proposal_id, decision,)
                    .await?
            ),
            DependencyCommand::Run { proposal_id } => print!(
                "{}",
                zen_agent_cli::run_dependency_run_command(endpoint, proposal_id).await?
            ),
        },
        Command::ExternalSourceTrust { command } => match command {
            ExternalSourceTrustCommand::List => print!(
                "{}",
                zen_agent_cli::run_external_source_trust_command(endpoint).await?
            ),
            ExternalSourceTrustCommand::Upsert {
                source_kind,
                source_id,
                transport,
                allow_network_egress,
                allow_local_process,
                credential_scope,
                permission,
            } => print!(
                "{}",
                zen_agent_cli::run_external_source_trust_upsert_command(
                    endpoint,
                    zen_agent_cli::client::ExternalSourceTrustUpsertRequest {
                        source_kind,
                        source_id,
                        transport,
                        allow_network_egress,
                        allow_local_process,
                        credential_scope,
                        permission,
                    },
                )
                .await?
            ),
        },
        Command::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_readiness_command(
                    endpoint,
                    zen_agent_cli::client::ReadinessCommand {
                        session_id,
                        prompt_text,
                        skill_names,
                        shell_command,
                        path,
                    },
                    json,
                )
                .await?
            );
        }
        Command::SwitchModel { model } => {
            print!(
                "{}",
                zen_agent_cli::run_switch_model_command(endpoint, model).await?
            );
        }
        Command::SwitchProviderProfile { profile_name } => {
            print!(
                "{}",
                zen_agent_cli::run_switch_provider_profile_command(endpoint, profile_name).await?
            );
        }
        Command::GatewaySend {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_gateway_send_command(
                    endpoint,
                    gateway_name,
                    external_thread_id,
                    prompt_text,
                    skill_names,
                )
                .await?
            );
        }
        Command::Channel { command } => match command {
            ChannelCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_list_command(endpoint).await?
                );
            }
            ChannelCommand::Enable { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_set_enabled_command(endpoint, adapter_id, true)
                        .await?
                );
            }
            ChannelCommand::Disable { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_set_enabled_command(endpoint, adapter_id, false)
                        .await?
                );
            }
            ChannelCommand::Test { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_test_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::TransportTest { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_transport_test_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::FeishuCheck { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_feishu_check_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::TransportPoll {
                adapter_id,
                cursor,
                limit,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_transport_poll_command(
                        endpoint, adapter_id, cursor, limit
                    )
                    .await?
                );
            }
            ChannelCommand::Submit {
                adapter_id,
                external_message_id,
                external_thread_id,
                external_user_id,
                text,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_submit_command(
                        endpoint,
                        adapter_id,
                        external_message_id,
                        external_thread_id,
                        external_user_id,
                        text,
                    )
                    .await?
                );
            }
            ChannelCommand::Bindings { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_bindings_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::Approve {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                session_id,
                reason,
                operator,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_approve_command(
                        endpoint,
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        session_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Reject {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                reason,
                operator,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_reject_command(
                        endpoint,
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Reset { command } => match command {
                ChannelResetCommand::Identity {
                    binding_id,
                    reason,
                    operator,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_channel_reset_command(
                            endpoint,
                            "identity".to_owned(),
                            binding_id,
                            reason,
                            operator,
                        )
                        .await?
                    );
                }
                ChannelResetCommand::Thread {
                    binding_id,
                    reason,
                    operator,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_channel_reset_command(
                            endpoint,
                            "thread".to_owned(),
                            binding_id,
                            reason,
                            operator,
                        )
                        .await?
                    );
                }
            },
            ChannelCommand::Rebind {
                thread_binding_id,
                session_id,
                workspace_id,
                reason,
                operator,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_rebind_command(
                        endpoint,
                        thread_binding_id,
                        session_id,
                        workspace_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Decisions { adapter_id, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_decisions_command(endpoint, adapter_id, limit)
                        .await?
                );
            }
            ChannelCommand::IngressDiagnostics { adapter_id, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_ingress_diagnostics_command(
                        endpoint, adapter_id, limit
                    )
                    .await?
                );
            }
            ChannelCommand::Threads { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_threads_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::Delivery { limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_delivery_command(endpoint, limit).await?
                );
            }
            ChannelCommand::DeliveryTick { limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_delivery_tick_command(endpoint, limit).await?
                );
            }
            ChannelCommand::PairingList { adapter_id, limit } => print!(
                "{}",
                zen_agent_cli::run_channel_pairing_list_command(endpoint, adapter_id, limit)
                    .await?
            ),
            ChannelCommand::PairingSubmit {
                adapter_id,
                external_user_id,
                external_thread_id,
                code,
                action,
            } => print!(
                "{}",
                zen_agent_cli::run_channel_pairing_submit_command(
                    endpoint,
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    code,
                    action
                )
                .await?
            ),
            ChannelCommand::BindingStatus {
                adapter_id,
                external_user_id,
                external_thread_id,
            } => print!(
                "{}",
                zen_agent_cli::run_channel_binding_status_command(
                    endpoint,
                    adapter_id,
                    external_user_id,
                    external_thread_id
                )
                .await?
            ),
            ChannelCommand::TraceInspect { channel_trace_id } => print!(
                "{}",
                zen_agent_cli::run_channel_trace_inspect_command(endpoint, channel_trace_id)
                    .await?
            ),
            ChannelCommand::TraceList { limit } => print!(
                "{}",
                zen_agent_cli::run_channel_trace_list_command(endpoint, limit).await?
            ),
            ChannelCommand::TransportDeliveryTick { adapter_id, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_transport_delivery_tick_command(
                        endpoint, adapter_id, limit
                    )
                    .await?
                );
            }
        },
        Command::Scheduler { command } => match command {
            SchedulerCommand::Status { json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_status_command(endpoint, json).await?
                );
            }
            SchedulerCommand::Queue {
                kind,
                state,
                limit,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_queue_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerQueueQuery {
                            kind,
                            execution_state: state,
                            limit,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Inspect { kind, id, json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_inspect_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerWorkRef { kind, work_id: id },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Retry {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_retry_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerMutationRequest {
                            work: zen_agent_cli::client::SchedulerWorkRef { kind, work_id: id },
                            expected_state,
                            expected_updated_at,
                            operator_reason: reason,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Cancel {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_cancel_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerMutationRequest {
                            work: zen_agent_cli::client::SchedulerWorkRef { kind, work_id: id },
                            expected_state,
                            expected_updated_at,
                            operator_reason: reason,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::RecoverStale { command } => match command {
                SchedulerRecoverStaleCommand::Preview { kind, limit, json } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduler_recover_stale_preview_command(
                            endpoint, kind, limit, json,
                        )
                        .await?
                    );
                }
                SchedulerRecoverStaleCommand::Apply {
                    preview_token,
                    reason,
                    json,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduler_recover_stale_apply_command(
                            endpoint,
                            preview_token,
                            reason,
                            json,
                        )
                        .await?
                    );
                }
            },
        },
        Command::Knowledge { command } => match command {
            KnowledgeCommand::List { json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_list_command(endpoint, json).await?
                );
            }
            KnowledgeCommand::Inspect { backend_id, json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_inspect_command(endpoint, backend_id, json)
                        .await?
                );
            }
            KnowledgeCommand::Check { backend_id, json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_check_command(endpoint, backend_id, json).await?
                );
            }
            KnowledgeCommand::Search {
                query,
                backend_ids,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_search_command(
                        endpoint,
                        zen_agent_cli::client::KnowledgeSearchCommand {
                            query_text: query,
                            backend_ids,
                            source_ids: Vec::new(),
                            metadata_filter: std::collections::BTreeMap::new(),
                            top_k: 8,
                            token_budget: 2_048,
                            timeout_ms: 2_000,
                        },
                        json,
                    )
                    .await?
                );
            }
        },
        Command::Stewardship { command } => match command {
            StewardshipCommand::Goal { command } => match command {
                StewardshipGoalCommand::Create {
                    title,
                    success_criteria,
                    scope,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_create_command(
                            endpoint,
                            title,
                            success_criteria,
                            scope,
                        )
                        .await?
                    );
                }
                StewardshipGoalCommand::List { state, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_list_command(endpoint, state, limit)
                            .await?
                    );
                }
                StewardshipGoalCommand::Inspect { goal_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_inspect_command(endpoint, goal_id)
                            .await?
                    );
                }
                StewardshipGoalCommand::Close { goal_id, reason } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_close_command(
                            endpoint, goal_id, reason,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::FollowUp { command } => match command {
                FollowUpCommand::Create {
                    goal_id,
                    session_id,
                    action_summary,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_create_command(
                            endpoint,
                            goal_id,
                            session_id,
                            action_summary,
                        )
                        .await?
                    );
                }
                FollowUpCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_list_command(endpoint, goal_id, limit).await?
                    );
                }
                FollowUpCommand::Inspect { follow_up_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_inspect_command(endpoint, follow_up_id)
                            .await?
                    );
                }
                FollowUpCommand::Cancel {
                    follow_up_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_cancel_command(
                            endpoint,
                            follow_up_id,
                            reason,
                        )
                        .await?
                    );
                }
                FollowUpCommand::Explain { follow_up_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_explain_command(endpoint, follow_up_id)
                            .await?
                    );
                }
                FollowUpCommand::DraftResume {
                    follow_up_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_draft_resume_command(
                            endpoint,
                            follow_up_id,
                            reason,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::Trigger { command } => match command {
                TriggerCommand::CreateTime {
                    goal_id,
                    follow_up_id,
                    due_at_rfc3339,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_create_time_command(
                            endpoint,
                            goal_id,
                            follow_up_id,
                            due_at_rfc3339,
                        )
                        .await?
                    );
                }
                TriggerCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_list_command(endpoint, goal_id, limit).await?
                    );
                }
                TriggerCommand::Tick { limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_tick_command(endpoint, limit).await?
                    );
                }
                TriggerCommand::Resume {
                    follow_up_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_resume_command(endpoint, follow_up_id, reason)
                            .await?
                    );
                }
            },
            StewardshipCommand::Schedule { command } => match command {
                ScheduleCommand::Preview {
                    schedule_intent_id,
                    now,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_preview_command(
                            endpoint,
                            schedule_intent_id,
                            now,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Inspect { schedule_intent_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_intent_inspect_command(
                            endpoint,
                            schedule_intent_id,
                        )
                        .await?
                    );
                }
                ScheduleCommand::List {
                    workspace,
                    state,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_intent_list_command(
                            endpoint, workspace, state, limit,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Upcoming {
                    workspace,
                    now,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_upcoming_command(
                            endpoint, workspace, now, limit,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Approve {
                    schedule_intent_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_approve_command(
                            endpoint,
                            schedule_intent_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Reject {
                    schedule_intent_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_reject_command(
                            endpoint,
                            schedule_intent_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Activate {
                    schedule_intent_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_activate_command(
                            endpoint,
                            schedule_intent_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Pause {
                    watch_trigger_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_pause_command(
                            endpoint,
                            watch_trigger_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Resume {
                    watch_trigger_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_resume_command(
                            endpoint,
                            watch_trigger_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Cancel {
                    watch_trigger_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_cancel_command(
                            endpoint,
                            watch_trigger_id,
                            reason,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::ScheduledAutomation { command } => match command {
                ScheduledAutomationCommand::Tick {
                    workspace_id,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduled_automation_tick_command(
                            endpoint,
                            workspace_id,
                            limit,
                        )
                        .await?
                    );
                }
                ScheduledAutomationCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduled_automation_list_command(
                            endpoint, goal_id, limit,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::Memory { command } => match command {
                MemoryCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_goal_memory_list_command(endpoint, goal_id, limit)
                            .await?
                    );
                }
            },
        },
        Command::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_memory_evidence_list_command(
                    endpoint,
                    workspace_id,
                    goal_id,
                    session_id,
                    scope,
                    limit,
                )
                .await?
            );
        }
        Command::Memory { command } => match command {
            OperatorMemoryCommand::Recall {
                workspace_id,
                session_id,
                query,
                scopes,
                limit,
                min_score,
                char_budget,
                verbose_breakdown,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_memory_recall_command_with_options(
                        endpoint,
                        workspace_id,
                        session_id,
                        query,
                        scopes,
                        limit,
                        min_score,
                        char_budget,
                        verbose_breakdown,
                    )
                    .await?
                );
            }
            OperatorMemoryCommand::Importance { command } => match command {
                MemoryImportanceCommand::List {
                    workspace_id,
                    review_state,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_memory_importance_list_command(
                            endpoint,
                            workspace_id,
                            review_state,
                            limit,
                        )
                        .await?
                    );
                }
                MemoryImportanceCommand::Commit {
                    workspace_id,
                    memory_id,
                    operator_note,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_memory_importance_commit_command(
                            endpoint,
                            workspace_id,
                            memory_id,
                            operator_note,
                        )
                        .await?
                    );
                }
                MemoryImportanceCommand::Override {
                    workspace_id,
                    memory_id,
                    tag,
                    operator_note,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_memory_importance_override_command(
                            endpoint,
                            workspace_id,
                            memory_id,
                            tag,
                            operator_note,
                        )
                        .await?
                    );
                }
            },
            OperatorMemoryCommand::Quality { workspace_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_memory_quality_command(endpoint, workspace_id).await?
                );
            }
        },
        Command::Autonomy { command } => match command {
            AutonomyCommand::Level { command } => match command {
                AutonomyLevelCommand::Set {
                    workspace_id,
                    level,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_autonomy_level_set_command(
                            endpoint,
                            workspace_id,
                            level
                        )
                        .await?
                    );
                }
                AutonomyLevelCommand::Get { workspace_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_autonomy_level_get_command(endpoint, workspace_id)
                            .await?
                    );
                }
            },
            AutonomyCommand::Delegation { command } => match command {
                DelegationCommand::Grant {
                    workspace_id,
                    goal_id,
                    level,
                    actions,
                    tools,
                    channels,
                    expires_at,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_delegation_grant_command(
                            endpoint,
                            zen_agent_cli::client::GrantDelegationScopeCommand {
                                workspace_id,
                                goal_id,
                                autonomy_level: level,
                                allowed_actions: actions,
                                allowed_tools: tools,
                                allowed_channels: channels,
                                starts_at: String::new(),
                                expires_at,
                                grant_reason: reason,
                            },
                        )
                        .await?
                    );
                }
                DelegationCommand::List {
                    workspace_id,
                    state,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_delegation_list_command(
                            endpoint,
                            workspace_id,
                            state,
                            limit
                        )
                        .await?
                    );
                }
                DelegationCommand::Revoke {
                    delegation_scope_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_delegation_revoke_command(
                            endpoint,
                            delegation_scope_id,
                            reason
                        )
                        .await?
                    );
                }
            },
            AutonomyCommand::Decide {
                workspace_id,
                action_kind,
                goal_id,
                session_id,
                channel_adapter_id,
                tool_name,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_autonomy_decide_command(
                        endpoint,
                        zen_agent_cli::client::DecideAutonomyCommand {
                            workspace_id,
                            action_kind,
                            goal_id,
                            session_id,
                            channel_adapter_id,
                            tool_name,
                            reason,
                        },
                    )
                    .await?
                );
            }
            AutonomyCommand::Audit { command } => match command {
                AutonomyAuditCommand::List {
                    workspace_id,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_autonomy_audit_list_command(
                            endpoint,
                            workspace_id,
                            limit
                        )
                        .await?
                    );
                }
            },
        },
        Command::Diagnostics { command } => match command {
            DiagnosticsCommand::Aggregate {
                session_id,
                goal_id,
                channel_adapter_id,
                limit,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_aggregated_diagnostics_command(
                        endpoint,
                        session_id,
                        goal_id,
                        channel_adapter_id,
                        limit,
                    )
                    .await?
                );
            }
            DiagnosticsCommand::ReductionMetrics {
                workspace_id,
                window_start_unix_secs,
                window_end_unix_secs,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_reduction_metrics_command(
                        endpoint,
                        workspace_id,
                        window_start_unix_secs,
                        window_end_unix_secs,
                    )
                    .await?
                );
            }
            DiagnosticsCommand::CanaryPromotion { command } => match command {
                CanaryPromotionCommand::Record {
                    workspace_id,
                    baseline_policy_digest,
                    canary_policy_digest,
                    baseline_policy_source,
                    canary_policy_source,
                    provider,
                    model,
                    effective_max_context_units,
                    invocation_kind,
                    sample_schema_revision,
                    baseline_window_start_unix_secs,
                    baseline_window_end_unix_secs,
                    canary_window_start_unix_secs,
                    canary_window_end_unix_secs,
                    rollback_owner,
                    operator_note,
                    intent,
                } => {
                    let baseline_key = zen_agent_cli::client::ReductionMetricsRollupKeySnapshot {
                        workspace_id: workspace_id.clone(),
                        policy_digest: baseline_policy_digest,
                        policy_source: baseline_policy_source,
                        provider: provider.clone(),
                        model: model.clone(),
                        effective_max_context_units,
                        invocation_kind: invocation_kind.clone(),
                        sample_schema_revision,
                    };
                    let canary_key = zen_agent_cli::client::ReductionMetricsRollupKeySnapshot {
                        workspace_id: workspace_id.clone(),
                        policy_digest: canary_policy_digest,
                        policy_source: canary_policy_source,
                        provider,
                        model,
                        effective_max_context_units,
                        invocation_kind,
                        sample_schema_revision,
                    };
                    print!(
                        "{}",
                        zen_agent_cli::run_canary_promotion_record_command(
                            endpoint,
                            zen_agent_cli::client::RecordCanaryPromotionAssessmentInput {
                                workspace_id,
                                baseline_key,
                                canary_key,
                                baseline_window_start_unix_secs,
                                baseline_window_end_unix_secs,
                                canary_window_start_unix_secs,
                                canary_window_end_unix_secs,
                                rollback_owner,
                                operator_note,
                                intent,
                            },
                        )
                        .await?
                    );
                }
                CanaryPromotionCommand::Get { record_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_canary_promotion_get_command(endpoint, record_id)
                            .await?
                    );
                }
                CanaryPromotionCommand::List {
                    workspace_id,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_canary_promotion_list_command(
                            endpoint,
                            workspace_id,
                            limit,
                        )
                        .await?
                    );
                }
            },
        },
        Command::Tasks { json } => {
            if json {
                print_json_command_result(zen_agent_cli::run_tasks_json_command(endpoint)).await?;
            } else {
                print!("{}", zen_agent_cli::run_tasks_command(endpoint).await?);
            }
        }
        Command::TaskGraph { command } => match command {
            TaskGraphCommand::List { limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_list_command(endpoint, limit).await?
                );
            }
            TaskGraphCommand::Inspect { task_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_inspect_command(endpoint, task_id).await?
                );
            }
            TaskGraphCommand::Plan { command } => match command {
                TaskGraphPlanCommand::Create {
                    parent_task_id,
                    goal,
                    toolsets,
                    sandbox_capabilities,
                    budget_cap_units,
                    approval_posture,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_task_graph_plan_create_command(
                            endpoint,
                            zen_agent_cli::client::CreateDelegatedTaskPlanCommand {
                                parent_task_id,
                                goal,
                                requested_toolsets: toolsets,
                                requested_sandbox_capabilities: sandbox_capabilities,
                                requested_budget_cap_units: budget_cap_units,
                                requested_approval_posture: approval_posture,
                                operator_reason: reason,
                            },
                        )
                        .await?
                    );
                }
                TaskGraphPlanCommand::Approve { plan_id, reason } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_task_graph_plan_review_command(
                            endpoint,
                            plan_id,
                            "APPROVED".to_owned(),
                            reason,
                        )
                        .await?
                    );
                }
                TaskGraphPlanCommand::Reject { plan_id, reason } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_task_graph_plan_review_command(
                            endpoint,
                            plan_id,
                            "REJECTED".to_owned(),
                            reason,
                        )
                        .await?
                    );
                }
            },
            TaskGraphCommand::CancelChild {
                child_task_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_cancel_child_command(
                        endpoint,
                        child_task_id,
                        note,
                    )
                    .await?
                );
            }
            TaskGraphCommand::Cancel { root_task_id, note } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_cancel_command(endpoint, root_task_id, note)
                        .await?
                );
            }
            TaskGraphCommand::ResumeParent {
                parent_task_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_resume_parent_command(
                        endpoint,
                        parent_task_id,
                        reason,
                    )
                    .await?
                );
            }
        },
        Command::InspectSession {
            session_id,
            after_sequence_no,
            limit,
            json,
        } => {
            if json {
                print_json_command_result(zen_agent_cli::run_inspect_session_json_command(
                    endpoint,
                    session_id,
                    after_sequence_no,
                    limit,
                ))
                .await?;
            } else {
                print!(
                    "{}",
                    zen_agent_cli::run_inspect_session_command(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        limit,
                    )
                    .await?
                );
            }
        }
        Command::Task { task_id } => {
            print!(
                "{}",
                zen_agent_cli::run_task_command(endpoint, task_id).await?
            );
        }
        Command::InspectTask {
            task_id,
            after_sequence_no,
            limit,
            json,
        } => {
            if json {
                print_json_command_result(zen_agent_cli::run_inspect_task_json_command(
                    endpoint,
                    task_id,
                    after_sequence_no,
                    limit,
                ))
                .await?;
            } else {
                print!(
                    "{}",
                    zen_agent_cli::run_inspect_task_command(
                        endpoint,
                        task_id,
                        after_sequence_no,
                        limit
                    )
                    .await?
                );
            }
        }
        Command::CancelTask { task_id, note } => {
            print!(
                "{}",
                zen_agent_cli::run_cancel_task_command(endpoint, task_id, note).await?
            );
        }
        Command::Transcript { session_id, json } => {
            if json {
                print_json_command_result(zen_agent_cli::run_transcript_json_command(
                    endpoint, session_id,
                ))
                .await?;
            } else {
                print!(
                    "{}",
                    zen_agent_cli::run_transcript_command(endpoint, session_id).await?
                );
            }
        }
        Command::InterruptSession { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_interrupt_session_command(endpoint, session_id).await?
            );
        }
        Command::ResumeSession { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_resume_session_command(endpoint, session_id).await?
            );
        }
        Command::RememberedApprovals => {
            print!(
                "{}",
                zen_agent_cli::run_remembered_approvals_command(endpoint).await?
            );
        }
        Command::RevokeRememberedApproval {
            remembered_approval_id,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_revoke_remembered_approval_command(
                    endpoint,
                    remembered_approval_id,
                )
                .await?
            );
        }
        Command::Profile { command } => match command {
            ProfileCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_list_command(endpoint, state, limit as usize)
                        .await?
                );
            }
            ProfileCommand::Get { profile_fact_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_get_command(endpoint, profile_fact_id).await?
                );
            }
            ProfileCommand::Explain { profile_fact_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_explain_command(endpoint, profile_fact_id).await?
                );
            }
            ProfileCommand::Disable {
                profile_fact_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_disable_command(endpoint, profile_fact_id, reason)
                        .await?
                );
            }
            ProfileCommand::Reset => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_reset_command(endpoint).await?
                );
            }
        },
        Command::SkillCandidates { command } => match command {
            SkillCandidateCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_list_command(
                        endpoint,
                        state,
                        limit as usize,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Inspect { skill_candidate_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_get_command(endpoint, skill_candidate_id)
                        .await?
                );
            }
            SkillCandidateCommand::Accept {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "ACCEPTED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Reject {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "REJECTED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Archive {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "ARCHIVED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
        },
        Command::LearningIntents { command } => match command {
            LearningIntentCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_list_command(
                        endpoint,
                        state,
                        limit as usize
                    )
                    .await?
                );
            }
            LearningIntentCommand::Approve {
                learning_intent_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_review_command(
                        endpoint,
                        learning_intent_id,
                        "APPROVED".to_owned(),
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            LearningIntentCommand::Reject {
                learning_intent_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_review_command(
                        endpoint,
                        learning_intent_id,
                        "REJECTED".to_owned(),
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            LearningIntentCommand::Route {
                learning_intent_id,
                operator_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_route_command(
                        endpoint,
                        learning_intent_id,
                        operator_id,
                        note,
                    )
                    .await?
                );
            }
        },
        Command::SkillLifecycle { command } => match command {
            SkillLifecycleCommand::Import {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_import_command(
                        endpoint,
                        skill_candidate_id,
                        note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::ImportPackage { skill_name, note } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_import_package_command(
                        endpoint, skill_name, note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::ExportPackage {
                skill_registry_entry_id,
                target,
                overwrite,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_export_package_command(
                        endpoint,
                        skill_registry_entry_id,
                        target,
                        overwrite,
                        note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_list_command(
                        endpoint,
                        state,
                        limit as usize,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Activate {
                skill_registry_entry_id,
                skill_version_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_activate_command(
                        endpoint,
                        skill_registry_entry_id,
                        skill_version_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Disable {
                skill_registry_entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_disable_command(
                        endpoint,
                        skill_registry_entry_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Retire {
                skill_registry_entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_retire_command(
                        endpoint,
                        skill_registry_entry_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Rollback {
                skill_registry_entry_id,
                target_skill_version_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_rollback_command(
                        endpoint,
                        skill_registry_entry_id,
                        target_skill_version_id,
                    )
                    .await?
                );
            }
        },
        Command::WatchEvents {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_watch_events_command(
                    endpoint,
                    session_id,
                    after_sequence_no,
                    replay_limit,
                    limit,
                )
                .await?
            );
        }
        Command::WatchTask { task_id, limit } => {
            print!(
                "{}",
                zen_agent_cli::run_watch_task_command(endpoint, task_id, limit).await?
            );
        }
    }

    Ok(())
}


