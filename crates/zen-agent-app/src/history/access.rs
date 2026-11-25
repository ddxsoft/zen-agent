//! Current-turn authority. No constructor is exposed across the App boundary.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};
use zen_agent_domain::{
    HistoryAccessScope, RetrievalOwner, SessionAuthorityRestriction, SessionRecord,
    HISTORY_SESSION_LIMIT,
};
use zen_agent_ports::SessionStorePort;

use crate::session::{
    api::TrustedIngressContext,
    cancellation::{TurnExecutionContext, TurnHistoryLease},
};

#[derive(Debug)]
pub(crate) struct HistoryTurnGrant {
    owner: RetrievalOwner,
    canonical_root: PathBuf,
    lease: TurnHistoryLease,
}

impl HistoryTurnGrant {
    pub(crate) fn track_references(
        &self,
        references: crate::history::references::HistoryReferenceStore,
    ) -> Result<()> {
        self.ensure_active()?;
        self.lease.track_references(references)?;
        self.ensure_active()
    }
    pub(crate) fn ensure_active(&self) -> Result<()> {
        self.lease.validate(&self.owner)
    }
    pub(crate) fn cancellation_token(&self) -> Result<tokio_util::sync::CancellationToken> {
        self.lease.cancellation_token()
    }
    pub(crate) fn guard_context(&self) -> zen_agent_ports::ToolExecutionContext {
        zen_agent_ports::ToolExecutionContext {
            workspace_id: self.owner.workspace_id.clone(),
            session_id: self.owner.session_id.0.to_string(),
            task_id: self.owner.task_id.clone(),
            authorization_root: self.canonical_root.clone(),
            working_directory: self.canonical_root.clone(),
            sandbox_profile: zen_agent_domain::SandboxProfile::no_external_access(),
        }
    }
    pub(crate) async fn bind(
        session: &SessionRecord,
        ingress: &TrustedIngressContext,
        turn: &TurnExecutionContext,
    ) -> Result<Self> {
        ensure!(
            session.owner_id == zen_agent_domain::UserId::local_single_user(),
            "history.actor_required"
        );
        Self::bind_authorized(session, ingress, turn).await
    }
    #[allow(dead_code)] // Exercised via #[path] integration test v0223_history_tools.rs
    pub(crate) async fn bind_team(
        session: &SessionRecord,
        actor: &zen_agent_domain::ActorContext,
        sessions: &dyn SessionStorePort,
        ingress: &TrustedIngressContext,
        turn: &TurnExecutionContext,
    ) -> Result<Self> {
        ensure!(
            actor.user_id() != zen_agent_domain::UserId::local_single_user()
                && actor.on_behalf_of().is_none(),
            "history.access_denied"
        );
        let canonical = sessions
            .get_session_for_owner(&actor.user_id(), &session.session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("history.access_denied"))?;
        ensure!(canonical == *session, "history.access_denied");
        Self::bind_authorized(&canonical, ingress, turn).await
    }
    async fn bind_authorized(
        session: &SessionRecord,
        ingress: &TrustedIngressContext,
        turn: &TurnExecutionContext,
    ) -> Result<Self> {
        ensure!(
            ingress.allows_history_for_owner(session.owner_id),
            "history.trusted_local_ingress_required"
        );
        ensure!(
            turn.session_id() == session.session_id.0.to_string(),
            "history.turn_mismatch"
        );
        let canonical_root = tokio::fs::canonicalize(&session.authorization_root)
            .await
            .map_err(|_| anyhow::anyhow!("history.authorization_root_unavailable"))?;
        let result = Self {
            owner: RetrievalOwner {
                user_id: session.owner_id,
                project_id: session.project_id,
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.clone(),
                task_id: turn.task_id().to_owned(),
                turn_id: turn.turn_id().to_owned(),
                authorization_digest: String::new(),
            },
            canonical_root,
            lease: turn.history_lease(),
        };
        result.lease.validate(&result.owner)?;
        Ok(result)
    }

    pub(crate) fn ensure_context(&self, turn: &TurnExecutionContext) -> Result<()> {
        self.lease.ensure_context(turn)?;
        ensure!(
            turn.session_id() == self.owner.session_id.0.to_string()
                && turn.task_id() == self.owner.task_id
                && turn.turn_id() == self.owner.turn_id,
            "history.turn_mismatch"
        );
        self.lease.validate(&self.owner)
    }
}

#[derive(Clone)]
pub(crate) struct HistoryAccessService {
    sessions: Arc<dyn SessionStorePort>,
}

impl HistoryAccessService {
    pub(crate) fn new(sessions: Arc<dyn SessionStorePort>) -> Self {
        Self { sessions }
    }

    pub(crate) async fn resolve(&self, grant: &HistoryTurnGrant) -> Result<HistoryAccessScope> {
        grant.lease.validate(&grant.owner)?;
        self.validate_caller(grant).await?;
        let mut allowed = Vec::new();
        let mut cursor = None;
        let mut digest = Sha256::new();
        for value in [
            "history.scope.v2",
            &grant.owner.user_id.0.to_string(),
            &grant
                .owner
                .project_id
                .map(|id| id.0.to_string())
                .unwrap_or_default(),
            &grant.owner.workspace_id,
            &grant.owner.session_id.0.to_string(),
            &grant.owner.task_id,
            &grant.owner.turn_id,
        ] {
            digest_field(&mut digest, value.as_bytes());
        }
        digest_field(
            &mut digest,
            grant
                .canonical_root
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("history.authorization_root_unavailable"))?
                .as_bytes(),
        );
        // Bound discovery as well as the final authorization set. Refuse an
        // incomplete set instead of silently relying on the operator list cap.
        let mut discovered = 0;
        loop {
            grant.lease.validate(&grant.owner)?;
            let page = self
                .sessions
                .list_history_session_candidates_for_owner(
                    &grant.owner.user_id,
                    &grant.owner.workspace_id,
                    grant.owner.project_id.as_ref(),
                    cursor.as_ref(),
                    128,
                )
                .await?;
            ensure!(page.len() <= 128, "history.scope_store_contract");
            let page_len = page.len();
            for session in page {
                let key = session.session_id.clone();
                ensure!(
                    cursor
                        .as_ref()
                        .is_none_or(|previous: &zen_agent_domain::SessionId| previous.0 < key.0),
                    "history.scope_store_contract"
                );
                cursor = Some(key.clone());
                discovered += 1;
                ensure!(discovered <= 16_384, "history.scope_capacity_exceeded");
                ensure!(
                    session.owner_id == grant.owner.user_id
                        && session.project_id == grant.owner.project_id
                        && session.workspace_id == grant.owner.workspace_id,
                    "history.scope_store_contract"
                );
                if !restriction_allows_history(
                    &grant.owner.user_id,
                    self.sessions.session_authority_restriction(&key).await?,
                ) {
                    continue;
                }
                let Ok(root) = tokio::fs::canonicalize(&session.authorization_root).await else {
                    continue;
                };
                let root_matches = root == grant.canonical_root
                    || (grant.owner.user_id != zen_agent_domain::UserId::local_single_user()
                        && root.parent().is_some()
                        && root.parent() == grant.canonical_root.parent());
                if !root_matches {
                    continue;
                }
                ensure!(
                    allowed.len() < HISTORY_SESSION_LIMIT,
                    "history.scope_capacity_exceeded"
                );
                digest_field(&mut digest, key.0.as_bytes());
                digest_field(&mut digest, b"local_capable");
                digest_field(
                    &mut digest,
                    &session.updated_at.unix_timestamp_nanos().to_be_bytes(),
                );
                allowed.push(key);
            }
            if page_len < 128 {
                break;
            }
        }
        ensure!(
            allowed.contains(&grant.owner.session_id),
            "history.access_denied"
        );
        // Recheck after the asynchronous enumeration, and again at the service
        // return boundary when search/read is wired in subsequent tasks.
        self.validate_caller(grant).await?;
        grant.lease.validate(&grant.owner)?;
        let mut owner = grant.owner.clone();
        owner.authorization_digest = format!("{:x}", digest.finalize());
        Ok(HistoryAccessScope {
            owner,
            allowed_session_ids: allowed,
        })
    }

    async fn validate_caller(&self, grant: &HistoryTurnGrant) -> Result<()> {
        let session = if grant.owner.user_id == zen_agent_domain::UserId::local_single_user() {
            self.sessions.get_session(&grant.owner.session_id).await?
        } else {
            self.sessions
                .get_session_for_owner(&grant.owner.user_id, &grant.owner.session_id)
                .await?
        }
        .ok_or_else(|| anyhow::anyhow!("history.access_denied"))?;
        ensure!(
            session.owner_id == grant.owner.user_id
                && session.project_id == grant.owner.project_id
                && session.workspace_id == grant.owner.workspace_id
                && session.lifecycle_state == zen_agent_domain::SessionLifecycleState::Idle,
            "history.access_denied"
        );
        ensure!(
            restriction_allows_history(
                &grant.owner.user_id,
                self.sessions
                    .session_authority_restriction(&session.session_id)
                    .await?,
            ),
            "history.access_denied"
        );
        let root = tokio::fs::canonicalize(&session.authorization_root)
            .await
            .map_err(|_| anyhow::anyhow!("history.authorization_root_unavailable"))?;
        ensure!(
            root == grant.canonical_root,
            "history.authorization_root_changed"
        );
        Ok(())
    }
}

fn restriction_allows_history(
    owner_id: &zen_agent_domain::UserId,
    restriction: SessionAuthorityRestriction,
) -> bool {
    match restriction {
        SessionAuthorityRestriction::LocalCapable => true,
        SessionAuthorityRestriction::Restricted(
            zen_agent_domain::ExecutionOrigin::RemoteHttp
            | zen_agent_domain::ExecutionOrigin::RemoteSse,
        ) => *owner_id != zen_agent_domain::UserId::local_single_user(),
        _ => false,
    }
}

fn digest_field(digest: &mut Sha256, field: &[u8]) {
    digest.update((field.len() as u64).to_be_bytes());
    digest.update(field);
}
