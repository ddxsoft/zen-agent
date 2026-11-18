use anyhow::{ensure,Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use sqlx::{sqlite::{SqliteConnectOptions,SqlitePoolOptions},Row,SqlitePool};
use std::{path::Path,process::{Child,Command,Stdio},time::{Duration as StdDuration,Instant}};
use time::{Duration,OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{migrate_approval_authority_v0200,SqliteRuntimeStateStore,mobile_access::sqlite::SqliteAccessStore};
use zen_agent_domain::*;
use zen_agent_domain::mobile_access::{OwnerKey,ToolBinding,VerifiedToolResult};
use zen_agent_ports::{MemoryStorePort,SessionStorePort,TaskStorePort,TeamIdentityStorePort,TeamLoginStorePort,BackgroundJobStorePort,BackgroundJobClaimRequest,BackgroundJobRecoveryRequest};
use zen_agent_ports::mobile_access::AccessStorePort;

const BASE:&str="5c72a0ec9e6f54302b139c78f4a7cc63bb047133";
const DB:&str="runtime-v0200.sqlite3";
const EPOCH:&str="epoch-v0200.json";
const TOKEN_HASH:&str="m0-only-synthetic-token-hash";
fn hash(p:&Path)->Result<String>{Ok(format!("{:x}",Sha256::digest(std::fs::read(p)?)))}
fn ttl()->Result<ApprovalTtlPolicy>{ApprovalTtlPolicy::new(600,28800,86400)}
async fn pool(p:&Path)->Result<SqlitePool>{Ok(SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(p).foreign_keys(true).create_if_missing(false)).await?)}
async fn checkpoint(p:&SqlitePool)->Result<()>{let row=sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").fetch_one(p).await?;ensure!(row.get::<i64,_>(0)==0,"busy backup writer");Ok(())}
fn copy_new(from:&Path,to:&Path)->Result<()>{ensure!(!to.exists(),"destination already exists");std::fs::create_dir_all(to.parent().unwrap())?;std::fs::copy(from,to)?;Ok(())}
fn session(owner:UserId,dir:&Path)->SessionRecord{let now=OffsetDateTime::now_utc();SessionRecord{owner_id:owner,project_id:None,repository_binding_id:None,repository_binding_version:None,base_sha:None,head_branch:None,session_id:SessionId(Uuid::new_v4()),workspace_id:"m0-recovery".into(),authorization_root:dir.into(),working_directory:dir.into(),lifecycle_state:SessionLifecycleState::Idle,created_at:now,updated_at:now}}
fn binding()->Result<ToolBinding>{Ok(serde_json::from_value(json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":{"path":"schema.json","pointer":"/input","sha256":"0".repeat(64)},"output_schema":{"path":"schema.json","pointer":"/output","sha256":"1".repeat(64)},"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536}))?)}
fn verified()->VerifiedToolResult{VerifiedToolResult{payload:json!({"text":"synthetic immutable data"}),schema_digest:"1".repeat(64),binding_revision:"v1".into(),mcp_bytes:100,executor_bytes:200}}
async fn snapshot(from:&Path,to:&Path)->Result<Value>{
 ensure!(!to.exists());std::fs::create_dir_all(to.join("authority"))?;
 for relative in [format!("authority/{DB}"),"access.sqlite3".into()] {
  let p=pool(&from.join(&relative)).await?;checkpoint(&p).await?;
  sqlx::query("VACUUM main INTO ?1").bind(to.join(&relative).to_string_lossy().as_ref()).execute(&p).await?;
  p.close().await;
 }
 for relative in [format!("authority/{EPOCH}"),"artifact.txt".into(),"channel-checkpoint.json".into()] {copy_new(&from.join(&relative),&to.join(&relative))?;}
 let mut files=Vec::new();
 for relative in [format!("authority/{DB}"),format!("authority/{EPOCH}"),"access.sqlite3".into(),"artifact.txt".into(),"channel-checkpoint.json".into()] {
  files.push(json!({"path":relative,"sha256":hash(&to.join(&relative))?,"bytes":std::fs::metadata(to.join(&relative))?.len()}));
 }
 let manifest=json!({"baseline_commit":BASE,"method":"all owned writers stopped; checkpoint busy=0; VACUUM INTO for both databases; exact epoch/artifact/checkpoint copy","files":files});
 std::fs::write(to.join("manifest.json"),serde_json::to_vec_pretty(&manifest)?)?;Ok(manifest)
}
fn restore(snapshot:&Path,to:&Path,manifest:&Value)->Result<()>{
 ensure!(!to.exists(),"restore never overwrites a live profile");
 for f in manifest["files"].as_array().unwrap(){let rel=f["path"].as_str().unwrap();ensure!(hash(&snapshot.join(rel))?==f["sha256"].as_str().unwrap());copy_new(&snapshot.join(rel),&to.join(rel))?;ensure!(hash(&to.join(rel))?==f["sha256"].as_str().unwrap());}Ok(())
}
struct OwnedChild(Child);
impl Drop for OwnedChild{fn drop(&mut self){if self.0.try_wait().ok().flatten().is_none(){let _=self.0.kill();}let _=self.0.wait();}}
async fn child_transaction(args:&[String])->Result<()>{
 let p=pool(Path::new(&args[2])).await?;let mut tx=p.begin().await?;
 let n=sqlx::query("UPDATE memories SET content='UNCOMMITTED_M0_SENTINEL' WHERE memory_id=?").bind(&args[4]).execute(&mut *tx).await?.rows_affected();ensure!(n==1);
 std::fs::write(&args[3],b"transaction-written-not-committed")?;
 std::thread::sleep(StdDuration::from_secs(30));tx.rollback().await?;p.close().await;Ok(())
}
fn main()->Result<()>{tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(observe())}
async fn observe()->Result<()>{
 let args=std::env::args().collect::<Vec<_>>();if args.get(1).map(String::as_str)==Some("--owned-uncommitted-writer"){return child_transaction(&args).await}
 let exe=std::env::current_exe()?;let id=exe.file_stem().unwrap().to_string_lossy().into_owned();
 let root=std::env::current_dir()?.join("target/v024-m0/win10-x64-rust1991/recovery-drills").join(format!("{id}-{}",Uuid::new_v4()));std::fs::create_dir_all(&root)?;
 let live=root.join("live");std::fs::create_dir_all(&live)?;
 let fresh=migrate_approval_authority_v0200(&live.join("authority")).await?;ensure!(fresh.kind==zen_agent_adapters::ApprovalMigrationKind::FreshInstall);
 let store=SqliteRuntimeStateStore::connect_v0200_fenced(&live.join("authority"),ttl()?).await?;
 let user=TeamUser{user_id:UserId(Uuid::new_v4()),display_name:"Synthetic recovery owner".into(),org_role:OrgRole::Member,enabled:true};store.create_user(&user).await?;
 let p=pool(&live.join("authority").join(DB)).await?;
 sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,name,is_default,created_at,updated_at) VALUES('m0-recovery',?,'M0 recovery',1,datetime('now'),datetime('now'))").bind(user.user_id.0.to_string()).execute(&p).await?;
 sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'synthetic','cli',9999999999)").bind(TOKEN_HASH).bind(user.user_id.0.to_string()).execute(&p).await?;p.close().await;
 let first_session=store.create_session(session(user.user_id.clone(),&live)).await?;
 let now=OffsetDateTime::now_utc();
 let task=TaskRecord{task_id:TaskId(Uuid::new_v4()),session_id:first_session.session_id.clone(),turn_id:String::new(),workspace_id:"m0-recovery".into(),input_text:"synthetic outcome unknown".into(),lifecycle_state:TaskLifecycleState::Planned,created_at:now,updated_at:now};store.create_task(task.clone()).await?;
 let job=BackgroundJobRecord{background_job_id:BackgroundJobId(Uuid::new_v4()),task_id:task.task_id.clone(),session_id:first_session.session_id.clone(),job_type:"m0.synthetic.unknown_effect".into(),payload_json:"{}".into(),due_at:now,lifecycle_state:BackgroundJobLifecycleState::Pending,output_json:None,last_error:None,created_at:now,updated_at:now,started_at:None,finished_at:None};store.create_background_job(job.clone()).await?;
 let claim=store.claim_due_background_jobs(BackgroundJobClaimRequest{holder_id:"owned-recovery-observer".into(),now:now+Duration::seconds(1),limit:1,max_attempts:3,lease_ttl:Duration::seconds(1),execution_timeout:Duration::seconds(1)}).await?.pop().ok_or_else(||anyhow::anyhow!("claim missing"))?;
 ensure!(store.begin_background_job_execution(claim.claim.clone(),now+Duration::seconds(1)).await?==SchedulerMutationOutcome::Applied);
 let memory1=store.create_memory_for_owner(&user.user_id,MemoryRecord::new_workspace("m0-recovery".into(),"baseline".into(),"COMMITTED_BEFORE_BACKUP".into(),now)).await?;
 ensure!(store.token_user(TOKEN_HASH,now.unix_timestamp()).await?==Some(user.user_id.clone()));drop(store);
 let access=SqliteAccessStore::connect(&live.join("access.sqlite3")).await?;let owner=OwnerKey::new("https://synthetic.invalid","m0-owner","m0-instance")?;
 let receipt1=access.commit_receipt(&owner,&binding()?,"before","digest-before",&verified()).await?;access.close().await;
 std::fs::write(live.join("artifact.txt"),b"COMMITTED_ARTIFACT_BEFORE")?;std::fs::write(live.join("channel-checkpoint.json"),b"{\"cursor\":\"before\"}")?;
 let backup=root.join("consistent-before");let backup_manifest=snapshot(&live,&backup).await?;
 // The only killed process is this observer's own child. No service PID is discovered or signalled.
 let ready=root.join("writer-ready");let mut child=OwnedChild(Command::new(&exe).arg("--owned-uncommitted-writer").arg(live.join("authority").join(DB)).arg(&ready).arg(memory1.memory_id.0.to_string()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?);
 let started=Instant::now();while !ready.exists()&&started.elapsed()<StdDuration::from_secs(10){ensure!(child.0.try_wait()?.is_none(),"writer exited before barrier");std::thread::sleep(StdDuration::from_millis(5));}
 ensure!(ready.exists(),"writer barrier timeout");child.0.kill()?;let interrupted_status=child.0.wait()?;
 let p=pool(&live.join("authority").join(DB)).await?;let committed:String=sqlx::query_scalar("SELECT content FROM memories WHERE memory_id=?").bind(memory1.memory_id.0.to_string()).fetch_one(&p).await?;let integrity:String=sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&p).await?;ensure!(committed=="COMMITTED_BEFORE_BACKUP"&&integrity=="ok");p.close().await;
 let store=SqliteRuntimeStateStore::connect_v0200_fenced(&live.join("authority"),ttl()?).await?;
 let memory2=store.create_memory_for_owner(&user.user_id,MemoryRecord::new_workspace("m0-recovery".into(),"post-backup".into(),"PRESERVE_POST_BACKUP_BODY".into(),now+Duration::seconds(2))).await?;
 let second_session=store.create_session(session(user.user_id.clone(),&live)).await?;
 store.revoke_token(TOKEN_HASH,(now+Duration::seconds(2)).unix_timestamp()).await?;ensure!(store.token_user(TOKEN_HASH,(now+Duration::seconds(3)).unix_timestamp()).await?.is_none());drop(store);
 let access=SqliteAccessStore::connect(&live.join("access.sqlite3")).await?;let receipt2=access.commit_receipt(&owner,&binding()?,"after","digest-after",&verified()).await?;access.close().await;
 std::fs::write(live.join("artifact.txt"),b"PRESERVE_POST_BACKUP_ARTIFACT")?;std::fs::write(live.join("channel-checkpoint.json"),b"{\"cursor\":\"after\"}")?;
 let preserved=root.join("preserved-post-backup");let preserved_manifest=snapshot(&live,&preserved).await?;
 let export=json!({"baseline_commit":BASE,"memory":memory2,"new_session_id":second_session.session_id.0,"immutable_access_receipt":receipt2,"revoked_token_hash":TOKEN_HASH,"job_outcome":"UNKNOWN_DO_NOT_REPLAY","complete_latest_snapshot":preserved_manifest});std::fs::write(preserved.join("post-backup-export.json"),serde_json::to_vec_pretty(&export)?)?;
 let restored=root.join("restored-new-path");restore(&backup,&restored,&backup_manifest)?;
 let before_repair=SqliteRuntimeStateStore::connect_v0200_fenced(&restored.join("authority"),ttl()?).await?;
 let p=pool(&restored.join("authority").join(DB)).await?;
 let missing_memory:i64=sqlx::query_scalar("SELECT COUNT(*) FROM memories WHERE memory_id=?").bind(memory2.memory_id.0.to_string()).fetch_one(&p).await?;p.close().await;
 let stale_token_valid=before_repair.token_user(TOKEN_HASH,now.unix_timestamp()).await?.is_some();
 let negative_gate_rejected=missing_memory==0&&stale_token_valid;ensure!(negative_gate_rejected,"negative recovery fixture not detected");
 // Replay only two explicitly listed pure-data records, not approvals, grants or effects.
 before_repair.create_memory_for_owner(&user.user_id,memory2.clone()).await?;before_repair.create_session(second_session.clone()).await?;
 before_repair.revoke_token(TOKEN_HASH,(now+Duration::seconds(2)).unix_timestamp()).await?;
 let recovered=before_repair.recover_expired_background_jobs(BackgroundJobRecoveryRequest{now:now+Duration::minutes(10),limit:10}).await?;
 let execution=before_repair.get_background_job_execution(&job.background_job_id).await?.ok_or_else(||anyhow::anyhow!("job disappeared"))?;
 let runnable=before_repair.list_runnable_background_jobs(now+Duration::minutes(10),100).await?;
 ensure!(execution.execution_state==SchedulerExecutionState::RecoveryRequired&&recovered.recovery_required_count==1&&!runnable.iter().any(|j|j.background_job_id==job.background_job_id));
 let revoked=before_repair.token_user(TOKEN_HASH,(now+Duration::seconds(3)).unix_timestamp()).await?.is_none();ensure!(revoked);drop(before_repair);
 // Import the preserved immutable receipt byte-for-byte with an explicit allowlist.
 let p=pool(&restored.join("access.sqlite3")).await?;sqlx::query("ATTACH DATABASE ? AS preserved").bind(preserved.join("access.sqlite3").to_string_lossy().as_ref()).execute(&p).await?;
 let imported=sqlx::query("INSERT INTO receipts(owner,id,binding_id,binding_revision,request_id,input_digest,kind,body,expires_at,retire_at) SELECT owner,id,binding_id,binding_revision,request_id,input_digest,kind,body,expires_at,retire_at FROM preserved.receipts WHERE id=?").bind(&receipt2.id).execute(&p).await?.rows_affected();ensure!(imported==1);sqlx::query("DETACH DATABASE preserved").execute(&p).await?;p.close().await;
 // Keep original and preserved snapshots untouched; only the new restore directory changes.
 for f in ["artifact.txt","channel-checkpoint.json"]{std::fs::copy(preserved.join(f),restored.join(f))?;ensure!(hash(&preserved.join(f))?==hash(&restored.join(f))?);}
 let access=SqliteAccessStore::connect(&restored.join("access.sqlite3")).await?;
 let restored_receipt1=access.get_receipt(&owner,&receipt1.id,OffsetDateTime::now_utc()).await?.ok_or_else(||anyhow::anyhow!("original receipt lost"))?;
 let restored_receipt2=access.get_receipt(&owner,&receipt2.id,OffsetDateTime::now_utc()).await?.ok_or_else(||anyhow::anyhow!("post-backup receipt lost"))?;
 ensure!(serde_json::to_value(&restored_receipt1)?==serde_json::to_value(&receipt1)?&&serde_json::to_value(&restored_receipt2)?==serde_json::to_value(&receipt2)?,"receipt bytes changed during restore");
 let other=OwnerKey::new("https://synthetic.invalid","other-owner","m0-instance")?;ensure!(access.get_receipt(&other,&receipt2.id,OffsetDateTime::now_utc()).await?.is_none());access.close().await;
 let p=pool(&restored.join("authority").join(DB)).await?;
 let memories:i64=sqlx::query_scalar("SELECT COUNT(*) FROM memories WHERE memory_id IN (?,?) AND owner_id=?").bind(memory1.memory_id.0.to_string()).bind(memory2.memory_id.0.to_string()).bind(user.user_id.0.to_string()).fetch_one(&p).await?;
 let sessions:i64=sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE session_id IN (?,?) AND owner_id=?").bind(first_session.session_id.0.to_string()).bind(second_session.session_id.0.to_string()).bind(user.user_id.0.to_string()).fetch_one(&p).await?;
 let body2:String=sqlx::query_scalar("SELECT content FROM memories WHERE memory_id=? AND owner_id=?").bind(memory2.memory_id.0.to_string()).bind(user.user_id.0.to_string()).fetch_one(&p).await?;
 let grants:i64=sqlx::query_scalar("SELECT COUNT(*) FROM approval_grants_v1 WHERE grant_state='ACTIVE'").fetch_one(&p).await?;let final_integrity:String=sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&p).await?;ensure!(memories==2&&sessions==2&&grants==0&&final_integrity=="ok"&&body2=="PRESERVE_POST_BACKUP_BODY");p.close().await;
 let epoch_before=hash(&backup.join("authority").join(EPOCH))?;let repeat=migrate_approval_authority_v0200(&restored.join("authority")).await?;let epoch_unchanged=hash(&restored.join("authority").join(EPOCH))?==epoch_before;ensure!(epoch_unchanged&&repeat.kind==zen_agent_adapters::ApprovalMigrationKind::AlreadyFenced);
 let service=std::env::current_dir()?.join("target/v024-m0/win10-x64-rust1991/default/debug/zen-agent-service.exe");
 let gate=Command::new(&service).arg("check-team-open-gate").arg("--database-url").arg(format!("sqlite://{}",restored.join("authority").to_string_lossy().replace('\\',"/"))).output()?;
 let gate_text=String::from_utf8_lossy(&gate.stdout);let gate_json:Value=serde_json::from_str(&gate_text)?;ensure!(gate.status.success()&&gate_json["data_ready"]==true,"current binary read gate rejected restored fixture");
 for (dir,manifest) in [(&backup,&backup_manifest),(&preserved,&preserved_manifest)]{for f in manifest["files"].as_array().unwrap(){ensure!(hash(&dir.join(f["path"].as_str().unwrap()))?==f["sha256"].as_str().unwrap(),"original snapshot changed");}}
 let result=json!({"baseline_commit":BASE,"evidence_level":"current_compiled_storage_libraries_actual_sqlite_owned_writer_interruption_and_actual_service_read_gate","artifacts_root":root,"fresh_kind":format!("{:?}",fresh.kind),"backup_manifest":backup_manifest,"preserved_manifest":preserved_manifest,"export_sha256":hash(&preserved.join("post-backup-export.json"))?,"writer_interrupted_after_uncommitted_barrier":true,"writer_exit":interrupted_status.code(),"uncommitted_write_rolled_back":true,"negative_recovery_gate_rejected":negative_gate_rejected,"pre_repair_token_would_be_valid":stale_token_valid,"post_backup_data_reconciled":{"memories":memories,"sessions":sessions,"receipt_original_ids_preserved":true,"other_owner_receipt_denied":true,"artifact_and_checkpoint_latest":true},"revocation_preserved":revoked,"unknown_effect_execution_state":format!("{:?}",execution.execution_state),"unknown_effect_excluded_from_runnable":true,"unknown_effect_executed_by_probe":false,"live_writes_permitted_after_restore":false,"write_gate_reason":"unknown effect requires manual disposition; no automatic replay","active_grants":grants,"epoch_unchanged":epoch_unchanged,"repeat_kind":format!("{:?}",repeat.kind),"service_executable":service,"service_executable_sha256":hash(&service)?,"service_gate_exit":gate.status.code(),"service_gate":gate_json,"snapshots_unchanged":true,"limitations":"Synthetic current-format fixture only; explicit scoped pure-data replay recipe, not a general production recovery utility; service read-only gate is not serve/shutdown or Docker/Unix/real-model validation; no historical/future-schema compatibility claim"});
 let output=format!("docs/plans/v0.24.0/evidence/m0/logs/{id}-data.json");std::fs::write(&output,serde_json::to_vec_pretty(&result)?)?;println!("{}",json!({"output":output,"fresh_kind":result["fresh_kind"],"negative_gate_rejected":negative_gate_rejected,"revocation_preserved":revoked,"memory_count":memories,"session_count":sessions,"unknown_effect_state":result["unknown_effect_execution_state"],"service_gate_exit":gate.status.code(),"write_gate_open":false}));Ok(())
}
