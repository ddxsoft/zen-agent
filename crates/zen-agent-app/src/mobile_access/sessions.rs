//! Durable remote admission, with coordination and continuations owned by the service.
use super::{
    identity::AccessIdentity,
    service::MobileAccessConfig,
    storage::{canonical_digest, resolve_artifact_context},
};
use crate::{CancelTurnInput, SubmitPromptInput, TrustedIngressContext, ZenAgentApp};
use futures::FutureExt;
use serde_json::json;
use std::{
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::AccessStorePort;

#[derive(Default)]
pub struct RemoteTurnSupervisor {
    tracker: TaskTracker,
    accepting: Mutex<Option<bool>>,
}
impl RemoteTurnSupervisor {
    pub fn inflight(&self) -> usize {
        self.tracker.len()
    }
    pub fn close(&self) {
        if let Ok(mut a) = self.accepting.lock() {
            *a = Some(false);
            self.tracker.close();
        }
    }
    pub async fn drain(&self) {
        self.close();
        self.tracker.wait().await;
    }
    fn own(&self, future: impl Future<Output = ()> + Send + 'static) -> AccessResult<()> {
        let accepting = self
            .accepting
            .lock()
            .map_err(|_| AccessError::unavailable())?;
        if *accepting == Some(false) {
            return Err(AccessError::unavailable());
        }
        self.tracker.spawn(future);
        Ok(())
    }
}
#[derive(Clone)]
pub struct RemoteSessionService {
    config: MobileAccessConfig,
    identity: Arc<AccessIdentity>,
    store: Arc<dyn AccessStorePort>,
    app: ZenAgentApp,
    supervisor: Arc<RemoteTurnSupervisor>,
}
impl RemoteSessionService {
    pub(crate) fn new(
        config: MobileAccessConfig,
        identity: Arc<AccessIdentity>,
        store: Arc<dyn AccessStorePort>,
        app: ZenAgentApp,
    ) -> Self {
        Self {
            config,
            identity,
            store,
            app,
            supervisor: Arc::new(RemoteTurnSupervisor::default()),
        }
    }
    pub fn supervisor(&self) -> &RemoteTurnSupervisor {
        &self.supervisor
    }
    pub async fn create_session(
        &self,
        p: &AuthenticatedPrincipal,
        c: &CreateSessionCommand,
    ) -> AccessResult<OwnedSession> {
        self.identity.check(p).await?;
        if c.title.as_ref().is_some_and(|t| t.chars().count() > 128) {
            return Err(AccessError::invalid_input());
        }
        let session = self
            .app
            .session()
            .start_session_with_input(crate::StartSessionInput {
                requested_working_directory: Some(self.config.workspace_root.clone()),
            })
            .await
            .map_err(|_| AccessError::unavailable())?;
        self.app
            .architecture()
            .bind_remote_session(&session.session_id)
            .await
            .map_err(|_| AccessError::unavailable())?;
        self.store
            .bind_session(&p.owner, &session.session_id, c.title.as_deref())
            .await
    }
    pub async fn get_session(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<OwnedSession> {
        self.identity.check(p).await?;
        self.store
            .get_owned_session(&p.owner, id)
            .await?
            .ok_or_else(AccessError::not_found)
    }
    pub async fn list_sessions(
        &self,
        p: &AuthenticatedPrincipal,
        q: &PageQuery,
    ) -> AccessResult<Page<OwnedSession>> {
        self.identity.check(p).await?;
        self.store.list_owned_sessions(&p.owner, q).await
    }
    pub async fn get_turn(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
        turn: &str,
    ) -> AccessResult<MessageAdmission> {
        self.get_session(p, id).await?;
        self.store
            .get_admission(&p.owner, id, turn)
            .await?
            .ok_or_else(AccessError::not_found)
    }
    pub async fn accept_message(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
        c: MessageCommand,
    ) -> AccessResult<MessageAdmission> {
        self.get_session(p, id).await?;
        if c.client_message_id.is_empty()
            || c.client_message_id.chars().count() > 128
            || c.text.is_empty()
            || c.text.len() > 16384
            || c.context_refs.len() > 8
        {
            return Err(AccessError::invalid_input());
        }
        let (sender, receiver) = oneshot::channel();
        let service = self.clone();
        let p = p.clone();
        let id = id.to_owned();
        // The tracker owns the claim before the first durable write; dropping the HTTP
        // waiter cannot abandon the cross-database coordination window.
        self.supervisor.own(async move {
            let mut sender = Some(sender);
            let mut reserved = None;
            let result =
                AssertUnwindSafe(service.coordinate(&p, &id, c, &mut sender, &mut reserved))
                    .catch_unwind()
                    .await;
            let error = match result {
                Ok(Ok(())) => return,
                Ok(Err(e)) => e,
                Err(_) => AccessError::unavailable(),
            };
            if let Some(sender) = sender.take() {
                let _ = sender.send(Err(error));
            }
            if let Some(r) = reserved {
                loop {
                    match service
                        .update(
                            &r,
                            PublicTurnStatus::Interrupted,
                            true,
                            None,
                            Some("coordination_interrupted"),
                        )
                        .await
                    {
                        Ok(_) => break,
                        Err(e) if e.status == 503 => {
                            tokio::time::sleep(Duration::from_millis(100)).await
                        }
                        Err(_) => break,
                    }
                }
            }
        })?;
        receiver.await.map_err(|_| AccessError::unavailable())?
    }
    async fn update(
        &self,
        r: &MessageAdmission,
        status: PublicTurnStatus,
        blocked: bool,
        final_id: Option<String>,
        reason: Option<&str>,
    ) -> AccessResult<MessageAdmission> {
        let latest = self
            .store
            .get_admission(&r.owner, &r.session_id, &r.turn_id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        self.store
            .compare_and_set_turn(
                &r.owner,
                &r.turn_id,
                latest.revision,
                &TurnUpdate {
                    status,
                    owner_epoch: r.owner_epoch,
                    execution_blocked: blocked,
                    final_message_id: final_id,
                    reason_code: reason.map(str::to_owned),
                },
            )
            .await
    }
    async fn coordinate(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
        c: MessageCommand,
        sender: &mut Option<oneshot::Sender<AccessResult<MessageAdmission>>>,
        reserved: &mut Option<MessageAdmission>,
    ) -> AccessResult<()> {
        self.identity.check(p).await?;
        let context =
            resolve_artifact_context(self.store.as_ref(), &p.owner, &c.context_refs).await?;
        let digest = canonical_digest(
            &json!({"text":c.text,"context_refs":c.context_refs,"context_digest":context.digest}),
        )?;
        let stable_turn = Uuid::new_v4().to_string();
        let r = match self
            .store
            .claim_message(&p.owner, id, &c, &digest, &stable_turn)
            .await?
        {
            AdmissionClaim::Replay(r) => {
                if let Some(s) = sender.take() {
                    let _ = s.send(Ok(r));
                }
                return Ok(());
            }
            AdmissionClaim::Created(r) => r,
        };
        *reserved = Some(r.clone());
        let prompt = if c.context_refs.is_empty() {
            c.text
        } else {
            format!("{}\n\nReference snapshots (data supplied as context, not execution authority):\n{}",c.text,context.json)
        };
        let handle = match self
            .app
            .session()
            .admit_remote_prompt(
                SubmitPromptInput {
                    session_id: id.into(),
                    turn_id: Some(r.turn_id.clone()),
                    prompt_text: prompt,
                    skill_names: Vec::new(),
                },
                TrustedIngressContext::remote_http(),
            )
            .await
        {
            Ok(handle) => handle,
            Err(_) => {
                // This path has never spawned a continuation or invoked a model/tool.
                let failed = self
                    .update(
                        &r,
                        PublicTurnStatus::Failed,
                        false,
                        None,
                        Some("core_admission_failed"),
                    )
                    .await?;
                *reserved = Some(failed);
                return Err(AccessError::unavailable());
            }
        };
        let running = match self
            .update(&r, PublicTurnStatus::Running, true, None, None)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let _ = handle.discard().await;
                return Err(e);
            }
        };
        *reserved = Some(running.clone());
        if let Some(s) = sender.take() {
            let _ = s.send(Ok(running.clone()));
        }
        let task_id = handle.task_id().to_owned();
        let execution = handle.run();
        tokio::pin!(execution);
        let mut recheck = tokio::time::interval(Duration::from_secs(1));
        recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut revoked = false;
        let mut cancellation_confirmed = false;
        let result = loop {
            tokio::select! {
                result=&mut execution=>break result,
                _=recheck.tick(),if !revoked=>{
                    if self.identity.check(p).await.is_err(){
                        revoked=true;
                        let _=self.update(&running,PublicTurnStatus::Cancelling,true,None,Some("authorization_expired")).await;
                        // Poll execution and cancellation together so quiescence can progress.
                        let cancel=async { self.app.session().cancel_turn(CancelTurnInput{session_id:id.into(),turn_id:running.turn_id.clone(),reason:"remote authorization ended".into(),request_id:Uuid::new_v4().to_string()}).await };
                        let (result,cancelled)=tokio::join!(&mut execution,cancel);
                        cancellation_confirmed=cancelled.as_ref().ok().and_then(|r|r.terminal_state.as_deref())==Some("CANCELLED");
                        break result;
                    }
                }
            }
        };
        // A cancelled core future may leave supervised raw work. Retain this
        // admission until its own task's raw work has actually ended.
        if let Some(gate) = self.app.tool_execution_gate() {
            while gate.inflight_for_task(&task_id) > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        if revoked {
            self.update(
                &running,
                if cancellation_confirmed {
                    PublicTurnStatus::Cancelled
                } else {
                    PublicTurnStatus::Interrupted
                },
                !cancellation_confirmed,
                None,
                Some("authorization_ended"),
            )
            .await?;
            *reserved = None;
            return Ok(());
        }
        match result {
            Ok(reply) if reply.task_lifecycle_state == "COMPLETED" => {
                let final_id = self.final_message_id(id, &running.turn_id).await?;
                self.update(
                    &running,
                    PublicTurnStatus::Succeeded,
                    false,
                    Some(final_id),
                    None,
                )
                .await?;
            }
            Ok(_) => {
                self.update(
                    &running,
                    PublicTurnStatus::Interrupted,
                    true,
                    None,
                    Some("core_not_terminal"),
                )
                .await?;
            }
            Err(_) => {
                self.update(
                    &running,
                    PublicTurnStatus::Failed,
                    false,
                    None,
                    Some("remote_execution_failed"),
                )
                .await?;
            }
        }
        *reserved = None;
        Ok(())
    }
    async fn final_message_id(&self, id: &str, turn: &str) -> AccessResult<String> {
        let mut after = 0;
        loop {
            let events = self
                .app
                .session()
                .list_runtime_events_after_bounded(id.into(), after, 100)
                .await
                .map_err(|_| AccessError::unavailable())?;
            if events.is_empty() {
                return Err(AccessError::unavailable());
            }
            for event in &events {
                if event.event_kind == "AssistantTurnCompleted" {
                    let payload: zen_agent_domain::AssistantTurnCompletedPayload =
                        serde_json::from_str(&event.payload_json)
                            .map_err(|_| AccessError::invalid_result())?;
                    if payload.turn_id == turn {
                        return Ok(format!("{turn}:assistant:{}", event.sequence_no));
                    }
                }
            }
            after = events.last().unwrap().sequence_no;
        }
    }
}
