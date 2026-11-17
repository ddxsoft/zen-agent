use anyhow::{ensure,Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use sqlx::{sqlite::{SqliteConnectOptions,SqlitePoolOptions},Row};
use std::path::Path;
use zen_agent_adapters::{migrate_approval_authority_v0200,create_v0192_deauthorized_rollback_copy,SqliteRuntimeStateStore};

fn hash(p:&Path)->Result<String>{Ok(format!("{:x}",Sha256::digest(std::fs::read(p)?)))}
async fn pool(p:&Path)->Result<sqlx::SqlitePool>{Ok(SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(p).create_if_missing(true).foreign_keys(true)).await?)}
async fn close(p:sqlx::SqlitePool)->Result<()>{sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&p).await?;p.close().await;Ok(())}
async fn counts(p:&Path)->Result<Value>{
 let db=pool(p).await?;
 let sessions=sqlx::query("SELECT session_id,workspace_id,owner_id FROM sessions ORDER BY session_id").fetch_all(&db).await?.iter().map(|r|json!({"id":r.get::<String,_>("session_id"),"workspace":r.get::<String,_>("workspace_id"),"owner":r.get::<String,_>("owner_id")})).collect::<Vec<_>>();
 let active:i64=sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests WHERE approval_state IN ('PENDING','APPROVED') OR mcp_mutation!=0 OR mcp_approval_binding_digest IS NOT NULL OR mcp_approval_expires_at IS NOT NULL").fetch_one(&db).await?;
 let remembered:i64=sqlx::query_scalar("SELECT COUNT(*) FROM remembered_approval_decisions").fetch_one(&db).await?;
 let tasks:i64=sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE input_text='secret-free migration fixture'").fetch_one(&db).await?;
 let audit=sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM legacy_remembered_approval_audit_v1").fetch_one(&db).await.ok();
 let grants=sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM approval_grants_v1").fetch_one(&db).await.ok();
 close(db).await?;Ok(json!({"sessions":sessions,"active_legacy_requests":active,"remembered":remembered,"history_tasks":tasks,"inactive_audit":audit,"grants":grants}))
}
fn main()->Result<()>{tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(observe())}
async fn observe()->Result<()>{
 let temp=tempfile::tempdir()?;let source=temp.path().join("legacy.sqlite3");
 let fixture_path="crates/zen-agent-adapters/tests/fixtures/v0192-approval-store.sql";
 let fixture=std::fs::read_to_string(fixture_path)?;
 let db=pool(&source).await?;sqlx::raw_sql(&fixture).execute(&db).await?;close(db).await?;
 let original=temp.path().join("before-ownership.sqlite3");std::fs::copy(&source,&original)?;
 let before_hash=hash(&original)?;ensure!(hash(&source)?==before_hash);
 let team_before=SqliteRuntimeStateStore::prepare_session_ownership(&source,false).await.unwrap_err().to_string();
 ensure!(team_before.contains("team.migration_required"));
 let prepared=SqliteRuntimeStateStore::prepare_session_ownership(&source,true).await?;
 let prepared_repeat=SqliteRuntimeStateStore::prepare_session_ownership(&source,true).await?;
 let before=counts(&source).await?;
 let prepared_snapshot=temp.path().join("prepared-snapshot.sqlite3");std::fs::copy(&source,&prepared_snapshot)?;
 let prepared_hash=hash(&prepared_snapshot)?;
 let migration=migrate_approval_authority_v0200(&source).await?;
 let after=counts(&migration.database_path).await?;
 let epoch_before=std::fs::read(source.join("epoch-v0200.json"))?;
 let repeat=migrate_approval_authority_v0200(&source).await?;
 let epoch_unchanged=epoch_before==std::fs::read(source.join("epoch-v0200.json"))?;
 let backup=migration.backup_path.as_ref().ok_or_else(||anyhow::anyhow!("missing legacy backup"))?;
 let backup_matches=hash(backup)?==prepared_hash;
 let rollback=temp.path().join("deauthorized-rollback.sqlite3");
 create_v0192_deauthorized_rollback_copy(backup,&rollback).await?;
 let rollback_state=counts(&rollback).await?;
 let overwrite_refused=create_v0192_deauthorized_rollback_copy(backup,&rollback).await.is_err();
 let restored=temp.path().join("restored.sqlite3");std::fs::copy(&original,&restored)?;
 ensure!(hash(&restored)?==before_hash);
 SqliteRuntimeStateStore::prepare_session_ownership(&restored,true).await?;
 let restored_outcome=migrate_approval_authority_v0200(&restored).await?;
 let restored_state=counts(&restored_outcome.database_path).await?;
 let team_after=SqliteRuntimeStateStore::prepare_session_ownership(&source,false).await.unwrap_err().to_string();
 ensure!(prepared==1 && prepared_repeat==0 && epoch_unchanged && backup_matches && overwrite_refused);
 for state in [&after,&rollback_state,&restored_state]{ensure!(state["active_legacy_requests"]==0 && state["remembered"]==0 && state["history_tasks"]==1);}
 ensure!(after["inactive_audit"]==2 && after["grants"]==0 && restored_state["inactive_audit"]==2);
 let record=json!({"evidence_level":"public_api_composition_existing_synthetic_v0192_fixture_closed_backup_not_crash_or_old_binary", "fixture":fixture_path,"fixture_sha256":format!("{:x}",Sha256::digest(fixture.as_bytes())),"before_ownership_sha256":before_hash,"prepared_snapshot_sha256":prepared_hash,"local_prepared":prepared,"local_repeat":prepared_repeat,"team_before_error":team_before,"team_after_error":team_after,"before":before,"migration_kind":format!("{:?}",migration.kind),"after":after,"repeat_kind":format!("{:?}",repeat.kind),"epoch_unchanged":epoch_unchanged,"migration_backup_matches_prepared":backup_matches,"rollback":rollback_state,"rollback_overwrite_refused":overwrite_refused,"restored":restored_state,"limitations":"No historical binary, approved version floor, OS interruption or future schema; fixture history is tasks, not runtime_events"});
 let exe=std::env::current_exe()?;let id=exe.file_stem().unwrap().to_string_lossy();
 let output=format!("docs/plans/v0.24.0/evidence/m0/logs/{id}-data.json");
 std::fs::write(&output,serde_json::to_vec_pretty(&record)?)?;println!("{}",json!({"output":output,"migration_kind":record["migration_kind"],"repeat_kind":record["repeat_kind"],"backup_matches":backup_matches,"epoch_unchanged":epoch_unchanged,"active_after":after["active_legacy_requests"]}));Ok(())
}
