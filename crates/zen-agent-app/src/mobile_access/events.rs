//! Live, bounded projections. The runtime journal and access state remain authoritative.
use super::{service::timestamp, sessions::RemoteSessionService};
use crate::TrustedIngressContext;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use time::OffsetDateTime;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use zen_agent_domain::{mobile_access::*, RuntimeEventKind, RuntimeEventRecord};
use zen_agent_ports::mobile_access::BindingRegistryPort;
#[derive(Clone)]
pub struct RemoteEventHub {
    inner: Arc<Hub>,
}
struct Hub {
    sessions: RemoteSessionService,
    bindings: Arc<dyn BindingRegistryPort>,
    quotas: Mutex<HashMap<OwnerKey, Arc<Semaphore>>>,
    stop: CancellationToken,
    tracker: TaskTracker,
    accepting: Mutex<bool>,
}
pub struct RemoteEventSubscription {
    receiver: mpsc::Receiver<Value>,
    stop: CancellationToken,
    _permit: OwnedSemaphorePermit,
    _ingress: TrustedIngressContext,
}
impl RemoteEventSubscription {
    pub async fn next_event(&mut self) -> Option<Value> {
        tokio::select! {biased;_=self.stop.cancelled()=>None,event=self.receiver.recv()=>event}
    }
    pub async fn closed(&self) {
        self.stop.cancelled().await;
    }
}
impl Drop for RemoteEventSubscription {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
struct Projection {
    cursor: i64,
    seq: u64,
    revisions: HashMap<String, u64>,
    pending: HashMap<String, RuntimeEventRecord>,
}
impl RemoteEventHub {
    pub(crate) fn new(
        sessions: RemoteSessionService,
        bindings: Arc<dyn BindingRegistryPort>,
    ) -> Self {
        Self {
            inner: Arc::new(Hub {
                sessions,
                bindings,
                quotas: Mutex::new(HashMap::new()),
                stop: CancellationToken::new(),
                tracker: TaskTracker::new(),
                accepting: Mutex::new(true),
            }),
        }
    }
    pub fn close(&self) {
        if let Ok(mut accepting) = self.inner.accepting.lock() {
            *accepting = false;
            self.inner.stop.cancel();
            self.inner.tracker.close();
        }
    }
    pub async fn drain(&self) {
        self.close();
        self.inner.tracker.wait().await;
    }
    pub async fn subscribe(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<RemoteEventSubscription> {
        self.inner.sessions.get_session(p, id).await?;
        if self.inner.stop.is_cancelled() {
            return Err(AccessError::unavailable());
        }
        let permit = {
            let mut quotas = self
                .inner
                .quotas
                .lock()
                .map_err(|_| AccessError::unavailable())?;
            quotas
                .entry(p.owner.clone())
                .or_insert_with(|| Arc::new(Semaphore::new(2)))
                .clone()
                .try_acquire_owned()
                .map_err(|_| AccessError::new("event_capacity", 429, true))?
        };
        let (sender, receiver) = mpsc::channel(256);
        let stop = self.inner.stop.child_token();
        let cursor = self
            .inner
            .sessions
            .app
            .architecture()
            .remote_event_head(id)
            .await
            .map_err(|_| AccessError::unavailable())?;
        let hub = self.clone();
        let p = p.clone();
        let id = id.to_owned();
        let watch_stop = stop.clone();
        let identity = hub.inner.sessions.identity.clone();
        let auth = p.clone();
        let accepting = self
            .inner
            .accepting
            .lock()
            .map_err(|_| AccessError::unavailable())?;
        if !*accepting {
            return Err(AccessError::unavailable());
        }
        self.inner.tracker.spawn(async move {
            let mut interval=tokio::time::interval(Duration::from_secs(1));
            loop {tokio::select!{_=watch_stop.cancelled()=>break,_=interval.tick()=>{if identity.check(&auth).await.is_err(){watch_stop.cancel();break;}}}}
        });
        let run_stop = stop.clone();
        self.inner.tracker.spawn(async move {
            let mut state=Projection{cursor,seq:0,revisions:HashMap::new(),pending:HashMap::new()};
            let mut interval=tokio::time::interval(Duration::from_millis(50));interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select!{_=run_stop.cancelled()=>break,_=interval.tick()=>{}}
                let result=tokio::select!{_=run_stop.cancelled()=>break,result=hub.poll(&p,&id,&mut state,&sender)=>result};
                if result.is_err(){run_stop.cancel();break;}
            }
        });
        Ok(RemoteEventSubscription {
            receiver,
            stop,
            _permit: permit,
            _ingress: TrustedIngressContext::remote_sse(),
        })
    }
    fn emit(
        &self,
        state: &mut Projection,
        sender: &mpsc::Sender<Value>,
        id: &str,
        turn: &str,
        kind: &str,
        at: OffsetDateTime,
        data: Value,
    ) -> AccessResult<()> {
        state.seq = state
            .seq
            .checked_add(1)
            .ok_or_else(AccessError::invalid_result)?;
        let event = json!({"schema_version":"live-events-v1","session_id":id,"turn_id":turn,"type":kind,"occurred_at":timestamp(at)?,"seq":state.seq,"data":data});
        if event.to_string().len() > 65536 {
            return Err(AccessError::invalid_result());
        }
        sender
            .try_send(event)
            .map_err(|_| AccessError::unavailable())
    }
    async fn poll(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
        state: &mut Projection,
        sender: &mpsc::Sender<Value>,
    ) -> AccessResult<()> {
        // Read committed access state first, then drain its preceding core events.
        // This prevents an access terminal racing ahead of its final message projection.
        let admissions = self
            .inner
            .sessions
            .store
            .list_admissions(&p.owner, id, &PageQuery::new(20, None, None)?)
            .await?;
        let head = self
            .inner
            .sessions
            .app
            .architecture()
            .remote_event_head(id)
            .await
            .map_err(|_| AccessError::unavailable())?;
        let mut admitted = admissions
            .items
            .iter()
            .map(|r| r.turn_id.clone())
            .collect::<HashSet<_>>();
        let bindings = self
            .inner
            .bindings
            .list()?
            .into_iter()
            .map(|b| (b.normalized_tool_name(), b.id))
            .collect::<HashMap<_, _>>();
        while state.cursor < head {
            let events = self
                .inner
                .sessions
                .app
                .architecture()
                .remote_event_page(id, state.cursor)
                .await
                .map_err(|_| AccessError::unavailable())?;
            if events.is_empty() {
                break;
            }
            for event in events.into_iter().filter(|e| e.sequence_no <= head) {
                state.cursor = event.sequence_no;
                let payload: Value = serde_json::from_str(&event.payload_json)
                    .map_err(|_| AccessError::invalid_result())?;
                let Some(turn) = payload
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .filter(|t| uuid::Uuid::parse_str(t).is_ok())
                else {
                    continue;
                };
                if !admitted.contains(turn) {
                    if self
                        .inner
                        .sessions
                        .store
                        .get_admission(&p.owner, id, turn)
                        .await?
                        .is_none()
                    {
                        continue;
                    }
                    if admitted.len() >= 20 {
                        return Err(AccessError::unavailable());
                    }
                    admitted.insert(turn.to_owned());
                }
                match event.event_kind {
                    RuntimeEventKind::AssistantDelta => {
                        // The core marks its complete-answer compatibility event true;
                        // actual provider stream fragments are explicitly false.
                        if payload.get("is_final_delta").and_then(Value::as_bool) != Some(false) {
                            continue;
                        }
                        let Some(text) = payload.get("delta_text").and_then(Value::as_str) else {
                            continue;
                        };
                        if text.chars().count() > 16384 {
                            return Err(AccessError::invalid_result());
                        }
                        self.emit(
                            state,
                            sender,
                            id,
                            turn,
                            "message.delta",
                            event.recorded_at,
                            json!({"text":text}),
                        )?;
                    }
                    RuntimeEventKind::ToolCallStarted
                    | RuntimeEventKind::ToolCallCompleted
                    | RuntimeEventKind::ToolCallFailed => {
                        let Some(binding) = payload
                            .get("tool_name")
                            .and_then(Value::as_str)
                            .and_then(|n| bindings.get(n))
                        else {
                            continue;
                        };
                        let (kind, data) = match event.event_kind {
                            RuntimeEventKind::ToolCallStarted => {
                                ("tool.started", json!({"tool_binding_id":binding}))
                            }
                            RuntimeEventKind::ToolCallCompleted => {
                                ("tool.completed", json!({"tool_binding_id":binding}))
                            }
                            _ => (
                                "tool.failed",
                                json!({"tool_binding_id":binding,"code":"tool_failed"}),
                            ),
                        };
                        self.emit(state, sender, id, turn, kind, event.recorded_at, data)?;
                    }
                    RuntimeEventKind::AssistantTurnCompleted => {
                        if state.pending.len() >= 20 && !state.pending.contains_key(turn) {
                            return Err(AccessError::unavailable());
                        }
                        state.pending.insert(turn.into(), event);
                    }
                    _ => {}
                }
            }
        }
        let visible = admissions
            .items
            .iter()
            .map(|r| r.turn_id.clone())
            .collect::<HashSet<_>>();
        state.revisions.retain(|turn, _| visible.contains(turn));
        state.pending.retain(|turn, _| visible.contains(turn));
        for r in admissions.items {
            if state.revisions.get(&r.turn_id) == Some(&r.revision) {
                continue;
            }
            if r.status == PublicTurnStatus::Succeeded {
                if let Some(event) = state.pending.remove(&r.turn_id) {
                    let payload: zen_agent_domain::AssistantTurnCompletedPayload =
                        serde_json::from_str(&event.payload_json)
                            .map_err(|_| AccessError::invalid_result())?;
                    if payload.assistant_text.chars().count() > 65536 {
                        return Err(AccessError::invalid_result());
                    }
                    self.emit(
                        state,
                        sender,
                        id,
                        &r.turn_id,
                        "message.completed",
                        event.recorded_at,
                        json!({"message_id":event.event_id.0,"text":payload.assistant_text}),
                    )?;
                }
            }
            let kind = match r.status {
                PublicTurnStatus::Running => Some("turn.started"),
                PublicTurnStatus::Cancelling => Some("turn.cancelling"),
                PublicTurnStatus::Succeeded => Some("turn.succeeded"),
                PublicTurnStatus::Failed => Some("turn.failed"),
                PublicTurnStatus::Cancelled => Some("turn.cancelled"),
                PublicTurnStatus::Interrupted => Some("turn.interrupted"),
                _ => None,
            };
            if let Some(kind) = kind {
                let data = if r.status == PublicTurnStatus::Running {
                    json!({"status":r.status,"revision":r.revision})
                } else {
                    json!({"status":r.status,"revision":r.revision,"execution_blocked":r.execution_blocked})
                };
                self.emit(state, sender, id, &r.turn_id, kind, r.updated_at, data)?;
            }
            if !r.status.is_active() {
                state.pending.remove(&r.turn_id);
            }
            state.revisions.insert(r.turn_id, r.revision);
        }
        Ok(())
    }
}
