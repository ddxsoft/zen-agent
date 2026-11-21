use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    Row, SqlitePool,
};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{
    MaintenanceJobStorePort, MemoryStorePort, TeamIdentityStorePort, TeamLoginStorePort,
};
use zen_agent_proto::control::{
    scheduler_control_client::SchedulerControlClient, GetSchedulerStatusRequest,
    SchedulerStatusSnapshot,
};

#[path = "support/v024_owned_service.rs"]
mod owned_process;
use owned_process::OwnedService;

const DB: &str = "runtime-v0200.sqlite3";
const EPOCH: &str = "epoch-v0200.json";
const TOKEN: &str = "t54-synthetic-revoked-token-hash";
const BASELINE_DDL: &str = include_str!("fixtures/v024_current_baseline_maintenance.sql");

fn artifact_root(label: &str) -> Result<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("target/v024-m1/win10-x64-rust1991/process-drills")
        .join(format!("t54-{label}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
fn digest(path: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(std::fs::read(path)?)))
}
fn ttl() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28800, 86400)
}
async fn pool(path: &Path) -> Result<SqlitePool> {
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(false),
        )
        .await?)
}
fn profile(
    root: &Path,
    enabled: bool,
    database: Option<&Path>,
) -> Result<zen_agent_core::LocalProfileLayout> {
    let layout = zen_agent_core::initialize_workspace_local_profile(root)?;
    let mut config: Value = serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    config["scheduler"] = json!({"enabled":enabled,"shutdown_grace_ms":1000,
        "background_jobs":{"enabled":false},"stewardship":{"enabled":false},
        "maintenance":{"enabled":true,"interval_ms":50,"batch_limit":10,"max_concurrency":1,"lease_ttl_ms":8000,"execution_timeout_ms":5000}});
    if let Some(database) = database {
        config["database_url"] =
            json!(format!("sqlite://{}", database.display()).replace('\\', "/"));
    }
    std::fs::write(
        &layout.service_config_path,
        serde_json::to_vec_pretty(&config)?,
    )?;
    Ok(layout)
}
fn address() -> Result<String> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .to_string())
}

async fn ready(child: &mut OwnedService, address: &str) -> Result<SchedulerStatusSnapshot> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        ensure!(
            child.running()?,
            "service exited before readiness: {}",
            child.diagnostics()
        );
        let endpoint = tonic::transport::Endpoint::from_shared(format!("http://{address}"))?
            .connect_timeout(Duration::from_millis(200))
            .timeout(Duration::from_millis(500));
        if let Ok(channel) = endpoint.connect().await {
            if let Ok(reply) = SchedulerControlClient::new(channel)
                .get_scheduler_status(GetSchedulerStatusRequest {})
                .await
            {
                if let Some(status) = reply.into_inner().status {
                    return Ok(status);
                }
            }
        }
        ensure!(
            Instant::now() < deadline,
            "service readiness timeout: {}",
            child.diagnostics()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn schema_digest(pool: &SqlitePool) -> Result<String> {
    let rows=sqlx::query("SELECT type,name,tbl_name,COALESCE(sql,'') AS ddl FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name").fetch_all(pool).await?;
    let entries: Vec<_> = rows
        .iter()
        .map(|row| {
            json!([
                row.get::<String, _>("type"),
                row.get::<String, _>("name"),
                row.get::<String, _>("tbl_name"),
                row.get::<String, _>("ddl")
            ])
        })
        .collect();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&entries)?)
    ))
}
async fn columns(pool: &SqlitePool) -> Result<Vec<String>> {
    Ok(sqlx::query("PRAGMA table_info(maintenance_jobs)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|row| row.get("name"))
        .collect())
}
async fn integrity(pool: &SqlitePool) -> Result<()> {
    ensure!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(pool)
            .await?
            == "ok"
    );
    Ok(())
}
async fn snapshot(from: &Path, to: &Path) -> Result<Value> {
    ensure!(!to.exists(), "snapshot path already exists");
    std::fs::create_dir_all(to)?;
    let pool = pool(&from.join(DB)).await?;
    let checkpoint = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&pool)
        .await?;
    ensure!(checkpoint.get::<i64, _>(0) == 0, "backup writer still busy");
    sqlx::query("VACUUM main INTO ?")
        .bind(to.join(DB).to_string_lossy().as_ref())
        .execute(&pool)
        .await?;
    pool.close().await;
    std::fs::copy(from.join(EPOCH), to.join(EPOCH))?;
    let files:Vec<_>=[DB,EPOCH].into_iter().map(|file|Ok(json!({"path":file,"sha256":digest(&to.join(file))?,"bytes":std::fs::metadata(to.join(file))?.len()}))).collect::<Result<_>>()?;
    let manifest = json!({"method":"owned writers stopped; checkpoint busy=0; VACUUM INTO + exact epoch copy","files":files});
    std::fs::write(
        to.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(manifest)
}
fn verify_snapshot(root: &Path, manifest: &Value) -> Result<()> {
    for file in manifest["files"].as_array().unwrap() {
        ensure!(
            digest(&root.join(file["path"].as_str().unwrap()))? == file["sha256"].as_str().unwrap(),
            "immutable snapshot changed"
        );
    }
    Ok(())
}
fn restore(from: &Path, to: &Path, manifest: &Value) -> Result<()> {
    ensure!(!to.exists(), "restore must use a new path");
    verify_snapshot(from, manifest)?;
    std::fs::create_dir_all(to)?;
    for file in manifest["files"].as_array().unwrap() {
        let name = file["path"].as_str().unwrap();
        std::fs::copy(from.join(name), to.join(name))?;
        ensure!(digest(&to.join(name))? == file["sha256"].as_str().unwrap());
    }
    Ok(())
}

#[tokio::test]
async fn v024_t54_service_startup_executes_and_recovers_maintenance() -> Result<()> {
    let root = artifact_root("service")?;
    let mut results = vec![];
    for phase in ["claim-before-backfill-commit", "before-terminal-commit"] {
        let case = root.join(if phase == "claim-before-backfill-commit" {
            "claim"
        } else {
            "finish"
        });
        let layout = profile(&case.join("profile"), true, None)?;
        let store =
            SqliteRuntimeStateStore::connect_v0200_fenced(&layout.state_db_path, ttl()?).await?;
        let db = pool(&layout.state_db_path.join(DB)).await?;
        for index in 0..4 {
            store
                .create_memory(MemoryRecord::new_workspace(
                    "default".into(),
                    format!("T54 {index}"),
                    format!("ACTUAL_BACKFILL_{index}"),
                    OffsetDateTime::now_utc(),
                ))
                .await?;
        }
        sqlx::query("DELETE FROM memory_fts_v2")
            .execute(&db)
            .await?;
        let past = OffsetDateTime::now_utc() - time::Duration::seconds(30);
        let unknown = store
            .create_maintenance_job(MaintenanceJobRecord::pending(
                "external.unknown-effect".into(),
                "{}".into(),
                past,
            ))
            .await?;
        let unknown_claim = store
            .claim_due_maintenance_jobs(past, "prior-unknown-owner", time::Duration::seconds(1), 1)
            .await?
            .remove(0);
        ensure!(unknown_claim.job.maintenance_job_id == unknown.maintenance_job_id);
        let backfill = store
            .create_maintenance_job(MaintenanceJobRecord::pending(
                "memory_fts.backfill".into(),
                "{\"batch_size\":10}".into(),
                OffsetDateTime::now_utc(),
            ))
            .await?;
        sqlx::query("CREATE TRIGGER t54_before_finish BEFORE UPDATE OF lifecycle_state ON maintenance_jobs WHEN OLD.lifecycle_state='RUNNING' BEGIN SELECT RAISE(ABORT,'T54_TERMINAL_TRANSACTION_BARRIER'); END").execute(&db).await?;
        if phase == "claim-before-backfill-commit" {
            // Abort the second content write so recovery must roll back the first as well.
            sqlx::query(
                "CREATE TRIGGER t54_backfill_rollback AFTER INSERT ON memory_fts_v2_content
                 WHEN (SELECT COUNT(*) FROM memory_fts_v2_content) = 2
                 BEGIN SELECT RAISE(ABORT,'T54_BACKFILL_TRANSACTION_BARRIER'); END",
            )
            .execute(&db)
            .await?;
        }
        // Recovery must be able to quarantine this expired unknown claim. The
        // terminal barrier applies only to our real backfill job, not recovery.
        sqlx::query("DROP TRIGGER t54_before_finish")
            .execute(&db)
            .await?;
        sqlx::query("CREATE TRIGGER t54_before_finish BEFORE UPDATE OF lifecycle_state ON maintenance_jobs WHEN OLD.lifecycle_state='RUNNING' AND OLD.job_type='memory_fts.backfill' BEGIN SELECT RAISE(ABORT,'T54_TERMINAL_TRANSACTION_BARRIER'); END").execute(&db).await?;
        let epoch_before = digest(&layout.state_db_path.join(EPOCH))?;
        let first_address = address()?;
        let mut first = OwnedService::start(
            &layout.profile_dir,
            &first_address,
            &case.join("first-child"),
        )?;
        ready(&mut first, &first_address).await?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let old_claim = loop {
            ensure!(first.running()?, "service failed: {}", first.diagnostics());
            let row=sqlx::query("SELECT claimed_by,fencing_token,lease_expires_at FROM maintenance_jobs WHERE maintenance_job_id=? AND lifecycle_state='RUNNING'").bind(backfill.maintenance_job_id.0.to_string()).fetch_optional(&db).await?;
            let count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memory_fts_v2")
                .fetch_one(&db)
                .await?;
            if let Some(row) = row {
                let status = ready(&mut first, &first_address).await?;
                let failed = status.workers.iter().any(|worker| {
                    worker.kind_code == "maintenance" && worker.failed_tick_count > 0
                });
                if failed
                    && count
                        == if phase == "claim-before-backfill-commit" {
                            0
                        } else {
                            4
                        }
                {
                    break MaintenanceClaim {
                        job: store
                            .get_maintenance_job(&backfill.maintenance_job_id)
                            .await?
                            .unwrap(),
                        holder_id: row.get("claimed_by"),
                        fencing_token: row.get::<i64, _>("fencing_token") as u64,
                        lease_expires_at: OffsetDateTime::parse(
                            &row.get::<String, _>("lease_expires_at"),
                            &time::format_description::well_known::Rfc3339,
                        )?,
                    };
                }
            }
            ensure!(
                Instant::now() < deadline,
                "did not observe real durable RUNNING at {phase}: {}",
                first.diagnostics()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        ensure!(old_claim.job.output_json.is_none());
        let first_pid = first.pid;
        let forced_exit = first.crash().await?;
        ensure!(!first.running()?);
        sqlx::query("DROP TRIGGER t54_before_finish")
            .execute(&db)
            .await?;
        sqlx::query("DROP TRIGGER IF EXISTS t54_backfill_rollback")
            .execute(&db)
            .await?;
        let second_address = address()?;
        let mut second = OwnedService::start(
            &layout.profile_dir,
            &second_address,
            &case.join("restart-child"),
        )?;
        ready(&mut second, &second_address).await?;
        ensure!(
            OffsetDateTime::now_utc() < old_claim.lease_expires_at,
            "fixture restart missed live-lease window"
        );
        let live=sqlx::query("SELECT lifecycle_state,claimed_by,fencing_token FROM maintenance_jobs WHERE maintenance_job_id=?").bind(backfill.maintenance_job_id.0.to_string()).fetch_one(&db).await?;
        ensure!(
            live.get::<String, _>("lifecycle_state") == "RUNNING"
                && live.get::<String, _>("claimed_by") == old_claim.holder_id
                && live.get::<i64, _>("fencing_token") == old_claim.fencing_token as i64,
            "restart stole a live lease"
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let job = store
                .get_maintenance_job(&backfill.maintenance_job_id)
                .await?
                .unwrap();
            if job.lifecycle_state == MaintenanceJobLifecycleState::Succeeded {
                break;
            }
            ensure!(
                second.running()? && Instant::now() < deadline,
                "restart failed to recover: {}",
                second.diagnostics()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let result = store
            .get_maintenance_job(&backfill.maintenance_job_id)
            .await?
            .unwrap();
        ensure!(
            serde_json::from_str::<Value>(result.output_json.as_deref().unwrap())?["ready"] == true
        );
        ensure!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memory_fts_v2")
                .fetch_one(&db)
                .await?
                == 4
        );
        let token = sqlx::query_scalar::<_, i64>(
            "SELECT fencing_token FROM maintenance_jobs WHERE maintenance_job_id=?",
        )
        .bind(backfill.maintenance_job_id.0.to_string())
        .fetch_one(&db)
        .await?;
        ensure!(token > old_claim.fencing_token as i64);
        ensure!(
            store
                .finish_maintenance_claim(
                    &old_claim,
                    Ok(MaintenanceSuccess {
                        output_json: "{\"stale\":true}".into(),
                        continuation: None
                    }),
                    OffsetDateTime::now_utc()
                )
                .await?
                == SchedulerMutationOutcome::InvalidState
        );
        ensure!(
            store
                .get_maintenance_job(&backfill.maintenance_job_id)
                .await?
                .unwrap()
                == result,
            "a rejected old holder must not change the actual completed result"
        );
        ensure!(
            store
                .get_maintenance_job(&unknown.maintenance_job_id)
                .await?
                .unwrap()
                .lifecycle_state
                == MaintenanceJobLifecycleState::RecoveryRequired
        );
        ensure!(!store
            .list_runnable_maintenance_jobs(OffsetDateTime::now_utc(), 100)
            .await?
            .iter()
            .any(|job| job.maintenance_job_id == unknown.maintenance_job_id));
        ensure!(
            sqlx::query_scalar::<_, i64>(
                "SELECT fencing_token FROM maintenance_jobs WHERE maintenance_job_id=?"
            )
            .bind(unknown.maintenance_job_id.0.to_string())
            .fetch_one(&db)
            .await?
                == unknown_claim.fencing_token as i64
        );
        let second_pid = second.pid;
        second.shutdown().await?;
        ensure!(!second.running()?);
        let schema = schema_digest(&db).await?;
        let third_address = address()?;
        let mut third = OwnedService::start(
            &layout.profile_dir,
            &third_address,
            &case.join("repeat-child"),
        )?;
        ready(&mut third, &third_address).await?;
        tokio::time::sleep(Duration::from_millis(180)).await;
        third.shutdown().await?;
        ensure!(schema_digest(&db).await? == schema);
        ensure!(digest(&layout.state_db_path.join(EPOCH))? == epoch_before);
        ensure!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM maintenance_jobs")
                .fetch_one(&db)
                .await?
                == 2,
            "repeated startup duplicated the queue"
        );
        integrity(&db).await?;
        results.push(json!({"phase":phase,"first_pid":first_pid,"forced_exit":forced_exit,"restart_pid":second_pid,"restart_graceful_exit":0,"repeat_pid":third.pid,"repeat_graceful_exit":0,"old_token":old_claim.fencing_token,"new_token":token,"fts_rows":4,"unknown":"RECOVERY_REQUIRED_not_replayed","schema_sha256":schema,"epoch_sha256":epoch_before}));
        db.close().await;
        drop(store);
    }
    let report = json!({"kind":"actual_service_binary_owned_process_crash_and_native_shutdown","binary":env!("CARGO_BIN_EXE_zen-agent-service"),"binary_sha256":digest(Path::new(env!("CARGO_BIN_EXE_zen-agent-service")))?,"service_children":6,"results":results});
    std::fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("T54_REPORT {}", root.join("report.json").display());
    Ok(())
}

struct OwnedWriter(Child);
impl Drop for OwnedWriter {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn schema_transaction_child() -> Result<()> {
    let Some(database) = std::env::var_os("T54_WRITER_DB") else {
        return Ok(());
    };
    let phase = std::env::var("T54_WRITER_PHASE")?;
    let db = pool(Path::new(&database)).await?;
    if phase == "partial" {
        sqlx::query("ALTER TABLE maintenance_jobs ADD COLUMN claimed_by TEXT")
            .execute(&db)
            .await?;
    }
    let mut tx = db.begin().await?;
    if phase != "before" {
        let ddl = if phase == "partial" {
            "ALTER TABLE maintenance_jobs ADD COLUMN lease_expires_at TEXT"
        } else {
            "ALTER TABLE maintenance_jobs ADD COLUMN claimed_by TEXT"
        };
        sqlx::query(ddl).execute(&mut *tx).await?;
        sqlx::query("UPDATE memories SET content='T54_UNCOMMITTED_SENTINEL'")
            .execute(&mut *tx)
            .await?;
    }
    std::fs::write(
        PathBuf::from(std::env::var_os("T54_WRITER_BARRIER").context("barrier missing")?),
        phase.as_bytes(),
    )?;
    tokio::time::sleep(Duration::from_secs(120)).await;
    tx.rollback().await?;
    Ok(())
}

async fn interrupt_writer(database: &Path, root: &Path, phase: &str) -> Result<Value> {
    let barrier = root.join(format!("{phase}.barrier"));
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["--exact", "schema_transaction_child", "--nocapture"])
        .env("T54_WRITER_DB", database)
        .env("T54_WRITER_PHASE", phase)
        .env("T54_WRITER_BARRIER", &barrier)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(
            root.join(format!("{phase}-writer.log")),
        )?)
        .stderr(std::fs::File::create(
            root.join(format!("{phase}-writer-error.log")),
        )?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = OwnedWriter(command.spawn()?);
    let pid = child.0.id();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !barrier.exists() {
        ensure!(
            child.0.try_wait()?.is_none(),
            "schema writer exited before barrier"
        );
        ensure!(Instant::now() < deadline, "schema writer barrier timeout");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    child.0.kill()?;
    let status = child.0.wait()?;
    ensure!(
        !status.success(),
        "interruption cannot count as graceful shutdown"
    );
    Ok(
        json!({"phase":phase,"writer_pid":pid,"forced_exit":status.code(),"signal_exit":!status.success(),"barrier":std::fs::read_to_string(barrier)?}),
    )
}

#[tokio::test]
async fn v024_t54_current_baseline_upgrade_interruption_and_restore() -> Result<()> {
    let root = artifact_root("restore")?;
    let layout = profile(&root.join("source-profile"), false, None)?;
    let store =
        SqliteRuntimeStateStore::connect_v0200_fenced(&layout.state_db_path, ttl()?).await?;
    let now = OffsetDateTime::now_utc();
    let user = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "T54 synthetic owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let original = store
        .create_memory_for_owner(
            &user.user_id,
            MemoryRecord::new_workspace(
                "t54-recovery".into(),
                "baseline".into(),
                "BASELINE_COMMITTED".into(),
                now,
            ),
        )
        .await?;
    let db = pool(&layout.state_db_path.join(DB)).await?;
    sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'synthetic','cli',9999999999)").bind(TOKEN).bind(user.user_id.0.to_string()).execute(&db).await?;
    ensure!(store.token_user(TOKEN, now.unix_timestamp()).await? == Some(user.user_id.clone()));
    // schema.rs differs from 5c72 only by the three maintenance fields and two
    // indexes. Reconstruct that exact affected table, retaining the fenced epoch.
    sqlx::query("DROP TABLE maintenance_jobs")
        .execute(&db)
        .await?;
    sqlx::query(BASELINE_DDL).execute(&db).await?;
    let legacy_unknown = Uuid::new_v4();
    sqlx::query("INSERT INTO maintenance_jobs(maintenance_job_id,job_type,payload_json,due_at,lifecycle_state,created_at,updated_at,started_at) VALUES(?,'external.baseline-unknown','{}','1970-01-01T00:00:00Z','RUNNING','1970-01-01T00:00:00Z','1970-01-01T00:00:00Z','1970-01-01T00:00:00Z')").bind(legacy_unknown.to_string()).execute(&db).await?;
    ensure!(columns(&db).await?.len() == 11);
    let epoch = digest(&layout.state_db_path.join(EPOCH))?;
    db.close().await;
    drop(store);
    let original_backup = root.join("original-baseline-snapshot");
    let original_manifest = snapshot(&layout.state_db_path, &original_backup).await?;
    let mut cuts = vec![];
    for phase in ["before", "transaction", "partial"] {
        let mut record = interrupt_writer(&layout.state_db_path.join(DB), &root, phase).await?;
        let db = pool(&layout.state_db_path.join(DB)).await?;
        let cols = columns(&db).await?;
        ensure!(cols.len() == if phase == "partial" { 12 } else { 11 });
        ensure!(!cols.iter().any(|name| name == "lease_expires_at"));
        ensure!(
            sqlx::query_scalar::<_, String>("SELECT content FROM memories WHERE memory_id=?")
                .bind(original.memory_id.0.to_string())
                .fetch_one(&db)
                .await?
                == "BASELINE_COMMITTED"
        );
        integrity(&db).await?;
        ensure!(digest(&layout.state_db_path.join(EPOCH))? == epoch);
        record["columns_after_crash"] = json!(cols);
        record["schema_sha256"] = json!(schema_digest(&db).await?);
        record["epoch_sha256"] = json!(epoch);
        cuts.push(record);
        db.close().await;
    }
    let mut upgraded_schema = String::new();
    let mut service_pids = vec![];
    for pass in 0..2 {
        let bind = address()?;
        let mut service = OwnedService::start(
            &layout.profile_dir,
            &bind,
            &root.join(format!("upgrade-service-{pass}")),
        )?;
        let status = ready(&mut service, &bind).await?;
        ensure!(
            !status.enabled
                && status
                    .workers
                    .iter()
                    .all(|worker| worker.completed_tick_count == 0)
        );
        service.shutdown().await?;
        service_pids.push(service.pid);
        let db = pool(&layout.state_db_path.join(DB)).await?;
        let cols = columns(&db).await?;
        ensure!(cols.len() == 14);
        for name in ["claimed_by", "lease_expires_at", "fencing_token"] {
            ensure!(cols.iter().any(|column| column == name));
        }
        let schema = schema_digest(&db).await?;
        if pass == 0 {
            upgraded_schema = schema;
        } else {
            ensure!(upgraded_schema == schema);
        }
        ensure!(digest(&layout.state_db_path.join(EPOCH))? == epoch);
        integrity(&db).await?;
        db.close().await;
    }
    let store =
        SqliteRuntimeStateStore::connect_v0200_fenced(&layout.state_db_path, ttl()?).await?;
    ensure!(
        store
            .recover_expired_maintenance_jobs(OffsetDateTime::now_utc(), 10)
            .await?
            .recovery_required_count
            == 1
    );
    let added = store
        .create_memory_for_owner(
            &user.user_id,
            MemoryRecord::new_workspace(
                "t54-recovery".into(),
                "post-snapshot".into(),
                "PRESERVE_NEW_WRITE_T54".into(),
                OffsetDateTime::now_utc(),
            ),
        )
        .await?;
    store
        .revoke_token(TOKEN, OffsetDateTime::now_utc().unix_timestamp())
        .await?;
    ensure!(store
        .token_user(TOKEN, OffsetDateTime::now_utc().unix_timestamp())
        .await?
        .is_none());
    let new_unknown = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "external.post-upgrade-unknown".into(),
            "{}".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let claim = store
        .claim_due_maintenance_jobs(
            OffsetDateTime::now_utc(),
            "post-upgrade-owner",
            time::Duration::seconds(30),
            1,
        )
        .await?
        .remove(0);
    ensure!(claim.job.maintenance_job_id == new_unknown.maintenance_job_id);
    ensure!(
        store
            .finish_maintenance_claim(
                &claim,
                Err(MaintenanceFailure {
                    code: MaintenanceFailureCode::OutcomeUnknown,
                    message: "preserve this unknown effect".into()
                }),
                OffsetDateTime::now_utc()
            )
            .await?
            == SchedulerMutationOutcome::Applied
    );
    let before_restore = store
        .get_maintenance_job(&new_unknown.maintenance_job_id)
        .await?
        .unwrap();
    drop(store);
    let preserved = root.join("latest-preserved-snapshot");
    let latest_manifest = snapshot(&layout.state_db_path, &preserved).await?;
    std::fs::write(
        preserved.join("post-snapshot-export.json"),
        serde_json::to_vec_pretty(
            &json!({"new_memory":added,"revoked_token_hash":TOKEN,"unknown_job":before_restore,"copy_policy":"entire consistent latest state into a new path; no grant or job replay"}),
        )?,
    )?;
    let bad_restore = root.join("rejected-stale-restore");
    restore(&original_backup, &bad_restore, &original_manifest)?;
    let bad = pool(&bad_restore.join(DB)).await?;
    let loses_write =
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memories WHERE memory_id=?")
            .bind(added.memory_id.0.to_string())
            .fetch_one(&bad)
            .await?
            == 0;
    let resurrects_revoked = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM team_api_tokens WHERE token_hash=? AND revoked_at IS NULL",
    )
    .bind(TOKEN)
    .fetch_one(&bad)
    .await?
        == 1;
    ensure!(
        loses_write && resurrects_revoked,
        "stale restore negative gate failed to reject"
    );
    bad.close().await;
    let restored = root.join("new-path-restored-state");
    restore(&preserved, &restored, &latest_manifest)?;
    let restored_store = SqliteRuntimeStateStore::connect_v0200_fenced(&restored, ttl()?).await?;
    ensure!(restored_store
        .token_user(TOKEN, OffsetDateTime::now_utc().unix_timestamp())
        .await?
        .is_none());
    ensure!(
        restored_store
            .get_maintenance_job(&new_unknown.maintenance_job_id)
            .await?
            .unwrap()
            == before_restore
    );
    ensure!(
        restored_store
            .get_maintenance_job(&MaintenanceJobId(legacy_unknown))
            .await?
            .unwrap()
            .lifecycle_state
            == MaintenanceJobLifecycleState::RecoveryRequired
    );
    ensure!(restored_store
        .list_runnable_maintenance_jobs(OffsetDateTime::now_utc(), 100)
        .await?
        .is_empty());
    let restored_db = pool(&restored.join(DB)).await?;
    ensure!(
        sqlx::query_scalar::<_, String>(
            "SELECT content FROM memories WHERE memory_id=? AND owner_id=?"
        )
        .bind(added.memory_id.0.to_string())
        .bind(user.user_id.0.to_string())
        .fetch_one(&restored_db)
        .await?
            == "PRESERVE_NEW_WRITE_T54"
    );
    ensure!(
        sqlx::query_scalar::<_, String>("SELECT content FROM memories WHERE memory_id=?")
            .bind(original.memory_id.0.to_string())
            .fetch_one(&restored_db)
            .await?
            == "BASELINE_COMMITTED"
    );
    ensure!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM approval_grants_v1 WHERE grant_state='ACTIVE'"
        )
        .fetch_one(&restored_db)
        .await?
            == 0
    );
    ensure!(
        schema_digest(&restored_db).await? == upgraded_schema
            && digest(&restored.join(EPOCH))? == epoch
    );
    integrity(&restored_db).await?;
    restored_db.close().await;
    drop(restored_store);
    let restored_layout = profile(&root.join("restored-profile"), false, Some(&restored))?;
    let bind = address()?;
    let mut restored_service = OwnedService::start(
        &restored_layout.profile_dir,
        &bind,
        &root.join("restored-service"),
    )?;
    ensure!(!ready(&mut restored_service, &bind).await?.enabled);
    restored_service.shutdown().await?;
    let final_store = SqliteRuntimeStateStore::connect_v0200_fenced(&restored, ttl()?).await?;
    ensure!(final_store
        .token_user(TOKEN, OffsetDateTime::now_utc().unix_timestamp())
        .await?
        .is_none());
    ensure!(
        final_store
            .get_maintenance_job(&new_unknown.maintenance_job_id)
            .await?
            .unwrap()
            == before_restore
    );
    ensure!(digest(&restored.join(EPOCH))? == epoch);
    verify_snapshot(&original_backup, &original_manifest)?;
    verify_snapshot(&preserved, &latest_manifest)?;
    let report = json!({"kind":"current_unpublished_baseline_affected_schema_actual_writer_interrupt_and_service_migrate_restore",
        "baseline_commit":"5c72a0ec9e6f54302b139c78f4a7cc63bb047133","baseline_ddl_sha256":format!("{:x}",Sha256::digest(BASELINE_DDL.as_bytes())),
        "binary_sha256":digest(Path::new(env!("CARGO_BIN_EXE_zen-agent-service")))?,"writer_cutpoints":cuts,"upgrade_service_pids":service_pids,"restored_service_pid":restored_service.pid,
        "service_children":3,"native_graceful_exit":0,"upgraded_schema_sha256":upgraded_schema,"epoch_sha256":epoch,"original_snapshot":original_manifest,"latest_snapshot":latest_manifest,
        "negative_stale_restore_rejected":true,"new_write_and_revocation_preserved":true,"unknown_effects":"RECOVERY_REQUIRED_not_replayed","active_grants":0,
        "live_writes_permitted":false,"gate_kind":"test operational assertions, not a product restore/write-enable command","artifacts_retained":root});
    std::fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("T54_REPORT {}", root.join("report.json").display());
    Ok(())
}
