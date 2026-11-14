use super::*;
use zen_agent_adapters::workspace_storage::WorkspaceFileStorage;
use zen_agent_domain::{
    RepositoryCandidateRecord, RepositoryPublishCandidate, RepositoryPublishOutcome,
};
use zen_agent_ports::{SessionCommand, SessionWorkspaceStorePort};

const BUNDLE_LIMIT: usize = 16 * 1024 * 1024;
// Retained while Ready: bundle plus a bounded, fresh verification/publish job.
const CANDIDATE_RESERVE: u64 = 116 * 1024 * 1024;

impl<S> WorkspaceService<S>
where
    S: zen_agent_ports::TeamAuditPort
        + TeamIdentityStorePort
        + WorkspaceStorePort
        + SessionStorePort
        + RuntimeEventStorePort
        + zen_agent_ports::WorkspaceFileStorePort
        + SessionWorkspaceStorePort,
{
    fn candidate_storage(&self) -> Result<WorkspaceFileStorage> {
        WorkspaceFileStorage::new(&self.data_root.join("repository-candidates"))
    }

    pub async fn prepare_repository_publish(
        &self,
        actor: &ActorContext,
        id: &SessionId,
        sha: &str,
    ) -> Result<RepositoryPublishCandidate> {
        let mut event =
            zen_agent_domain::TeamAuditEvent::new(Some(actor), "repository.candidate_prepare")?;
        event.session_id = Some(id.0.to_string());
        crate::team_audit::observe(
            self.store.as_ref(),
            event,
            Box::pin(async {
                self.check_actor(actor).await?;
                let repos = self.repositories()?;
                let transfer = repos
                    .transfer
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("repository.transfer_not_configured"))?;
                let mut c = repos
                    .store
                    .begin_repository_candidate(
                        &actor.user_id(),
                        id,
                        sha,
                        CANDIDATE_RESERVE,
                        self.file_limits.private_bytes,
                        OffsetDateTime::now_utc().unix_timestamp(),
                    )
                    .await?
                    .candidate;
                let staging = self.data_root.join("repository-jobs");
                let operation = async {
                    let output = self
                        .execute_session_command(
                            actor,
                            id,
                            SessionCommand {
                                argv: vec![
                                    "/opt/zen-agent/session-worker".into(),
                                    "--repository-bundle".into(),
                                    sha.into(),
                                ],
                                cwd: "/workspace/repo".into(),
                                stdin: vec![],
                                timeout_secs: 45,
                                max_output_bytes: BUNDLE_LIMIT,
                            },
                            tokio_util::sync::CancellationToken::new(),
                        )
                        .await?;
                    ensure!(
                        output.exit_code == 0
                            && !output.stdout.is_empty()
                            && output.stdout.len() <= BUNDLE_LIMIT,
                        "repository.bundle_export_failed"
                    );
                    c.size = output.stdout.len() as u64;
                    let stored = self
                        .candidate_storage()?
                        .write_stream(&c.candidate_id, c.size, output.stdout.as_slice())
                        .await?;
                    c.bundle_hash = stored;
                    let credential = repos
                        .validate_binding(actor, &c.binding, c.credential_version)
                        .await?;
                    let token = repos.secrets.get(&credential.secret_ref).await?;
                    let verified = transfer
                        .verify_candidate(&c, &token, &output.stdout, &staging)
                        .await?;
                    transfer.cleanup_job(&c.candidate_id, &staging).await?;
                    c.expected_remote_sha = verified.expected_remote_sha;
                    c.summary = verified.summary;
                    repos.store.finish_repository_candidate(&c).await?;
                    Ok(c.clone())
                }
                .await;
                if operation.is_err() {
                    let cleaned = transfer
                        .cleanup_job(&c.candidate_id, &staging)
                        .await
                        .is_ok();
                    // Partial bytes stay charged until startup proves worker cleanup.
                    let actual = if cleaned {
                        self.discard_candidate_bytes(&c)
                            .map(|_| 0)
                            .unwrap_or(CANDIDATE_RESERVE)
                    } else {
                        CANDIDATE_RESERVE
                    };
                    repos
                        .store
                        .settle_repository_candidate(
                            &actor.user_id(),
                            &c.candidate_id,
                            "Failed",
                            cleaned,
                            actual,
                        )
                        .await?;
                }
                operation
            }),
        )
        .await
    }

    async fn checked_candidate(
        &self,
        actor: &ActorContext,
        id: &SessionId,
        candidate_id: &str,
    ) -> Result<RepositoryCandidateRecord> {
        self.check_actor(actor).await?;
        let record = self
            .repositories()?
            .store
            .repository_candidate(&actor.user_id(), candidate_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("repository.candidate_unavailable"))?;
        ensure!(
            record.candidate.session_id == *id,
            "repository.candidate_unavailable"
        );
        self.check_file_workspace(actor, &record.candidate.workspace_id)
            .await?;
        self.repositories()?
            .validate_binding(
                actor,
                &record.candidate.binding,
                record.candidate.credential_version,
            )
            .await?;
        ensure!(
            record.candidate.expires_at > OffsetDateTime::now_utc().unix_timestamp(),
            "repository.candidate_expired"
        );
        Ok(record)
    }

    pub async fn repository_candidate_for_approval(
        &self,
        actor: &ActorContext,
        id: &SessionId,
        candidate_id: &str,
    ) -> Result<RepositoryPublishCandidate> {
        let record = self.checked_candidate(actor, id, candidate_id).await?;
        ensure!(record.state == "Ready", "repository.candidate_unavailable");
        let c = record.candidate;
        self.candidate_storage()?
            .read(&c.candidate_id, c.size, &c.bundle_hash)?;
        Ok(c)
    }

    pub async fn publish_approved_repository(
        &self,
        actor: &ActorContext,
        id: &SessionId,
        sealed: &RepositoryPublishCandidate,
    ) -> Result<RepositoryPublishOutcome> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "repository.publish")?;
        event.session_id = Some(id.0.to_string());
        event.candidate_id = Some(sealed.candidate_id.clone());
        event.head_sha = Some(sealed.head_sha.clone());
        crate::team_audit::observe(
            self.store.as_ref(),
            event,
            Box::pin(async {
                let record = self
                    .checked_candidate(actor, id, &sealed.candidate_id)
                    .await?;
                ensure!(record.candidate == *sealed, "repository.candidate_changed");
                let repos = self.repositories()?;
                let transfer = repos
                    .transfer
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("repository.transfer_not_configured"))?;
                repos
                    .store
                    .claim_repository_publish(
                        &actor.user_id(),
                        &sealed.candidate_id,
                        OffsetDateTime::now_utc().unix_timestamp(),
                    )
                    .await?;
                let staging = self.data_root.join("repository-jobs");
                let operation = async {
                    let bundle = self.candidate_storage()?.read(
                        &sealed.candidate_id,
                        sealed.size,
                        &sealed.bundle_hash,
                    )?;
                    let credential = repos
                        .validate_binding(actor, &sealed.binding, sealed.credential_version)
                        .await?;
                    let token = repos.secrets.get(&credential.secret_ref).await?;
                    transfer
                        .publish_candidate(sealed, &token, &bundle, &staging)
                        .await
                }
                .await;
                let cleaned = transfer
                    .cleanup_job(&sealed.candidate_id, &staging)
                    .await
                    .is_ok();
                let state = operation
                    .as_ref()
                    .map(|r| r.publish_status.as_str())
                    .unwrap_or("NeedsAttention");
                repos
                    .store
                    .settle_repository_candidate(
                        &actor.user_id(),
                        &sealed.candidate_id,
                        state,
                        cleaned,
                        sealed.size,
                    )
                    .await?;
                ensure!(cleaned, "repository.publish_needs_attention");
                let outcome = operation?;
                if outcome.publish_status == "RemoteConflict" {
                    anyhow::bail!("repository.remote_conflict");
                }
                Ok(outcome)
            }),
        )
        .await
    }

    fn discard_candidate_bytes(&self, c: &RepositoryPublishCandidate) -> Result<()> {
        let id = uuid::Uuid::parse_str(&c.candidate_id)?;
        ensure!(
            id.to_string() == c.candidate_id,
            "repository.invalid_candidate"
        );
        let root = self.data_root.join("repository-candidates");
        if !root.exists() {
            return Ok(());
        }
        // The canonical private storage root and server UUID bound both paths.
        self.candidate_storage()?;
        for name in [c.candidate_id.clone(), format!("{}.part", c.candidate_id)] {
            match std::fs::remove_file(root.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    pub(crate) async fn expire_repository_candidates(&self, now: i64) -> Result<()> {
        let Some(repos) = &self.repositories else {
            return Ok(());
        };
        let mut after = String::new();
        let mut failed = false;
        loop {
            let page = repos
                .store
                .pending_repository_candidates(now, &after)
                .await?;
            let count = page.len();
            for record in page {
                after = record.candidate.candidate_id.clone();
                let result: Result<()> = async {
                    if !matches!(
                        record.state.as_str(),
                        "Preparing" | "Publishing" | "InFlight" | "Uncertain"
                    ) && record.candidate.expires_at <= now
                    {
                        let mut audit = zen_agent_domain::TeamAuditEvent::new(
                            None,
                            "repository.candidate_expire",
                        )?;
                        audit.on_behalf_of_user_id = Some(record.candidate.owner_id.0.to_string());
                        audit.session_id = Some(record.candidate.session_id.0.to_string());
                        audit.candidate_id = Some(record.candidate.candidate_id.clone());
                        audit.head_sha = Some(record.candidate.head_sha.clone());
                        crate::team_audit::observe(
                            self.store.as_ref(),
                            audit,
                            Box::pin(async {
                                self.discard_candidate_bytes(&record.candidate)?;
                                repos
                                    .store
                                    .settle_repository_candidate(
                                        &record.candidate.owner_id,
                                        &record.candidate.candidate_id,
                                        "Expired",
                                        true,
                                        0,
                                    )
                                    .await?;
                                Ok(())
                            }),
                        )
                        .await?;
                    }
                    Ok(())
                }
                .await;
                if result.is_err() {
                    failed = true;
                    tracing::warn!(candidate_id=%after, reason_code="repository.expiry_pending");
                }
            }
            if count < 100 {
                break;
            }
        }
        ensure!(!failed, "repository.expiry_pending");
        Ok(())
    }

    /// Startup only: stop the exact old job, then observe the remote. Never push.
    pub(crate) async fn reconcile_repository_candidates(&self) -> Result<()> {
        let event = zen_agent_domain::TeamAuditEvent::new(None, "repository.candidate_reconcile")?;
        crate::team_audit::observe(
            self.store.as_ref(),
            event,
            Box::pin(async {
                let Some(repos) = &self.repositories else {
                    return Ok(());
                };
                let Some(transfer) = &repos.transfer else {
                    return Ok(());
                };
                let now = OffsetDateTime::now_utc().unix_timestamp();
                let staging = self.data_root.join("repository-jobs");
                let mut after = String::new();
                let mut failed = false;
                loop {
                    let page = repos.store.pending_repository_candidates(now, &after).await?;
                    let count = page.len();
                    for record in page {
                        after = record.candidate.candidate_id.clone();
                        let result: Result<()> = async {
                            let c = record.candidate;
                            let stopped = transfer
                                .cleanup_job(&c.candidate_id, &staging)
                                .await
                                .is_ok();
                            if !stopped {
                                if matches!(
                                    record.state.as_str(),
                                    "Preparing" | "Publishing" | "InFlight" | "Uncertain"
                                ) {
                                    repos
                                        .store
                                        .settle_repository_candidate(
                                            &c.owner_id,
                                            &c.candidate_id,
                                            "NeedsAttention",
                                            false,
                                            record.reserved_bytes,
                                        )
                                        .await?;
                                }
                                return Ok(());
                            }
                            if record.state == "Preparing"
                                || (record.state == "Uncertain" && record.approval_request_id.is_none())
                            {
                                let bytes = if self.discard_candidate_bytes(&c).is_ok() {
                                    0
                                } else {
                                    record.reserved_bytes
                                };
                                repos
                                    .store
                                    .settle_repository_candidate(
                                        &c.owner_id,
                                        &c.candidate_id,
                                        "Failed",
                                        true,
                                        bytes,
                                    )
                                    .await?;
                            } else if matches!(
                                record.state.as_str(),
                                "Publishing" | "InFlight" | "Uncertain"
                            ) {
                                let observation = async {
                                    let credential = repos
                                        .store
                                        .validate_repository_binding(
                                            &c.owner_id,
                                            &c.binding,
                                            c.credential_version,
                                        )
                                        .await?;
                                    let token = repos.secrets.get(&credential.secret_ref).await?;
                                    transfer.probe_candidate(&c, &token, &staging).await
                                }
                                .await;
                                let state = if observation
                                    .is_ok_and(|sha| sha.as_deref() == Some(c.head_sha.as_str()))
                                {
                                    "Published"
                                } else {
                                    "NeedsAttention"
                                };
                                let cleaned = transfer
                                    .cleanup_job(&c.candidate_id, &staging)
                                    .await
                                    .is_ok();
                                repos
                                    .store
                                    .settle_repository_candidate(
                                        &c.owner_id,
                                        &c.candidate_id,
                                        state,
                                        cleaned,
                                        c.size,
                                    )
                                    .await?;
                            } else if c.expires_at <= now && self.discard_candidate_bytes(&c).is_ok() {
                                repos
                                    .store
                                    .settle_repository_candidate(
                                        &c.owner_id,
                                        &c.candidate_id,
                                        "Expired",
                                        true,
                                        0,
                                    )
                                    .await?;
                            }
                            Ok(())
                        }
                        .await;
                        if result.is_err() {
                            failed = true;
                            tracing::warn!(candidate_id=%after, reason_code="repository.recovery_pending");
                        }
                    }
                    if count < 100 {
                        break;
                    }
                }
                ensure!(!failed, "repository.recovery_pending");
                Ok(())
            }),
        )
        .await
    }
}
