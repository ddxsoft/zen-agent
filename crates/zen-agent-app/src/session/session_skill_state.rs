use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
    time::Duration,
};

use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SessionId, SessionSkillAttachment, SessionSkillIdentityValue, SessionSkillName,
    SessionSkillReasonCode, SessionSkillState, SkillAttachmentBudgetProjection,
    SkillAttachmentContentIdentity, SkillAttachmentProposal, SkillAttachmentProposalId,
    SkillAttachmentProposalStatus, SkillAttachmentResolutionSource,
    DEFAULT_SKILL_ATTACHMENT_PROPOSAL_TTL_SECONDS, MAX_ACTIVE_SESSION_SKILLS,
    MAX_PENDING_SKILL_PROPOSALS_PER_SESSION,
};
use zen_agent_ports::{
    CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    ConfirmSessionSkillAttachmentOutcome, ConfirmSessionSkillAttachmentRequest,
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillConfirmationStorePort,
    SessionSkillOperationsStorePort, SessionSkillStateStorePort, SessionSkillStorePort,
    SkillAttachmentProposalStorePort,
};

const MAX_PROPOSAL_CREATE_ATTEMPTS: usize = 3;

#[derive(Clone)]
pub(crate) struct SessionSkillRuntimePorts {
    pub store: Arc<dyn SessionSkillStorePort>,
    pub operations_store: Arc<dyn SessionSkillOperationsStorePort>,
}

impl SessionSkillRuntimePorts {
    pub(crate) fn from_store<T>(store: Arc<T>) -> Self
    where
        T: SessionSkillStorePort + SessionSkillOperationsStorePort + 'static,
    {
        Self {
            store: store.clone(),
            operations_store: store,
        }
    }
}

/// Adapts the original public builder input with separately supplied stores.
pub(crate) struct SplitSessionSkillStore {
    pub proposals: Arc<dyn SkillAttachmentProposalStorePort>,
    pub states: Arc<dyn SessionSkillStateStorePort>,
    pub confirmations: Arc<dyn SessionSkillConfirmationStorePort>,
}

#[async_trait::async_trait]
impl SkillAttachmentProposalStorePort for SplitSessionSkillStore {
    async fn get_proposal(
        &self,
        session_id: &SessionId,
        proposal_id: &SkillAttachmentProposalId,
    ) -> anyhow::Result<Option<SkillAttachmentProposal>> {
        self.proposals.get_proposal(session_id, proposal_id).await
    }

    async fn list_pending_proposals(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<SkillAttachmentProposal>> {
        self.proposals.list_pending_proposals(session_id).await
    }

    async fn insert_pending_proposal(
        &self,
        request: InsertPendingSkillProposalRequest,
    ) -> anyhow::Result<InsertPendingSkillProposalOutcome> {
        self.proposals.insert_pending_proposal(request).await
    }

    async fn resolve_proposal(
        &self,
        request: ResolveSkillProposalRequest,
    ) -> anyhow::Result<ResolveSkillProposalOutcome> {
        self.proposals.resolve_proposal(request).await
    }
}

#[async_trait::async_trait]
impl SessionSkillStateStorePort for SplitSessionSkillStore {
    async fn get_session_skill_state(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<SessionSkillState>> {
        self.states.get_session_skill_state(session_id).await
    }

    async fn compare_and_swap_session_skill_state(
        &self,
        request: CompareAndSwapSessionSkillStateRequest,
    ) -> anyhow::Result<CompareAndSwapSessionSkillStateOutcome> {
        self.states
            .compare_and_swap_session_skill_state(request)
            .await
    }
}

#[async_trait::async_trait]
impl SessionSkillConfirmationStorePort for SplitSessionSkillStore {
    async fn confirm_session_skill_attachment(
        &self,
        request: ConfirmSessionSkillAttachmentRequest,
    ) -> anyhow::Result<ConfirmSessionSkillAttachmentOutcome> {
        self.confirmations
            .confirm_session_skill_attachment(request)
            .await
    }
}

#[derive(Clone)]
pub(crate) struct SessionSkillStateService {
    store: Arc<dyn SessionSkillStorePort>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpsertSessionSkillOutcome {
    Attached(SessionSkillState),
    Reattached(SessionSkillState),
    AlreadyAttached(SessionSkillState),
    ActiveLimitReached(SessionSkillState),
    RevisionConflict(SessionSkillState),
}

#[derive(Debug, Clone)]
pub(crate) struct ConfirmValidatedProposalInput {
    pub proposal: SkillAttachmentProposal,
    pub attachment: SessionSkillAttachment,
    pub expected_revision: u64,
    pub now: OffsetDateTime,
    pub exclusive_group: Option<String>,
    pub existing_exclusive_groups: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfirmValidatedProposalResult {
    pub outcome: ConfirmValidatedProposalOutcome,
    pub replaced_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfirmValidatedProposalOutcome {
    Accepted {
        proposal: SkillAttachmentProposal,
        state: SessionSkillState,
    },
    AlreadyAccepted {
        proposal: SkillAttachmentProposal,
        state: SessionSkillState,
    },
    ProposalConflict {
        proposal: SkillAttachmentProposal,
    },
    RevisionConflict {
        state: SessionSkillState,
    },
    ActiveLimitReached {
        state: SessionSkillState,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpsertSessionSkillResult {
    pub outcome: UpsertSessionSkillOutcome,
    pub replaced_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetSessionSkillStageOutcome {
    Updated(SessionSkillState),
    RevisionConflict(SessionSkillState),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DetachSessionSkillOutcome {
    Detached(SessionSkillState),
    NotAttached(SessionSkillState),
    RevisionConflict(SessionSkillState),
}

pub(crate) struct ValidatedSessionSkillAttachment {
    pub session_id: SessionId,
    pub attachment: SessionSkillAttachment,
    pub exclusive_group: Option<String>,
    pub existing_exclusive_groups: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolveProposalForM1Decision {
    Accepted,
    Rejected,
    Expired,
    Stale,
    #[allow(dead_code)] // supersede path covered in unit tests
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
    pub(crate) fn service_name(&self) -> &'static str {
        "session_skill_state"
    }

    pub(crate) fn new(store: Arc<dyn SessionSkillStorePort>) -> Self {
        Self {
            store,
            proposal_ttl: Duration::from_secs(DEFAULT_SKILL_ATTACHMENT_PROPOSAL_TTL_SECONDS as u64),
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
                .store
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
        self.store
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
            .store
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

    pub(crate) async fn get_state(
        &self,
        session_id: &SessionId,
        now: OffsetDateTime,
    ) -> Result<SessionSkillState, SessionSkillStateServiceError> {
        Ok(self
            .read_persisted_state(session_id)
            .await
            .map_err(|_| self.persistence_error(session_id))?
            .unwrap_or_else(|| SessionSkillState::empty(session_id.clone(), now)))
    }

    pub(crate) async fn read_persisted_state(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<SessionSkillState>> {
        self.store.get_session_skill_state(session_id).await
    }

    pub(crate) async fn confirm_validated_proposal(
        &self,
        input: ConfirmValidatedProposalInput,
    ) -> Result<ConfirmValidatedProposalResult, SessionSkillStateServiceError> {
        let session_id = input.proposal.session_id.clone();
        if input.proposal.status != SkillAttachmentProposalStatus::Pending
            || input.attachment.proposal_id.as_ref() != Some(&input.proposal.proposal_id)
            || !input
                .attachment
                .skill_identity
                .same_binding(&input.proposal.skill_identity)
        {
            return Err(SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.proposal.invalid_confirmation",
                input.proposal.proposal_id.0.to_string(),
            ));
        }
        let current = self.get_state(&session_id, input.now).await?;
        if current.revision != input.expected_revision {
            return Ok(ConfirmValidatedProposalResult {
                outcome: ConfirmValidatedProposalOutcome::RevisionConflict { state: current },
                replaced_skills: Vec::new(),
            });
        }

        let stable_name = &input.attachment.skill_identity.stable_skill_name;
        let replacing_existing = current.attachment(stable_name).is_some();
        let replaced_skills = exclusive_group_replacements(
            &current,
            stable_name,
            input.exclusive_group.as_deref(),
            &input.existing_exclusive_groups,
        );
        let retained = current
            .active_attachments
            .len()
            .saturating_sub(usize::from(replacing_existing))
            .saturating_sub(replaced_skills.len());
        if retained + 1 > MAX_ACTIVE_SESSION_SKILLS {
            return Ok(ConfirmValidatedProposalResult {
                outcome: ConfirmValidatedProposalOutcome::ActiveLimitReached { state: current },
                replaced_skills: Vec::new(),
            });
        }
        let mut attachments = current
            .active_attachments
            .iter()
            .filter(|attachment| {
                let name = attachment.skill_identity.stable_skill_name.as_str();
                attachment.skill_identity.stable_skill_name != *stable_name
                    && !replaced_skills.iter().any(|replaced| replaced == name)
            })
            .cloned()
            .collect::<Vec<_>>();
        attachments.push(input.attachment.clone());
        let next_revision = input.expected_revision.checked_add(1).ok_or_else(|| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.session.revision_overflow",
                session_id.0.to_string(),
            )
        })?;
        let replacement_state = SessionSkillState::try_from_parts_with_stage(
            session_id.clone(),
            next_revision,
            attachments,
            current.active_stage.clone(),
            input.now,
        )
        .map_err(|_| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.session.invalid_state",
                session_id.0.to_string(),
            )
        })?;
        let resolution_source = match input.attachment.attached_by {
            zen_agent_domain::SessionSkillAttachedBy::OperatorCli => {
                SkillAttachmentResolutionSource::OperatorCli
            }
            zen_agent_domain::SessionSkillAttachedBy::OperatorTui => {
                SkillAttachmentResolutionSource::OperatorTui
            }
            zen_agent_domain::SessionSkillAttachedBy::OperatorApi => {
                SkillAttachmentResolutionSource::OperatorApi
            }
            _ => {
                return Err(SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::InvalidArgument,
                    "skill.proposal.invalid_operator_source",
                    input.proposal.proposal_id.0.to_string(),
                ));
            }
        };
        let accepted_proposal = input
            .proposal
            .transition(
                SkillAttachmentProposalStatus::Accepted,
                input.now,
                resolution_source,
                vec![SessionSkillReasonCode::ProposalAccepted],
            )
            .map_err(|_| {
                SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::Conflict,
                    SessionSkillReasonCode::SessionRevisionConflict.as_str(),
                    input.proposal.proposal_id.0.to_string(),
                )
            })?;
        match self
            .store
            .confirm_session_skill_attachment(ConfirmSessionSkillAttachmentRequest {
                session_id: session_id.clone(),
                proposal_id: input.proposal.proposal_id,
                expected_proposal_status: SkillAttachmentProposalStatus::Pending,
                accepted_proposal,
                expected_state_revision: input.expected_revision,
                attachment: input.attachment,
                replacement_state,
            })
            .await
            .map_err(|_| self.persistence_error(&session_id))?
        {
            ConfirmSessionSkillAttachmentOutcome::Applied { proposal, state } => {
                Ok(ConfirmValidatedProposalResult {
                    outcome: ConfirmValidatedProposalOutcome::Accepted { proposal, state },
                    replaced_skills,
                })
            }
            ConfirmSessionSkillAttachmentOutcome::Idempotent { proposal, state } => {
                Ok(ConfirmValidatedProposalResult {
                    outcome: ConfirmValidatedProposalOutcome::AlreadyAccepted { proposal, state },
                    replaced_skills: Vec::new(),
                })
            }
            ConfirmSessionSkillAttachmentOutcome::ProposalNotFound => {
                Err(SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::NotFound,
                    "skill.proposal.not_found",
                    session_id.0.to_string(),
                ))
            }
            ConfirmSessionSkillAttachmentOutcome::ProposalConflict { current } => {
                Ok(ConfirmValidatedProposalResult {
                    outcome: ConfirmValidatedProposalOutcome::ProposalConflict {
                        proposal: current,
                    },
                    replaced_skills: Vec::new(),
                })
            }
            ConfirmSessionSkillAttachmentOutcome::StateConflict { current } => {
                Ok(ConfirmValidatedProposalResult {
                    outcome: ConfirmValidatedProposalOutcome::RevisionConflict {
                        state: current
                            .unwrap_or_else(|| SessionSkillState::empty(session_id, input.now)),
                    },
                    replaced_skills: Vec::new(),
                })
            }
        }
    }

    pub(crate) async fn upsert_validated_attachment(
        &self,
        input: ValidatedSessionSkillAttachment,
        expected_revision: u64,
    ) -> Result<UpsertSessionSkillResult, SessionSkillStateServiceError> {
        let current = self
            .get_state(&input.session_id, input.attachment.attached_at)
            .await?;
        if current.revision != expected_revision {
            return Ok(UpsertSessionSkillResult {
                outcome: UpsertSessionSkillOutcome::RevisionConflict(current),
                replaced_skills: Vec::new(),
            });
        }
        let existing = current.active_attachments.iter().find(|attachment| {
            attachment.skill_identity.stable_skill_name
                == input.attachment.skill_identity.stable_skill_name
        });
        if existing.is_some_and(|existing| {
            existing
                .skill_identity
                .same_binding(&input.attachment.skill_identity)
        }) {
            return Ok(UpsertSessionSkillResult {
                outcome: UpsertSessionSkillOutcome::AlreadyAttached(current),
                replaced_skills: Vec::new(),
            });
        }
        let replaced_skills = exclusive_group_replacements(
            &current,
            &input.attachment.skill_identity.stable_skill_name,
            input.exclusive_group.as_deref(),
            &input.existing_exclusive_groups,
        );
        let retained = current
            .active_attachments
            .len()
            .saturating_sub(usize::from(existing.is_some()))
            .saturating_sub(replaced_skills.len());
        if retained + 1 > MAX_ACTIVE_SESSION_SKILLS {
            return Ok(UpsertSessionSkillResult {
                outcome: UpsertSessionSkillOutcome::ActiveLimitReached(current),
                replaced_skills: Vec::new(),
            });
        }
        let reattached = existing.is_some();
        let mut attachments = current
            .active_attachments
            .iter()
            .filter(|attachment| {
                let name = attachment.skill_identity.stable_skill_name.as_str();
                attachment.skill_identity.stable_skill_name
                    != input.attachment.skill_identity.stable_skill_name
                    && !replaced_skills.iter().any(|replaced| replaced == name)
            })
            .cloned()
            .collect::<Vec<_>>();
        attachments.push(input.attachment.clone());
        let replacement = SessionSkillState::try_from_parts_with_stage(
            input.session_id.clone(),
            expected_revision.checked_add(1).ok_or_else(|| {
                SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::InvalidArgument,
                    "skill.session.revision_overflow",
                    input.session_id.0.to_string(),
                )
            })?,
            attachments,
            current.active_stage.clone(),
            input.attachment.attached_at,
        )
        .map_err(|_| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.session.invalid_state",
                input.session_id.0.to_string(),
            )
        })?;
        match self
            .store
            .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
                session_id: input.session_id.clone(),
                expected_revision,
                replacement,
            })
            .await
            .map_err(|_| self.persistence_error(&input.session_id))?
        {
            CompareAndSwapSessionSkillStateOutcome::Applied(state) => Ok(UpsertSessionSkillResult {
                outcome: if reattached {
                    UpsertSessionSkillOutcome::Reattached(state)
                } else {
                    UpsertSessionSkillOutcome::Attached(state)
                },
                replaced_skills,
            }),
            CompareAndSwapSessionSkillStateOutcome::Conflict { current } => {
                Ok(UpsertSessionSkillResult {
                    outcome: UpsertSessionSkillOutcome::RevisionConflict(
                        current.unwrap_or_else(|| {
                            SessionSkillState::empty(input.session_id, input.attachment.attached_at)
                        }),
                    ),
                    replaced_skills: Vec::new(),
                })
            }
        }
    }

    pub(crate) async fn set_session_skill_stage(
        &self,
        session_id: SessionId,
        stage: Option<String>,
        expected_revision: u64,
        now: OffsetDateTime,
    ) -> Result<SetSessionSkillStageOutcome, SessionSkillStateServiceError> {
        let stage = match stage {
            Some(raw) => {
                let normalized = raw.trim().to_ascii_lowercase();
                if !zen_agent_domain::is_valid_session_skill_stage(&normalized) {
                    return Err(SessionSkillStateServiceError::new(
                        SessionSkillStateServiceErrorKind::InvalidArgument,
                        "skill.session.invalid_stage",
                        session_id.0.to_string(),
                    ));
                }
                Some(normalized)
            }
            None => None,
        };
        let current = self.get_state(&session_id, now).await?;
        if current.revision != expected_revision {
            return Ok(SetSessionSkillStageOutcome::RevisionConflict(current));
        }
        if current.active_stage == stage {
            return Ok(SetSessionSkillStageOutcome::Updated(current));
        }
        let replacement = SessionSkillState::try_from_parts_with_stage(
            session_id.clone(),
            expected_revision.checked_add(1).ok_or_else(|| {
                SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::InvalidArgument,
                    "skill.session.revision_overflow",
                    session_id.0.to_string(),
                )
            })?,
            current.active_attachments.clone(),
            stage,
            now,
        )
        .map_err(|_| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.session.invalid_state",
                session_id.0.to_string(),
            )
        })?;
        match self
            .store
            .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
                session_id: session_id.clone(),
                expected_revision,
                replacement,
            })
            .await
            .map_err(|_| self.persistence_error(&session_id))?
        {
            CompareAndSwapSessionSkillStateOutcome::Applied(state) => {
                Ok(SetSessionSkillStageOutcome::Updated(state))
            }
            CompareAndSwapSessionSkillStateOutcome::Conflict { current } => {
                Ok(SetSessionSkillStageOutcome::RevisionConflict(
                    current.unwrap_or_else(|| SessionSkillState::empty(session_id, now)),
                ))
            }
        }
    }

    pub(crate) async fn detach(
        &self,
        session_id: SessionId,
        stable_skill_name: SessionSkillName,
        expected_revision: u64,
        now: OffsetDateTime,
    ) -> Result<DetachSessionSkillOutcome, SessionSkillStateServiceError> {
        let current = self.get_state(&session_id, now).await?;
        if current.revision != expected_revision {
            return Ok(DetachSessionSkillOutcome::RevisionConflict(current));
        }
        if !current
            .active_attachments
            .iter()
            .any(|attachment| attachment.skill_identity.stable_skill_name == stable_skill_name)
        {
            return Ok(DetachSessionSkillOutcome::NotAttached(current));
        }
        let attachments = current
            .active_attachments
            .iter()
            .filter(|attachment| attachment.skill_identity.stable_skill_name != stable_skill_name)
            .cloned()
            .collect();
        let replacement = SessionSkillState::try_from_parts_with_stage(
            session_id.clone(),
            expected_revision.checked_add(1).ok_or_else(|| {
                SessionSkillStateServiceError::new(
                    SessionSkillStateServiceErrorKind::InvalidArgument,
                    "skill.session.revision_overflow",
                    session_id.0.to_string(),
                )
            })?,
            attachments,
            current.active_stage.clone(),
            now,
        )
        .map_err(|_| {
            SessionSkillStateServiceError::new(
                SessionSkillStateServiceErrorKind::InvalidArgument,
                "skill.session.invalid_state",
                session_id.0.to_string(),
            )
        })?;
        match self
            .store
            .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
                session_id: session_id.clone(),
                expected_revision,
                replacement,
            })
            .await
            .map_err(|_| self.persistence_error(&session_id))?
        {
            CompareAndSwapSessionSkillStateOutcome::Applied(state) => {
                Ok(DetachSessionSkillOutcome::Detached(state))
            }
            CompareAndSwapSessionSkillStateOutcome::Conflict { current } => {
                Ok(DetachSessionSkillOutcome::RevisionConflict(
                    current.unwrap_or_else(|| SessionSkillState::empty(session_id, now)),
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

    pub(crate) async fn list_pending(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<SkillAttachmentProposal>, SessionSkillStateServiceError> {
        self.store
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

fn exclusive_group_replacements(
    current: &SessionSkillState,
    incoming_name: &SessionSkillName,
    incoming_group: Option<&str>,
    existing_groups: &BTreeMap<String, String>,
) -> Vec<String> {
    let Some(group) = incoming_group else {
        return Vec::new();
    };
    let mut replaced = current
        .active_attachments
        .iter()
        .filter(|attachment| {
            let name = attachment.skill_identity.stable_skill_name.as_str();
            name != incoming_name.as_str()
                && existing_groups.get(name).map(String::as_str) == Some(group)
        })
        .map(|attachment| {
            attachment
                .skill_identity
                .stable_skill_name
                .as_str()
                .to_owned()
        })
        .collect::<Vec<_>>();
    replaced.sort();
    replaced
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use anyhow::Result;
    use async_trait::async_trait;
    use zen_agent_domain::{
        SessionSkillAttachedBy, SessionSkillSourceKind, SkillAttachmentBudgetPosture,
        SkillAttachmentContentIdentity,
    };
    use zen_agent_ports::{
        CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    };

    use super::*;

    #[derive(Default)]
    struct FakeSessionSkillStore {
        proposals: Mutex<Vec<SkillAttachmentProposal>>,
        insert_count: Mutex<usize>,
        conflicts_remaining: Mutex<usize>,
        state: Mutex<Option<SessionSkillState>>,
        write_count: Mutex<usize>,
        force_conflict: Mutex<bool>,
    }

    impl FakeSessionSkillStore {
        fn insert_count(&self) -> usize {
            *self.insert_count.lock().expect("insert count lock")
        }

        fn set_conflicts(&self, count: usize) {
            *self.conflicts_remaining.lock().expect("conflict lock") = count;
        }
    }

    #[async_trait]
    impl SkillAttachmentProposalStorePort for FakeSessionSkillStore {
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

    impl FakeSessionSkillStore {
        fn write_count(&self) -> usize {
            *self.write_count.lock().expect("write count lock")
        }

        fn force_next_conflict(&self) {
            *self.force_conflict.lock().expect("force conflict lock") = true;
        }
    }

    #[async_trait]
    impl SessionSkillStateStorePort for FakeSessionSkillStore {
        async fn get_session_skill_state(
            &self,
            session_id: &SessionId,
        ) -> Result<Option<SessionSkillState>> {
            Ok(self
                .state
                .lock()
                .expect("state lock")
                .as_ref()
                .filter(|state| &state.session_id == session_id)
                .cloned())
        }

        async fn compare_and_swap_session_skill_state(
            &self,
            request: CompareAndSwapSessionSkillStateRequest,
        ) -> Result<CompareAndSwapSessionSkillStateOutcome> {
            *self.write_count.lock().expect("write count lock") += 1;
            let mut state = self.state.lock().expect("state lock");
            if std::mem::take(&mut *self.force_conflict.lock().expect("force conflict lock")) {
                return Ok(CompareAndSwapSessionSkillStateOutcome::Conflict {
                    current: state.clone(),
                });
            }
            let current_revision = state.as_ref().map_or(0, |state| state.revision);
            if current_revision != request.expected_revision {
                return Ok(CompareAndSwapSessionSkillStateOutcome::Conflict {
                    current: state.clone(),
                });
            }
            *state = Some(request.replacement.clone());
            Ok(CompareAndSwapSessionSkillStateOutcome::Applied(
                request.replacement,
            ))
        }
    }

    #[async_trait]
    impl SessionSkillConfirmationStorePort for FakeSessionSkillStore {
        async fn confirm_session_skill_attachment(
            &self,
            request: ConfirmSessionSkillAttachmentRequest,
        ) -> Result<ConfirmSessionSkillAttachmentOutcome> {
            let mut proposals = self.proposals.lock().expect("proposal lock");
            let Some(current) = proposals.iter_mut().find(|proposal| {
                proposal.session_id == request.session_id
                    && proposal.proposal_id == request.proposal_id
            }) else {
                return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalNotFound);
            };
            let mut state = self.state.lock().expect("state lock");
            if current.status == SkillAttachmentProposalStatus::Accepted
                && state.as_ref().is_some_and(|state| {
                    state.active_attachments.iter().any(|attachment| {
                        attachment.proposal_id.as_ref() == Some(&request.proposal_id)
                            && attachment
                                .skill_identity
                                .same_binding(&request.attachment.skill_identity)
                    })
                })
            {
                return Ok(ConfirmSessionSkillAttachmentOutcome::Idempotent {
                    proposal: current.clone(),
                    state: state.clone().expect("idempotent state"),
                });
            }
            if current.status != request.expected_proposal_status {
                return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict {
                    current: current.clone(),
                });
            }
            if state.as_ref().map_or(0, |state| state.revision) != request.expected_state_revision {
                return Ok(ConfirmSessionSkillAttachmentOutcome::StateConflict {
                    current: state.clone(),
                });
            }
            *current = request.accepted_proposal.clone();
            *state = Some(request.replacement_state.clone());
            Ok(ConfirmSessionSkillAttachmentOutcome::Applied {
                proposal: request.accepted_proposal,
                state: request.replacement_state,
            })
        }
    }

    fn identity(name: &str, hash: &str) -> Result<SkillAttachmentContentIdentity> {
        Ok(SkillAttachmentContentIdentity {
            identity_version: 1,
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

    fn validated(
        session_id: &SessionId,
        name: &str,
        hash: &str,
        now: OffsetDateTime,
    ) -> Result<ValidatedSessionSkillAttachment> {
        Ok(ValidatedSessionSkillAttachment {
            session_id: session_id.clone(),
            attachment: SessionSkillAttachment {
                skill_identity: identity(name, hash)?,
                proposal_id: None,
                attached_by: SessionSkillAttachedBy::OperatorCli,
                attached_at: now,
            },
            exclusive_group: None,
            existing_exclusive_groups: BTreeMap::new(),
        })
    }

    #[tokio::test]
    async fn proposal_creation_reuses_and_enforces_pending_limit() -> Result<()> {
        let store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(store.clone());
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
        let store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(store.clone());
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
        let store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(store.clone());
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

    #[tokio::test]
    async fn attach_detach_are_bounded_idempotent_and_revision_checked() -> Result<()> {
        let state_store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(state_store.clone());
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let state = service.get_state(&session_id, now).await?;
        assert_eq!(state.revision, 0);
        assert_eq!(state_store.write_count(), 0);

        let attached = service
            .upsert_validated_attachment(validated(&session_id, "docs", "sha256:a", now)?, 0)
            .await?;
        let UpsertSessionSkillOutcome::Attached(state) = attached.outcome else {
            panic!("first attach must apply")
        };
        assert_eq!(state.revision, 1);
        assert_eq!(state_store.write_count(), 1);

        assert!(matches!(
            service
                .upsert_validated_attachment(validated(&session_id, "docs", "sha256:a", now)?, 1)
                .await?
                .outcome,
            UpsertSessionSkillOutcome::AlreadyAttached(_)
        ));
        assert_eq!(state_store.write_count(), 1);
        assert!(matches!(
            service
                .upsert_validated_attachment(validated(&session_id, "docs", "sha256:b", now)?, 1)
                .await?
                .outcome,
            UpsertSessionSkillOutcome::Reattached(_)
        ));
        let reattached_state = service.get_state(&session_id, now).await?;
        assert_eq!(reattached_state.revision, 2);
        assert!(matches!(
            service
                .upsert_validated_attachment(validated(&session_id, "other", "sha256:o", now)?, 0)
                .await?
                .outcome,
            UpsertSessionSkillOutcome::RevisionConflict(_)
        ));
        assert_eq!(state_store.write_count(), 2);

        let mut revision = 2;
        for index in 1..MAX_ACTIVE_SESSION_SKILLS {
            let outcome = service
                .upsert_validated_attachment(
                    validated(
                        &session_id,
                        &format!("skill-{index}"),
                        &format!("sha256:{index}"),
                        now + time::Duration::seconds(index as i64),
                    )?,
                    revision,
                )
                .await?
                .outcome;
            let UpsertSessionSkillOutcome::Attached(state) = outcome else {
                panic!("bounded attach must apply")
            };
            revision = state.revision;
        }
        assert!(matches!(
            service
                .upsert_validated_attachment(
                    validated(&session_id, "overflow", "sha256:x", now)?,
                    revision
                )
                .await?
                .outcome,
            UpsertSessionSkillOutcome::ActiveLimitReached(_)
        ));

        let detached = service
            .detach(
                session_id.clone(),
                SessionSkillName::new("docs")?,
                revision,
                now + time::Duration::seconds(20),
            )
            .await?;
        let DetachSessionSkillOutcome::Detached(state) = detached else {
            panic!("existing attachment must detach")
        };
        assert_eq!(state.revision, revision + 1);
        let writes_after_detach = state_store.write_count();
        assert!(matches!(
            service
                .detach(
                    session_id.clone(),
                    SessionSkillName::new("docs")?,
                    state.revision,
                    now + time::Duration::seconds(21),
                )
                .await?,
            DetachSessionSkillOutcome::NotAttached(_)
        ));
        assert_eq!(state_store.write_count(), writes_after_detach);

        state_store.force_next_conflict();
        assert!(matches!(
            service
                .detach(
                    session_id,
                    SessionSkillName::new("skill-1")?,
                    state.revision,
                    now + time::Duration::seconds(22),
                )
                .await?,
            DetachSessionSkillOutcome::RevisionConflict(_)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn atomic_confirmation_accepts_validated_pending_proposal() -> Result<()> {
        let store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(store);
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let created = service
            .create_or_reuse_proposal(input(&session_id, "docs", "sha256:a", now)?)
            .await?;
        let pending = proposal(&created).clone();
        let attachment = SessionSkillAttachment {
            skill_identity: pending.skill_identity.clone(),
            proposal_id: Some(pending.proposal_id.clone()),
            attached_by: SessionSkillAttachedBy::OperatorCli,
            attached_at: now + time::Duration::seconds(1),
        };

        let outcome = service
            .confirm_validated_proposal(ConfirmValidatedProposalInput {
                proposal: pending,
                attachment,
                expected_revision: 0,
                now: now + time::Duration::seconds(1),
                exclusive_group: None,
                existing_exclusive_groups: BTreeMap::new(),
            })
            .await?;
        assert!(matches!(
            outcome.outcome,
            ConfirmValidatedProposalOutcome::Accepted { state, .. } if state.revision == 1
        ));
        Ok(())
    }

    #[tokio::test]
    async fn attaching_skill_in_same_exclusive_group_atomically_replaces_prior_member_and_keeps_ungrouped()
    -> Result<()> {
        let store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(store.clone());
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();

        let base = service
            .upsert_validated_attachment(validated(&session_id, "base-cli", "sha256:base", now)?, 0)
            .await?;
        assert!(base.replaced_skills.is_empty());
        assert!(matches!(base.outcome, UpsertSessionSkillOutcome::Attached(_)));

        let mut role_a = validated(
            &session_id,
            "role-a",
            "sha256:role-a",
            now + time::Duration::seconds(1),
        )?;
        role_a.exclusive_group = Some("role".to_owned());
        let role_a_result = service.upsert_validated_attachment(role_a, 1).await?;
        assert!(role_a_result.replaced_skills.is_empty());
        assert_eq!(store.write_count(), 2);

        let mut role_b = validated(
            &session_id,
            "role-b",
            "sha256:role-b",
            now + time::Duration::seconds(2),
        )?;
        role_b.exclusive_group = Some("role".to_owned());
        role_b
            .existing_exclusive_groups
            .insert("role-a".to_owned(), "role".to_owned());
        let result = service.upsert_validated_attachment(role_b, 2).await?;
        assert_eq!(result.replaced_skills, vec!["role-a".to_owned()]);
        let replaced_skills = result.replaced_skills.clone();
        let UpsertSessionSkillOutcome::Attached(state) = result.outcome else {
            panic!("exclusive group swap must apply in one CAS");
        };
        assert_eq!(store.write_count(), 3);
        assert_eq!(state.revision, 3);
        let active_names = state
            .active_attachments
            .iter()
            .map(|attachment| attachment.skill_identity.stable_skill_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(active_names, vec!["base-cli", "role-b"]);
        let attached_event = state
            .active_attachments
            .iter()
            .find(|attachment| attachment.skill_identity.stable_skill_name.as_str() == "role-b")
            .expect("role-b attachment");
        let payload = zen_agent_domain::SessionSkillMutationEventPayload::from_state(
            &state,
            attached_event,
            SessionSkillReasonCode::SessionAttached,
            now + time::Duration::seconds(2),
        )
        .with_replaced_skills(replaced_skills);
        let serialized = serde_json::to_string(&payload)?;
        assert!(
            serialized.contains("\"replaced_skills\":[\"role-a\"]"),
            "{serialized}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn set_and_clear_session_skill_stage_updates_revision_and_preserves_attachments() -> Result<()>
    {
        let store = Arc::new(FakeSessionSkillStore::default());
        let service = SessionSkillStateService::new(store.clone());
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let attached = service
            .upsert_validated_attachment(validated(&session_id, "base-cli", "sha256:base", now)?, 0)
            .await?;
        assert!(matches!(attached.outcome, UpsertSessionSkillOutcome::Attached(_)));

        let SetSessionSkillStageOutcome::Updated(staged) = service
            .set_session_skill_stage(session_id.clone(), Some("Review".to_owned()), 1, now)
            .await?
        else {
            panic!("stage set must apply");
        };
        assert_eq!(staged.active_stage.as_deref(), Some("review"));
        assert_eq!(staged.revision, 2);
        assert_eq!(staged.active_attachments.len(), 1);

        let SetSessionSkillStageOutcome::Updated(cleared) = service
            .set_session_skill_stage(session_id.clone(), None, 2, now)
            .await?
        else {
            panic!("stage clear must apply");
        };
        assert_eq!(cleared.active_stage, None);
        assert_eq!(cleared.revision, 3);
        assert_eq!(cleared.active_attachments.len(), 1);

        assert!(matches!(
            service
                .set_session_skill_stage(session_id, Some("bad stage".to_owned()), 3, now)
                .await,
            Err(error) if error.reason_code() == "skill.session.invalid_stage"
        ));
        Ok(())
    }
}
