use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    FrontierStoreAttemptId, FrontierStoreBreakerPolicy, FrontierStoreBreakerState,
    FrontierStoreFailureEvidence, FrontierStoreFailureKind, FrontierStoreOperation,
    ReplayInvocationLoadContext, SessionContextProjectionId,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome,
    FrontierCommitRejectionReason, SessionProjectionRowToken,
};

use super::frontier_store_breaker::{
    apply_frontier_store_observation, plan_frontier_store_attempt, FrontierStoreObservation,
};

const MAX_CONFLICT_RECOMPUTES: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierCommitAttempt {
    pub command: FrontierCommitCommand,
    pub attempt_id: FrontierStoreAttemptId,
    pub observed_at: OffsetDateTime,
}

#[async_trait]
pub trait FrontierConflictRecomputeStep: Send {
    async fn reload_and_recompute(
        &mut self,
        current: Option<SessionProjectionRowToken>,
        load_context: &mut ReplayInvocationLoadContext,
        recompute_ordinal: u8,
    ) -> Result<Option<FrontierCommitAttempt>>;
}

pub struct FrontierCommitCoordinatorInput<'a> {
    pub store: &'a dyn ContextProjectionStorePort,
    pub load_context: &'a mut ReplayInvocationLoadContext,
    pub recompute_step: &'a mut dyn FrontierConflictRecomputeStep,
    pub breaker_policy: &'a FrontierStoreBreakerPolicy,
    pub breaker_enabled: bool,
    pub initial_attempt: FrontierCommitAttempt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierCommitCoordinatorEvidence {
    pub last_attempt_id: FrontierStoreAttemptId,
    pub attempt_count: u8,
    pub recompute_count: u8,
    pub expected_frontier: Option<i64>,
    pub candidate_frontier: i64,
    pub current_frontier: Option<i64>,
    pub breaker_reason: Option<FrontierStoreFailureKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontierCommitCoordinatorDecision {
    Advanced {
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
        evidence: FrontierCommitCoordinatorEvidence,
    },
    Rejected {
        reason: FrontierCommitRejectionReason,
        evidence: FrontierCommitCoordinatorEvidence,
    },
    ConflictExhausted {
        current: Option<SessionProjectionRowToken>,
        evidence: FrontierCommitCoordinatorEvidence,
    },
    NoCandidateAfterRecompute {
        evidence: FrontierCommitCoordinatorEvidence,
    },
    BreakerOpen {
        state: FrontierStoreBreakerState,
        evidence: FrontierCommitCoordinatorEvidence,
    },
    StoreReadDegraded {
        evidence: FrontierCommitCoordinatorEvidence,
    },
    StoreCommitDegraded {
        failure_kind: FrontierStoreFailureKind,
        evidence: FrontierCommitCoordinatorEvidence,
    },
}

pub async fn commit_frontier_with_recompute(
    input: FrontierCommitCoordinatorInput<'_>,
) -> Result<FrontierCommitCoordinatorDecision> {
    let session_id = input
        .initial_attempt
        .command
        .candidate_projection
        .session_id
        .clone();
    let current_breaker = match input.store.get_frontier_store_breaker(&session_id).await {
        Ok(record) => record,
        Err(_) => {
            return Ok(FrontierCommitCoordinatorDecision::StoreReadDegraded {
                evidence: evidence(&input.initial_attempt, 0, 0, None, None),
            });
        }
    };
    let attempt_plan = plan_frontier_store_attempt(
        input.breaker_policy,
        current_breaker,
        session_id,
        input.breaker_enabled,
        input.initial_attempt.observed_at,
    )?;
    if input
        .store
        .upsert_frontier_store_breaker(attempt_plan.breaker.clone())
        .await
        .is_err()
    {
        return Ok(FrontierCommitCoordinatorDecision::StoreReadDegraded {
            evidence: evidence(&input.initial_attempt, 0, 0, None, None),
        });
    }
    if !attempt_plan.permitted {
        return Ok(FrontierCommitCoordinatorDecision::BreakerOpen {
            state: attempt_plan.breaker.state,
            evidence: evidence(
                &input.initial_attempt,
                0,
                0,
                None,
                attempt_plan.breaker.reason,
            ),
        });
    }

    let mut breaker = attempt_plan.breaker;
    let mut attempt = input.initial_attempt;
    let mut attempt_count = 0_u8;
    let mut recompute_count = 0_u8;
    loop {
        attempt_count = attempt_count
            .checked_add(1)
            .expect("frontier CAS attempts are statically bounded");
        match input
            .store
            .compare_and_advance_session_frontier(attempt.command.clone())
            .await
        {
            Ok(FrontierCommitOutcome::Advanced {
                projection_id,
                through_sequence_no,
                ..
            }) => {
                if let Ok(closed) = apply_frontier_store_observation(
                    input.breaker_policy,
                    &breaker,
                    FrontierStoreObservation::Success,
                    attempt.observed_at,
                ) {
                    let _ = input.store.upsert_frontier_store_breaker(closed).await;
                }
                return Ok(FrontierCommitCoordinatorDecision::Advanced {
                    projection_id,
                    through_sequence_no,
                    evidence: evidence(
                        &attempt,
                        attempt_count,
                        recompute_count,
                        None,
                        breaker.reason,
                    ),
                });
            }
            Ok(FrontierCommitOutcome::Rejected { reason }) => {
                return Ok(FrontierCommitCoordinatorDecision::Rejected {
                    reason,
                    evidence: evidence(
                        &attempt,
                        attempt_count,
                        recompute_count,
                        None,
                        breaker.reason,
                    ),
                });
            }
            Ok(FrontierCommitOutcome::Conflict { current }) => {
                let current_frontier = current.as_ref().map(|token| token.through_sequence_no);
                if recompute_count >= MAX_CONFLICT_RECOMPUTES {
                    return Ok(FrontierCommitCoordinatorDecision::ConflictExhausted {
                        current,
                        evidence: evidence(
                            &attempt,
                            attempt_count,
                            recompute_count,
                            current_frontier,
                            breaker.reason,
                        ),
                    });
                }
                recompute_count += 1;
                let next = match input
                    .recompute_step
                    .reload_and_recompute(current, input.load_context, recompute_count)
                    .await
                {
                    Ok(next) => next,
                    Err(_) => {
                        let failure_kind = FrontierStoreFailureKind::ProjectionReadFailed;
                        let failure = FrontierStoreFailureEvidence {
                            attempt_id: attempt.attempt_id.clone(),
                            session_id: attempt.command.candidate_projection.session_id.clone(),
                            projection_id: Some(
                                attempt.command.candidate_projection.projection_id.clone(),
                            ),
                            operation: FrontierStoreOperation::ReadProjection,
                            failure_kind,
                            expected_frontier: expected_frontier(&attempt.command.expected),
                            candidate_frontier: Some(
                                attempt.command.candidate_projection.through_sequence_no,
                            ),
                            created_at: attempt.observed_at,
                        };
                        let _ = input.store.insert_frontier_store_failure(failure).await;
                        if let Ok(updated) = apply_frontier_store_observation(
                            input.breaker_policy,
                            &breaker,
                            FrontierStoreObservation::Failure(failure_kind),
                            attempt.observed_at,
                        ) {
                            breaker = updated;
                            let _ = input
                                .store
                                .upsert_frontier_store_breaker(breaker.clone())
                                .await;
                        }
                        return Ok(FrontierCommitCoordinatorDecision::StoreReadDegraded {
                            evidence: evidence(
                                &attempt,
                                attempt_count,
                                recompute_count,
                                current_frontier,
                                breaker.reason,
                            ),
                        });
                    }
                };
                let Some(next) = next else {
                    return Ok(
                        FrontierCommitCoordinatorDecision::NoCandidateAfterRecompute {
                            evidence: evidence(
                                &attempt,
                                attempt_count,
                                recompute_count,
                                current_frontier,
                                breaker.reason,
                            ),
                        },
                    );
                };
                attempt = next;
            }
            Err(_) => {
                let failure_kind = FrontierStoreFailureKind::CommitFailed;
                let failure = FrontierStoreFailureEvidence {
                    attempt_id: attempt.attempt_id.clone(),
                    session_id: attempt.command.candidate_projection.session_id.clone(),
                    projection_id: Some(attempt.command.candidate_projection.projection_id.clone()),
                    operation: FrontierStoreOperation::CompareAndAdvance,
                    failure_kind,
                    expected_frontier: expected_frontier(&attempt.command.expected),
                    candidate_frontier: Some(
                        attempt.command.candidate_projection.through_sequence_no,
                    ),
                    created_at: attempt.observed_at,
                };
                let _ = input.store.insert_frontier_store_failure(failure).await;
                if let Ok(updated) = apply_frontier_store_observation(
                    input.breaker_policy,
                    &breaker,
                    FrontierStoreObservation::Failure(failure_kind),
                    attempt.observed_at,
                ) {
                    breaker = updated;
                    let _ = input
                        .store
                        .upsert_frontier_store_breaker(breaker.clone())
                        .await;
                }
                return Ok(FrontierCommitCoordinatorDecision::StoreCommitDegraded {
                    failure_kind,
                    evidence: evidence(
                        &attempt,
                        attempt_count,
                        recompute_count,
                        None,
                        breaker.reason,
                    ),
                });
            }
        }
    }
}

fn evidence(
    attempt: &FrontierCommitAttempt,
    attempt_count: u8,
    recompute_count: u8,
    current_frontier: Option<i64>,
    breaker_reason: Option<FrontierStoreFailureKind>,
) -> FrontierCommitCoordinatorEvidence {
    FrontierCommitCoordinatorEvidence {
        last_attempt_id: attempt.attempt_id.clone(),
        attempt_count,
        recompute_count,
        expected_frontier: expected_frontier(&attempt.command.expected),
        candidate_frontier: attempt.command.candidate_projection.through_sequence_no,
        current_frontier,
        breaker_reason,
    }
}

fn expected_frontier(expected: &ExpectedFrontier) -> Option<i64> {
    match expected {
        ExpectedFrontier::Absent { .. } => None,
        ExpectedFrontier::Present {
            through_sequence_no,
            ..
        } => Some(*through_sequence_no),
    }
}
