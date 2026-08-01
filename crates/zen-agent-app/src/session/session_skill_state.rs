use std::{collections::BTreeSet, fmt, sync::Arc, time::Duration};

use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SessionId, SessionSkillIdentityValue, SessionSkillReasonCode, SkillAttachmentBudgetProjection,
    SkillAttachmentContentIdentity, SkillAttachmentProposal, SkillAttachmentProposalId,
    SkillAttachmentProposalStatus, SkillAttachmentResolutionSource,
    DEFAULT_SKILL_ATTACHMENT_PROPOSAL_TTL_SECONDS, MAX_PENDING_SKILL_PROPOSALS_PER_SESSION,
};
use zen_agent_ports::{
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillStateStorePort,
    SkillAttachmentProposalStorePort,
};

const MAX_PROPOSAL_CREATE_ATTEMPTS: usize = 3;

#[derive(Clone)]
pub(crate) struct SessionSkillStateService {
    proposal_store: Arc<dyn SkillAttachmentProposalStorePort>,
    #[allow(dead_code)]
    state_store: Arc<dyn SessionSkillStateStorePort>,
    proposal_ttl: Duration,
}

#[derive(Debug, Clone)]
pub(crate) struct CreateSkillAttachmentProposalInput {
    pub session_id: SessionId,
    pub skill_identity: SkillAttachmentContentIdentity,
    pub attachment_decision_digest: SessionSkillIdentityValue,
    pub budget_projection: SkillAttachmentBudgetProjection,
    pub reason_codes: Vec<SessionSkillReasonCode>,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CreateSkillAttachmentProposalOutcome {
    Created(SkillAttachmentProposal),
    Reused(SkillAttachmentProposal),
    PendingLimitReached { pending_count: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolveProposalForM1Decision {
    Accepted,
    Rejected,
    Expired,
    Stale,
    Superseded,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolveProposalForM1Input {
    pub session_id: SessionId,
    pub proposal_id: SkillAttachmentProposalId,
    pub decision: ResolveProposalForM1Decision,
    pub source: SkillAttachmentResolutionSource,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionSkillStateServiceErrorKind {
    InvalidArgument,
    NotFound,
    Conflict,
    PersistenceUnavailable,
    ConfirmationRevalidationRequired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionSkillStateServiceError {
    kind: SessionSkillStateServiceErrorKind,
    reason_code: &'static str,
    context: String,
}

impl SessionSkillStateServiceError {
    fn new(
        kind: SessionSkillStateServiceErrorKind,
        reason_code: &'static str,
        context: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            reason_code,
            context: context.into(),
        }
    }

    pub(crate) fn kind(&self) -> SessionSkillStateServiceErrorKind {
        self.kind
    }

    pub(crate) fn reason_code(&self) -> &'static str {
        self.reason_code
    }
}

impl fmt::Display for SessionSkillStateServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.reason_code, self.context)
    }
}

impl std::error::Error for SessionSkillStateServiceError {}

impl SessionSkillStateService {
    pub(crate) fn new(
        proposal_store: Arc<dyn SkillAttachmentProposalStorePort>,
        state_store: Arc<dyn SessionSkillStateStorePort>,
    ) -> Self {
        Self::with_proposal_ttl(
            proposal_store,
            state_store,
            Duration::from_secs(DEFAULT_SKILL_ATTACHMENT_PROPOSAL_TTL_SECONDS as u64),
        )
    }

    fn with_proposal_ttl(
        proposal_store: Arc<dyn SkillAttachmentProposalStorePort>,
        state_store: Arc<dyn SessionSkillStateStorePort>,
        proposal_ttl: Duration,
    ) -> Self {
        Self {
            proposal_store,
            state_store,
            proposal_ttl,
        }
    }

    pub(crate) async fn create_or_reuse_proposal(
        &self,
        input: CreateSkillAttachmentProposalInput,
    ) -> Result<CreateSkillAttachmentProposalOutcome, SessionSkillStateServiceError> {
        for _attempt in 0..MAX_PROPOSAL_CREATE_ATTEMPTS {
            self.expire_due_proposals(&input.session_id, input.now)
                .await?;
            let pending = self.list_pending(&input.session_id).await?;
            let candidate = self.build_pending_proposal(&input)?;

            if let Some(existing) = pending
                .iter()
                .find(|proposal| proposal.same_preview_binding(&candidate))
            {
                return Ok(CreateSkillAttachmentProposalOutcome::Reused(
                    existing.clone(),
                ));
            }

            let supersede_pending_ids = pending
                .iter()
                .filter(|proposal| {
                    proposal.skill_identity.stable_skill_name
                        == candidate.skill_identity.stable_skill_name
                })
                .map(|proposal| proposal.proposal_id.clone())
                .collect::<BTreeSet<_>>();
            let retained_count = pending.len().saturating_sub(supersede_pending_ids.len());
            if retained_count >= MAX_PENDING_SKILL_PROPOSALS_PER_SESSION {
                return Ok(CreateSkillAttachmentProposalOutcome::PendingLimitReached {
                    pending_count: pending.len(),
                });
            }

            let expected_pending_ids = pending
                .iter()
                .map(|proposal| proposal.proposal_id.clone())
                .collect();
            let outcome = self
                .proposal_store
                .insert_pending_proposal(InsertPendingSkillProposalRequest {
                    proposal: candidate,
                    expected_pending_ids,
                    supersede_pending_ids,
                })
                .await
                .map_err(|_| self.persistence_error(&input.session_id))?;
            match outcome {
                InsertPendingSkillProposalOutcome::Created(proposal) => {
                    return Ok(CreateSkillAttachmentProposalOutcome::Created(proposal));
                }
                InsertPendingSkillProposalOutcome::Reused(proposal) => {
                    return Ok(CreateSkillAttachmentProposalOutcome::Reused(proposal));
                }
                InsertPendingSkillProposalOutcome::Conflict { .. } => continue,
            }
        }
        Err(SessionSkillStateServiceError::new(
            SessionSkillStateServiceErrorKind::Conflict,
            SessionSkillReasonCode::SessionRevisionConflict.as_str(),
            input.session_id.0.to_string(),
        ))
    }

    pub(crate) async fn get_proposal(
        &self,
        session_id: &SessionId,
        proposal_id: &SkillAttachmentProposalId,
    ) -> Result<Option<SkillAttachmentProposal>, SessionSkillStateServiceError> {
        self.proposal_store
            .get_proposal(session_id, proposal_id)
            .await
            .map_err(|_| self.persistence_error(session_id))
    }

    pub(crate) async fn resolve_proposal_for_m1(
        &self,
        input: ResolveProposalForM1Input,
    ) -> Result<SkillAttachmentProposal, SessionSkillStateServiceError> {
        if input.decision == ResolveProposalForM1Decision::Accepted {
            return Err(SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::ConfirmationRevalidationRequired,
                "skill.proposal.confirmation_revalidation_required",
                input.proposal_id.0.to_string(),
            ));
        }
        let proposal = self
            .get_proposal(&input.session_id, &input.proposal_id)
            .await?
            .ok_or_else(|| {
                SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::NotFound,
                    "skill.proposal.not_found",
                    input.proposal_id.0.to_string(),
                )
            })?;
        let (status, reason) = match input.decision {
            ResolveProposalForM1Decision::Accepted => unreachable!(),
            ResolveProposalForM1Decision::Rejected => (
                SkillAttachmentProposalStatus::Rejected,
                SessionSkillReasonCode::ProposalRejected,
            ),
            ResolveProposalForM1Decision::Expired => {
                if input.now < proposal.expires_at {
                    return Err(SessionSkillStateServiceError::new(
                        SessionSkillStateServiceErrorKind::InvalidArgument,
                        "skill.proposal.not_expired",
                        input.proposal_id.0.to_string(),
                    ));
                }
                (
                    SkillAttachmentProposalStatus::Expired,
                    SessionSkillReasonCode::ProposalExpired,
                )
            }
            ResolveProposalForM1Decision::Stale => (
                SkillAttachmentProposalStatus::Stale,
                SessionSkillReasonCode::ProposalStale,
            ),
            ResolveProposalForM1Decision::Superseded => (
                SkillAttachmentProposalStatus::Superseded,
                SessionSkillReasonCode::ProposalSuperseded,
            ),
        };
        if proposal.status == status {
            return Ok(proposal);
        }
        let replacement = proposal
            .transition(status, input.now, input.source, vec![reason])
            .map_err(|_| {
                SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::Conflict,
                    SessionSkillReasonCode::SessionRevisionConflict.as_str(),
                    input.proposal_id.0.to_string(),
                )
            })?;
        match self
            .proposal_store
            .resolve_proposal(ResolveSkillProposalRequest {
                proposal_id: input.proposal_id.clone(),
                session_id: input.session_id.clone(),
                expected_status: SkillAttachmentProposalStatus::Pending,
                replacement,
            })
            .await
            .map_err(|_| self.persistence_error(&input.session_id))?
        {
            ResolveSkillProposalOutcome::Resolved(proposal)
            | ResolveSkillProposalOutcome::Idempotent(proposal) => Ok(proposal),
            ResolveSkillProposalOutcome::NotFound => Err(SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::NotFound,
                "skill.proposal.not_found",
                input.proposal_id.0.to_string(),
            )),
            ResolveSkillProposalOutcome::Conflict { current } => {
                Err(SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::Conflict,
                    SessionSkillReasonCode::SessionRevisionConflict.as_str(),
                    current.proposal_id.0.to_string(),
                ))
            }
        }
    }

    async fn expire_due_proposals(
        &self,
        session_id: &SessionId,
        now: OffsetDateTime,
    ) -> Result<(), SessionSkillStateServiceError> {
        let pending = self.list_pending(session_id).await?;
        for proposal in pending
            .into_iter()
            .filter(|proposal| proposal.is_expired_at(now))
        {
            let input = ResolveProposalForM1Input {
                session_id: session_id.clone(),
                proposal_id: proposal.proposal_id,
                decision: ResolveProposalForM1Decision::Expired,
                source: SkillAttachmentResolutionSource::ServiceExpiry,
                now,
            };
            match self.resolve_proposal_for_m1(input).await {
                Ok(_) => {}
                Err(error) if error.kind() == SessionSkillStateServiceErrorKind::Conflict => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn list_pending(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<SkillAttachmentProposal>, SessionSkillStateServiceError> {
        self.proposal_store
            .list_pending_proposals(session_id)
            .await
            .map_err(|_| self.persistence_error(session_id))
    }

    fn build_pending_proposal(
        &self,
        input: &CreateSkillAttachmentProposalInput,
    ) -> Result<SkillAttachmentProposal, SessionSkillStateServiceError> {
        let ttl = time::Duration::try_from(self.proposal_ttl).map_err(|_| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.proposal.invalid_ttl",
                input.session_id.0.to_string(),
            )
        })?;
        SkillAttachmentProposal::pending(
            SkillAttachmentProposalId(Uuid::new_v4()),
            input.session_id.clone(),
            input.skill_identity.clone(),
            input.attachment_decision_digest.clone(),
            input.budget_projection.clone(),
            input.reason_codes.clone(),
            input.now,
            input.now + ttl,
        )
        .map_err(|_| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.proposal.invalid_argument",
                input.session_id.0.to_string(),
            )
        })
    }

    fn persistence_error(&self, session_id: &SessionId) -> SessionSkillStateServiceError {
        SessionSkillStateServiceError::new(
            SessionSkillStateServiceErrorKind::PersistenceUnavailable,
            "skill.proposal.persistence_unavailable",
            session_id.0.to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use anyhow::Result;
    use async_trait::async_trait;
    use zen_agent_domain::{
        SessionSkillSourceKind, SkillAttachmentBudgetPosture, SkillAttachmentContentIdentity,
    };
    use zen_agent_ports::{
        CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    };

    use super::*;

    #[derive(Default)]
    struct FakeProposalStore {
        proposals: Mutex<Vec<SkillAttachmentProposal>>,
        insert_count: Mutex<usize>,
        conflicts_remaining: Mutex<usize>,
    }

    impl FakeProposalStore {
        fn insert_count(&self) -> usize {
            *self.insert_count.lock().expect("insert count lock")
        }

        fn set_conflicts(&self, count: usize) {
            *self.conflicts_remaining.lock().expect("conflict lock") = count;
        }
    }

    #[async_trait]
    impl SkillAttachmentProposalStorePort for FakeProposalStore {
        async fn get_proposal(
            &self,
            session_id: &SessionId,
            proposal_id: &SkillAttachmentProposalId,
        ) -> Result<Option<SkillAttachmentProposal>> {
            Ok(self
                .proposals
                .lock()
                .expect("proposal lock")
                .iter()
                .find(|proposal| {
                    &proposal.session_id == session_id && &proposal.proposal_id == proposal_id
                })
                .cloned())
        }

        async fn list_pending_proposals(
            &self,
            session_id: &SessionId,
        ) -> Result<Vec<SkillAttachmentProposal>> {
            Ok(self
                .proposals
                .lock()
                .expect("proposal lock")
                .iter()
                .filter(|proposal| {
                    &proposal.session_id == session_id
                        && proposal.status == SkillAttachmentProposalStatus::Pending
                })
                .cloned()
                .collect())
        }

        async fn insert_pending_proposal(
            &self,
            request: InsertPendingSkillProposalRequest,
        ) -> Result<InsertPendingSkillProposalOutcome> {
            *self.insert_count.lock().expect("insert count lock") += 1;
            let should_conflict = {
                let mut conflicts = self.conflicts_remaining.lock().expect("conflict lock");
                if *conflicts > 0 {
                    *conflicts -= 1;
                    true
                } else {
                    false
                }
            };
            if should_conflict {
                return Ok(InsertPendingSkillProposalOutcome::Conflict {
                    current_pending: self
                        .proposals
                        .lock()
                        .expect("proposal lock")
                        .iter()
                        .filter(|proposal| {
                            proposal.session_id == request.proposal.session_id
                                && proposal.status == SkillAttachmentProposalStatus::Pending
                        })
                        .cloned()
                        .collect(),
                });
            }
            let mut proposals = self.proposals.lock().expect("proposal lock");
            if let Some(existing) = proposals
                .iter()
                .find(|proposal| {
                    proposal.status == SkillAttachmentProposalStatus::Pending
                        && proposal.same_preview_binding(&request.proposal)
                })
                .cloned()
            {
                return Ok(InsertPendingSkillProposalOutcome::Reused(existing));
            }
            let current_ids = proposals
                .iter()
                .filter(|proposal| {
                    proposal.session_id == request.proposal.session_id
                        && proposal.status == SkillAttachmentProposalStatus::Pending
                })
                .map(|proposal| proposal.proposal_id.clone())
                .collect::<BTreeSet<_>>();
            if current_ids != request.expected_pending_ids {
                return Ok(InsertPendingSkillProposalOutcome::Conflict {
                    current_pending: proposals
                        .iter()
                        .filter(|proposal| {
                            proposal.session_id == request.proposal.session_id
                                && proposal.status == SkillAttachmentProposalStatus::Pending
                        })
                        .cloned()
                        .collect(),
                });
            }
            for proposal in &mut *proposals {
                if request
                    .supersede_pending_ids
                    .contains(&proposal.proposal_id)
                {
                    *proposal = proposal.transition(
                        SkillAttachmentProposalStatus::Superseded,
                        request.proposal.created_at,
                        SkillAttachmentResolutionSource::ServiceSupersede,
                        vec![SessionSkillReasonCode::ProposalSuperseded],
                    )?;
                }
            }
            proposals.push(request.proposal.clone());
            Ok(InsertPendingSkillProposalOutcome::Created(request.proposal))
        }

        async fn resolve_proposal(
            &self,
            request: ResolveSkillProposalRequest,
        ) -> Result<ResolveSkillProposalOutcome> {
            let mut proposals = self.proposals.lock().expect("proposal lock");
            let Some(current) = proposals.iter_mut().find(|proposal| {
                proposal.session_id == request.session_id
                    && proposal.proposal_id == request.proposal_id
            }) else {
                return Ok(ResolveSkillProposalOutcome::NotFound);
            };
            if current.status == request.replacement.status {
                return Ok(ResolveSkillProposalOutcome::Idempotent(current.clone()));
            }
            if current.status != request.expected_status {
                return Ok(ResolveSkillProposalOutcome::Conflict {
                    current: current.clone(),
                });
            }
            *current = request.replacement.clone();
            Ok(ResolveSkillProposalOutcome::Resolved(request.replacement))
        }
    }

    #[derive(Default)]
    struct FakeStateStore;

    #[async_trait]
    impl SessionSkillStateStorePort for FakeStateStore {
        async fn get_session_skill_state(
            &self,
            _session_id: &SessionId,
        ) -> Result<Option<zen_agent_domain::SessionSkillState>> {
            Ok(None)
        }

        async fn compare_and_swap_session_skill_state(
            &self,
            _request: CompareAndSwapSessionSkillStateRequest,
        ) -> Result<CompareAndSwapSessionSkillStateOutcome> {
            unreachable!("Task 4 proposal tests do not mutate session state")
        }
    }

    fn service(store: Arc<FakeProposalStore>) -> SessionSkillStateService {
        SessionSkillStateService::new(store, Arc::new(FakeStateStore))
    }

    fn identity(name: &str, hash: &str) -> Result<SkillAttachmentContentIdentity> {
        Ok(SkillAttachmentContentIdentity {
            stable_skill_name: zen_agent_domain::SessionSkillName::new(name)?,
            source_kind: SessionSkillSourceKind::Workspace,
            source_root_identity: SessionSkillIdentityValue::new("workspace-root")?,
            package_version: Some(SessionSkillIdentityValue::new("1.0.0")?),
            lifecycle_version_id: None,
            content_hash: SessionSkillIdentityValue::new(hash)?,
            catalog_scope_fingerprint: SessionSkillIdentityValue::new("scope")?,
        })
    }

    fn input(
        session_id: &SessionId,
        name: &str,
        hash: &str,
        now: OffsetDateTime,
    ) -> Result<CreateSkillAttachmentProposalInput> {
        Ok(CreateSkillAttachmentProposalInput {
            session_id: session_id.clone(),
            skill_identity: identity(name, hash)?,
            attachment_decision_digest: SessionSkillIdentityValue::new("decision")?,
            budget_projection: SkillAttachmentBudgetProjection {
                estimated_context_bytes: 100,
                estimated_context_tokens: 25,
                context_limit_tokens: Some(8_000),
                posture: SkillAttachmentBudgetPosture::Fits,
            },
            reason_codes: vec![SessionSkillReasonCode::ProposalPending],
            now,
        })
    }

    fn proposal(outcome: &CreateSkillAttachmentProposalOutcome) -> &SkillAttachmentProposal {
        match outcome {
            CreateSkillAttachmentProposalOutcome::Created(proposal)
            | CreateSkillAttachmentProposalOutcome::Reused(proposal) => proposal,
            CreateSkillAttachmentProposalOutcome::PendingLimitReached { .. } => {
                panic!("expected proposal")
            }
        }
    }

    #[tokio::test]
    async fn proposal_creation_reuses_and_enforces_pending_limit() -> Result<()> {
        let store = Arc::new(FakeProposalStore::default());
        let service = service(store.clone());
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let repeated = input(&session_id, "docs", "sha256:docs", now)?;
        let first = service.create_or_reuse_proposal(repeated.clone()).await?;
        let second = service.create_or_reuse_proposal(repeated).await?;
        assert_eq!(proposal(&first).proposal_id, proposal(&second).proposal_id);
        assert_eq!(proposal(&first).expires_at, proposal(&second).expires_at);
        assert_eq!(store.insert_count(), 1);

        for index in 1..MAX_PENDING_SKILL_PROPOSALS_PER_SESSION {
            service
                .create_or_reuse_proposal(input(
                    &session_id,
                    &format!("skill-{index}"),
                    &format!("sha256:{index}"),
                    now,
                )?)
                .await?;
        }
        let writes_before_limit = store.insert_count();
        assert_eq!(
            service
                .create_or_reuse_proposal(input(&session_id, "overflow", "sha256:x", now)?)
                .await?,
            CreateSkillAttachmentProposalOutcome::PendingLimitReached { pending_count: 5 }
        );
        assert_eq!(store.insert_count(), writes_before_limit);

        let replacement = service
            .create_or_reuse_proposal(input(&session_id, "docs", "sha256:changed", now)?)
            .await?;
        assert_ne!(
            proposal(&first).proposal_id,
            proposal(&replacement).proposal_id
        );
        let pending = store.list_pending_proposals(&session_id).await?;
        assert_eq!(pending.len(), 5);
        assert!(pending
            .iter()
            .any(|item| { item.skill_identity.stable_skill_name.as_str() == "skill-1" }));
        Ok(())
    }

    #[tokio::test]
    async fn proposal_resolution_is_idempotent_and_accept_fails_closed() -> Result<()> {
        let store = Arc::new(FakeProposalStore::default());
        let service = service(store.clone());
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let created = service
            .create_or_reuse_proposal(input(&session_id, "docs", "sha256:docs", now)?)
            .await?;
        let proposal_id = proposal(&created).proposal_id.clone();
        let accepted_error = service
            .resolve_proposal_for_m1(ResolveProposalForM1Input {
                session_id: session_id.clone(),
                proposal_id: proposal_id.clone(),
                decision: ResolveProposalForM1Decision::Accepted,
                source: SkillAttachmentResolutionSource::OperatorCli,
                now,
            })
            .await
            .expect_err("M1 must require M3 confirmation revalidation");
        assert_eq!(
            accepted_error.reason_code(),
            "skill.proposal.confirmation_revalidation_required"
        );

        let reject = ResolveProposalForM1Input {
            session_id: session_id.clone(),
            proposal_id: proposal_id.clone(),
            decision: ResolveProposalForM1Decision::Rejected,
            source: SkillAttachmentResolutionSource::OperatorCli,
            now,
        };
        let first = service.resolve_proposal_for_m1(reject.clone()).await?;
        let second = service.resolve_proposal_for_m1(reject).await?;
        assert_eq!(first, second);
        assert_eq!(first.status, SkillAttachmentProposalStatus::Rejected);

        let other_session_error = service
            .resolve_proposal_for_m1(ResolveProposalForM1Input {
                session_id: SessionId(Uuid::new_v4()),
                proposal_id,
                decision: ResolveProposalForM1Decision::Stale,
                source: SkillAttachmentResolutionSource::ServiceRevalidation,
                now,
            })
            .await
            .expect_err("cross-session proposal must not resolve");
        assert_eq!(
            other_session_error.kind(),
            SessionSkillStateServiceErrorKind::NotFound
        );

        for (name, decision, source, expected) in [
            (
                "stale",
                ResolveProposalForM1Decision::Stale,
                SkillAttachmentResolutionSource::ServiceRevalidation,
                SkillAttachmentProposalStatus::Stale,
            ),
            (
                "superseded",
                ResolveProposalForM1Decision::Superseded,
                SkillAttachmentResolutionSource::ServiceSupersede,
                SkillAttachmentProposalStatus::Superseded,
            ),
        ] {
            let created = service
                .create_or_reuse_proposal(input(&session_id, name, &format!("sha256:{name}"), now)?)
                .await?;
            let resolved = service
                .resolve_proposal_for_m1(ResolveProposalForM1Input {
                    session_id: session_id.clone(),
                    proposal_id: proposal(&created).proposal_id.clone(),
                    decision,
                    source,
                    now,
                })
                .await?;
            assert_eq!(resolved.status, expected);
        }
        Ok(())
    }

    #[tokio::test]
    async fn pending_expiry_boundary_and_conflict_retries_are_bounded() -> Result<()> {
        let store = Arc::new(FakeProposalStore::default());
        let service = service(store.clone());
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let created = service
            .create_or_reuse_proposal(input(&session_id, "expires", "sha256:e", now)?)
            .await?;
        let early = service
            .resolve_proposal_for_m1(ResolveProposalForM1Input {
                session_id: session_id.clone(),
                proposal_id: proposal(&created).proposal_id.clone(),
                decision: ResolveProposalForM1Decision::Expired,
                source: SkillAttachmentResolutionSource::ServiceExpiry,
                now: proposal(&created).expires_at - time::Duration::nanoseconds(1),
            })
            .await
            .expect_err("expiry before boundary must fail");
        assert_eq!(
            early.kind(),
            SessionSkillStateServiceErrorKind::InvalidArgument
        );
        let expired = service
            .resolve_proposal_for_m1(ResolveProposalForM1Input {
                session_id: session_id.clone(),
                proposal_id: proposal(&created).proposal_id.clone(),
                decision: ResolveProposalForM1Decision::Expired,
                source: SkillAttachmentResolutionSource::ServiceExpiry,
                now: proposal(&created).expires_at,
            })
            .await?;
        assert_eq!(expired.status, SkillAttachmentProposalStatus::Expired);

        let automatic = service
            .create_or_reuse_proposal(input(&session_id, "automatic", "sha256:a", now)?)
            .await?;
        let automatic_expiry = proposal(&automatic).expires_at;
        let replacement = service
            .create_or_reuse_proposal(input(
                &session_id,
                "automatic",
                "sha256:a",
                automatic_expiry,
            )?)
            .await?;
        assert_ne!(
            proposal(&automatic).proposal_id,
            proposal(&replacement).proposal_id,
            "expired exact binding must not be reused"
        );
        assert_eq!(
            service
                .get_proposal(&session_id, &proposal(&automatic).proposal_id)
                .await?
                .expect("expired proposal persisted")
                .status,
            SkillAttachmentProposalStatus::Expired
        );

        store.set_conflicts(1);
        let retried = service
            .create_or_reuse_proposal(input(&session_id, "retry", "sha256:r", now)?)
            .await?;
        assert!(matches!(
            retried,
            CreateSkillAttachmentProposalOutcome::Created(_)
        ));
        let before_exhaustion = store.insert_count();
        store.set_conflicts(3);
        let error = service
            .create_or_reuse_proposal(input(&session_id, "conflict", "sha256:c", now)?)
            .await
            .expect_err("three conflicts must stop");
        assert_eq!(error.kind(), SessionSkillStateServiceErrorKind::Conflict);
        assert_eq!(
            error.reason_code(),
            SessionSkillReasonCode::SessionRevisionConflict.as_str()
        );
        assert_eq!(store.insert_count() - before_exhaustion, 3);
        Ok(())
    }
}
