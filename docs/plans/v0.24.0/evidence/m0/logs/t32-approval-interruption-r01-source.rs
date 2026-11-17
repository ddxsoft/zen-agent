use anyhow::{ensure,Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use sqlx::sqlite::{SqliteConnectOptions,SqlitePoolOptions};
use std::{path::Path,process::{Command,Stdio},time::{Duration,Instant}};
use zen_agent_adapters::{migrate_approval_authority_v0200,SqliteRuntimeStateStore};
fn main()->Result<()>{tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(observe())}
async fn observe()->Result<()>{
 let args=std::env::args().collect::<Vec<_>>();
 if args.get(1).map(String::as_str)==Some("--owned-migration-child") {migrate_approval_authority_v0200(Path::new(&args[2])).await?;return Ok(())}
 let dir=tempfile::tempdir()?;let path=dir.path().join("interrupted.sqlite3");
 let fixture=std::fs::read_to_string("crates/zen-agent-adapters/tests/fixtures/v0192-approval-store.sql")?;
 let pool=SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(&path).create_if_missing(true)).await?;
 sqlx::raw_sql(&fixture).execute(&pool).await?;sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&pool).await?;pool.close().await;
 SqliteRuntimeStateStore::prepare_session_ownership(&path,true).await?;
 let pool=SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(&path)).await?;
 sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&pool).await?;pool.close().await;
 let before=std::fs::read(&path)?;let original_hash=format!("{:x}",Sha256::digest(&before));
 // The child is ours; no user or service process is signalled.
 let exe=std::env::current_exe()?;
 let mut child=Command::new(&exe).arg("--owned-migration-child").arg(&path).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
 let marker=path.with_file_name("interrupted.sqlite3.v0200-migration.json");
 let start=Instant::now();let mut observed=Value::Null;let mut killed=false;
 while start.elapsed()<Duration::from_secs(15) {
  if let Ok(bytes)=std::fs::read(&marker) {if let Ok(value)=serde_json::from_slice::<Value>(&bytes) {
   observed=value;
   if observed["phase"]=="BACKUP_VERIFIED" {child.kill()?;killed=true;break}
  }}
  if child.try_wait()?.is_some(){break}
  std::thread::sleep(Duration::from_millis(1));
 }
 if child.try_wait()?.is_none() {child.kill()?;}
 let status=child.wait()?;
 let marker_after_kill=std::fs::read(&marker).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok());
 let resumed=migrate_approval_authority_v0200(&path).await?;
 let repeat=migrate_approval_authority_v0200(&path).await?;
 let backup=path.with_file_name("interrupted.sqlite3.v0192-backup");
 let backup_hash=format!("{:x}",Sha256::digest(std::fs::read(&backup)?));
 let pool=SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(&resumed.database_path)).await?;
 let active:i64=sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests WHERE approval_state IN ('PENDING','APPROVED') OR mcp_mutation!=0 OR mcp_approval_binding_digest IS NOT NULL").fetch_one(&pool).await?;
 let remembered:i64=sqlx::query_scalar("SELECT COUNT(*) FROM remembered_approval_decisions").fetch_one(&pool).await?;
 let audit:i64=sqlx::query_scalar("SELECT COUNT(*) FROM legacy_remembered_approval_audit_v1").fetch_one(&pool).await?;
 let history:i64=sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE input_text='secret-free migration fixture'").fetch_one(&pool).await?;
 pool.close().await;
 let record=json!({"evidence_level":"owned_windows_child_public_existing_migration_synthetic_prepared_fixture","kill_requested_after_observed_backup_verified":killed,"last_marker_before_kill":observed,"marker_after_child_exit":marker_after_kill,"child_exit":status.code(),"source_sha256":original_hash,"backup_sha256":backup_hash,"backup_matches":backup_hash==original_hash,"resume_kind":format!("{:?}",resumed.kind),"repeat_kind":format!("{:?}",repeat.kind),"active_requests":active,"remembered":remembered,"inactive_audit":audit,"history_tasks":history,"limitations":"Marker sampled before kill may advance; one interruption, not all 10 private fault points; no historical binary, approved version floor or future migration proof"});
 let id=exe.file_stem().unwrap().to_string_lossy();let output=format!("docs/plans/v0.24.0/evidence/m0/logs/{id}-data.json");std::fs::write(&output,serde_json::to_vec_pretty(&record)?)?;
 println!("{}",record);ensure!(killed && backup_hash==original_hash && active==0 && remembered==0 && audit==2 && history==1,"interruption assertion incomplete; keep actual data");Ok(())
}
