use crate::error::ClientError;
use serde::{Deserialize, Serialize};
use zen_agent_proto::control::{
    scheduler_control_client::SchedulerControlClient, ApplyRecoverStaleSchedulerWorkRequest,
    CancelSchedulerWorkRequest, GetSchedulerStatusRequest, InspectSchedulerWorkRequest,
    ListSchedulerQueueRequest, PreviewRecoverStaleSchedulerWorkRequest, RetrySchedulerWorkRequest,
    SchedulerExecutionStateValue, SchedulerHealthStateValue, SchedulerLeaseStateValue,
    SchedulerOperationResultValue, SchedulerRetryDispositionValue,
    SchedulerStatusSnapshot as ProtoSchedulerStatusSnapshot, SchedulerWorkerStateValue,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerHealth {
    Unspecified,
    Disabled,
    Healthy,
    Degraded,
    Stalled,
    RecoveryRequired,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerWorkerState {
    Unavailable,
    Unspecified,
    Disabled,
    Starting,
    Idle,
    Running,
    Throttled,
    Stopping,
    Stopped,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerExecutionState {
    Unspecified,
    Ready,
    Claimed,
    Executing,
    Succeeded,
    RetryScheduled,
    DeadLettered,
    RecoveryRequired,
    Canceled,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerLeaseState {
    Unspecified,
    None,
    Active,
    Expired,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerOperationResult {
    Unspecified,
    Applied,
    NotFound,
    InvalidState,
    StaleExpectation,
    PreviewExpired,
    UnsupportedKind,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerRetryDisposition {
    Unspecified,
    NoRetry,
    RetryScheduled,
    DeadLettered,
    RecoveryRequired,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerWorkRef {
    pub kind: String,
    pub work_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerHealthReason {
    pub code: String,
    pub worker_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerWorkerSnapshot {
    pub kind: String,
    pub state: SchedulerWorkerState,
    pub last_tick_at: Option<String>,
    pub last_success_at: Option<String>,
    pub last_heartbeat_at: Option<String>,
    pub last_error_code: Option<String>,
    pub last_duration_ms: Option<u64>,
    pub completed_tick_count: u64,
    pub failed_tick_count: u64,
    pub skipped_overlap_count: u64,
    pub throttle_multiplier: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerQueueMetrics {
    pub due_count: u64,
    pub running_count: u64,
    pub retry_scheduled_count: u64,
    pub recovery_required_count: u64,
    pub dead_lettered_count: u64,
    pub oldest_due_age_ms: Option<u64>,
    pub active_lease_count: u64,
    pub expired_lease_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerProcessMetrics {
    pub continued_count: u64,
    pub claimed_count: u64,
    pub executed_count: u64,
    pub failed_count: u64,
    pub retry_scheduled_count: u64,
    pub dead_lettered_count: u64,
    pub recovery_required_count: u64,
    pub stale_fence_count: u64,
    pub claim_conflict_count: u64,
    pub deduplicated_count: u64,
    pub skipped_overlap_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerStatus {
    pub observed_at: String,
    pub health: SchedulerHealth,
    pub health_reasons: Vec<SchedulerHealthReason>,
    pub enabled: bool,
    pub started_at: Option<String>,
    pub workers: Vec<SchedulerWorkerSnapshot>,
    pub queue: Option<SchedulerQueueMetrics>,
    pub process: Option<SchedulerProcessMetrics>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerQueueQuery {
    pub kind: Option<String>,
    pub execution_state: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerQueueItem {
    pub work: SchedulerWorkRef,
    pub execution_state: SchedulerExecutionState,
    pub business_state_code: String,
    pub action_state_code: Option<String>,
    pub effective_due_at: Option<String>,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub lease_state: SchedulerLeaseState,
    pub lease_expires_at: Option<String>,
    pub last_heartbeat_at: Option<String>,
    pub last_error_code: Option<String>,
    pub failure_class_code: Option<String>,
    pub recovery_note_code: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerWorkDetail {
    pub item: SchedulerQueueItem,
    pub safe_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerMutationRequest {
    pub work: SchedulerWorkRef,
    pub expected_state: String,
    pub expected_updated_at: String,
    pub operator_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerRecoveryPreview {
    pub preview_token: String,
    pub work: SchedulerWorkRef,
    pub expected_state: SchedulerExecutionState,
    pub expected_updated_at: String,
    pub recovery_reason_code: String,
    pub proposed_disposition: SchedulerRetryDisposition,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerOperation {
    pub result: SchedulerOperationResult,
    pub work: Option<SchedulerWorkDetail>,
}

pub async fn get_scheduler_status(endpoint: String) -> Result<SchedulerStatus, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .get_scheduler_status(GetSchedulerStatusRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .status
        .map(map_status_snapshot)
        .ok_or_else(|| missing_field("scheduler status missing"))
}

pub async fn list_scheduler_queue(
    endpoint: String,
    query: SchedulerQueueQuery,
) -> Result<Vec<SchedulerQueueItem>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .list_scheduler_queue(ListSchedulerQueueRequest {
            kind_code: non_empty_option(query.kind),
            execution_state: non_empty_option(query.execution_state)
                .map(|code| proto_execution_state(&code)),
            limit: bounded_limit(query.limit) as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.items.into_iter().map(map_queue_item).collect())
}

pub async fn inspect_scheduler_work(
    endpoint: String,
    work: SchedulerWorkRef,
) -> Result<SchedulerWorkDetail, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .inspect_scheduler_work(InspectSchedulerWorkRequest {
            work: Some(proto_work_ref(work)),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .work
        .map(map_work_detail)
        .ok_or_else(|| missing_field("scheduler work detail missing"))
}

pub async fn retry_scheduler_work(
    endpoint: String,
    request: SchedulerMutationRequest,
) -> Result<SchedulerOperation, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .retry_scheduler_work(RetrySchedulerWorkRequest {
            work: Some(proto_work_ref(request.work)),
            expected_state: Some(proto_execution_state(&request.expected_state)),
            expected_updated_at: request.expected_updated_at,
            operator_reason: request.operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .operation
        .map(map_operation)
        .ok_or_else(|| missing_field("scheduler retry operation missing"))
}

pub async fn cancel_scheduler_work(
    endpoint: String,
    request: SchedulerMutationRequest,
) -> Result<SchedulerOperation, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .cancel_scheduler_work(CancelSchedulerWorkRequest {
            work: Some(proto_work_ref(request.work)),
            expected_state: Some(proto_execution_state(&request.expected_state)),
            expected_updated_at: request.expected_updated_at,
            operator_reason: request.operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .operation
        .map(map_operation)
        .ok_or_else(|| missing_field("scheduler cancel operation missing"))
}

pub async fn preview_recover_stale_scheduler_work(
    endpoint: String,
    kind: Option<String>,
    limit: usize,
) -> Result<Vec<SchedulerRecoveryPreview>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .preview_recover_stale_scheduler_work(PreviewRecoverStaleSchedulerWorkRequest {
            kind_code: non_empty_option(kind),
            limit: bounded_limit(limit) as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .candidates
        .into_iter()
        .map(map_recovery_preview)
        .collect())
}

pub async fn apply_recover_stale_scheduler_work(
    endpoint: String,
    preview_token: String,
    operator_reason: String,
) -> Result<SchedulerOperation, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = SchedulerControlClient::new(channel);
    let reply = client
        .apply_recover_stale_scheduler_work(ApplyRecoverStaleSchedulerWorkRequest {
            preview_token,
            operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .operation
        .map(map_operation)
        .ok_or_else(|| missing_field("scheduler recovery operation missing"))
}

pub fn map_status_snapshot(proto: ProtoSchedulerStatusSnapshot) -> SchedulerStatus {
    SchedulerStatus {
        observed_at: proto.observed_at,
        health: proto
            .health
            .map(map_health_value)
            .unwrap_or_else(missing_health),
        health_reasons: proto
            .health_reasons
            .into_iter()
            .map(|reason| SchedulerHealthReason {
                code: reason.code,
                worker_kind: reason.worker_kind_code,
            })
            .collect(),
        enabled: proto.enabled,
        started_at: proto.started_at,
        workers: proto.workers.into_iter().map(map_worker).collect(),
        queue: proto.queue.map(|queue| SchedulerQueueMetrics {
            due_count: queue.due_count,
            running_count: queue.running_count,
            retry_scheduled_count: queue.retry_scheduled_count,
            recovery_required_count: queue.recovery_required_count,
            dead_lettered_count: queue.dead_lettered_count,
            oldest_due_age_ms: queue.oldest_due_age_ms,
            active_lease_count: queue.active_lease_count,
            expired_lease_count: queue.expired_lease_count,
        }),
        process: proto.process.map(|process| SchedulerProcessMetrics {
            continued_count: process.continued_count,
            claimed_count: process.claimed_count,
            executed_count: process.executed_count,
            failed_count: process.failed_count,
            retry_scheduled_count: process.retry_scheduled_count,
            dead_lettered_count: process.dead_lettered_count,
            recovery_required_count: process.recovery_required_count,
            stale_fence_count: process.stale_fence_count,
            claim_conflict_count: process.claim_conflict_count,
            deduplicated_count: process.deduplicated_count,
            skipped_overlap_count: process.skipped_overlap_count,
        }),
    }
}

pub fn map_health(value: i32, code: &str) -> SchedulerHealth {
    let label = enum_label(value, code, HEALTH_LABELS);
    match label.as_str() {
        "SCHEDULER_HEALTH_STATE_UNSPECIFIED" => SchedulerHealth::Unspecified,
        "SCHEDULER_HEALTH_STATE_DISABLED" => SchedulerHealth::Disabled,
        "SCHEDULER_HEALTH_STATE_HEALTHY" => SchedulerHealth::Healthy,
        "SCHEDULER_HEALTH_STATE_DEGRADED" => SchedulerHealth::Degraded,
        "SCHEDULER_HEALTH_STATE_STALLED" => SchedulerHealth::Stalled,
        "SCHEDULER_HEALTH_STATE_RECOVERY_REQUIRED" => SchedulerHealth::RecoveryRequired,
        _ => SchedulerHealth::Unknown(label),
    }
}

pub fn map_worker_state(value: i32, code: &str) -> SchedulerWorkerState {
    let label = enum_label(value, code, WORKER_LABELS);
    match label.as_str() {
        "SCHEDULER_WORKER_STATE_UNSPECIFIED" => SchedulerWorkerState::Unspecified,
        "SCHEDULER_WORKER_STATE_DISABLED" => SchedulerWorkerState::Disabled,
        "SCHEDULER_WORKER_STATE_UNAVAILABLE" => SchedulerWorkerState::Unavailable,
        "SCHEDULER_WORKER_STATE_STARTING" => SchedulerWorkerState::Starting,
        "SCHEDULER_WORKER_STATE_IDLE" => SchedulerWorkerState::Idle,
        "SCHEDULER_WORKER_STATE_RUNNING" => SchedulerWorkerState::Running,
        "SCHEDULER_WORKER_STATE_THROTTLED" => SchedulerWorkerState::Throttled,
        "SCHEDULER_WORKER_STATE_STOPPING" => SchedulerWorkerState::Stopping,
        "SCHEDULER_WORKER_STATE_STOPPED" => SchedulerWorkerState::Stopped,
        _ => SchedulerWorkerState::Unknown(label),
    }
}

pub fn map_execution_state(value: i32, code: &str) -> SchedulerExecutionState {
    let label = enum_label(value, code, EXECUTION_LABELS);
    match label.as_str() {
        "SCHEDULER_EXECUTION_STATE_UNSPECIFIED" => SchedulerExecutionState::Unspecified,
        "SCHEDULER_EXECUTION_STATE_READY" => SchedulerExecutionState::Ready,
        "SCHEDULER_EXECUTION_STATE_CLAIMED" => SchedulerExecutionState::Claimed,
        "SCHEDULER_EXECUTION_STATE_EXECUTING" => SchedulerExecutionState::Executing,
        "SCHEDULER_EXECUTION_STATE_SUCCEEDED" => SchedulerExecutionState::Succeeded,
        "SCHEDULER_EXECUTION_STATE_RETRY_SCHEDULED" => SchedulerExecutionState::RetryScheduled,
        "SCHEDULER_EXECUTION_STATE_DEAD_LETTERED" => SchedulerExecutionState::DeadLettered,
        "SCHEDULER_EXECUTION_STATE_RECOVERY_REQUIRED" => SchedulerExecutionState::RecoveryRequired,
        "SCHEDULER_EXECUTION_STATE_CANCELED" => SchedulerExecutionState::Canceled,
        _ => SchedulerExecutionState::Unknown(label),
    }
}

pub fn map_lease_state(value: i32, code: &str) -> SchedulerLeaseState {
    let label = enum_label(value, code, LEASE_LABELS);
    match label.as_str() {
        "SCHEDULER_LEASE_STATE_UNSPECIFIED" => SchedulerLeaseState::Unspecified,
        "SCHEDULER_LEASE_STATE_NONE" => SchedulerLeaseState::None,
        "SCHEDULER_LEASE_STATE_ACTIVE" => SchedulerLeaseState::Active,
        "SCHEDULER_LEASE_STATE_EXPIRED" => SchedulerLeaseState::Expired,
        _ => SchedulerLeaseState::Unknown(label),
    }
}

pub fn map_operation_result(value: i32, code: &str) -> SchedulerOperationResult {
    let label = enum_label(value, code, OPERATION_LABELS);
    match label.as_str() {
        "SCHEDULER_OPERATION_RESULT_UNSPECIFIED" => SchedulerOperationResult::Unspecified,
        "SCHEDULER_OPERATION_RESULT_APPLIED" => SchedulerOperationResult::Applied,
        "SCHEDULER_OPERATION_RESULT_NOT_FOUND" => SchedulerOperationResult::NotFound,
        "SCHEDULER_OPERATION_RESULT_INVALID_STATE" => SchedulerOperationResult::InvalidState,
        "SCHEDULER_OPERATION_RESULT_STALE_EXPECTATION" => {
            SchedulerOperationResult::StaleExpectation
        }
        "SCHEDULER_OPERATION_RESULT_PREVIEW_EXPIRED" => SchedulerOperationResult::PreviewExpired,
        "SCHEDULER_OPERATION_RESULT_UNSUPPORTED_KIND" => SchedulerOperationResult::UnsupportedKind,
        _ => SchedulerOperationResult::Unknown(label),
    }
}

pub fn map_retry_disposition(value: i32, code: &str) -> SchedulerRetryDisposition {
    let label = enum_label(value, code, RETRY_LABELS);
    match label.as_str() {
        "SCHEDULER_RETRY_DISPOSITION_UNSPECIFIED" => SchedulerRetryDisposition::Unspecified,
        "SCHEDULER_RETRY_DISPOSITION_NO_RETRY" => SchedulerRetryDisposition::NoRetry,
        "SCHEDULER_RETRY_DISPOSITION_RETRY_SCHEDULED" => SchedulerRetryDisposition::RetryScheduled,
        "SCHEDULER_RETRY_DISPOSITION_DEAD_LETTERED" => SchedulerRetryDisposition::DeadLettered,
        "SCHEDULER_RETRY_DISPOSITION_RECOVERY_REQUIRED" => {
            SchedulerRetryDisposition::RecoveryRequired
        }
        _ => SchedulerRetryDisposition::Unknown(label),
    }
}

fn map_worker(proto: zen_agent_proto::control::SchedulerWorkerSnapshot) -> SchedulerWorkerSnapshot {
    SchedulerWorkerSnapshot {
        kind: proto.kind_code,
        state: proto
            .state
            .map(map_worker_state_value)
            .unwrap_or_else(|| SchedulerWorkerState::Unknown("MISSING".to_owned())),
        last_tick_at: proto.last_tick_at,
        last_success_at: proto.last_success_at,
        last_heartbeat_at: proto.last_heartbeat_at,
        last_error_code: proto.last_error_code,
        last_duration_ms: proto.last_duration_ms,
        completed_tick_count: proto.completed_tick_count,
        failed_tick_count: proto.failed_tick_count,
        skipped_overlap_count: proto.skipped_overlap_count,
        throttle_multiplier: proto.throttle_multiplier,
    }
}

fn map_queue_item(
    proto: zen_agent_proto::control::SchedulerQueueItemSnapshot,
) -> SchedulerQueueItem {
    SchedulerQueueItem {
        work: proto
            .work
            .map(map_work_ref)
            .unwrap_or_else(missing_work_ref),
        execution_state: proto
            .execution_state
            .map(map_execution_state_value)
            .unwrap_or_else(|| SchedulerExecutionState::Unknown("MISSING".to_owned())),
        business_state_code: proto.business_state_code,
        action_state_code: proto.action_state_code,
        effective_due_at: proto.effective_due_at,
        attempt_count: proto.attempt_count,
        max_attempts: proto.max_attempts,
        lease_state: proto
            .lease_state
            .map(map_lease_state_value)
            .unwrap_or_else(|| SchedulerLeaseState::Unknown("MISSING".to_owned())),
        lease_expires_at: proto.lease_expires_at,
        last_heartbeat_at: proto.last_heartbeat_at,
        last_error_code: proto.last_error_code,
        failure_class_code: proto.failure_class_code,
        recovery_note_code: proto.recovery_note_code,
        updated_at: proto.updated_at,
    }
}

fn map_work_detail(
    proto: zen_agent_proto::control::SchedulerWorkDetailSnapshot,
) -> SchedulerWorkDetail {
    SchedulerWorkDetail {
        item: proto
            .item
            .map(map_queue_item)
            .unwrap_or_else(missing_queue_item),
        safe_summary: proto.safe_summary,
    }
}

fn map_recovery_preview(
    proto: zen_agent_proto::control::SchedulerRecoveryPreviewSnapshot,
) -> SchedulerRecoveryPreview {
    SchedulerRecoveryPreview {
        preview_token: proto.preview_token,
        work: proto
            .work
            .map(map_work_ref)
            .unwrap_or_else(missing_work_ref),
        expected_state: proto
            .expected_state
            .map(map_execution_state_value)
            .unwrap_or_else(|| SchedulerExecutionState::Unknown("MISSING".to_owned())),
        expected_updated_at: proto.expected_updated_at,
        recovery_reason_code: proto.recovery_reason_code,
        proposed_disposition: proto
            .proposed_disposition
            .map(map_retry_disposition_value)
            .unwrap_or_else(|| SchedulerRetryDisposition::Unknown("MISSING".to_owned())),
        expires_at: proto.expires_at,
    }
}

fn map_operation(
    proto: zen_agent_proto::control::SchedulerOperationSnapshot,
) -> SchedulerOperation {
    SchedulerOperation {
        result: proto
            .result
            .map(map_operation_result_value)
            .unwrap_or_else(|| SchedulerOperationResult::Unknown("MISSING".to_owned())),
        work: proto.work.map(map_work_detail),
    }
}

fn map_work_ref(proto: zen_agent_proto::control::SchedulerWorkRef) -> SchedulerWorkRef {
    SchedulerWorkRef {
        kind: proto.kind_code,
        work_id: proto.work_id,
    }
}

fn proto_work_ref(work: SchedulerWorkRef) -> zen_agent_proto::control::SchedulerWorkRef {
    zen_agent_proto::control::SchedulerWorkRef {
        kind_code: work.kind,
        work_id: work.work_id,
    }
}

fn proto_execution_state(code: &str) -> SchedulerExecutionStateValue {
    SchedulerExecutionStateValue {
        value: zen_agent_proto::control::SchedulerExecutionState::from_str_name(code)
            .map(|value| value as i32)
            .unwrap_or_default(),
        code: code.to_owned(),
    }
}

fn map_health_value(value: SchedulerHealthStateValue) -> SchedulerHealth {
    map_health(value.value, &value.code)
}

fn map_worker_state_value(value: SchedulerWorkerStateValue) -> SchedulerWorkerState {
    map_worker_state(value.value, &value.code)
}

fn map_execution_state_value(value: SchedulerExecutionStateValue) -> SchedulerExecutionState {
    map_execution_state(value.value, &value.code)
}

fn map_lease_state_value(value: SchedulerLeaseStateValue) -> SchedulerLeaseState {
    map_lease_state(value.value, &value.code)
}

fn map_operation_result_value(value: SchedulerOperationResultValue) -> SchedulerOperationResult {
    map_operation_result(value.value, &value.code)
}

fn map_retry_disposition_value(value: SchedulerRetryDispositionValue) -> SchedulerRetryDisposition {
    map_retry_disposition(value.value, &value.code)
}

fn enum_label(value: i32, code: &str, known: &[(i32, &str)]) -> String {
    let trimmed = code.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    known
        .iter()
        .find_map(|(candidate, label)| (*candidate == value).then_some(*label))
        .unwrap_or("")
        .to_owned()
        .if_empty_unknown(value)
}

trait EmptyUnknown {
    fn if_empty_unknown(self, value: i32) -> String;
}

impl EmptyUnknown for String {
    fn if_empty_unknown(self, value: i32) -> String {
        if self.is_empty() {
            format!("UNKNOWN_{value}")
        } else {
            self
        }
    }
}

fn bounded_limit(limit: usize) -> usize {
    limit.clamp(1, 100)
}

fn non_empty_option(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

fn missing_field(message: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: message.to_owned(),
    }
}

fn missing_health() -> SchedulerHealth {
    SchedulerHealth::Unknown("MISSING".to_owned())
}

fn missing_work_ref() -> SchedulerWorkRef {
    SchedulerWorkRef {
        kind: "MISSING".to_owned(),
        work_id: "MISSING".to_owned(),
    }
}

fn missing_queue_item() -> SchedulerQueueItem {
    SchedulerQueueItem {
        work: missing_work_ref(),
        execution_state: SchedulerExecutionState::Unknown("MISSING".to_owned()),
        business_state_code: String::new(),
        action_state_code: None,
        effective_due_at: None,
        attempt_count: 0,
        max_attempts: 0,
        lease_state: SchedulerLeaseState::Unknown("MISSING".to_owned()),
        lease_expires_at: None,
        last_heartbeat_at: None,
        last_error_code: None,
        failure_class_code: None,
        recovery_note_code: None,
        updated_at: String::new(),
    }
}

const HEALTH_LABELS: &[(i32, &str)] = &[
    (0, "SCHEDULER_HEALTH_STATE_UNSPECIFIED"),
    (1, "SCHEDULER_HEALTH_STATE_DISABLED"),
    (2, "SCHEDULER_HEALTH_STATE_HEALTHY"),
    (3, "SCHEDULER_HEALTH_STATE_DEGRADED"),
    (4, "SCHEDULER_HEALTH_STATE_STALLED"),
    (5, "SCHEDULER_HEALTH_STATE_RECOVERY_REQUIRED"),
];

const WORKER_LABELS: &[(i32, &str)] = &[
    (0, "SCHEDULER_WORKER_STATE_UNSPECIFIED"),
    (1, "SCHEDULER_WORKER_STATE_DISABLED"),
    (8, "SCHEDULER_WORKER_STATE_UNAVAILABLE"),
    (2, "SCHEDULER_WORKER_STATE_STARTING"),
    (3, "SCHEDULER_WORKER_STATE_IDLE"),
    (4, "SCHEDULER_WORKER_STATE_RUNNING"),
    (5, "SCHEDULER_WORKER_STATE_THROTTLED"),
    (6, "SCHEDULER_WORKER_STATE_STOPPING"),
    (7, "SCHEDULER_WORKER_STATE_STOPPED"),
];

const EXECUTION_LABELS: &[(i32, &str)] = &[
    (0, "SCHEDULER_EXECUTION_STATE_UNSPECIFIED"),
    (1, "SCHEDULER_EXECUTION_STATE_READY"),
    (2, "SCHEDULER_EXECUTION_STATE_CLAIMED"),
    (3, "SCHEDULER_EXECUTION_STATE_EXECUTING"),
    (4, "SCHEDULER_EXECUTION_STATE_SUCCEEDED"),
    (5, "SCHEDULER_EXECUTION_STATE_RETRY_SCHEDULED"),
    (6, "SCHEDULER_EXECUTION_STATE_DEAD_LETTERED"),
    (7, "SCHEDULER_EXECUTION_STATE_RECOVERY_REQUIRED"),
    (8, "SCHEDULER_EXECUTION_STATE_CANCELED"),
];

const LEASE_LABELS: &[(i32, &str)] = &[
    (0, "SCHEDULER_LEASE_STATE_UNSPECIFIED"),
    (1, "SCHEDULER_LEASE_STATE_NONE"),
    (2, "SCHEDULER_LEASE_STATE_ACTIVE"),
    (3, "SCHEDULER_LEASE_STATE_EXPIRED"),
];

const OPERATION_LABELS: &[(i32, &str)] = &[
    (0, "SCHEDULER_OPERATION_RESULT_UNSPECIFIED"),
    (1, "SCHEDULER_OPERATION_RESULT_APPLIED"),
    (2, "SCHEDULER_OPERATION_RESULT_NOT_FOUND"),
    (3, "SCHEDULER_OPERATION_RESULT_INVALID_STATE"),
    (4, "SCHEDULER_OPERATION_RESULT_STALE_EXPECTATION"),
    (5, "SCHEDULER_OPERATION_RESULT_PREVIEW_EXPIRED"),
    (6, "SCHEDULER_OPERATION_RESULT_UNSUPPORTED_KIND"),
];

const RETRY_LABELS: &[(i32, &str)] = &[
    (0, "SCHEDULER_RETRY_DISPOSITION_UNSPECIFIED"),
    (1, "SCHEDULER_RETRY_DISPOSITION_NO_RETRY"),
    (2, "SCHEDULER_RETRY_DISPOSITION_RETRY_SCHEDULED"),
    (3, "SCHEDULER_RETRY_DISPOSITION_DEAD_LETTERED"),
    (4, "SCHEDULER_RETRY_DISPOSITION_RECOVERY_REQUIRED"),
];
