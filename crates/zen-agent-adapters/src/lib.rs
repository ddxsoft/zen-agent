#[cfg(feature = "channels")]
mod channels;
#[cfg(feature = "local-embeddings")]
mod embedding;
#[cfg(feature = "local-embeddings")]
pub use embedding::{EmbeddingRuntimeStatus, LocalOnnxEmbedding};
#[cfg(feature = "core-runtime")]
mod compatibility;
#[cfg(feature = "core-runtime")]
mod credential_pool;
#[cfg(feature = "core-runtime")]
mod dependency_preparation;
#[cfg(feature = "core-runtime")]
mod encrypted_secret_backend;
#[cfg(feature = "core-runtime")]
mod execpolicy_config;
#[cfg(feature = "core-runtime")]
mod extensions;
#[cfg(feature = "core-runtime")]
pub use execpolicy_config::{load_execpolicy, LoadedExecPolicy, EXECPOLICY_FILE_NAME};
#[cfg(feature = "core-runtime")]
mod filesystem_access;
#[cfg(feature = "core-runtime")]
mod filesystem_broker;
#[cfg(feature = "core-runtime")]
mod knowledge;
#[cfg(feature = "core-runtime")]
mod llm;
#[cfg(feature = "core-runtime")]
mod managed_runtime;
#[cfg(feature = "core-runtime")]
mod mcp_auth;
#[cfg(feature = "core-runtime")]
mod mcp_catalog;
#[cfg(feature = "core-runtime")]
mod mcp_client_router;
#[cfg(feature = "core-runtime")]
mod mcp_config;
#[cfg(feature = "core-runtime")]
mod mcp_http;
#[cfg(feature = "core-runtime")]
mod mcp_oauth_credential_pool;
#[cfg(feature = "core-runtime")]
mod mcp_oauth_http;
#[cfg(feature = "protected-secrets")]
mod mcp_oauth_token_store;
#[cfg(feature = "core-runtime")]
mod mcp_pagination;
#[cfg(feature = "core-runtime")]
mod mcp_pkce_callback;
#[cfg(feature = "core-runtime")]
mod mcp_protocol;
#[cfg(feature = "core-runtime")]
mod mcp_sse;
#[cfg(feature = "core-runtime")]
mod mcp_sse_parser;
#[cfg(feature = "core-runtime")]
mod mcp_ssrf;
#[cfg(feature = "core-runtime")]
mod mcp_stdio;
#[cfg(feature = "core-runtime")]
mod mcp_stdio_session;
#[cfg(feature = "core-runtime")]
mod policy;
#[cfg(any(feature = "core-runtime", feature = "program-config"))]
mod program_config;
#[cfg(feature = "core-runtime")]
mod program_output_artifact_store;
#[cfg(feature = "core-runtime")]
mod program_secret_store;
#[cfg(feature = "core-runtime")]
mod sandbox;
#[cfg(feature = "core-runtime")]
pub use sandbox::native_local::{
    current_host_native_backend, default_native_shell_executable, inspect_native_resource_identity,
    native_local_enforced_controls, native_local_supported_controls, NativeLocalOutputBroker,
    NativeLocalSandboxConfig, NativeLocalSandboxRuntime, ProgramExecutionObserver,
    ProgramExecutionObserverGuard, ProgramExecutionObserverHub, ProgramProgressEvent,
};
#[cfg(feature = "core-runtime")]
pub use sandbox::session_container::{
    session_container_resource_args, verify_session_container_inspect_limits,
    DockerSessionContainers, EffectiveContainerLimits,
};
#[cfg(feature = "core-runtime")]
pub use sandbox::workspace_export;
#[cfg(feature = "core-runtime")]
pub use sandbox::workspace_meter;
#[cfg(feature = "core-runtime")]
mod tools;
#[cfg(feature = "core-runtime")]
mod web;
#[cfg(feature = "web-test-fixture")]
pub use web::test_support as web_test_support;
#[cfg(feature = "core-runtime")]
pub use web::{
    normalize_web_url, normalize_workbench_web_search_endpoint, research_evidence_id,
    research_page_reference, TavilyWebRetrieval, ValidatedWebConfig,
};
#[cfg(feature = "web-test-fixture")]
pub use web::{BraveSearchFixture, BraveSearchLanguage};

#[cfg(feature = "core-runtime")]
use zen_agent_domain::WorkspaceId;
#[cfg(feature = "core-runtime")]
use zen_agent_ports::WorkspacePort;

#[cfg(feature = "core-runtime")]
mod sqlite;
#[cfg(feature = "core-runtime")]
pub use sqlite::append_team_audit_in_tx;

#[cfg(feature = "core-runtime")]
pub struct InMemoryWorkspacePort;
#[cfg(feature = "channels")]
pub use channels::{
    BoundedFeishuHttpClient, EmailChannelAdapter, EnvFeishuOutboundSecretResolver,
    FeishuApprovalCardTransport, FeishuCallbackSecretResolverPort, FeishuCallbackVerifier,
    FeishuChannelAdapter, FeishuHttpFailure, FeishuHttpResponse, FeishuOutboundSecretResolverPort,
    FeishuOutboundTransport, ScriptedFeishuHttpClient, StaticFeishuCallbackSecretResolver,
    StaticFeishuOutboundSecretResolver,
};
#[cfg(feature = "core-runtime")]
pub use compatibility::StaticCompatibilityCatalog;
#[cfg(feature = "core-runtime")]
pub use credential_pool::{CredentialDefinition, LocalCredentialPool};
#[cfg(feature = "core-runtime")]
pub use dependency_preparation::LocalDependencyPreparationInspector;
#[cfg(feature = "core-runtime")]
pub use encrypted_secret_backend::{
    EncryptedFileSecretBackend, EncryptedFileSecretConfig, SecretBackendPreflightError,
    DEFAULT_SYSTEM_KEK_PATH, DEFAULT_SYSTEM_SECRETS_PATH, ENV_SECRETS_FILE, ENV_SECRET_KEK_PATH,
    SYSTEMD_KEK_CREDENTIAL_NAME,
};
#[cfg(feature = "core-runtime")]
pub use extensions::{
    local_plugin_executable_tool_spec_from_manifest,
    local_skill_executable_tool_spec_from_manifest, normalize_remote_registry_index,
    verify_signed_mcp_registry_index, FileRemoteRegistryCatalog, FilesystemSkillCatalog,
    FilesystemSkillPackageWriter, HttpRemoteRegistryCatalog, McpRegistryIndexAllowlist,
    McpRegistryVerificationEvidence, McpRegistryVerificationOutcome, McpRegistryVerificationStatus,
    NormalizedRemoteRegistryIndex, StaticExtensionCatalog, WorkspaceSkillTargetPlan,
    WorkspaceSkillTargetPolicy, WorkspaceSkillTargetPolicyError,
};
#[cfg(feature = "core-runtime")]
pub use filesystem_broker::FilesystemWorkspaceOutputBroker;
#[cfg(feature = "core-runtime")]
pub use knowledge::{
    filesystem_knowledge_capabilities, filesystem_knowledge_registration,
    load_knowledge_backend_configs, load_knowledge_backend_configs_with_dependencies,
    load_knowledge_credential_definitions, normalize_workbench_zenkb_endpoint, parse_zenkb_configs,
    validate_zenkb_contract_version, validate_zenkb_endpoint, EmptyKnowledgeBackendRegistry,
    FilesystemKnowledgeBackendChecker, FilesystemKnowledgeRetriever,
    KnowledgeBackendCheckRegistration, KnowledgeBackendRegistration, KnowledgeConfigLoadReport,
    KnowledgeConfigSourceEvidence, ParsedZenKbConfigs, StaticKnowledgeBackendChecker,
    StaticKnowledgeBackendRegistry, TeamKnowledgeRegistry, ValidatedZenKbConfig, ZenKbCapabilities,
    ZenKbCapabilityState, ZenKbCitation, ZenKbCollection, ZenKbCollectionPage,
    ZenKbCollectionState, ZenKbErrorCode, ZenKbErrorDetail, ZenKbErrorEnvelope,
    ZenKbKnowledgeBackendChecker, ZenKbKnowledgeRetriever, ZenKbLocator, ZenKbNeighbor,
    ZenKbProbeTransport, ZenKbProfileAuthorizations, ZenKbRankingMethod, ZenKbResolveResponse,
    ZenKbSearchFilters, ZenKbSearchHit, ZenKbSearchRequest, ZenKbSearchResponse, ZenKbSearchStatus,
    ZenKbTransport, ZenKbWarning,
};
#[cfg(feature = "core-runtime")]
pub use llm::{AnthropicCompatibleChatModel, OpenAiCompatibleChatModel, StubChatModel};
#[cfg(feature = "core-runtime")]
pub use managed_runtime::{
    LocalRuntimeBootstrapper, LocalRuntimeCacheLifecycle, LocalRuntimeResolver,
};
#[cfg(feature = "core-runtime")]
pub use mcp_catalog::{
    normalize_mcp_catalog, McpCatalogInput, NormalizedMcpCatalog, NormalizedMcpResource,
};
#[cfg(feature = "core-runtime")]
pub use mcp_client_router::{McpClientRouter, McpRoute};
#[cfg(feature = "core-runtime")]
pub use mcp_config::{
    load_mcp_server_config_file, load_mcp_server_configs_from_dir,
    parse_and_validate_mcp_server_toml, render_and_validate_mcp_server_toml, McpConfigError,
    McpConfigLoadReport, McpCredentialDefinition, McpHeaderBinding, McpServerConfig,
};
#[cfg(feature = "core-runtime")]
pub use mcp_http::{McpHttpClient, McpHttpServerConfig};
#[cfg(feature = "core-runtime")]
pub use mcp_oauth_credential_pool::{McpOAuthCredentialPool, McpOAuthCredentialSource};
#[cfg(feature = "core-runtime")]
pub use mcp_oauth_http::{
    McpOAuthDeviceCode, McpOAuthHttpClient, McpOAuthHttpDeviceAuthorizationStart,
};
#[cfg(feature = "desktop-keyring")]
pub use mcp_oauth_token_store::KeyringProtectedSecretBackend;
#[cfg(feature = "core-runtime")]
pub use mcp_oauth_token_store::McpOAuthProtectedTokenStore;
#[cfg(feature = "protected-secrets")]
pub use mcp_oauth_token_store::{InMemoryProtectedSecretBackend, ProtectedSecretBackend};
#[cfg(feature = "core-runtime")]
pub use mcp_pagination::CatalogPageBudget;
#[cfg(feature = "core-runtime")]
pub use mcp_pkce_callback::{
    McpPkceCallback, McpPkceLoopbackCallbackListener, McpPkceLoopbackCallbackListenerFactory,
};
#[cfg(feature = "core-runtime")]
pub use mcp_protocol::{
    bound_mcp_json_output, build_mcp_json_rpc_request as build_mcp_json_rpc_request_for_test,
    decode_mcp_stdio_message, encode_mcp_stdio_message,
    extract_mcp_json_rpc_result as extract_mcp_json_rpc_result_for_test, extract_mcp_response,
    map_mcp_resource_read_result as map_mcp_resource_read_result_for_test,
    map_mcp_resources_list_result as map_mcp_resources_list_result_for_test,
    map_mcp_tool_call_result as map_mcp_tool_call_result_for_test,
    map_mcp_tools_list_result as map_mcp_tools_list_result_for_test, mcp_initialize_params,
    negotiate_mcp_initialize, McpNegotiatedCapabilities,
};
#[cfg(feature = "core-runtime")]
pub use mcp_sse::{McpSseClient, McpSseServerConfig};
#[cfg(feature = "core-runtime")]
pub use mcp_ssrf::{McpOutboundPolicy, MCP_SSRF_BLOCKED_REASON};
#[cfg(feature = "core-runtime")]
pub use mcp_stdio::{
    mcp_stdio_command_args_for_test, FakeMcpResourceContent, FakeMcpToolOutput, McpStdioClient,
    McpStdioServerConfig,
};
#[cfg(feature = "core-runtime")]
pub use mcp_stdio_session::{McpStdioFramedRequest, McpStdioFraming};
#[cfg(feature = "core-runtime")]
pub use policy::{
    BuiltinPromptInjectionGuard, StaticPersonalPolicyEvaluator, StaticSandboxProfileCatalog,
    TomlRiskPolicyEvaluator,
};
#[cfg(any(feature = "core-runtime", feature = "program-config"))]
pub use program_config::{
    load_program_registry_from_toml, normalize_native_display_path, parse_program_registry_toml,
    refresh_program_digest_in_toml, validate_program_against_schema, InMemoryProgramRegistry,
    ProgramDigestRefreshReport, ProgramRegistryLimits, ProgramSchemaClassificationConflict,
    ProgramSchemaValidationReport,
};
#[cfg(feature = "core-runtime")]
pub use program_output_artifact_store::{
    LocalProgramOutputArtifactStore, DEFAULT_PROGRAM_OUTPUT_ARTIFACT_TTL_SECS,
    MAX_PROGRAM_OUTPUT_ARTIFACT_BYTES, MAX_PROGRAM_OUTPUT_READ_BYTES, PROGRAM_OUTPUT_DISPLAY_DIR,
    RUNTIME_OUTPUTS_DIR,
};
#[cfg(feature = "core-runtime")]
pub use program_secret_store::{
    program_secret_account_key, redact_sensitive_bytes, ProtectedProgramSecretResolver,
    PROGRAM_SECRET_ACCOUNT_PREFIX,
};
#[cfg(feature = "core-runtime")]
pub fn is_symlink_or_reparse_metadata(meta: &std::fs::Metadata) -> bool {
    program_output_artifact_store::is_symlink_or_reparse(meta)
}
#[cfg(feature = "core-runtime")]
pub fn open_readonly_file_nofollow(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    options.open(path)
}
#[cfg(feature = "core-runtime")]
pub use sandbox::docker::{
    activate_prepared_docker_one_shot, activate_prepared_docker_process_session,
    bounded_snapshot_digest, build_docker_create_invocation, build_docker_invocation,
    build_docker_start_invocation, collect_successful_docker_lease, copy_bounded_snapshot_inputs,
    create_verified_docker_canary, docker_adapter_supported_controls, docker_container_is_absent,
    drive_one_shot_attached, inspect_docker_service_root_policy, measure_snapshot_tree,
    parse_docker_canary_identity, parse_docker_create_discovery_ids, parse_docker_discovery_ids,
    parse_docker_image_identity, parse_docker_info_storage_driver,
    parse_docker_reconcile_observation, parse_docker_version_identity,
    prepare_stopped_docker_container, reconcile_docker_artifact, reconcile_docker_startup,
    reject_hostile_docker_environment, terminate_attached_docker_session,
    terminate_prepared_docker_lease, verify_cli_authority, verify_cli_file_identity,
    verify_docker_prepared_inspect, verify_local_endpoint_identity,
    DockerActivationEnvironmentProvider, DockerArtifactState, DockerAttachedProcess,
    DockerAttachedSession, DockerCanaryControl, DockerCanaryIdentity, DockerCliTransport,
    DockerCommandOutput, DockerControlMount, DockerControlPlane, DockerCreateRecoveryIdentity,
    DockerImageIdentity, DockerInvocation, DockerLifecycleControl, DockerLocalBreaker,
    DockerOneShotProtocol, DockerOperation, DockerOutputCandidate, DockerOutputLimits,
    DockerPrepareControl, DockerPreparedLease, DockerPreparedSpecInput,
    DockerProcessSessionProtocol, DockerReconcileObservation, DockerRecoveryControl,
    DockerSandboxRuntime, DockerSealedSnapshot, DockerServiceRootPolicy, DockerSnapshotRequest,
    DockerSnapshotStore, DockerStartupReconcileResult, DockerSuccessfulOutputControl,
    DockerTransportError, DockerVersionIdentity,
    EmptyProductionDockerActivationEnvironmentProvider, ProcessDockerCliTransport,
    ResolvedActivationEnvironment, INIT_PATH,
};
#[cfg(feature = "core-runtime")]
pub use sqlite::{
    create_v0192_deauthorized_rollback_copy, migrate_approval_authority_v0200,
    read_active_provider_profile_readonly, read_provider_profiles_readonly, ApprovalMigrationKind,
    ApprovalMigrationOutcome, FtsReadinessCounters, ProviderProfileMutationError,
    ProviderProfileRecordMeta, RevocationNotice, RuntimeEventNotice, SessionSummaryMeta,
    SqliteApprovalAuthorityStore, SqliteFrontierFaultPoint, SqliteRuntimeStateStore,
    SqliteWebResultCache, StoredWorkbenchSkillsConfig, StoredWorkbenchWebSearchConfig,
    StoredWorkbenchZenKbConfig, StoredZenKbRetrievalConfig, TeamOpenGateIssue, TeamOpenGateReport,
    WebCacheScope, WebCacheStats, WebCacheValue,
};
#[cfg(feature = "core-runtime")]
pub use tools::{
    apply_native_fs_edit, apply_native_fs_patch, bounded_sanitized_tool_output_projection,
    build_mcp_mutation_preview, classify_glob_pattern as classify_glob_pattern_for_test,
    classify_shell_command, classify_shell_command as classify_shell_command_for_test,
    classify_workspace_path, classify_workspace_path as classify_workspace_path_for_test,
    fixed_program_cancel_input_schema, fixed_program_input_schema,
    fixed_program_output_read_input_schema, fixed_program_poll_input_schema, fixed_program_tools,
    local_plugin_executable_registry_source_from_snapshot,
    local_skill_executable_registry_source_from_snapshot, native_tool_input_schema,
    parse_native_fs_patch, parse_native_git_input, preview_native_fs_edit, preview_native_fs_patch,
    query_native_git_diff, query_native_git_log, query_native_git_show, query_native_git_status,
    reduce_tool_output_projection, sanitized_tool_output_failure_projection,
    shell_cancel_input_schema, shell_cancel_tool, shell_output_read_input_schema,
    shell_output_read_tool, shell_poll_input_schema, shell_poll_tool, shell_run_input_schema,
    BuiltinToolOutputCompactor, CompositeToolRegistry, LegacyCompatToolRegistry,
    LegacyToolCompatibilityExecutor, LocalPluginExecutableToolExecutor,
    LocalSkillExecutableToolExecutor, McpMutationPreview, McpToolExecutor, McpToolMetadataMaps,
    NativeAndLegacyToolExecutor, NativeFsEditApplyContext, NativeFsEditInput,
    NativeFsPatchApplyContext, NativeFsPatchInput, NativeGitDiffInput, NativeGitLogInput,
    NativeGitShowInput, NativeGitStatusInput, NativeToolExecutor, ParsedNativeFsPatch,
    PathSafetyClassification, ReadonlyGitPrivateDirectory, ReadonlyGitQueryRecord,
    ReloadableMcpToolMetadata, ShellCommandClassification, StaticNativeToolRegistry,
    StaticToolRegistry, StubToolExecutor, ToolRegistrySource, MAX_POLL_BATCH_HANDLES,
    READONLY_GIT_EXECUTION_VIEW_BYTES,
};

#[cfg(feature = "core-runtime")]
impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}

#[cfg(feature = "core-runtime")]
pub mod document_delivery;
#[cfg(feature = "core-runtime")]
pub mod mobile_access;
#[cfg(feature = "core-runtime")]
pub mod skill_eval;

/// Read-only historical approvals for runtime composition.
#[cfg(feature = "core-runtime")]
pub use sqlite::SqliteLegacyApprovalHistory;

#[cfg(feature = "core-runtime")]
mod repository_credentials;
#[cfg(feature = "core-runtime")]
pub mod team_iam;
#[cfg(feature = "core-runtime")]
pub mod workspace_storage;
#[cfg(feature = "core-runtime")]
pub use repository_credentials::RepositorySecrets;
#[cfg(feature = "core-runtime")]
pub mod repository_transfer;
#[cfg(feature = "core-runtime")]
pub use repository_transfer::RepositoryRemotePolicy;
