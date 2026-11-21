//! Bounded provenance for committed handles and exact delivered tool messages.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use time::OffsetDateTime;
use zen_agent_domain::*;
use zen_agent_ports::KnowledgeFeedbackStorePort;

const POLICY: &str = "knowledge-policy-v1";
const MAX_BYTES: usize = 8 * 1024 * 1024;
#[derive(Clone)]
struct Entry {
    owner: RetrievalOwner,
    search: String,
    policy: String,
    reference: KnowledgeReference,
    expires: OffsetDateTime,
    fetched: bool,
    deliveries: Vec<(String, String)>,
    consumed: Option<(String, String)>,
    bytes: usize,
}
#[derive(Default)]
struct State {
    entries: BTreeMap<String, Entry>,
}
impl State {
    fn purge(&mut self, now: OffsetDateTime) {
        self.entries.retain(|_, e| now < e.expires);
    }
}
#[derive(Debug, Clone, Copy)]
pub struct KnowledgeTrackingDiagnostics {
    pub references: usize,
    pub retained_bytes: usize,
    pub dropped: u64,
}
pub struct KnowledgeUseTracker {
    store: Arc<dyn KnowledgeFeedbackStorePort>,
    enabled: AtomicBool,
    gate: tokio::sync::RwLock<()>,
    state: Mutex<State>,
    dropped: AtomicU64,
}
pub(crate) fn text_digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
pub(crate) fn owner_from_parts(
    user_id: zen_agent_domain::UserId,
    project_id: Option<zen_agent_domain::ProjectId>,
    workspace: &str,
    session: &str,
    task: &str,
    turn: &str,
    root: &std::path::Path,
) -> Result<RetrievalOwner> {
    let owner = RetrievalOwner {
        user_id,
        project_id,
        workspace_id: workspace.into(),
        session_id: SessionId(uuid::Uuid::parse_str(session)?),
        task_id: task.into(),
        turn_id: turn.into(),
        authorization_digest: text_digest(&serde_json::to_string(root)?),
    };
    validate_knowledge_feedback_owner(&owner)?;
    Ok(owner)
}
impl KnowledgeUseTracker {
    pub fn new(store: Arc<dyn KnowledgeFeedbackStorePort>) -> Self {
        Self {
            store,
            enabled: AtomicBool::new(false),
            gate: Default::default(),
            state: Default::default(),
            dropped: AtomicU64::new(0),
        }
    }
    pub async fn set_enabled(&self, enabled: bool) {
        if !enabled {
            self.stop_admission();
        }
        let _guard = self.gate.write().await;
        if !enabled {
            self.state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entries
                .clear();
        }
        self.enabled.store(enabled, Ordering::Release);
    }
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }
    pub fn stop_admission(&self) {
        self.enabled.store(false, Ordering::Release);
    }
    fn active(&self) -> Result<()> {
        ensure!(self.enabled(), "knowledge.feedback_disabled");
        Ok(())
    }
    pub fn diagnostics(&self) -> KnowledgeTrackingDiagnostics {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.purge(OffsetDateTime::now_utc());
        KnowledgeTrackingDiagnostics {
            references: s.entries.len(),
            retained_bytes: s.entries.values().map(|e| e.bytes).sum(),
            dropped: self.dropped.load(Ordering::Relaxed),
        }
    }
    fn dropped(&self, n: usize) {
        let _ = self
            .dropped
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_add(n as u64))
            });
    }
    async fn persist(&self, owner: &RetrievalOwner, events: Vec<KnowledgeUseEvent>) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        // One absolute deadline includes gate waiting and the drop counter.
        // Reserve 1ms for Tokio timer rounding; this is a 50ms soft I/O budget.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(49);
        let _guard = match tokio::time::timeout_at(deadline, self.gate.read()).await {
            Ok(g) => g,
            Err(_) => {
                self.dropped(events.len());
                anyhow::bail!("knowledge.feedback_tracking_dropped");
            }
        };
        self.active()?;
        let mut saved = 0;
        let result = tokio::time::timeout_at(deadline - Duration::from_millis(10), async {
            for e in &events {
                self.store.record_use(e).await?;
                saved += 1;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await;
        match result {
            Ok(Ok(())) => Ok(()),
            other => {
                self.dropped(events.len() - saved);
                // SQLite counts returned errors itself; timeouts need a
                // separate best-effort counter within the remaining budget.
                if other.is_err() {
                    let _ = tokio::time::timeout_at(
                        deadline,
                        self.store.note_dropped(&owner.workspace_id),
                    )
                    .await;
                }
                anyhow::bail!("knowledge.feedback_tracking_dropped")
            }
        }
    }
    pub async fn search_completed(
        &self,
        owner: &RetrievalOwner,
        tool_call_id: &str,
        result_count: u32,
        reason: Option<&str>,
    ) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.search_with_id(owner, &id, POLICY, tool_call_id, result_count, reason)
            .await?;
        Ok(id)
    }
    pub(crate) async fn search_with_id(
        &self,
        owner: &RetrievalOwner,
        id: &str,
        policy: &str,
        tool: &str,
        count: u32,
        reason: Option<&str>,
    ) -> Result<()> {
        let mut e = event(
            owner,
            id,
            policy,
            tool,
            KnowledgeUseKind::SearchCompleted,
            None,
        );
        e.result_count = Some(count);
        e.reason_code = reason.map(str::to_owned);
        self.persist(owner, vec![e]).await
    }
    pub(crate) fn bind_reference(
        &self,
        owner: &RetrievalOwner,
        search: &str,
        id: &str,
        reference: &KnowledgeReference,
        policy: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.active()?;
        validate_knowledge_feedback_owner(owner)?;
        for value in [search, id, policy, reference.source_id.as_str()] {
            validate_knowledge_feedback_id(value)?;
        }
        if let Some(v) = reference.content_digest.as_ref() {
            validate_knowledge_feedback_id(v.as_str())?;
        }
        let json = serde_json::to_vec(reference)?;
        ensure!(
            json.len() <= 4096,
            "knowledge.feedback_tracking_capacity_exceeded"
        );
        let reference: KnowledgeReference = serde_json::from_slice(&json)?;
        // Includes bounded strings, four receipts, map nodes and spare capacity.
        let bytes = 4096
            + json.len() * 2
            + owner.workspace_id.len() * 2
            + owner.task_id.len() * 2
            + owner.turn_id.len() * 2
            + owner.authorization_digest.len() * 2;
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        // Disable may have cleared the map while reference validation ran.
        self.active()?;
        state.purge(now);
        if let Some(e) = state.entries.get(id) {
            ensure!(
                e.owner == *owner
                    && e.search == search
                    && e.reference == reference
                    && e.policy == policy,
                "knowledge.feedback_event_conflict"
            );
            return Ok(());
        }
        let session_count = state
            .entries
            .values()
            .filter(|e| {
                e.owner.workspace_id == owner.workspace_id && e.owner.session_id == owner.session_id
            })
            .count();
        if session_count >= 128
            || state.entries.len() >= 2048
            || state.entries.values().map(|e| e.bytes).sum::<usize>() + bytes > MAX_BYTES
        {
            self.dropped(1);
            anyhow::bail!("knowledge.feedback_tracking_capacity_exceeded");
        }
        state.entries.insert(
            id.to_owned(),
            Entry {
                owner: owner.clone(),
                search: search.to_owned(),
                policy: policy.to_owned(),
                reference,
                expires: now + time::Duration::minutes(15),
                fetched: false,
                deliveries: vec![],
                consumed: None,
                bytes,
            },
        );
        Ok(())
    }
    fn entry(&self, owner: &RetrievalOwner, id: &str) -> Option<Entry> {
        if !self.enabled() {
            return None;
        }
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.purge(OffsetDateTime::now_utc());
        s.entries.get(id).filter(|e| e.owner == *owner).cloned()
    }
    pub(crate) fn search_for_reference(
        &self,
        owner: &RetrievalOwner,
        id: &str,
    ) -> Option<(String, KnowledgeReference)> {
        self.entry(owner, id).map(|e| (e.search, e.reference))
    }
    pub async fn fetched(
        &self,
        owner: &RetrievalOwner,
        search: &str,
        reference: &KnowledgeReference,
        tool: &str,
        succeeded: bool,
        reason: Option<&str>,
    ) -> Result<()> {
        self.active()?;
        let entries = {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            s.purge(OffsetDateTime::now_utc());
            s.entries
                .iter()
                .filter(|(_, e)| {
                    e.owner == *owner && e.search == search && e.reference == *reference
                })
                .map(|(id, e)| (id.clone(), e.clone()))
                .collect::<Vec<_>>()
        };
        let (_, entry) = entries
            .first()
            .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_source_unavailable"))?;
        let kind = if succeeded {
            KnowledgeUseKind::FetchSucceeded
        } else {
            KnowledgeUseKind::FetchFailed
        };
        let mut e = event(owner, search, &entry.policy, tool, kind, Some(reference));
        e.reason_code = reason.map(str::to_owned);
        self.persist(owner, vec![e]).await?;
        if succeeded {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            for (id, _) in entries {
                if let Some(e) = s.entries.get_mut(&id) {
                    e.fetched = true;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn delivered(
        &self,
        owner: &RetrievalOwner,
        id: &str,
        tool: &str,
        output: &str,
    ) -> Result<()> {
        self.active()?;
        validate_knowledge_feedback_id(tool)?;
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.purge(OffsetDateTime::now_utc());
        let e = s
            .entries
            .get_mut(id)
            .filter(|e| e.owner == *owner && e.fetched)
            .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_source_unavailable"))?;
        let receipt = (tool.to_owned(), text_digest(output));
        if !e.deliveries.contains(&receipt) {
            if e.deliveries.len() >= 4 {
                self.dropped(1);
                anyhow::bail!("knowledge.feedback_tracking_capacity_exceeded");
            }
            e.deliveries.push(receipt);
        }
        Ok(())
    }
    pub(crate) fn references_in_request(
        &self,
        owner: &RetrievalOwner,
        request: &ChatCompletionRequest,
    ) -> Vec<(String, String)> {
        if !self.enabled() {
            return vec![];
        }
        // Match actual tool role/call id and exact final guarded message digest.
        let messages = request
            .messages
            .iter()
            .filter(|m| {
                m.role == ModelMessageRole::Tool
                    && m.tool_name.as_deref() == Some("knowledge.fetch")
            })
            .filter_map(|m| {
                m.tool_call_id
                    .as_ref()
                    .filter(|id| id.len() <= 128)
                    .map(|id| (id.clone(), text_digest(&m.content)))
            })
            .collect::<BTreeSet<_>>();
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.purge(OffsetDateTime::now_utc());
        s.entries
            .iter()
            .filter(|(_, e)| e.owner == *owner && e.fetched)
            .filter_map(|(id, e)| {
                e.deliveries
                    .iter()
                    .find(|d| messages.contains(d))
                    .map(|(tool, _)| (id.clone(), tool.clone()))
            })
            .collect()
    }
    pub async fn consumed(
        &self,
        owner: &RetrievalOwner,
        request_id: &str,
        ids: &[String],
    ) -> Result<()> {
        ensure!(
            ids.len() <= 128,
            "knowledge.feedback_tracking_capacity_exceeded"
        );
        let receipts = ids
            .iter()
            .filter_map(|id| {
                let e = self.entry(owner, id)?;
                e.deliveries
                    .first()
                    .map(|(tool, _)| (id.clone(), tool.clone()))
            })
            .collect::<Vec<_>>();
        self.consumed_receipts(owner, request_id, &receipts).await
    }
    pub(crate) async fn consumed_receipts(
        &self,
        owner: &RetrievalOwner,
        request_id: &str,
        receipts: &[(String, String)],
    ) -> Result<()> {
        validate_knowledge_feedback_id(request_id)?;
        ensure!(
            receipts.len() <= 128,
            "knowledge.feedback_tracking_capacity_exceeded"
        );
        let mut events = Vec::new();
        let mut accepted = Vec::new();
        for (id, tool) in receipts
            .iter()
            .map(|(id, tool)| (id, tool))
            .collect::<BTreeMap<_, _>>()
        {
            if let Some(e) = self
                .entry(owner, id)
                .filter(|e| e.fetched && e.deliveries.iter().any(|(t, _)| t == tool))
            {
                let mut use_event = event(
                    owner,
                    &e.search,
                    &e.policy,
                    tool,
                    KnowledgeUseKind::ConsumedByModel,
                    Some(&e.reference),
                );
                use_event.model_request_id = Some(request_id.to_owned());
                events.push(use_event);
                accepted.push((id.clone(), tool.clone()));
            }
        }
        self.persist(owner, events).await?;
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        for (id, tool) in accepted {
            if let Some(e) = s.entries.get_mut(&id).filter(|e| e.owner == *owner) {
                e.consumed = Some((request_id.to_owned(), tool));
            }
        }
        Ok(())
    }
    pub async fn cited(
        &self,
        owner: &RetrievalOwner,
        completion: &str,
        ids: &[String],
    ) -> Result<()> {
        validate_knowledge_feedback_id(completion)?;
        ensure!(
            ids.len() <= 128,
            "knowledge.feedback_tracking_capacity_exceeded"
        );
        let mut events = Vec::new();
        for id in ids.iter().collect::<BTreeSet<_>>() {
            if let Some(e) = self.entry(owner, id) {
                if let Some((request, tool)) = e.consumed {
                    let mut use_event = event(
                        owner,
                        &e.search,
                        &e.policy,
                        &tool,
                        KnowledgeUseKind::CitedInFinal,
                        Some(&e.reference),
                    );
                    use_event.model_request_id = Some(request);
                    use_event.completion_event_id = Some(completion.to_owned());
                    events.push(use_event);
                }
            }
        }
        self.persist(owner, events).await
    }
    pub(crate) async fn cited_in_answer(
        &self,
        owner: &RetrievalOwner,
        completion: &str,
        text: &str,
    ) -> Result<()> {
        let targets = citation_targets(text);
        let ids = {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            s.purge(OffsetDateTime::now_utc());
            let mut ids = BTreeSet::new();
            for target in targets {
                let candidates = s
                    .entries
                    .iter()
                    .filter(|(id, e)| {
                        e.owner == *owner
                            && e.consumed.is_some()
                            && (id.as_str() == target || citation_uri(&e.reference) == target)
                    })
                    .collect::<Vec<_>>();
                let versions = candidates
                    .iter()
                    .map(|(_, e)| {
                        (
                            e.reference.source_id.as_str(),
                            e.reference.content_digest.as_ref().map(|v| v.as_str()),
                        )
                    })
                    .collect::<BTreeSet<_>>();
                if versions.len() == 1 {
                    ids.extend(candidates.into_iter().map(|(id, _)| id.clone()));
                }
            }
            ids.into_iter().collect::<Vec<_>>()
        };
        self.cited(owner, completion, &ids).await
    }
}
fn event(
    owner: &RetrievalOwner,
    search: &str,
    policy: &str,
    tool: &str,
    kind: KnowledgeUseKind,
    reference: Option<&KnowledgeReference>,
) -> KnowledgeUseEvent {
    KnowledgeUseEvent {
        event_id: uuid::Uuid::new_v4().to_string(),
        workspace_id: owner.workspace_id.clone(),
        session_id: owner.session_id.0.to_string(),
        task_id: owner.task_id.clone(),
        turn_id: owner.turn_id.clone(),
        authorization_digest: owner.authorization_digest.clone(),
        search_id: search.to_owned(),
        source_id: reference.map(|r| r.source_id.as_str().into()),
        content_version: reference
            .and_then(|r| r.content_digest.as_ref().map(|v| v.as_str().into())),
        policy_revision: policy.into(),
        tool_call_id: tool.into(),
        model_request_id: None,
        completion_event_id: None,
        result_count: None,
        reason_code: None,
        kind,
        recorded_at: OffsetDateTime::now_utc(),
    }
}
fn citation_uri(r: &KnowledgeReference) -> String {
    r.uri
        .as_ref()
        .map(|u| u.as_str().to_owned())
        .unwrap_or_else(|| {
            format!(
                "knowledge://{}/{}/{}{}",
                r.backend_id,
                r.source_id,
                r.document_id,
                r.chunk_id
                    .as_ref()
                    .map(|c| format!("#{c}"))
                    .unwrap_or_default()
            )
        })
}
fn citation_targets(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut code: Option<usize> = None;
    for line in text.lines() {
        // Be conservative about examples: indented blocks and multiline code
        // spans must not turn a copied citation marker into a usage claim.
        if code.is_none() && (line.starts_with("    ") || line.starts_with('\t')) {
            continue;
        }
        let line = line.trim_start();
        let marker = line.as_bytes().first().copied().unwrap_or(0);
        let run = line.bytes().take_while(|c| *c == marker).count();
        if matches!(marker, b'`' | b'~') && run >= 3 {
            if let Some((kind, count)) = fence {
                if marker == kind && run >= count && line[run..].trim().is_empty() {
                    fence = None;
                }
            } else {
                fence = Some((marker, run));
            }
            continue;
        }
        if fence.is_some() || line.starts_with('>') {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                let run = bytes[i..].iter().take_while(|c| **c == b'`').count();
                if code == Some(run) {
                    code = None;
                } else if code.is_none() {
                    code = Some(run);
                }
                i += run;
                continue;
            }
            if code.is_none()
                && (i == 0 || bytes[i - 1] != b'\\')
                && line[i..].starts_with("[source: ")
            {
                if let Some(end) = line[i + 9..].find(']') {
                    let target = &line[i + 9..i + 9 + end];
                    if !target.is_empty() && target.len() <= 2048 && result.len() < 128 {
                        result.insert(target.to_owned());
                    }
                    i += 9 + end + 1;
                    continue;
                }
            }
            i += line[i..].chars().next().unwrap().len_utf8();
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoopFeedbackStore;

    #[async_trait::async_trait]
    impl KnowledgeFeedbackStorePort for NoopFeedbackStore {
        async fn record_use(&self, _event: &KnowledgeUseEvent) -> Result<()> {
            Ok(())
        }
        async fn record_feedback(
            &self,
            _scope: &RetrievalOwner,
            _origin: KnowledgeFeedbackOrigin,
            _input: &KnowledgeFeedbackInput,
        ) -> Result<KnowledgeFeedbackReceipt> {
            anyhow::bail!("unused in tracking unit test")
        }
        async fn usage(&self, _query: &KnowledgeUsageQuery) -> Result<KnowledgeUsageReport> {
            anyhow::bail!("unused in tracking unit test")
        }
        async fn prune(&self, _now: OffsetDateTime, _limit: u16) -> Result<u32> {
            Ok(0)
        }
        async fn set_retention_days(&self, _days: u8) -> Result<()> {
            Ok(())
        }
        async fn note_dropped(&self, _workspace_id: &str) -> Result<()> {
            Ok(())
        }
    }

    fn oversized(text: &str) -> String {
        let mut s = String::with_capacity(4 * 1024 * 1024);
        s.push_str(text);
        s
    }

    fn entry_heap_capacity(id: &String, entry: &Entry) -> usize {
        let deliveries_cap = entry.deliveries.capacity() * std::mem::size_of::<(String, String)>()
            + entry
                .deliveries
                .iter()
                .map(|(tool, digest)| tool.capacity() + digest.capacity())
                .sum::<usize>();
        let consumed_cap = entry
            .consumed
            .as_ref()
            .map_or(0, |(req, tool)| req.capacity() + tool.capacity());
        id.capacity()
            + entry.owner.workspace_id.capacity()
            + entry.owner.task_id.capacity()
            + entry.owner.turn_id.capacity()
            + entry.owner.authorization_digest.capacity()
            + entry.search.capacity()
            + entry.policy.capacity()
            + entry.reference.heap_capacity()
            + deliveries_cap
            + consumed_cap
    }

    #[tokio::test]
    async fn oversized_spare_capacity_owner_and_reference_stay_within_charged_bytes_and_preserve_feedback_lifecycle(
    ) -> Result<()> {
        let tracker = KnowledgeUseTracker::new(Arc::new(NoopFeedbackStore));
        tracker.set_enabled(true).await;
        let now = OffsetDateTime::now_utc();
        let owner = RetrievalOwner {
            user_id: UserId::local_single_user(),
            project_id: None,
            workspace_id: oversized("ws-1"),
            session_id: SessionId(uuid::Uuid::new_v4()),
            task_id: oversized("task-1"),
            turn_id: oversized("turn-1"),
            authorization_digest: oversized(&"a".repeat(64)),
        };
        let reference = KnowledgeReference {
            backend_id: KnowledgeBackendId::new(oversized("zenkb"))?,
            source_id: KnowledgeSourceId::new(oversized("col-1"))?,
            document_id: KnowledgeDocumentId::new(oversized("doc-1"))?,
            chunk_id: Some(KnowledgeChunkId::new(oversized("chunk-1"))?),
            uri: Some(KnowledgeUri::new(oversized("https://example.invalid/doc#1"))?),
            content_digest: Some(KnowledgeContentDigest::new(oversized("digest-1"))?),
        };
        assert!(reference.heap_capacity() >= 20 * 1024 * 1024);

        tracker.bind_reference(&owner, "search-1", "ref-1", &reference, POLICY, now)?;
        tracker
            .fetched(&owner, "search-1", &reference, "call-1", true, None)
            .await?;
        for idx in 0..4 {
            tracker.delivered(&owner, "ref-1", &format!("call-{idx}"), &format!("out-{idx}"))?;
        }
        tracker.consumed(&owner, "req-1", &["ref-1".to_owned()]).await?;

        let state = tracker.state.lock().unwrap();
        let (id, entry) = state.entries.get_key_value("ref-1").expect("bound entry");
        assert!(entry.fetched);
        assert_eq!(entry.deliveries.len(), 4);
        assert!(entry.consumed.is_some());
        let retained = entry_heap_capacity(id, entry);
        assert!(
            retained <= entry.bytes,
            "retained heap capacity {retained} exceeded charged bytes {}",
            entry.bytes
        );
        assert!(
            retained < 16 * 1024,
            "spare capacity leaked into KnowledgeUseTracker: retained={retained}"
        );
        Ok(())
    }
}
