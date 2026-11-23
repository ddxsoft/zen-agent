use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    BackgroundJobExecutionRecord, BackgroundJobId, BackgroundJobRecord, SchedulerClaim,
    SchedulerFailureClass, SchedulerMutationOutcome, SchedulerRetryDisposition, SessionId, TaskId,
    TaskLifecycleState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobClaimRequest {
    pub holder_id: String,
    /// Latest due time eligible in this tick.
    pub due_before: OffsetDateTime,
    /// Time of this claim, used for its lease and execution deadline.
    pub now: OffsetDateTime,
    pub limit: usize,
    pub max_attempts: u32,
    pub lease_ttl: Duration,
    pub execution_timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedBackgroundJob {
    pub job: BackgroundJobRecord,
    pub claim: SchedulerClaim,
    pub execution: BackgroundJobExecutionRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobLeaseRenewRequest {
    pub claim: SchedulerClaim,
    pub now: OffsetDateTime,
    pub renewed_until: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobCompletionRequest {
    pub claim: SchedulerClaim,
    pub completed_at: OffsetDateTime,
    pub output_json: String,
}

/// User-visible changes committed only by the holder of the terminal job write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobPublication {
    pub task_state: Option<TaskLifecycleState>,
    pub assistant_text: Option<String>,
    pub audit_output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobFailureRequest {
    pub claim: SchedulerClaim,
    pub failed_at: OffsetDateTime,
    pub error_code: String,
    pub sanitized_error: String,
    pub failure_class: SchedulerFailureClass,
    pub retry_disposition: SchedulerRetryDisposition,
    pub next_attempt_at: Option<OffsetDateTime>,
    pub recovery_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobRecoveryRequest {
    pub now: OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BackgroundJobRecoverySummary {
    pub retry_scheduled_count: usize,
    pub recovery_required_count: usize,
    pub dead_lettered_count: usize,
}

#[async_trait]
pub trait BackgroundJobStorePort: Send + Sync {
    async fn create_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord>;

    async fn get_background_job(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobRecord>>;

    async fn get_background_job_execution(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobExecutionRecord>>;

    async fn claim_due_background_jobs(
        &self,
        request: BackgroundJobClaimRequest,
    ) -> Result<Vec<ClaimedBackgroundJob>>;

    async fn begin_background_job_execution(
        &self,
        claim: SchedulerClaim,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome>;

    async fn renew_background_job_lease(
        &self,
        request: BackgroundJobLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome>;

    async fn complete_background_job(
        &self,
        request: BackgroundJobCompletionRequest,
    ) -> Result<SchedulerMutationOutcome>;

    async fn complete_background_job_with_publication(
        &self,
        _request: BackgroundJobCompletionRequest,
        _publication: BackgroundJobPublication,
    ) -> Result<SchedulerMutationOutcome> {
        anyhow::bail!("atomic background job publication is not supported")
    }

    async fn fail_background_job(
        &self,
        request: BackgroundJobFailureRequest,
    ) -> Result<SchedulerMutationOutcome>;

    async fn fail_background_job_with_publication(
        &self,
        _request: BackgroundJobFailureRequest,
        _publication: BackgroundJobPublication,
    ) -> Result<SchedulerMutationOutcome> {
        anyhow::bail!("atomic background job publication is not supported")
    }

    async fn recover_expired_background_jobs(
        &self,
        request: BackgroundJobRecoveryRequest,
    ) -> Result<BackgroundJobRecoverySummary>;

    async fn update_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord>;

    async fn list_task_background_jobs(&self, task_id: &TaskId)
        -> Result<Vec<BackgroundJobRecord>>;

    async fn list_runnable_background_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>>;

    async fn list_active_background_jobs_for_session_by_type(
        &self,
        session_id: &SessionId,
        job_type: &str,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>>;

    async fn get_latest_background_job_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<BackgroundJobRecord>>;
}
