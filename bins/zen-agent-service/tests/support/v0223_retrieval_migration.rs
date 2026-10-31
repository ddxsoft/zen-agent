use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use zen_agent_ports::{HistoryStorePort, SemanticMemoryStorePort};

const BASELINE: &str = "2b690ca18cd519b19d2f721742e170f1bc80214a";
struct OldService(Child, String);
impl OldService {
    async fn start(binary: &Path, profile: &Path, url: &str, root: &Path) -> Result<Self> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        drop(listener);
        let log = std::fs::File::create(root.join(format!("old-service-{}.log", address.port())))?;
        let mut command = Command::new(binary);
        command
            .args([
                "serve",
                "--bind-address",
                &address.to_string(),
                "--database-url",
                url,
                "--profile-dir",
            ])
            .arg(profile)
            .current_dir(root)
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut service = Self(command.spawn()?, format!("http://{address}"));
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            ensure!(
                service.0.try_wait()?.is_none(),
                "compatible binary exited before readiness"
            );
            if let Ok(mut client) = zen_agent_proto::control::diagnostics_control_client::DiagnosticsControlClient::connect(service.1.clone()).await {
                if client.get_readiness(zen_agent_proto::control::GetReadinessRequest {session_id:None,prompt_text:String::new(),skill_names:vec![],shell_command:String::new(),path:String::new()}).await.is_ok() { return Ok(service); }
            }
            ensure!(
                Instant::now() < deadline,
                "compatible binary readiness timeout"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
impl Drop for OldService {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn facts_and_events(pool: &sqlx::SqlitePool) -> Result<Value> {
    let facts: Vec<String> = sqlx::query_scalar("SELECT json_object('memory_id',memory_id,'workspace_id',workspace_id,'scope',scope,'session_id',session_id,'source_task_id',source_task_id,'title',title,'content',content,'created_at',created_at,'updated_at',updated_at) FROM memories ORDER BY memory_id").fetch_all(pool).await?;
    let events: Vec<String> = sqlx::query_scalar("SELECT json_object('event_id',event_id,'session_id',session_id,'sequence_no',sequence_no,'event_kind',event_kind,'payload_json',payload_json,'recorded_at',recorded_at) FROM runtime_events ORDER BY event_id").fetch_all(pool).await?;
    Ok(
        json!({"facts":facts.len(),"fact_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&facts)?)),"events":events.len(),"event_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&events)?))}),
    )
}

#[cfg(feature = "local-embeddings")]
#[tokio::test]
async fn migration_actual_baseline_binary_upgrade_restart_ready_disable_and_reopen() -> Result<()> {
    let path = match std::env::var("ZEN_V0223_COMPATIBLE_MANIFEST") {
        Ok(path) => PathBuf::from(path),
        Err(_) => {
            super::output(
                "migration.json",
                &json!({"passed":false,"status":"unverified","reason":"actual compatible baseline binary manifest required"}),
            )?;
            anyhow::bail!("actual compatible baseline binary manifest required");
        }
    };
    let provenance: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        provenance["commit"] == BASELINE,
        "unverified baseline source revision"
    );
    let binary = PathBuf::from(
        provenance["binary"]
            .as_str()
            .context("missing binary path")?,
    );
    let binary_hash = format!("{:x}", Sha256::digest(std::fs::read(&binary)?));
    ensure!(
        provenance["sha256"] == binary_hash,
        "compatible binary digest mismatch"
    );
    let dir = tempfile::tempdir()?;
    let mut init = Command::new(&binary);
    init.args(["init-profile", "--root-dir"])
        .arg(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        init.creation_flags(0x08000000);
    }
    ensure!(
        init.status()?.success(),
        "baseline profile initialization failed"
    );
    let profile = dir.path().join(".zen-agent");
    let url = format!("sqlite://{}", dir.path().join("migration.sqlite").display());
    let old = OldService::start(&binary, &profile, &url, dir.path()).await?;
    let session = zen_agent_client::start_session(old.1.clone()).await?;
    drop(old);
    // Seed through the baseline schema before the new store runs migrations.
    let raw = sqlx::SqlitePool::connect(&url).await?;
    ensure!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='history_index_metadata')"
        )
        .fetch_one(&raw)
        .await?,
        "baseline must predate history migration"
    );
    for (id, content) in [(1, "简短回答并核对原文。"), (2, "保留所有原始事实和事件。")]
    {
        sqlx::query("INSERT INTO memories(memory_id,workspace_id,scope,title,content,created_at,updated_at) VALUES(?1,?2,'WORKSPACE','migration fact',?3,'2026-10-29T00:00:00Z','2026-10-29T00:00:00Z')")
            .bind(uuid::Uuid::from_u128(id).to_string()).bind(&session.workspace_id).bind(content).execute(&raw).await?;
    }
    sqlx::query("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<200) INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) SELECT printf('%08x-1111-4000-8000-%012x',x,x),?1,10000+x,'UserPromptSubmitted',json_object('prompt_text',printf('migration original %d',x)),'2026-10-29T00:00:00Z' FROM n")
        .bind(&session.session_id).execute(&raw).await?;
    let before = facts_and_events(&raw).await?;
    raw.close().await;
    let upgraded = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    upgraded.request_reindex(42).await?;
    ensure!(
        upgraded.project_page(100).await?.has_more,
        "fixture must restart mid-build"
    );
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let building: String = sqlx::query_scalar(
        "SELECT building_generation FROM history_index_metadata WHERE singleton=1",
    )
    .fetch_one(&raw)
    .await?;
    drop(upgraded);
    let reopened = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    ensure!(
        sqlx::query_scalar::<_, String>(
            "SELECT building_generation FROM history_index_metadata WHERE singleton=1"
        )
        .fetch_one(&raw)
        .await?
            == building,
        "restart lost partial generation"
    );
    while reopened.project_page(100).await?.has_more {}
    ensure!(
        reopened.index_ready().await?,
        "history new generation not ready"
    );
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        Some(url.clone()),
        Some(profile.clone()),
    )?;
    config.semantic_memory = zen_agent_core::SemanticMemoryConfig {
        enabled: true,
        artifact_dir: PathBuf::from(std::env::var("ZEN_V0223_MODEL_DIR")?),
        identity_manifest: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/embeddings/v0.22.3/model-lock.json"),
        rebuild_nonce: 42,
    };
    let prepared = zen_agent_service::memory_retrieval::prepare(config, reopened.clone()).await;
    let deps = prepared
        .deps
        .as_ref()
        .context("actual embedding must load")?;
    deps.ensure_partition(
        &zen_agent_domain::SemanticPartition::workspace(&session.workspace_id)?,
        tokio_util::sync::CancellationToken::new(),
    )
    .await?;
    let active = reopened
        .active(&zen_agent_domain::SemanticPartition::workspace(
            &session.workspace_id,
        )?)
        .await?
        .context("missing ready semantic generation")?;
    ensure!(
        active.complete && active.vector_count == 2,
        "new semantic generation incomplete"
    );
    let supervisor = prepared.start().context("missing actual worker")?;
    supervisor.shutdown().await?;
    let after_upgrade = facts_and_events(&raw).await?;
    ensure!(
        before == after_upgrade,
        "upgrade changed authoritative facts/events"
    );
    // Turn off all three features in this isolated profile, then actually use
    // the recorded baseline binary. This proves only this named binary pair.
    let config_path = profile.join("service.json");
    let mut profile_value: Value = serde_json::from_slice(&std::fs::read(&config_path)?)?;
    profile_value["semantic_memory"]["enabled"] = json!(false);
    profile_value["history_evidence"] = json!({"enabled":false});
    profile_value["knowledge_feedback"] = json!({"enabled":false,"retention_days":30});
    std::fs::write(config_path, serde_json::to_vec_pretty(&profile_value)?)?;
    drop(reopened);
    raw.close().await;
    let old = OldService::start(&binary, &profile, &url, dir.path()).await?;
    let restored =
        zen_agent_client::fetch_session_snapshot(old.1.clone(), session.session_id.clone()).await?;
    ensure!(
        restored.workspace_id == session.workspace_id,
        "baseline cannot read original session"
    );
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let after_rollback = facts_and_events(&raw).await?;
    ensure!(
        before == after_rollback,
        "compatible reopen changed authoritative facts/events"
    );
    drop(old);
    raw.close().await;
    super::output(
        "migration.json",
        &json!({"passed":true,"baseline_commit":BASELINE,"baseline_binary_sha256":binary_hash,"before":before,"after_upgrade":after_upgrade,"after_compatible_reopen":after_rollback,"history_restart_mid_build":true,"history_new_ready":true,"semantic_actual_new_ready":true,"disabled_before_reopen":true,"scope":"Only this verified baseline/current database pair; other older binaries require a pre-upgrade backup. Child services used isolated profiles and were terminated by their own test handles."}),
    )
}
