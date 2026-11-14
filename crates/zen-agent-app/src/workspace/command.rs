use super::*;
use tokio_util::sync::CancellationToken;
use zen_agent_ports::{SessionCommand, SessionCommandOutput, SessionWorkspaceStorePort};

impl<S> WorkspaceService<S>
where
    S: zen_agent_ports::TeamAuditPort + TeamIdentityStorePort
        + WorkspaceStorePort
        + SessionStorePort
        + RuntimeEventStorePort
        + zen_agent_ports::WorkspaceFileStorePort
        + SessionWorkspaceStorePort,
{
    pub async fn open_session_process(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        command: SessionCommand,
        cancel: CancellationToken,
    ) -> Result<Box<dyn zen_agent_ports::SessionProcessPort>> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "container.process_open")?;
        event.session_id = Some(session.0.to_string());
        crate::team_audit::observe(self.store.as_ref(), event, Box::pin(async {
            self.prepare_session(actor, session, &[]).await?;
            let lock = super::session::session_lock(&self.data_root, session)?;
            let _guard = tokio::select! {guard=lock.lock()=>guard,_=cancel.cancelled()=>return Err(anyhow::anyhow!("turn.cancelled"))};
            let spec = self.authorized_container_spec(actor, session).await?;
            let state = self
                .store
                .session_workspace(&actor.user_id(), session)
                .await?
                .ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
            ensure!(
                state.state == "Ready" && state.slot_reserved,
                "session.not_prepared"
            );
            let port = self
                .session_containers
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))?;
            self.enforce_session_storage(&spec).await?;
            ensure!(!cancel.is_cancelled(), "turn.cancelled");
            let result = tokio::select! {result=port.open_process(&spec,command)=>result,_=cancel.cancelled()=>Err(anyhow::anyhow!("turn.cancelled"))};
            let result = self.finish_session_operation(&spec, result).await;
            self.store
                .touch_session_container(
                    &actor.user_id(),
                    session,
                    time::OffsetDateTime::now_utc().unix_timestamp(),
                )
                .await?;
            result
        })).await
    }

    /// None closes the process; Some exchanges bytes through the original bounded protocol.
    pub async fn session_process_exchange(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        process: &mut dyn zen_agent_ports::SessionProcessPort,
        payload: Option<Vec<u8>>,
        timeout_secs: u64,
        max_output_bytes: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>> {
        let lock = super::session::session_lock(&self.data_root, session)?;
        let _guard = tokio::select! {guard=lock.lock()=>guard,_=cancel.cancelled()=>return Err(anyhow::anyhow!("turn.cancelled"))};
        let spec = self.authorized_container_spec(actor, session).await?;
        let port = self
            .session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))?;
        let operation = async {
            let state = self
                .store
                .session_workspace(&actor.user_id(), session)
                .await?
                .ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
            ensure!(
                state.state == "Ready"
                    && state.slot_reserved
                    && port.reconcile(&spec).await?
                        == zen_agent_ports::SessionContainerObservation::Running,
                "session.stdio_closed"
            );
            if payload.is_some() {
                self.enforce_session_storage(&spec).await?;
            }
            match payload {
                Some(bytes) => {
                    process
                        .exchange(bytes, timeout_secs, max_output_bytes)
                        .await
                }
                None => process.close().await.map(|_| Vec::new()),
            }
        };
        let result = tokio::select! {result=operation=>result,_=cancel.cancelled()=>Err(anyhow::anyhow!("turn.cancelled"))};
        let result = self.finish_session_operation(&spec, result).await;
        self.store
            .touch_session_container(
                &actor.user_id(),
                session,
                time::OffsetDateTime::now_utc().unix_timestamp(),
            )
            .await?;
        result
    }

    pub fn session_execution_identity(&self) -> Result<String> {
        self.session_containers
            .as_ref()
            .and_then(|port| port.execution_identity())
            .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))
    }
    /// Serializes execution with input preparation, stop, maintenance and export.
    /// Cancellation stops the verified container, including detached descendants.
    pub async fn execute_session_command(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        command: SessionCommand,
        cancel: CancellationToken,
    ) -> Result<SessionCommandOutput> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "container.command")?;
        event.session_id = Some(session.0.to_string());
        crate::team_audit::observe(self.store.as_ref(), event, Box::pin(async {
            ensure!(!cancel.is_cancelled(), "turn.cancelled");
            self.prepare_session(actor, session, &[]).await?;
            let lock = super::session::session_lock(&self.data_root, session)?;
            let _guard = tokio::select! { guard=lock.lock()=>guard, _=cancel.cancelled()=>return Err(anyhow::anyhow!("turn.cancelled")) };
            let spec = self.authorized_container_spec(actor, session).await?;
            let state = self
                .store
                .session_workspace(&actor.user_id(), session)
                .await?
                .ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
            ensure!(
                state.state == "Ready" && state.slot_reserved,
                "session.not_prepared"
            );
            let port = self
                .session_containers
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))?;
            self.enforce_session_storage(&spec).await?;
            ensure!(!cancel.is_cancelled(), "turn.cancelled");
            let result = tokio::select! {
                result=port.exec(&spec,command)=>result,
                _=cancel.cancelled()=>Err(anyhow::anyhow!("turn.cancelled")),
            };
            let result = result.and_then(|output| {
                ensure!(output.exit_code != 75, "session.command_limit");
                Ok(output)
            });
            let result = self.finish_session_operation(&spec, result).await;
            self.store
                .touch_session_container(
                    &actor.user_id(),
                    session,
                    time::OffsetDateTime::now_utc().unix_timestamp(),
                )
                .await?;
            result
        })).await
    }
}
