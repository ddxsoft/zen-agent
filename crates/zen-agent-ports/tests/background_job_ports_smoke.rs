use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, SessionId, TaskId,
};
use zen_agent_ports::BackgroundJobStorePort;

struct NoopBackgroundJobStore;

#[async_trait]
impl BackgroundJobStorePort for NoopBackgroundJobStore {
    async fn create_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        Ok(job)
    }

    async fn get_background_job(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobRecord>> {
        Ok(Some(make_background_job_record(background_job_id.clone())))
    }

    async fn update_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        Ok(job)
    }

    async fn list_task_background_jobs(
        &self,
        task_id: &TaskId,
    ) -> Result<Vec<BackgroundJobRecord>> {
        Ok(vec![make_background_job_record(BackgroundJobId(
            Uuid::from_u128(task_id.0.as_u128() + 1),
        ))])
    }

    async fn list_runnable_background_jobs(
        &self,
        _now: OffsetDateTime,
        _limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>> {
        Ok(vec![make_background_job_record(BackgroundJobId(
            Uuid::nil(),
        ))])
    }

    async fn list_active_background_jobs_for_session_by_type(
        &self,
        session_id: &SessionId,
        job_type: &str,
        _limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>> {
        Ok(vec![BackgroundJobRecord {
            session_id: session_id.clone(),
            job_type: job_type.to_owned(),
            ..make_background_job_record(BackgroundJobId(Uuid::from_u128(11)))
        }])
    }

    async fn get_latest_background_job_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<BackgroundJobRecord>> {
        Ok(Some(BackgroundJobRecord {
            session_id: session_id.clone(),
            ..make_background_job_record(BackgroundJobId(Uuid::from_u128(
                session_id.0.as_u128() + 2,
            )))
        }))
    }
}

#[tokio::test]
async fn background_job_ports_smoke() -> Result<()> {
    let store = NoopBackgroundJobStore;
    let job_id = BackgroundJobId(Uuid::nil());
    let session_id = SessionId(Uuid::from_u128(7));
    let task_id = TaskId(Uuid::from_u128(9));

    let job = store
        .get_background_job(&job_id)
        .await?
        .expect("job snapshot should exist");
    let latest = store
        .get_latest_background_job_for_session(&session_id)
        .await?
        .expect("latest session job should exist");
    let task_jobs = store.list_task_background_jobs(&task_id).await?;
    let runnable = store
        .list_runnable_background_jobs(OffsetDateTime::UNIX_EPOCH, 10)
        .await?;
    let active = store
        .list_active_background_jobs_for_session_by_type(
            &session_id,
            "memory_deposition.threshold_check",
            4,
        )
        .await?;

    assert_eq!(job.background_job_id, job_id);
    assert_eq!(job.lifecycle_state, BackgroundJobLifecycleState::Pending);
    assert_eq!(latest.session_id, session_id);
    assert_eq!(task_jobs.len(), 1);
    assert_eq!(runnable.len(), 1);
    assert_eq!(runnable[0].job_type, "background:echo");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].session_id, session_id);
    assert_eq!(active[0].job_type, "memory_deposition.threshold_check");
    Ok(())
}

fn make_background_job_record(background_job_id: BackgroundJobId) -> BackgroundJobRecord {
    BackgroundJobRecord {
        background_job_id,
        task_id: TaskId(Uuid::from_u128(9)),
        session_id: SessionId(Uuid::from_u128(7)),
        job_type: "background:echo".to_owned(),
        payload_json: r#"{"text":"hello world"}"#.to_owned(),
        due_at: OffsetDateTime::UNIX_EPOCH,
        lifecycle_state: BackgroundJobLifecycleState::Pending,
        output_json: None,
        last_error: None,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
        started_at: None,
        finished_at: None,
    }
}
