mod memory_context;
mod prompt_assembly;
mod service_shell;
mod session_runtime;
mod transcript_projection;

use memory_context::RecordingChatModel;
use zen_agent_adapters::{SqliteRuntimeStateStore, StubChatModel, StubToolExecutor};
use zen_agent_core::bootstrap_workspace;
use zen_agent_domain::WorkspaceId;

pub use service_shell::{
    HealthSnapshot, ServiceShellAppService, SessionShellSnapshot, VersionSnapshot,
};
pub use session_runtime::{
    ApprovalRequestSnapshot, ApprovalResponseResult, BackgroundJobSnapshot, InterruptSessionResult,
    MemorySnapshot, ResumeSessionResult, RuntimeEventDeltaSnapshot, SchedulerTickResult,
    SessionTranscriptItemSnapshot, SessionTranscriptSnapshot, TaskEventDeltaSnapshot,
    TaskRuntimeSnapshot, ToolCallSnapshot,
};
pub use session_runtime::{SessionRuntimeAppService, SessionRuntimeSnapshot, SubmitPromptResult};
pub type SqliteSessionRuntimeAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StubToolExecutor,
    StubChatModel,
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
    StubToolExecutor,
    RecordingChatModel,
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
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store,
        StubToolExecutor,
        StubChatModel,
    ))
}

pub async fn build_memory_aware_test_service() -> anyhow::Result<MemoryAwareTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-aware-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store,
        StubToolExecutor,
        RecordingChatModel::default(),
    ))
}

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}
