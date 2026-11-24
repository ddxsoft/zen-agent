#[cfg(feature = "channels")]
mod channels;
#[cfg(feature = "local-embeddings")]
mod embedding;
#[cfg(feature = "local-embeddings")]
pub use embedding::{EmbeddingRuntimeStatus, LocalOnnxEmbedding};
#[cfg(feature = "full")]
mod compatibility;
#[cfg(feature = "full")]
mod credential_pool;
#[cfg(feature = "full")]
mod dependency_preparation;
#[cfg(feature = "full")]
mod encrypted_secret_backend;
#[cfg(feature = "full")]
mod extensions;
#[cfg(feature = "full")]
mod filesystem_access;
#[cfg(feature = "full")]
mod filesystem_broker;
#[cfg(feature = "full")]
mod knowledge;
#[cfg(feature = "full")]
mod llm;
#[cfg(feature = "full")]
mod managed_runtime;
#[cfg(feature = "full")]
mod mcp_auth;
#[cfg(feature = "full")]
mod mcp_catalog;
#[cfg(feature = "full")]
mod mcp_client_router;
#[cfg(feature = "full")]
mod mcp_config;
#[cfg(feature = "full")]
mod mcp_http;
#[cfg(feature = "full")]
mod mcp_oauth_credential_pool;
#[cfg(feature = "full")]
mod mcp_oauth_http;
#[cfg(feature = "protected-secrets")]
mod mcp_oauth_token_store;
#[cfg(feature = "full")]
mod mcp_pagination;
#[cfg(feature = "full")]
mod mcp_pkce_callback;
#[cfg(feature = "full")]
mod mcp_protocol;
#[cfg(feature = "full")]
mod mcp_sse;
#[cfg(feature = "full")]
mod mcp_sse_parser;
#[cfg(feature = "full")]
mod mcp_stdio;
#[cfg(feature = "full")]
mod mcp_stdio_session;
#[cfg(feature = "full")]
mod policy;
#[cfg(feature = "full")]
mod sandbox;
#[cfg(feature = "full")]
pub use sandbox::session_container::DockerSessionContainers;
#[cfg(feature = "full")]
pub use sandbox::workspace_export;
#[cfg(feature = "full")]
pub use sandbox::workspace_meter;
#[cfg(feature = "full")]
mod tools;
#[cfg(feature = "full")]
mod web;
#[cfg(feature = "web-test-fixture")]
pub use web::test_support as web_test_support;
#[cfg(feature = "full")]
pub use web::{normalize_web_url, TavilyWebRetrieval, ValidatedWebConfig};

#[cfg(feature = "full")]
use zen_agent_domain::WorkspaceId;
#[cfg(feature = "full")]
use zen_agent_ports::WorkspacePort;

#[cfg(feature = "full")]
mod sqlite;
#[cfg(feature = "full")]
pub use sqlite::append_team_audit_in_tx;

#[cfg(feature = "full")]
pub struct InMemoryWorkspacePort;
#[cfg(feature = "channels")]
pub use channels::{
    BoundedFeishuHttpClient, EmailChannelAdapter, EnvFeishuOutboundSecretResolver,
    FeishuApprovalCardTransport, FeishuCallbackSecretResolverPort, FeishuCallbackVerifier,
    FeishuChannelAdapter, FeishuHttpFailure, FeishuHttpResponse, FeishuOutboundSecretResolverPort,
    FeishuOutboundTransport, ScriptedFeishuHttpClient, StaticFeishuCallbackSecretResolver,
    StaticFeishuOutboundSecretResolver,
};
#[cfg(feature = "full")]
pub use compatibility::StaticCompatibilityCatalog;
#[cfg(feature = "full")]
pub use credential_pool::{CredentialDefinition, LocalCredentialPool};
#[cfg(feature = "full")]
pub use dependency_preparation::LocalDependencyPreparationInspector;
#[cfg(feature = "full")]
pub use encrypted_secret_backend::{
    EncryptedFileSecretBackend, EncryptedFileSecretConfig, SecretBackendPreflightError,
    DEFAULT_SYSTEM_KEK_PATH, DEFAULT_SYSTEM_SECRETS_PATH, ENV_SECRETS_FILE, ENV_SECRET_KEK_PATH,
    SYSTEMD_KEK_CREDENTIAL_NAME,
};
#[cfg(feature = "full")]
pub use extensions::{
    local_plugin_executable_tool_spec_from_manifest,
    local_skill_executable_tool_spec_from_manifest, normalize_remote_registry_index,
    verify_signed_mcp_registry_index, FileRemoteRegistryCatalog, FilesystemSkillCatalog,
    FilesystemSkillPackageWriter, HttpRemoteRegistryCatalog, McpRegistryIndexAllowlist,
    McpRegistryVerificationEvidence, McpRegistryVerificationOutcome, McpRegistryVerificationStatus,
    NormalizedRemoteRegistryIndex, StaticExtensionCatalog, WorkspaceSkillTargetPlan,
    WorkspaceSkillTargetPolicy, WorkspaceSkillTargetPolicyError,
};
#[cfg(feature = "full")]
pub use filesystem_broker::FilesystemWorkspaceOutputBroker;
#[cfg(feature = "full")]
pub use knowledge::{
    filesystem_knowledge_capabilities, filesystem_knowledge_registration,
    load_knowledge_backend_configs, load_knowledge_backend_configs_with_dependencies,
    load_knowledge_credential_definitions, parse_zenkb_configs, validate_zenkb_contract_version,
    validate_zenkb_endpoint, EmptyKnowledgeBackendRegistry, FilesystemKnowledgeBackendChecker,
    FilesystemKnowledgeRetriever, KnowledgeBackendCheckRegistration, KnowledgeBackendRegistration,
    KnowledgeConfigLoadReport, KnowledgeConfigSourceEvidence, ParsedZenKbConfigs,
    StaticKnowledgeBackendChecker, StaticKnowledgeBackendRegistry, TeamKnowledgeRegistry,
    ValidatedZenKbConfig, ZenKbCapabilities, ZenKbCapabilityState, ZenKbCitation, ZenKbCollection,
    ZenKbCollectionPage, ZenKbCollectionState, ZenKbErrorCode, ZenKbErrorDetail,
    ZenKbErrorEnvelope, ZenKbKnowledgeBackendChecker, ZenKbKnowledgeRetriever, ZenKbLocator,
    ZenKbNeighbor, ZenKbProfileAuthorizations, ZenKbRankingMethod, ZenKbResolveResponse,
    ZenKbSearchFilters, ZenKbSearchHit, ZenKbSearchRequest, ZenKbSearchResponse, ZenKbSearchStatus,
    ZenKbTransport, ZenKbWarning,
};
#[cfg(feature = "full")]
pub use llm::{AnthropicCompatibleChatModel, OpenAiCompatibleChatModel, StubChatModel};
#[cfg(feature = "full")]
pub use managed_runtime::{
    LocalRuntimeBootstrapper, LocalRuntimeCacheLifecycle, LocalRuntimeResolver,
};
#[cfg(feature = "full")]
pub use mcp_catalog::{
    normalize_mcp_catalog, McpCatalogInput, NormalizedMcpCatalog, NormalizedMcpResource,
};
#[cfg(feature = "full")]
pub use mcp_client_router::{McpClientRouter, McpRoute};
#[cfg(feature = "full")]
pub use mcp_config::{
    load_mcp_server_configs_from_dir, McpConfigError, McpConfigLoadReport, McpCredentialDefinition,
    McpHeaderBinding, McpServerConfig,
};
#[cfg(feature = "full")]
pub use mcp_http::{McpHttpClient, McpHttpServerConfig};
#[cfg(feature = "full")]
pub use mcp_oauth_credential_pool::{McpOAuthCredentialPool, McpOAuthCredentialSource};
#[cfg(feature = "full")]
pub use mcp_oauth_http::{
    McpOAuthDeviceCode, McpOAuthHttpClient, McpOAuthHttpDeviceAuthorizationStart,
};
#[cfg(feature = "full")]
pub use mcp_oauth_token_store::McpOAuthProtectedTokenStore;
#[cfg(feature = "protected-secrets")]
pub use mcp_oauth_token_store::{
    InMemoryProtectedSecretBackend, KeyringProtectedSecretBackend, ProtectedSecretBackend,
};
#[cfg(feature = "full")]
pub use mcp_pagination::CatalogPageBudget;
#[cfg(feature = "full")]
pub use mcp_pkce_callback::{
    McpPkceCallback, McpPkceLoopbackCallbackListener, McpPkceLoopbackCallbackListenerFactory,
};
#[cfg(feature = "full")]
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
#[cfg(feature = "full")]
pub use mcp_sse::{McpSseClient, McpSseServerConfig};
#[cfg(feature = "full")]
pub use mcp_stdio::{
    mcp_stdio_command_args_for_test, FakeMcpResourceContent, FakeMcpToolOutput, McpStdioClient,
    McpStdioServerConfig,
};
#[cfg(feature = "full")]
pub use mcp_stdio_session::{McpStdioFramedRequest, McpStdioFraming};
#[cfg(feature = "full")]
pub use policy::{
    BuiltinPromptInjectionGuard, StaticPersonalPolicyEvaluator, StaticSandboxProfileCatalog,
    TomlRiskPolicyEvaluator,
};
#[cfg(feature = "full")]
pub use sandbox::docker::{
    activate_prepared_docker_one_shot, activate_prepared_docker_process_session,
    build_docker_create_invocation, build_docker_invocation, build_docker_start_invocation,
    collect_successful_docker_lease, copy_bounded_snapshot_inputs, create_verified_docker_canary,
    docker_adapter_supported_controls, docker_container_is_absent, drive_one_shot_attached,
    inspect_docker_service_root_policy, measure_snapshot_tree, parse_docker_canary_identity,
    parse_docker_create_discovery_ids, parse_docker_discovery_ids, parse_docker_image_identity,
    parse_docker_info_storage_driver, parse_docker_reconcile_observation,
    parse_docker_version_identity, prepare_stopped_docker_container, reconcile_docker_artifact,
    reconcile_docker_startup, reject_hostile_docker_environment, terminate_attached_docker_session,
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
#[cfg(feature = "full")]
pub use sqlite::{
    create_v0192_deauthorized_rollback_copy, migrate_approval_authority_v0200,
    ApprovalMigrationKind, ApprovalMigrationOutcome, FtsReadinessCounters,
    SqliteApprovalAuthorityStore, SqliteFrontierFaultPoint, SqliteRuntimeStateStore,
    TeamOpenGateIssue, TeamOpenGateReport,
};
#[cfg(feature = "full")]
pub use tools::{
    apply_native_fs_edit, apply_native_fs_patch, bounded_sanitized_tool_output_projection,
    build_mcp_mutation_preview, classify_glob_pattern as classify_glob_pattern_for_test,
    classify_shell_command, classify_shell_command as classify_shell_command_for_test,
    classify_workspace_path, classify_workspace_path as classify_workspace_path_for_test,
    local_plugin_executable_registry_source_from_snapshot,
    local_skill_executable_registry_source_from_snapshot, native_tool_input_schema,
    parse_native_fs_patch, parse_native_git_input, preview_native_fs_edit, preview_native_fs_patch,
    query_native_git_diff, query_native_git_log, query_native_git_show, query_native_git_status,
    reduce_tool_output_projection, sanitized_tool_output_failure_projection,
    BuiltinToolOutputCompactor, CompositeToolRegistry, LegacyCompatToolRegistry,
    LegacyToolCompatibilityExecutor, LocalPluginExecutableToolExecutor,
    LocalSkillExecutableToolExecutor, McpMutationPreview, McpToolExecutor,
    NativeAndLegacyToolExecutor, NativeFsEditApplyContext, NativeFsEditInput,
    NativeFsPatchApplyContext, NativeFsPatchInput, NativeGitDiffInput, NativeGitLogInput,
    NativeGitShowInput, NativeGitStatusInput, NativeToolExecutor, ParsedNativeFsPatch,
    PathSafetyClassification, ReadonlyGitPrivateDirectory, ReadonlyGitQueryRecord,
    ShellCommandClassification, StaticNativeToolRegistry, StaticToolRegistry, StubToolExecutor,
    ToolRegistrySource, READONLY_GIT_EXECUTION_VIEW_BYTES,
};

#[cfg(feature = "full")]
impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}

#[cfg(feature = "full")]
pub mod document_delivery;
#[cfg(feature = "full")]
pub mod mobile_access;

/// Read-only historical approvals for runtime composition.
#[cfg(feature = "full")]
pub use sqlite::SqliteLegacyApprovalHistory;

#[cfg(feature = "full")]
mod repository_credentials;
#[cfg(feature = "full")]
pub mod team_iam;
#[cfg(feature = "full")]
pub mod workspace_storage;
#[cfg(feature = "full")]
pub use repository_credentials::RepositorySecrets;
#[cfg(feature = "full")]
pub mod repository_transfer;
#[cfg(feature = "full")]
pub use repository_transfer::RepositoryRemotePolicy;
