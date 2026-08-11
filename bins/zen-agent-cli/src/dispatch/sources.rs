use crate::args::{
    DependencyCommand, ExternalSourceTrustCommand, RuntimeCacheCommand, RuntimeCommand,
    RuntimeSourcePolicyCommand,
};

use super::{CommandContext, CommandResult};

pub(crate) async fn runtime(context: &CommandContext, command: RuntimeCommand) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        RuntimeCommand::List => crate::run_runtime_list_command(endpoint).await,
        RuntimeCommand::SourcePolicy { command } => match command {
            RuntimeSourcePolicyCommand::List => {
                crate::run_runtime_source_policy_list_command(endpoint).await
            }
        },
        RuntimeCommand::Cache { command } => match command {
            RuntimeCacheCommand::List { cache_dir } => {
                crate::run_runtime_cache_list_command(endpoint, cache_dir).await
            }
            RuntimeCacheCommand::Inspect {
                cache_dir,
                cache_key,
            } => crate::run_runtime_cache_inspect_command(endpoint, cache_dir, cache_key).await,
            RuntimeCacheCommand::Verify {
                cache_dir,
                cache_key,
            } => crate::run_runtime_cache_verify_command(endpoint, cache_dir, cache_key).await,
            RuntimeCacheCommand::Prune { cache_dir } => {
                crate::run_runtime_cache_prune_command(endpoint, cache_dir).await
            }
            RuntimeCacheCommand::Cleanup { cache_dir, apply } => {
                crate::run_runtime_cache_cleanup_command(endpoint, cache_dir, apply).await
            }
        },
        RuntimeCommand::Bootstrap {
            runtime_kind,
            download_source,
            checksum,
            cache_dir,
        } => {
            crate::run_runtime_bootstrap_command(
                endpoint,
                runtime_kind,
                download_source,
                checksum,
                cache_dir,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}

pub(crate) async fn dependency(
    context: &CommandContext,
    command: DependencyCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        DependencyCommand::Inspect {
            manager,
            manifest_path_label,
            lockfile_path_label,
            dependency_root_label,
        } => {
            crate::run_dependency_inspect_command(
                endpoint,
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            )
            .await
        }
        DependencyCommand::Prepare {
            manager,
            manifest_path_label,
            lockfile_path_label,
            dependency_root_label,
        } => {
            crate::run_dependency_prepare_command(
                endpoint,
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            )
            .await
        }
        DependencyCommand::Review {
            proposal_id,
            decision,
        } => crate::run_dependency_review_command(endpoint, proposal_id, decision).await,
        DependencyCommand::Run { proposal_id } => {
            crate::run_dependency_run_command(endpoint, proposal_id).await
        }
    };
    super::rendered_outcome(result)
}

pub(crate) async fn external_trust(
    context: &CommandContext,
    command: ExternalSourceTrustCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        ExternalSourceTrustCommand::List => {
            crate::run_external_source_trust_command(endpoint).await
        }
        ExternalSourceTrustCommand::Upsert {
            source_kind,
            source_id,
            transport,
            allow_network_egress,
            allow_local_process,
            credential_scope,
            permission,
        } => {
            crate::run_external_source_trust_upsert_command(
                endpoint,
                crate::client::ExternalSourceTrustUpsertRequest {
                    source_kind,
                    source_id,
                    transport,
                    allow_network_egress,
                    allow_local_process,
                    credential_scope,
                    permission,
                },
            )
            .await
        }
    };
    super::rendered_outcome(result)
}
