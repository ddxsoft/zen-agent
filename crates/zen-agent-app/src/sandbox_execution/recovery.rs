use std::collections::BTreeSet;

use time::OffsetDateTime;
use zen_agent_domain::{
    AuditBreakerHealth, BrokeredOutputCandidateEvidence, BrokeredOutputStartupCandidate,
    BrokeredOutputStartupReconcileRequest, ExecutionAuditState, ExecutionEffectKind,
    ExecutionIntentRecord, SandboxStartupReconcileRequest, StartupRecoveryEntry,
    MAX_STARTUP_RECONCILE_ENTRIES,
};
use zen_agent_ports::{
    AdvanceExecutionCommand, AdvanceExecutionOutcome, BreakerMutationOutcome,
    PendingBrokeredOutputBinding,
};

use super::contracts::{
    CoordinatorError, CoordinatorErrorCode, StartupRecoveryFailure, StartupRecoverySummary,
    REASON_RECOVERED_ABORTED, REASON_RECOVERY_FAILED, REASON_START_AMBIGUOUS,
    REASON_STATE_CONFLICT,
};
use super::coordinator::CrashSafeExecutionCoordinator;

impl CrashSafeExecutionCoordinator {
    pub async fn recover_startup(
        &self,
        limit: usize,
    ) -> Result<StartupRecoverySummary, StartupRecoveryFailure> {
        if !(1..=MAX_STARTUP_RECONCILE_ENTRIES).contains(&limit) {
            return Err(StartupRecoveryFailure::new(
                StartupRecoverySummary::default(),
                CoordinatorError::new(CoordinatorErrorCode::StateConflict, REASON_STATE_CONFLICT),
            ));
        }

        let mut summary = StartupRecoverySummary::default();
        let admission = match self.authority.load_effect_admission().await {
            Ok(snapshot) => snapshot,
            Err(_) => return Err(self.recovery_failure(summary, 0).await),
        };
        let verified = match self
            .authority
            .verify_startup_audit_health(admission.epoch, OffsetDateTime::now_utc())
            .await
        {
            Ok(
                BreakerMutationOutcome::Updated(snapshot)
                | BreakerMutationOutcome::AlreadyApplied(snapshot),
            ) if snapshot.health != AuditBreakerHealth::Unknown => snapshot,
            Ok(
                BreakerMutationOutcome::Updated(snapshot)
                | BreakerMutationOutcome::AlreadyApplied(snapshot)
                | BreakerMutationOutcome::Conflict(snapshot)
                | BreakerMutationOutcome::UnresolvedIncidents(snapshot),
            ) => {
                return Err(self.recovery_failure(summary, snapshot.epoch).await);
            }
            Err(_) => return Err(self.recovery_failure(summary, admission.epoch).await),
        };
        summary.breaker_open = verified.health == AuditBreakerHealth::Open;

        let candidates = match self.authority.list_recovery_candidates(limit).await {
            Ok(candidates) => candidates,
            Err(_) => return Err(self.recovery_failure(summary, verified.epoch).await),
        };
        summary.scanned = candidates.len() as u64;
        if candidates.len() > limit {
            summary.retained = summary.scanned;
            return Err(self.recovery_failure(summary, verified.epoch).await);
        }
        // A full page may omit later durable claims. Defer the unclaimed sweep
        // until a complete inventory fits, including live output approvals.
        let mut pending_output = if candidates.len() == limit {
            Vec::new()
        } else {
            match self
                .authority
                .list_live_output_bindings(limit, OffsetDateTime::now_utc())
                .await
            {
                Ok(bindings) => bindings,
                Err(_) => return Err(self.recovery_failure(summary, verified.epoch).await),
            }
        };
        let claims_only = candidates.len() == limit
            || pending_output.len().saturating_add(candidates.len()) > MAX_STARTUP_RECONCILE_ENTRIES;
        if claims_only {
            pending_output.clear();
        }
        let process_candidates = candidates
            .iter()
            .filter(|candidate| candidate.effect_kind == ExecutionEffectKind::SandboxProcess)
            .cloned()
            .collect::<Vec<_>>();
        let output_candidates = candidates
            .iter()
            .filter(|candidate| candidate.effect_kind == ExecutionEffectKind::BrokeredOutputApply)
            .cloned()
            .collect::<Vec<_>>();
        if (!output_candidates.is_empty() || !pending_output.is_empty()) && self.output.is_none() {
            summary.retained = summary.scanned;
            return Err(self.recovery_failure(summary, verified.epoch).await);
        }
        let request = match recovery_request(&process_candidates) {
            Ok(request) => request,
            Err(()) => {
                summary.retained = summary.scanned;
                return Err(self.recovery_failure(summary, verified.epoch).await);
            }
        };
        let request = if claims_only {
            request.claims_only()
        } else {
            request
        };
        let expected_claims = claimed_execution_ids(&request);
        let report = match self.runtime.reconcile_startup(request).await {
            Ok(report) => report,
            Err(_) => {
                summary.retained = summary.scanned;
                return Err(self.recovery_failure(summary, verified.epoch).await);
            }
        };
        let reported_claims = report
            .claim_outcomes()
            .iter()
            .map(|outcome| outcome.execution_id().to_string())
            .collect::<BTreeSet<_>>();
        if reported_claims != expected_claims
            || report.claim_outcomes().len() != expected_claims.len()
            || (claims_only
                && (report.disposed_unclaimed_container_count() != 0
                    || report.disposed_unclaimed_filesystem_count() != 0))
        {
            summary.retained = summary.scanned;
            return Err(self.recovery_failure(summary, verified.epoch).await);
        }
        summary.disposed_unclaimed = report
            .disposed_unclaimed_container_count()
            .saturating_add(report.disposed_unclaimed_filesystem_count());

        if let Some(output) = self.output.as_ref() {
            let output_request = match output_recovery_request(&output_candidates, &pending_output)
            {
                Ok(request) => request,
                Err(()) => {
                    summary.retained = summary.scanned;
                    return Err(self.recovery_failure(summary, verified.epoch).await);
                }
            };
            let output_request = if claims_only {
                output_request.claims_only()
            } else {
                output_request
            };
            let expected_ambiguous = output_candidates
                .iter()
                .filter(|candidate| {
                    matches!(
                        candidate.state,
                        ExecutionAuditState::Starting | ExecutionAuditState::Running
                    )
                })
                .count() as u64;
            let expected_discarded = output_candidates
                .iter()
                .filter(|candidate| {
                    candidate.state == ExecutionAuditState::Prepared
                        && candidate.prepared_evidence.is_some()
                })
                .count() as u64;
            let output_report = match output.reconcile_startup(output_request).await {
                Ok(report)
                    if report.inspected() == output_candidates.len() as u64
                        && report.ambiguous() == expected_ambiguous
                        && report.discarded() == expected_discarded
                        && (!claims_only || report.disposed_unclaimed() == 0) =>
                {
                    report
                }
                _ => {
                    summary.retained = summary.scanned;
                    return Err(self.recovery_failure(summary, verified.epoch).await);
                }
            };
            summary.disposed_unclaimed = summary
                .disposed_unclaimed
                .saturating_add(output_report.discarded())
                .saturating_add(output_report.disposed_unclaimed());
        }

        let mut output_ambiguity = false;
        for candidate in &candidates {
            let Some((next_state, reason)) =
                recovery_disposition(candidate.effect_kind, candidate.state)
            else {
                summary.retained = summary.scanned.saturating_sub(summary.recovered);
                return Err(self.recovery_failure(summary, verified.epoch).await);
            };
            let outcome = self
                .authority
                .advance_execution(AdvanceExecutionCommand {
                    execution_id: candidate.execution_id.clone(),
                    expected_state: candidate.state,
                    expected_revision: candidate.state_revision,
                    next_state,
                    prepared_evidence: None,
                    reason_code: Some(reason.to_owned()),
                    activation_admission_epoch: None,
                    now: OffsetDateTime::now_utc(),
                })
                .await;
            let recovered = match outcome {
                Ok(
                    AdvanceExecutionOutcome::Advanced(record)
                    | AdvanceExecutionOutcome::AlreadyApplied(record),
                ) => exact_terminal(&record, &candidate.execution_id, next_state),
                Ok(AdvanceExecutionOutcome::Conflict) => match self
                    .authority
                    .get_execution_intent(&candidate.execution_id)
                    .await
                {
                    Ok(Some(record)) => terminal_winner(&record, &candidate.execution_id),
                    _ => false,
                },
                Ok(AdvanceExecutionOutcome::IllegalTransition) | Err(_) => false,
            };
            if !recovered {
                summary.retained = summary.scanned.saturating_sub(summary.recovered);
                return Err(self.recovery_failure(summary, verified.epoch).await);
            }
            summary.recovered += 1;
            output_ambiguity |= candidate.effect_kind == ExecutionEffectKind::BrokeredOutputApply
                && matches!(
                    candidate.state,
                    ExecutionAuditState::Starting | ExecutionAuditState::Running
                );
        }

        if output_ambiguity {
            summary.retained = summary.scanned.saturating_sub(summary.recovered);
            return Err(self.recovery_failure(summary, verified.epoch).await);
        }

        let remaining = match self.authority.list_recovery_candidates(1).await {
            Ok(remaining) => remaining,
            Err(_) => return Err(self.recovery_failure(summary, verified.epoch).await),
        };
        summary.more_work = claims_only || !remaining.is_empty();
        if summary.more_work {
            return Ok(summary);
        }

        let _transition = self.gate.transition.lock().await;
        self.gate.mark_startup_complete_after_empty_recovery();
        summary.startup_complete = true;
        Ok(summary)
    }

    async fn recovery_failure(
        &self,
        mut summary: StartupRecoverySummary,
        expected_epoch: u64,
    ) -> StartupRecoveryFailure {
        summary.breaker_open = true;
        let error = self
            .fail_closed(None, None, expected_epoch, REASON_RECOVERY_FAILED)
            .await;
        StartupRecoveryFailure::new(summary, error)
    }
}

fn output_recovery_request(
    candidates: &[ExecutionIntentRecord],
    pending: &[PendingBrokeredOutputBinding],
) -> Result<BrokeredOutputStartupReconcileRequest, ()> {
    let entries = candidates
        .iter()
        .map(|candidate| {
            let evidence = match candidate.state {
                ExecutionAuditState::Intent => None,
                ExecutionAuditState::Prepared
                | ExecutionAuditState::Starting
                | ExecutionAuditState::Running => Some(
                    BrokeredOutputCandidateEvidence::restore_persistence_record(
                        candidate.prepared_evidence.as_ref().ok_or(())?,
                        &candidate.execution_id,
                        &candidate.execution_plan_digest,
                        &candidate.lease_nonce,
                        &candidate.owner_token,
                    )
                    .map_err(|_| ())?,
                ),
                _ => return Err(()),
            };
            BrokeredOutputStartupCandidate::new(
                candidate.execution_id.clone(),
                candidate.state,
                evidence,
            )
            .map_err(|_| ())
        })
        .collect::<Result<Vec<_>, _>>()?;
    BrokeredOutputStartupReconcileRequest::new_with_pending(
        entries,
        pending
            .iter()
            .map(|binding| binding.candidate().clone())
            .collect(),
    )
    .map_err(|_| ())
}

fn recovery_request(
    candidates: &[ExecutionIntentRecord],
) -> Result<SandboxStartupReconcileRequest, ()> {
    let entries = candidates
        .iter()
        .map(|candidate| match candidate.state {
            ExecutionAuditState::Intent => {
                Ok(StartupRecoveryEntry::intent(candidate.execution_id.clone()))
            }
            ExecutionAuditState::Prepared
            | ExecutionAuditState::Starting
            | ExecutionAuditState::Running => {
                let evidence = candidate.prepared_evidence.as_ref().ok_or(())?;
                let claim = evidence
                    .restore_reconcile_request(
                        &candidate.execution_id,
                        &candidate.execution_plan_digest,
                        &candidate.lease_nonce,
                        &candidate.owner_token,
                    )
                    .map_err(|_| ())?;
                Ok(StartupRecoveryEntry::claimed(claim))
            }
            _ => Err(()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    SandboxStartupReconcileRequest::new(entries).map_err(|_| ())
}

fn claimed_execution_ids(request: &SandboxStartupReconcileRequest) -> BTreeSet<String> {
    request
        .entries()
        .iter()
        .filter(|entry| entry.claim().is_some())
        .map(|entry| entry.execution_id().to_string())
        .collect()
}

fn recovery_disposition(
    effect_kind: ExecutionEffectKind,
    state: ExecutionAuditState,
) -> Option<(ExecutionAuditState, &'static str)> {
    match (effect_kind, state) {
        (
            ExecutionEffectKind::BrokeredOutputApply,
            ExecutionAuditState::Starting | ExecutionAuditState::Running,
        ) => Some((ExecutionAuditState::StartAmbiguous, REASON_START_AMBIGUOUS)),
        (_, state) => match state {
            ExecutionAuditState::Intent
            | ExecutionAuditState::Prepared
            | ExecutionAuditState::Running => {
                Some((ExecutionAuditState::Aborted, REASON_RECOVERED_ABORTED))
            }
            ExecutionAuditState::Starting => {
                Some((ExecutionAuditState::StartAmbiguous, REASON_START_AMBIGUOUS))
            }
            _ => None,
        },
    }
}

fn terminal_winner(
    record: &ExecutionIntentRecord,
    execution_id: &zen_agent_domain::ExecutionIdentity,
) -> bool {
    record.execution_id == *execution_id && record.state.is_terminal()
}

fn exact_terminal(
    record: &ExecutionIntentRecord,
    execution_id: &zen_agent_domain::ExecutionIdentity,
    expected_state: ExecutionAuditState,
) -> bool {
    record.execution_id == *execution_id && record.state == expected_state
}
