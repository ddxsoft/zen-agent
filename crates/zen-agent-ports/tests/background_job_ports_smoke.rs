use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    BackgroundJobExecutionRecord, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, SchedulerClaim, SchedulerExecutionState, SchedulerFailureClass,
    SchedulerMutationOutcome, SchedulerRetryDisposition, SchedulerWorkKind, SessionId, TaskId,
};
use zen_agent_ports::{
    BackgroundJobClaimRequest, BackgroundJobCompletionRequest, BackgroundJobFailureRequest,
    BackgroundJobLeaseRenewRequest, BackgroundJobRecoveryRequest, BackgroundJobRecoverySummary,
    BackgroundJobStorePort, ClaimedBackgroundJob,
};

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

    async fn get_background_job_execution(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobExecutionRecord>> {
        Ok(Some(make_execution_record(background_job_id.clone())))
    }

    async fn claim_due_background_jobs(
        &self,
        request: BackgroundJobClaimRequest,
    ) -> Result<Vec<ClaimedBackgroundJob>> {
        let job_id = BackgroundJobId(Uuid::nil());
        let execution = make_execution_record(job_id.clone());
        Ok(vec![ClaimedBackgroundJob {
            job: make_background_job_record(job_id),
            claim: SchedulerClaim {
                work_kind: SchedulerWorkKind::BackgroundJob,
                work_id: Uuid::nil().to_string(),
                holder_id: request.holder_id,
                attempt_no: 1,
                lease_expires_at: request.now + request.lease_ttl,
                fencing_token: 1,
            },
            execution,
        }])
    }

    async fn begin_background_job_execution(
        &self,
        _claim: SchedulerClaim,
        _now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome> {
        Ok(SchedulerMutationOutcome::Applied)
    }

    async fn renew_background_job_lease(
        &self,
        _request: BackgroundJobLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome> {
        Ok(SchedulerMutationOutcome::Applied)
    }

    async fn complete_background_job(
        &self,
        _request: BackgroundJobCompletionRequest,
    ) -> Result<SchedulerMutationOutcome> {
        Ok(SchedulerMutationOutcome::Applied)
    }

    async fn fail_background_job(
        &self,
        _request: BackgroundJobFailureRequest,
    ) -> Result<SchedulerMutationOutcome> {
        Ok(SchedulerMutationOutcome::Applied)
    }

    async fn recover_expired_background_jobs(
        &self,
        _request: BackgroundJobRecoveryRequest,
    ) -> Result<BackgroundJobRecoverySummary> {
        Ok(BackgroundJobRecoverySummary::default())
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

    let now = OffsetDateTime::UNIX_EPOCH;
    let claimed = store.claim_due_background_jobs(claim_request(now)).await?;
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].claim.work_kind, SchedulerWorkKind::BackgroundJob);
    assert_eq!(claimed[0].execution.max_attempts, 3);
    assert_eq!(
        store
            .begin_background_job_execution(claimed[0].claim.clone(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                claim: claimed[0].claim.clone(),
                now,
                renewed_until: now + Duration::seconds(30),
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .complete_background_job(BackgroundJobCompletionRequest {
                claim: claimed[0].claim.clone(),
                completed_at: now,
                output_json: "{}".to_owned(),
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .fail_background_job(BackgroundJobFailureRequest {
                claim: claimed[0].claim.clone(),
                failed_at: now,
                error_code: "scheduler.test".to_owned(),
                sanitized_error: "test".to_owned(),
                failure_class: SchedulerFailureClass::PermanentInput,
                retry_disposition: SchedulerRetryDisposition::DeadLettered,
                next_attempt_at: None,
                recovery_note: None,
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .recover_expired_background_jobs(BackgroundJobRecoveryRequest { now, limit: 4 })
            .await?,
        BackgroundJobRecoverySummary::default()
    );
    assert_eq!(
        store
            .get_background_job_execution(&job_id)
            .await?
            .expect("execution projection")
            .attempt_count,
        1
    );
    Ok(())
}

fn claim_request(now: OffsetDateTime) -> BackgroundJobClaimRequest {
    BackgroundJobClaimRequest {
        holder_id: "worker-a".to_owned(),
        due_before: now,
        now,
        limit: 4,
        max_attempts: 3,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    }
}

fn make_execution_record(background_job_id: BackgroundJobId) -> BackgroundJobExecutionRecord {
    BackgroundJobExecutionRecord {
        background_job_id,
        execution_state: SchedulerExecutionState::Claimed,
        attempt_count: 1,
        max_attempts: 3,
        next_attempt_at: None,
        claimed_by: Some("worker-a".to_owned()),
        lease_expires_at: Some(OffsetDateTime::UNIX_EPOCH + Duration::seconds(30)),
        last_heartbeat_at: Some(OffsetDateTime::UNIX_EPOCH),
        fencing_token: 1,
        execution_timeout_at: Some(OffsetDateTime::UNIX_EPOCH + Duration::minutes(5)),
        last_error_code: None,
        failure_class: None,
        dead_lettered_at: None,
        recovery_note: None,
    }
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
