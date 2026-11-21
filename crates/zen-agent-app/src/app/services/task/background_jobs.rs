use super::*;

fn memory_archivist_output_json(run: &MemoryDepositionRunSummary) -> String {
    json!({
        "status": if run.degraded_count > 0 {
            "memory_archivist_degraded"
        } else {
            "memory_archivist_completed"
        },
        "run_id": run.run_id.0.to_string(),
        "proposed_count": run.proposed_count,
        "skipped_count": run.skipped_count,
        "degraded_count": run.degraded_count,
        "degraded_reason": run.degraded_reason.map(|reason| reason.as_str()),
        "duplicate_count": run.duplicate_count,
    })
    .to_string()
}

impl TaskService {
    pub(crate) async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> Result<Option<BackgroundJobSnapshot>> {
        let background_job_id = BackgroundJobId(Uuid::parse_str(&background_job_id)?);
        let job = self
            .deps
            .background_jobs
            .get_background_job(&background_job_id)
            .await?;
        job.as_ref().map(build_background_job_snapshot).transpose()
    }

    pub(crate) async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        self.deps
            .background_jobs
            .list_task_background_jobs(&task_id)
            .await?
            .into_iter()
            .map(|job| build_background_job_snapshot(&job))
            .collect()
    }

    pub(crate) async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        let runtime = SchedulerRuntimeConfig::manual_background_defaults();
        let summary = self
            .run_configured_background_jobs_once(
                &format!("{}:background-job", runtime.holder_id),
                &runtime.background_jobs,
                &runtime.retry,
                now,
            )
            .await?;
        Ok(SchedulerTickResult {
            executed_job_count: summary.executed_count,
            failed_job_count: summary.failed_count,
            claimed_job_count: summary.claimed_count,
            retry_scheduled_count: summary.retry_scheduled_count,
            dead_lettered_count: summary.dead_lettered_count,
            recovery_required_count: summary.recovery_required_count,
            stale_fence_count: summary.stale_fence_count,
        })
    }

    pub(crate) async fn run_configured_background_jobs_once(
        &self,
        holder_id: &str,
        worker: &SchedulerWorkerConfig,
        retry: &SchedulerRetryConfig,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        if !worker.enabled {
            return Ok(SchedulerTickSummary::default());
        }
        let recovery = self
            .deps
            .background_jobs
            .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
                now,
                limit: worker.batch_limit,
            })
            .await?;
        // Durable pending windows survive the gap between a page commit and job completion.
        // Rescan bounded metadata on each scheduler tick so a crash cannot strand a page.
        if self.deps.memory_deposition_policy.enabled
            && self.deps.memory_deposition_policy.archivist_mode
                == MemoryArchivistMode::Deterministic
        {
            let pending = self
                .deps
                .memory_deposition
                .list_pending_memory_archivist_progress(worker.batch_limit.min(100) as u32)
                .await?;
            for progress in pending {
                let trigger = if self.deps.memory_deposition_policy.preset
                    == MemoryArchivistPreset::Threshold
                {
                    "threshold"
                } else {
                    "background"
                };
                self.enqueue_threshold_memory_archivist(
                    &progress.session_id,
                    &progress.workspace_id,
                    now,
                    trigger,
                )
                .await?;
            }
        }
        let mut summary = SchedulerTickSummary {
            retry_scheduled_count: recovery.retry_scheduled_count,
            dead_lettered_count: recovery.dead_lettered_count,
            recovery_required_count: recovery.recovery_required_count,
            ..Default::default()
        };
        let mut remaining = worker.batch_limit;
        while remaining > 0 {
            let slice = remaining.min(worker.max_concurrency);
            let claims = self
                .deps
                .background_jobs
                .claim_due_background_jobs(BackgroundJobClaimRequest {
                    holder_id: holder_id.to_owned(),
                    now,
                    limit: slice,
                    max_attempts: retry.max_attempts,
                    lease_ttl: worker.lease_ttl,
                    execution_timeout: worker.execution_timeout,
                })
                .await?;
            if claims.is_empty() {
                break;
            }
            remaining -= claims.len();
            summary.claimed_count += claims.len();
            let mut tasks = tokio::task::JoinSet::new();
            for claimed in claims {
                let service = self.clone();
                let store = self.deps.background_jobs.clone();
                let heartbeat_claim = claimed.claim.clone();
                let lease_ttl = worker.lease_ttl;
                let retry = retry.clone();
                tasks.spawn(async move {
                    let renew_claim = heartbeat_claim.clone();
                    run_with_lease_heartbeat(
                        lease_ttl,
                        move |heartbeat_now| {
                            let store = store.clone();
                            let claim = renew_claim.clone();
                            async move {
                                store
                                    .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                                        claim,
                                        now: heartbeat_now,
                                        renewed_until: heartbeat_now + lease_ttl,
                                    })
                                    .await
                            }
                        },
                        async move {
                            let mut result = SchedulerTickResult {
                                executed_job_count: 1,
                                failed_job_count: 0,
                                claimed_job_count: 1,
                                retry_scheduled_count: 0,
                                dead_lettered_count: 0,
                                recovery_required_count: 0,
                                stale_fence_count: 0,
                            };
                            service
                                .execute_claimed_background_job(claimed, now, &retry, &mut result)
                                .await;
                            Ok(SchedulerClaimOutcome {
                                executed_count: result.executed_job_count,
                                failed_count: result.failed_job_count,
                                retry_scheduled_count: result.retry_scheduled_count,
                                dead_lettered_count: result.dead_lettered_count,
                                recovery_required_count: result.recovery_required_count,
                                stale_fence_count: result.stale_fence_count,
                            })
                        },
                    )
                    .await
                });
            }
            while let Some(joined) = tasks.join_next().await {
                match joined {
                    Ok(LeaseBoundWorkOutcome::Completed(Ok(outcome))) => {
                        summary.fold_claim(outcome)
                    }
                    Ok(LeaseBoundWorkOutcome::LeaseLost) => {
                        summary.stale_fence_count += 1;
                        summary.recovery_required_count += 1;
                    }
                    Ok(LeaseBoundWorkOutcome::HeartbeatFailed(error)) => {
                        let _ = error;
                        summary.failed_count += 1;
                        summary.recovery_required_count += 1;
                    }
                    Ok(LeaseBoundWorkOutcome::Completed(Err(_))) | Err(_) => {
                        summary.failed_count += 1;
                        summary.recovery_required_count += 1;
                    }
                }
            }
        }
        Ok(summary)
    }
    pub(crate) async fn register_memory_archivist_threshold_check(
        &self,
        task: &TaskRecord,
    ) -> Result<Option<BackgroundJobRecord>> {
        const JOB_TYPE: &str = "memory_deposition.threshold_check";
        const ACTIVE_QUERY_LIMIT: usize = 1;

        if !self.deps.memory_deposition_policy.enabled
            || self.deps.memory_deposition_policy.preset != MemoryArchivistPreset::Threshold
            || !self.deps.memory_deposition_policy.thresholds.enabled
            || task.lifecycle_state != TaskLifecycleState::Completed
            || BackgroundJobRecord::is_legacy_sidecar_pseudo_task(task)
        {
            return Ok(None);
        }
        if !self
            .deps
            .background_jobs
            .list_active_background_jobs_for_session_by_type(
                &task.session_id,
                JOB_TYPE,
                ACTIVE_QUERY_LIMIT,
            )
            .await?
            .is_empty()
        {
            return Ok(None);
        }

        let now = OffsetDateTime::now_utc();
        let check_task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: task.session_id.clone(),
                turn_id: String::new(),
                workspace_id: task.workspace_id.clone(),
                input_text: "memory archivist threshold evaluation".to_owned(),
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: check_task.task_id,
                session_id: task.session_id.clone(),
                job_type: JOB_TYPE.to_owned(),
                payload_json: json!({
                    "schema_version": "v0.8.5-m3-threshold-check-v1",
                    "workspace_id": task.workspace_id,
                    "session_id": task.session_id.0.to_string(),
                })
                .to_string(),
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        Ok(Some(job))
    }

    pub(crate) async fn enqueue_memory_archivist_for_test(
        &self,
        session_id: String,
        workspace_id: String,
    ) -> Result<BackgroundJobSnapshot> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        let now = OffsetDateTime::now_utc();
        let task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session_id.clone(),
                turn_id: String::new(),
                workspace_id: workspace_id.clone(),
                input_text: "memory archivist background extraction".to_owned(),
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let payload_json = json!({
            "schema_version": "v0.8.3-m2-archivist-job-v1",
            "workspace_id": workspace_id,
            "session_id": session_id.0.to_string(),
        })
        .to_string();
        let job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: task.task_id,
                session_id,
                job_type: "memory_deposition.archivist".to_owned(),
                payload_json,
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        build_background_job_snapshot(&job)
    }

    pub(crate) async fn register_background_prompt(
        &self,
        session: zen_agent_domain::SessionRecord,
        planned_task: TaskRecord,
        job_type: String,
        payload_json: String,
        sequence_start: i64,
    ) -> Result<SubmitPromptResult> {
        let now = OffsetDateTime::now_utc();
        let background_job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: planned_task.task_id.clone(),
                session_id: session.session_id.clone(),
                job_type,
                payload_json,
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        let mut next_sequence_no = sequence_start;
        let scheduled_event = self
            .deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::BackgroundJobScheduled,
                serde_json::to_string(&BackgroundJobScheduledPayload {
                    background_job_id: background_job.background_job_id.0.to_string(),
                    task_id: planned_task.task_id.0.to_string(),
                    job_type: background_job.job_type.clone(),
                    due_at: format_rfc3339(background_job.due_at)?,
                })?,
            )
            .await?;
        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            turn_id: planned_task.turn_id.clone(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text: String::new(),
            runtime_event_count: sequence_start as usize,
            last_event_type: Some(scheduled_event.event_kind.as_str().to_owned()),
            task_id: planned_task.task_id.0.to_string(),
            task_lifecycle_state: planned_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: None,
            approval_request_state: None,
            background_job_id: Some(background_job.background_job_id.0.to_string()),
            background_job_state: Some(background_job.lifecycle_state.as_str().to_owned()),
        })
    }

    async fn execute_claimed_background_job(
        &self,
        claimed: ClaimedBackgroundJob,
        now: OffsetDateTime,
        retry: &SchedulerRetryConfig,
        result: &mut SchedulerTickResult,
    ) {
        let task = match self.deps.tasks.get_task(&claimed.job.task_id).await {
            Ok(Some(task)) => task,
            Ok(None) => {
                self.persist_claim_failure(
                    &claimed,
                    None,
                    now,
                    "task not found for background job".to_owned(),
                    SchedulerFailureClass::PermanentInput,
                    retry,
                    result,
                )
                .await;
                return;
            }
            Err(error) => {
                self.persist_claim_failure(
                    &claimed,
                    None,
                    now,
                    error.to_string(),
                    SchedulerFailureClass::RetryableDependency,
                    retry,
                    result,
                )
                .await;
                return;
            }
        };
        let execution_identity = match self
            .authorize_claimed_background_job(&claimed.job, &task)
            .await
        {
            Ok(identity) => identity,
            Err(error) => {
                self.persist_claim_failure(
                    &claimed,
                    Some(task),
                    now,
                    error.to_string(),
                    SchedulerFailureClass::PolicyBlocked,
                    retry,
                    result,
                )
                .await;
                return;
            }
        };
        if let Err(error) = Self::validate_claimed_background_job(&claimed.job) {
            self.persist_claim_failure(
                &claimed,
                Some(task),
                now,
                error.to_string(),
                SchedulerFailureClass::PermanentInput,
                retry,
                result,
            )
            .await;
            return;
        }

        match self
            .deps
            .background_jobs
            .begin_background_job_execution(claimed.claim.clone(), now)
            .await
        {
            Ok(SchedulerMutationOutcome::Applied) => {}
            Ok(SchedulerMutationOutcome::StaleFence) => {
                result.stale_fence_count += 1;
                return;
            }
            Ok(_) | Err(_) => {
                result.failed_job_count += 1;
                return;
            }
        }

        let mut next_sequence_no = match self.deps.journal.list(&claimed.job.session_id).await {
            Ok(events) => {
                events
                    .iter()
                    .map(|event| event.sequence_no)
                    .max()
                    .unwrap_or(0)
                    + 1
            }
            Err(error) => {
                self.persist_claim_failure(
                    &claimed,
                    Some(task),
                    now,
                    error.to_string(),
                    SchedulerFailureClass::OutcomeUnknown,
                    retry,
                    result,
                )
                .await;
                return;
            }
        };
        if let Err(error) = self
            .deps
            .journal
            .append(
                &claimed.job.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::BackgroundJobStarted,
                match serde_json::to_string(&BackgroundJobStartedPayload {
                    background_job_id: claimed.job.background_job_id.0.to_string(),
                    task_id: claimed.job.task_id.0.to_string(),
                    job_type: claimed.job.job_type.clone(),
                }) {
                    Ok(payload) => payload,
                    Err(error) => {
                        self.persist_claim_failure(
                            &claimed,
                            Some(task),
                            now,
                            error.to_string(),
                            SchedulerFailureClass::OutcomeUnknown,
                            retry,
                            result,
                        )
                        .await;
                        return;
                    }
                },
            )
            .await
        {
            self.persist_claim_failure(
                &claimed,
                Some(task),
                now,
                error.to_string(),
                SchedulerFailureClass::OutcomeUnknown,
                retry,
                result,
            )
            .await;
            return;
        }
        // Only dedicated user background-prompt tasks (PLANNED, non-sidecar) may have
        // their lifecycle driven by the scheduler and emit AssistantTurnCompleted.
        // Sidecar jobs (memory_evidence.* and memory_deposition.*) execute under their
        // explicit BackgroundJobExecutionIdentity without hijacking user tasks or transcript.
        let drives_task_lifecycle = execution_identity.drives_task_lifecycle;
        let executing_task = if drives_task_lifecycle {
            match self
                .transition_record_and_runtime_event(
                    &claimed.job.session_id,
                    task,
                    TaskLifecycleState::Executing,
                    "background job started",
                    &mut next_sequence_no,
                )
                .await
            {
                Ok(task) => task,
                Err(error) => {
                    self.persist_claim_failure(
                        &claimed,
                        None,
                        now,
                        error.to_string(),
                        SchedulerFailureClass::OutcomeUnknown,
                        retry,
                        result,
                    )
                    .await;
                    return;
                }
            }
        } else {
            task
        };

        let execution = if claimed.job.job_type == "memory_evidence.summary" {
            crate::maintenance::evidence_derivation::derive_summary(
                self.deps.memory_evidence.as_ref(),
                self.deps.sessions.as_ref(),
                &claimed.job,
                &executing_task,
            )
            .await
            .map(|output| (String::new(), output))
            .map_err(anyhow::Error::from)
        } else if claimed.job.job_type == "memory_deposition.threshold_check" {
            self.execute_memory_archivist_threshold_check(&claimed.job)
                .await
        } else if claimed.job.job_type == "memory_deposition.archivist" {
            self.execute_memory_archivist_job(&claimed.job).await
        } else {
            execute_deterministic_background_job(&claimed.job)
        };

        let finished_at = if claimed.job.job_type.starts_with("memory_evidence.") {
            now.max(OffsetDateTime::now_utc())
        } else {
            now
        };
        match execution {
            Ok((assistant_text, output_json)) => {
                if drives_task_lifecycle {
                    if let Err(error) = self
                        .deps
                        .journal
                        .append(
                            &claimed.job.session_id,
                            &mut next_sequence_no,
                            RuntimeEventKind::AssistantTurnCompleted,
                            match serde_json::to_string(&AssistantTurnCompletedPayload {
                                task_id: executing_task.task_id.0.to_string(),
                                turn_id: String::new(),
                                assistant_text,
                            }) {
                                Ok(payload) => payload,
                                Err(error) => {
                                    self.persist_claim_failure(
                                        &claimed,
                                        Some(executing_task),
                                        now,
                                        error.to_string(),
                                        SchedulerFailureClass::OutcomeUnknown,
                                        retry,
                                        result,
                                    )
                                    .await;
                                    return;
                                }
                            },
                        )
                        .await
                    {
                        self.persist_claim_failure(
                            &claimed,
                            Some(executing_task),
                            now,
                            error.to_string(),
                            SchedulerFailureClass::OutcomeUnknown,
                            retry,
                            result,
                        )
                        .await;
                        return;
                    }
                    if let Err(error) = self
                        .transition_record_and_runtime_event(
                            &claimed.job.session_id,
                            executing_task.clone(),
                            TaskLifecycleState::Completed,
                            "background job completed",
                            &mut next_sequence_no,
                        )
                        .await
                    {
                        self.persist_claim_failure(
                            &claimed,
                            None,
                            now,
                            error.to_string(),
                            SchedulerFailureClass::OutcomeUnknown,
                            retry,
                            result,
                        )
                        .await;
                        return;
                    }
                }
                match self
                    .deps
                    .background_jobs
                    .complete_background_job(BackgroundJobCompletionRequest {
                        claim: claimed.claim.clone(),
                        completed_at: finished_at,
                        output_json: output_json.clone(),
                    })
                    .await
                {
                    Ok(SchedulerMutationOutcome::Applied) => {
                        let _ = self
                            .deps
                            .journal
                            .append(
                                &claimed.job.session_id,
                                &mut next_sequence_no,
                                RuntimeEventKind::BackgroundJobCompleted,
                                serde_json::to_string(&BackgroundJobCompletedPayload {
                                    background_job_id: claimed.job.background_job_id.0.to_string(),
                                    outcome: BackgroundJobLifecycleState::Succeeded
                                        .as_str()
                                        .to_owned(),
                                    output_json,
                                })
                                .unwrap_or_else(|_| "{}".to_owned()),
                            )
                            .await;
                    }
                    Ok(SchedulerMutationOutcome::StaleFence) => {
                        result.stale_fence_count += 1;
                    }
                    Ok(_) | Err(_) => {
                        result.failed_job_count += 1;
                    }
                }
            }
            Err(error) => {
                let failure_class = error
                    .downcast_ref::<crate::maintenance::evidence_derivation::DerivationFailure>()
                    .map_or(SchedulerFailureClass::OutcomeUnknown, |failure| failure.class.clone());
                self.persist_claim_failure(
                    &claimed,
                    Some(executing_task),
                    finished_at,
                    error.to_string(),
                    failure_class,
                    retry,
                    result,
                )
                .await;
            }
        }
    }

    async fn authorize_claimed_background_job(
        &self,
        job: &BackgroundJobRecord,
        anchor_task: &TaskRecord,
    ) -> Result<zen_agent_domain::BackgroundJobExecutionIdentity> {
        anyhow::ensure!(
            job.session_id == anchor_task.session_id,
            "team.execution.denied"
        );
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
        if let Some(workspace) = payload.get("workspace_id") {
            anyhow::ensure!(
                workspace.as_str() == Some(anchor_task.workspace_id.as_str()),
                "team.execution.denied"
            );
        }
        if let Some(session) = payload.get("session_id") {
            anyhow::ensure!(
                session.as_str() == Some(anchor_task.session_id.0.to_string().as_str()),
                "team.execution.denied"
            );
        }

        let actor = self
            .deps
            .sessions
            .restore_execution_actor(&anchor_task.task_id)
            .await?;
        self.deps
            .sessions
            .authorize_execution(anchor_task, actor.as_ref())
            .await?;

        Ok(zen_agent_domain::BackgroundJobExecutionIdentity {
            background_job_id: job.background_job_id.clone(),
            job_type: job.job_type.clone(),
            execution_class: job.execution_class(),
            session_id: job.session_id.clone(),
            workspace_id: anchor_task.workspace_id.clone(),
            anchor_task_id: anchor_task.task_id.clone(),
            drives_task_lifecycle: job.drives_task_lifecycle(anchor_task),
        })
    }

    fn validate_claimed_background_job(job: &BackgroundJobRecord) -> Result<()> {
        match job.job_type.as_str() {
            "memory_evidence.summary" => {
                crate::maintenance::evidence_derivation::parse_payload(&job.payload_json)
                    .map(|_| ())
                    .map_err(anyhow::Error::from)
            }
            "memory_deposition.threshold_check" | "memory_deposition.archivist" => {
                let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
                anyhow::ensure!(
                    payload
                        .get("workspace_id")
                        .and_then(|value| value.as_str())
                        .is_some(),
                    "background job payload missing workspace_id"
                );
                Ok(())
            }
            _ => execute_deterministic_background_job(job).map(|_| ()),
        }
    }

    async fn persist_claim_failure(
        &self,
        claimed: &ClaimedBackgroundJob,
        task: Option<TaskRecord>,
        now: OffsetDateTime,
        error: String,
        failure_class: SchedulerFailureClass,
        retry: &SchedulerRetryConfig,
        result: &mut SchedulerTickResult,
    ) {
        result.failed_job_count += 1;
        let disposition = retry_disposition(
            failure_class,
            claimed.claim.attempt_no,
            claimed.execution.max_attempts,
        );
        let next_attempt_at =
            (disposition == SchedulerRetryDisposition::RetryScheduled).then(|| {
                retry_due_at(
                    &claimed.job.background_job_id,
                    claimed.claim.attempt_no,
                    now,
                    retry,
                )
            });
        let recovery_note = (disposition == SchedulerRetryDisposition::RecoveryRequired)
            .then(|| "scheduler.recovery.non_idempotent_outcome_unknown".to_owned());
        let error_code = match failure_class {
            SchedulerFailureClass::RetryableDependency => {
                "scheduler.background.retryable_dependency"
            }
            SchedulerFailureClass::PermanentInput => "scheduler.background.permanent_input",
            SchedulerFailureClass::PolicyBlocked => "scheduler.background.policy_blocked",
            SchedulerFailureClass::LeaseLost => "scheduler.background.lease_lost",
            SchedulerFailureClass::OutcomeUnknown => "scheduler.background.outcome_unknown",
        };
        let outcome = self
            .deps
            .background_jobs
            .fail_background_job(BackgroundJobFailureRequest {
                claim: claimed.claim.clone(),
                failed_at: now,
                error_code: error_code.to_owned(),
                sanitized_error: sanitize_scheduler_error(&error),
                failure_class,
                retry_disposition: disposition,
                next_attempt_at,
                recovery_note,
            })
            .await;
        match outcome {
            Ok(SchedulerMutationOutcome::Applied) => match disposition {
                SchedulerRetryDisposition::RetryScheduled => result.retry_scheduled_count += 1,
                SchedulerRetryDisposition::DeadLettered | SchedulerRetryDisposition::NoRetry => {
                    result.dead_lettered_count += 1;
                    if let Some(task) = task {
                        if let Ok(events) = self.deps.journal.list(&claimed.job.session_id).await {
                            let mut next_sequence_no = events
                                .iter()
                                .map(|event| event.sequence_no)
                                .max()
                                .unwrap_or(0)
                                + 1;
                            if claimed.job.can_fail_task(&task) {
                                let _ = self
                                    .transition_record_and_runtime_event(
                                        &claimed.job.session_id,
                                        task,
                                        TaskLifecycleState::Failed,
                                        "background job failed",
                                        &mut next_sequence_no,
                                    )
                                    .await;
                            }
                            let _ = self
                                .deps
                                .journal
                                .append(
                                    &claimed.job.session_id,
                                    &mut next_sequence_no,
                                    RuntimeEventKind::BackgroundJobCompleted,
                                    serde_json::to_string(&BackgroundJobCompletedPayload {
                                        background_job_id: claimed
                                            .job
                                            .background_job_id
                                            .0
                                            .to_string(),
                                        outcome: BackgroundJobLifecycleState::Failed
                                            .as_str()
                                            .to_owned(),
                                        output_json: json!({ "error": error }).to_string(),
                                    })
                                    .unwrap_or_else(|_| "{}".to_owned()),
                                )
                                .await;
                        }
                    }
                }
                SchedulerRetryDisposition::RecoveryRequired => {
                    result.recovery_required_count += 1;
                }
            },
            Ok(SchedulerMutationOutcome::StaleFence) => result.stale_fence_count += 1,
            Ok(_) | Err(_) => {}
        }
    }
    async fn execute_memory_archivist_job(
        &self,
        job: &BackgroundJobRecord,
    ) -> Result<(String, String)> {
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
        let workspace_id = payload["workspace_id"]
            .as_str()
            .ok_or_else(|| anyhow!("archivist job missing workspace_id"))?
            .to_owned();
        let session_id = payload["session_id"].as_str().map(str::to_owned);
        let trigger = payload["trigger"].as_str().unwrap_or("background");
        if !self
            .archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .insert(workspace_id.clone())
        {
            let run = self
                .persist_degraded_archivist_run(
                    workspace_id,
                    &job.session_id,
                    trigger,
                    MemoryDepositionDegradedReason::ReentrySuppressed,
                )
                .await?;
            return Ok((String::new(), memory_archivist_output_json(&run)));
        }

        let timeout_ms = self.archivist_timeout_ms(trigger);
        let execution = tokio::time::timeout(
            std::time::Duration::from_millis(timeout_ms),
            self.run_memory_archivist_background_job(trigger, workspace_id.clone(), session_id),
        )
        .await;
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .remove(&workspace_id);
        let run = match execution {
            Ok(Ok(run)) => run,
            Ok(Err(_)) => {
                self.persist_degraded_archivist_run(
                    workspace_id,
                    &job.session_id,
                    trigger,
                    MemoryDepositionDegradedReason::ExtractionFailed,
                )
                .await?
            }
            Err(_) => {
                self.persist_degraded_archivist_run(
                    workspace_id,
                    &job.session_id,
                    trigger,
                    MemoryDepositionDegradedReason::Timeout,
                )
                .await?
            }
        };
        Ok((String::new(), memory_archivist_output_json(&run)))
    }

    fn archivist_timeout_ms(&self, trigger: &str) -> u64 {
        if trigger == "threshold" {
            self.deps.memory_deposition_policy.thresholds.timeout_ms
        } else {
            self.deps.memory_deposition_policy.timeout_ms
        }
    }

    async fn persist_degraded_archivist_run(
        &self,
        workspace_id: String,
        session_id: &zen_agent_domain::SessionId,
        trigger: &str,
        reason: MemoryDepositionDegradedReason,
    ) -> Result<MemoryDepositionRunSummary> {
        let mut run = MemoryDepositionRunSummary::new(
            workspace_id,
            trigger.to_owned(),
            0,
            0,
            0,
            0,
            0,
            OffsetDateTime::now_utc(),
        )?;
        run.session_id = Some(session_id.clone());
        run.degraded_count = 1;
        run.degraded_reason = Some(reason);
        self.deps
            .memory_deposition
            .persist_memory_deposition_run(run)
            .await
    }

    async fn execute_memory_archivist_threshold_check(
        &self,
        job: &BackgroundJobRecord,
    ) -> Result<(String, String)> {
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
        let workspace_id = payload["workspace_id"]
            .as_str()
            .ok_or_else(|| anyhow!("threshold check missing workspace_id"))?;
        let progress = self
            .deps
            .memory_deposition
            .get_memory_archivist_progress(workspace_id, &job.session_id)
            .await?;
        let after = progress.as_ref().map_or(0, |p| p.scanned_through_sequence);
        let latest = self
            .deps
            .journal
            .archivist_latest_sequence(&job.session_id)
            .await?;
        let pending = progress.as_ref().and_then(|p| p.pending_through_sequence);
        let through = pending.unwrap_or(latest);
        let metrics = self
            .deps
            .journal
            .archivist_metrics(&job.session_id, after, through)
            .await?;
        let turn_count = metrics.completed_turns;
        let tool_call_count = metrics.completed_tool_calls;
        // The persisted policy name is historical: this metric remains UTF-8 bytes.
        let token_growth = metrics.payload_utf8_bytes.min(u32::MAX as u64) as u32;
        let turns_since_last_archivist = metrics.completed_turns;
        let max_events = self
            .deps
            .memory_deposition_policy
            .thresholds
            .max_source_events as usize;
        let bounded = self
            .deps
            .journal
            .archivist_page(
                &job.session_id,
                latest.saturating_sub(max_events as i64),
                latest,
                max_events,
            )
            .await?;
        let extraction_running_for_workspace = self
            .archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .contains(workspace_id);
        let extraction_in_progress = extraction_running_for_workspace
            || !self
                .deps
                .background_jobs
                .list_active_background_jobs_for_session_by_type(
                    &job.session_id,
                    "memory_deposition.archivist",
                    1,
                )
                .await?
                .is_empty();
        let context_pressure_basis_points = bounded.iter().rev().find_map(|event| {
            if event.event_kind != RuntimeEventKind::ContextSignalEmitted {
                return None;
            }
            let signal =
                serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()?;
            (signal.max_context_units > 0).then(|| {
                signal
                    .used_context_units
                    .saturating_mul(10_000)
                    .saturating_div(signal.max_context_units)
                    .min(10_000) as u16
            })
        });
        let evaluation = evaluate_memory_archivist_threshold(
            &self.deps.memory_deposition_policy,
            MemoryArchivistThresholdInput {
                turn_count,
                tool_call_count,
                context_pressure_basis_points,
                token_growth,
                turns_since_last_archivist,
                extraction_in_progress,
            },
        );

        let pending_continuation = pending.is_some()
            && !extraction_in_progress
            && self.deps.memory_deposition_policy.enabled
            && self.deps.memory_deposition_policy.thresholds.enabled
            && self.deps.memory_deposition_policy.preset.allows_threshold();
        let fired = evaluation.fired || pending_continuation;
        if fired {
            self.enqueue_threshold_memory_archivist(
                &job.session_id,
                workspace_id,
                OffsetDateTime::now_utc(),
                "threshold",
            )
            .await?;
        }
        Ok((
            String::new(),
            json!({
                "status": "threshold_evaluated",
                "outcome": if pending_continuation { "pending_window_continuation" } else { evaluation.outcome.as_str() },
                "fired": fired,
                "pending_window_continuation": pending_continuation,
                "turn_count": turn_count,
                "tool_call_count": tool_call_count,
                "context_pressure_basis_points": context_pressure_basis_points,
                "token_growth": token_growth,
                "turns_since_last_archivist": turns_since_last_archivist,
                "extraction_in_progress": extraction_in_progress,
            })
            .to_string(),
        ))
    }

    async fn enqueue_threshold_memory_archivist(
        &self,
        session_id: &zen_agent_domain::SessionId,
        workspace_id: &str,
        now: OffsetDateTime,
        trigger: &str,
    ) -> Result<Option<BackgroundJobRecord>> {
        const JOB_TYPE: &str = "memory_deposition.archivist";
        if !self
            .deps
            .background_jobs
            .list_active_background_jobs_for_session_by_type(session_id, JOB_TYPE, 1)
            .await?
            .is_empty()
        {
            return Ok(None);
        }
        let task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session_id.clone(),
                turn_id: String::new(),
                workspace_id: workspace_id.to_owned(),
                input_text: format!("memory archivist {trigger} extraction"),
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: task.task_id,
                session_id: session_id.clone(),
                job_type: JOB_TYPE.to_owned(),
                payload_json: json!({
                    "schema_version": "v0.8.5-m3-threshold-archivist-v1",
                    "workspace_id": workspace_id,
                    "session_id": session_id.0.to_string(),
                    "trigger": trigger,
                })
                .to_string(),
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        Ok(Some(job))
    }

    async fn run_memory_archivist_background_job(
        &self,
        trigger: &str,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        let now = OffsetDateTime::now_utc();
        if !self.deps.memory_deposition_policy.enabled
            || self.deps.memory_deposition_policy.archivist_mode
                != MemoryArchivistMode::Deterministic
        {
            return MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                1,
                0,
                now,
            );
        }

        crate::memory::workflow::archivist_page::run_archivist_page(
            self.deps.journal.as_ref(),
            self.deps.memory_deposition.as_ref(),
            self.deps.learning_intents.as_ref(),
            &self.deps.memory_deposition_policy,
            workspace_id,
            session_id,
            trigger,
        )
        .await
    }
}
