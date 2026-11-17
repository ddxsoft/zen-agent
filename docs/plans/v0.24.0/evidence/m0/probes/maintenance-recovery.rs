//! Isolated maintenance state observation, with deliberately malformed input.
use anyhow::Result;
use serde_json::{json,Value};
use time::{Duration,OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::MaintenanceJobRecord;
use zen_agent_ports::MaintenanceJobStorePort;
fn snapshot(job:&MaintenanceJobRecord)->Value{
    json!({"id":job.maintenance_job_id.0.to_string(),"type":job.job_type,
        "state":job.lifecycle_state.as_str(),"last_error":job.last_error,
        "output_json":job.output_json,"started":job.started_at.is_some(),"finished":job.finished_at.is_some()})
}
fn outcome(result:Result<usize>)->Value{
    match result{Ok(count)=>json!({"completed_count":count}),Err(e)=>json!({"error":e.to_string()})}
}
fn main()->Result<()>{
    std::thread::Builder::new().name("m0-maintenance-observer".into()).stack_size(16*1024*1024)
        .spawn(||->Result<()>{let rt=tokio::runtime::Builder::new_multi_thread().enable_all()
            .thread_stack_size(16*1024*1024).build()?;rt.block_on(Box::pin(observe()))})?
        .join().map_err(|_|anyhow::anyhow!("observer thread panicked"))?
}
async fn observe()->Result<()>{
    let dir=tempfile::tempdir()?;
    let url=format!("sqlite://{}",dir.path().join("maintenance.db").display()).replace('\\',"/");
    let store=SqliteRuntimeStateStore::connect(&url).await?;
    let now=OffsetDateTime::now_utc();
    let malformed=store.create_maintenance_job(MaintenanceJobRecord::pending(
        "memory_fts.backfill".into(),"{malformed".into(),now-Duration::seconds(2))).await?;
    let unknown=store.create_maintenance_job(MaintenanceJobRecord::pending(
        "m0.unknown.kind".into(),"{}".into(),now-Duration::seconds(1))).await?;
    let tick_time=now+Duration::seconds(60);
    let first=outcome(store.run_due_maintenance_jobs_once(tick_time).await);
    let malformed_after_first=store.get_maintenance_job(&malformed.maintenance_job_id).await?.unwrap();
    let unknown_after_first=store.get_maintenance_job(&unknown.maintenance_job_id).await?.unwrap();
    let second=outcome(store.run_due_maintenance_jobs_once(tick_time).await);
    let unknown_after_second=store.get_maintenance_job(&unknown.maintenance_job_id).await?.unwrap();
    drop(store);
    let reopened=SqliteRuntimeStateStore::connect(&url).await?;
    let restart=outcome(reopened.run_due_maintenance_jobs_once(tick_time+Duration::seconds(60)).await);
    let after_restart=reopened.get_maintenance_job(&malformed.maintenance_job_id).await?.unwrap();
    let record=json!({"evidence_level":"actual_sqlite_manual_maintenance_helper_not_production_worker",
        "malformed_input":"{malformed","first_tick":first,"malformed_after_first":snapshot(&malformed_after_first),
        "unknown_after_first":snapshot(&unknown_after_first),"second_tick":second,
        "unknown_after_second":snapshot(&unknown_after_second),"restart_tick":restart,
        "malformed_after_restart":snapshot(&after_restart),
        "limitations":"simulated malformed input and reopen, not process crash; EXECUTING side-effect jobs are separate"});
    let stem=std::env::current_exe()?.file_stem().unwrap().to_string_lossy().into_owned();
    let output=format!("docs/plans/v0.24.0/evidence/m0/logs/{stem}-data.json");
    std::fs::write(&output,serde_json::to_vec_pretty(&record)?)?;
    println!("{}",json!({"output":output,"first_tick":record["first_tick"],
        "state_after_first":record["malformed_after_first"]["state"],
        "state_after_restart":record["malformed_after_restart"]["state"],
        "unknown_type_state":record["unknown_after_second"]["state"]}));
    Ok(())
}
