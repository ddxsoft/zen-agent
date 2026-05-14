mod autonomy_policy;
mod channel_delivery;
mod channel_ingress;
mod compatibility;
mod context_recovery;
mod follow_up_scheduler;
mod learning_projection;
mod memory_context;
mod profile_projection;
mod prompt_assembly;
mod service_shell;
mod session_runtime;
mod skill_candidate_pipeline;
mod skill_context;
mod stewardship;
mod transcript_projection;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use memory_context::RecordingChatModel;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use zen_agent_adapters::{
    NativeAndLegacyToolExecutor, SqliteRuntimeStateStore, StaticCompatibilityCatalog,
    StaticExtensionCatalog, StaticPersonalPolicyEvaluator, StaticSandboxProfileCatalog,
    StaticToolRegistry, StubChatModel,
};
use zen_agent_core::bootstrap_workspace;
use zen_agent_domain::{
    MemoryId, MemoryRecord, PersonalBudgetLimit, ProfileFact, ProfileFactId, ProfileFactState,
    WorkspaceId,
};
use zen_agent_domain::{RuntimeEventRecord, SessionId};
use zen_agent_ports::{
    ChatModelPort, ExtensionCatalogPort, MemoryStorePort, ProfileFactStorePort,
    RuntimeEventStorePort,
};

pub use autonomy_policy::{
    AutonomyAuditEventSnapshot, AutonomyDecisionRequest, AutonomyDecisionSnapshot,
    AutonomyLevelSnapshot, DelegationScopeSnapshot, GrantDelegationScopeRequest,
};
pub use channel_delivery::{
    ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickResult, QueuedChannelDeliverySnapshot,
};
pub use channel_ingress::{
    ChannelBindingDecisionSnapshot, ChannelBindingReviewRequest, ChannelIdentityBindingSnapshot,
    ChannelIngressDiagnosticSnapshot, ChannelIngressRequest, ChannelIngressResult, ChannelSnapshot,
    ChannelThreadBindingSnapshot,
};
pub use compatibility::{
    CompatibilityAppService, CompatibilityEntrySnapshot, CompatibilityMatrixSnapshot,
};
pub use context_recovery::{load_or_rebuild_session_prompt_context, SessionPromptContext};
pub use follow_up_scheduler::{
    CreateWatchTriggerRequest, FollowUpSchedulerTickResult, ManualFollowUpResumeRequest,
};
pub use service_shell::{
    HealthSnapshot, ServiceShellAppService, SessionShellSnapshot, VersionSnapshot,
};
pub use session_runtime::{
    ApprovalRequestSnapshot, ApprovalResponseResult, BackgroundJobSnapshot, BudgetUsageAppSnapshot,
    ExperienceRecordSnapshot, ExtensionsCatalogSnapshot, GatewaySnapshot,
    GatewaySubmitPromptResult, InterruptSessionResult, MemorySnapshot, PluginSnapshot,
    ProfileFactSnapshot, RememberedApprovalDecisionSnapshot, RespondApprovalOptions,
    ResumeSessionResult, RuntimeEventDeltaSnapshot, SchedulerTickResult,
    SessionDiagnosticsSnapshot, SessionTranscriptItemSnapshot, SessionTranscriptSnapshot,
    SkillCandidateContentBlockSnapshot, SkillCandidateSnapshot, SkillCandidateSourceSnapshot,
    SkillRegistryEntrySnapshot, SkillSnapshot, SkillVersionSnapshot, TaskDiagnosticsSnapshot,
    TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
};
pub use session_runtime::{SessionRuntimeAppService, SessionRuntimeSnapshot, SubmitPromptResult};
pub use stewardship::{
    CreateFollowUpRequest, CreateStewardshipGoalRequest, FollowUpTaskSnapshot,
    GoalMemoryLinkSnapshot, StewardshipGoalSnapshot, WatchTriggerSnapshot,
};

#[derive(Debug, Clone)]
pub struct ProjectionReadSpyRuntimeEventStore {
    inner: SqliteRuntimeStateStore,
    attempted_full_history_read: Arc<AtomicBool>,
}

impl ProjectionReadSpyRuntimeEventStore {
    fn new(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            attempted_full_history_read: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[async_trait]
impl RuntimeEventStorePort for ProjectionReadSpyRuntimeEventStore {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        self.inner.append_event(event).await
    }

    async fn list_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.attempted_full_history_read
            .store(true, Ordering::SeqCst);
        Err(anyhow!(
            "full history replay blocked by projection-read test spy"
        ))
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .list_session_events_after(session_id, after_sequence_no)
            .await
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .list_session_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingMemoryStore {
    inner: SqliteRuntimeStateStore,
    fail_recall: bool,
    fail_write: bool,
    write_attempts: Arc<AtomicUsize>,
}

impl FaultInjectingMemoryStore {
    fn recall_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: true,
            fail_write: false,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn write_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: false,
            fail_write: true,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[async_trait]
impl MemoryStorePort for FaultInjectingMemoryStore {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        if self.fail_write {
            self.write_attempts.fetch_add(1, Ordering::SeqCst);
            return Err(anyhow!("memory write fault injected"));
        }
        self.inner.create_memory(memory).await
    }

    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        self.inner.update_memory(memory).await
    }

    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        self.inner.get_memory(memory_id).await
    }

    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        if self.fail_recall {
            return Err(anyhow!("memory recall fault injected"));
        }
        self.inner
            .list_memories_for_context(workspace_id, session_id)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingProfileFactStore {
    inner: SqliteRuntimeStateStore,
}

impl FaultInjectingProfileFactStore {
    fn recall_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl ProfileFactStorePort for FaultInjectingProfileFactStore {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
        self.inner.upsert_profile_fact(fact).await
    }

    async fn get_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>> {
        self.inner.get_profile_fact(profile_fact_id).await
    }

    async fn get_profile_fact_by_key(&self, profile_key: &str) -> Result<Option<ProfileFact>> {
        self.inner.get_profile_fact_by_key(profile_key).await
    }

    async fn list_profile_facts(
        &self,
        state: Option<ProfileFactState>,
        limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        self.inner.list_profile_facts(state, limit).await
    }

    async fn list_active_profile_facts_for_context(
        &self,
        _workspace_id: &str,
        _limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        Err(anyhow!("profile recall fault injected"))
    }

    async fn disable_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
        reason: String,
    ) -> Result<Option<ProfileFact>> {
        self.inner
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    async fn reset_profile_facts(&self) -> Result<u64> {
        self.inner.reset_profile_facts().await
    }
}

pub type SqliteSessionRuntimeAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    StubChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type ConfiguredSqliteSessionRuntimeAppService<M> = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    M,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K> = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    M,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    K,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type MemoryAwareTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type ProjectionReadTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    ProjectionReadSpyRuntimeEventStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type RecallFailingTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    FaultInjectingMemoryStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type WriteFailingTestAppService = RecallFailingTestAppService;
pub type ProfileRecallFailingTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    FaultInjectingProfileFactStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;

pub async fn build_sqlite_backed_app_service() -> anyhow::Result<SqliteSessionRuntimeAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-app-{}.sqlite3", uuid::Uuid::new_v4()));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_sqlite_backed_app_service_with_database_url(&database_url).await
}

pub async fn build_sqlite_backed_app_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        database_url,
        unique_temp_workspace_root("zen-agent-app-workspace"),
        StubChatModel,
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_workspace_root(
    workspace_root: PathBuf,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    std::fs::create_dir_all(&workspace_root)?;
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-app-{}.sqlite3", uuid::Uuid::new_v4()));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace_root,
        StubChatModel,
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model<M>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<M>>
where
    M: ChatModelPort + Clone,
{
    build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog(
        database_url,
        workspace_root,
        chat_model,
        StaticExtensionCatalog::for_p5_m1(),
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog<
    M,
    K,
>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
    extension_catalog: K,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K>>
where
    M: ChatModelPort + Clone,
    K: ExtensionCatalogPort + Clone,
{
    std::fs::create_dir_all(&workspace_root)?;
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        chat_model,
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        extension_catalog,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_sqlite_backed_app_service_with_database_url_and_chat_model<M>(
    database_url: &str,
    chat_model: M,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<M>>
where
    M: ChatModelPort + Clone,
{
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        database_url,
        unique_temp_workspace_root("zen-agent-app-workspace"),
        chat_model,
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_session_tool_budget(
    max_tool_units: u32,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-app-budget-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-app-budget-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        StubChatModel,
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store,
        workspace_root,
        PersonalBudgetLimit::session_tool_units(max_tool_units),
    ))
}

pub async fn build_memory_aware_test_service() -> anyhow::Result<MemoryAwareTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-aware-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_memory_aware_test_service_with_database_url(&database_url).await
}

pub async fn build_memory_aware_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<MemoryAwareTestAppService> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-aware-workspace");
    std::fs::create_dir_all(&workspace_root)?;

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_projection_read_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<ProjectionReadTestAppService> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let runtime_event_store = ProjectionReadSpyRuntimeEventStore::new(store.clone());
    let workspace_root = unique_temp_workspace_root("zen-agent-projection-read-workspace");
    std::fs::create_dir_all(&workspace_root)?;

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        runtime_event_store,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_memory_recall_failing_test_service(
) -> anyhow::Result<RecallFailingTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-recall-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_memory_recall_failing_test_service_with_database_url(&database_url).await
}

pub async fn build_memory_recall_failing_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<RecallFailingTestAppService> {
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-recall-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let memory_store = FaultInjectingMemoryStore::recall_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        memory_store,
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_memory_write_failing_test_service() -> anyhow::Result<WriteFailingTestAppService>
{
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-write-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-write-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let memory_store = FaultInjectingMemoryStore::write_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        memory_store,
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_profile_recall_failing_test_service(
) -> anyhow::Result<ProfileRecallFailingTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-profile-recall-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-profile-recall-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let profile_store = FaultInjectingProfileFactStore::recall_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        profile_store,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

fn unique_temp_workspace_root(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()))
}

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}

pub async fn build_compatibility_snapshot_for_p5_m4() -> anyhow::Result<CompatibilityMatrixSnapshot>
{
    let service = CompatibilityAppService::new(StaticCompatibilityCatalog::for_p5_m4());
    service.list_compatibility().await
}
