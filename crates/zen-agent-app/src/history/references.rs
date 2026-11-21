//! Shared in-process history handle quota. Only committed handles can resolve.
use crate::shared::handle_cache::{
    CacheError, CacheQuotas, EvictionPolicy, PreparedItem, ScopedLeaseCache,
};
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zen_agent_domain::{
    HistoryAccessScope, HistoryAnchor, HistoryRead, HistorySearch, RetrievalOwner, SessionId,
};

const TTL: Duration = Duration::from_secs(15 * 60);
const GLOBAL_HANDLES: usize = 2048;
const SESSION_HANDLES: usize = 128;
const GLOBAL_BYTES: usize = 8 * 1024 * 1024;

type Cache = ScopedLeaseCache<SessionId, HistoryEntry, Instant>;

#[derive(Clone)]
pub(crate) struct HistoryReferenceStore(Arc<Mutex<Cache>>);

impl Default for HistoryReferenceStore {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(SESSION_HANDLES),
                session_bytes: None,
                global_handles: GLOBAL_HANDLES,
                global_bytes: GLOBAL_BYTES,
            },
            EvictionPolicy::HardReject,
        ))))
    }
}

struct HistoryEntry {
    owner: RetrievalOwner,
    payload: Handle,
}

pub(crate) struct HistoryReferenceLease {
    store: HistoryReferenceStore,
    handles: Vec<String>,
    pending: bool,
}

#[derive(Clone, serde::Serialize)]
enum Handle {
    Search {
        binding: String,
        backend: String,
    },
    Message {
        anchor: HistoryAnchor,
    },
    Read {
        anchor: HistoryAnchor,
        reference: String,
        before: u8,
        after: u8,
        backend: String,
    },
}

fn map_cache_error(err: CacheError) -> anyhow::Error {
    match err {
        CacheError::Unavailable => anyhow::anyhow!("history.reference_unavailable"),
        CacheError::CapacityExceeded | CacheError::ClockOverflow => {
            anyhow::anyhow!("history.reference_capacity_exceeded")
        }
    }
}

impl HistoryReferenceStore {
    pub(crate) fn same_store(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub(crate) fn clear(&self) {
        if let Ok(mut cache) = self.0.lock() {
            cache.clear(|_, _| {});
        }
    }
    pub(crate) fn revoke_turn(&self, session: &str, task: &str, turn: &str) {
        if let Ok(mut cache) = self.0.lock() {
            cache.retain(
                |_, e| {
                    !(e.value.owner.session_id.0.to_string() == session
                        && e.value.owner.task_id == task
                        && e.value.owner.turn_id == turn)
                },
                |_, _| {},
            );
        }
    }
    pub(crate) fn revoke_issued(
        &self,
        context: &zen_agent_ports::ToolExecutionContext,
        ids: &[&str],
    ) {
        if let Ok(mut cache) = self.0.lock() {
            cache.retain(
                |id, e| {
                    !(ids.contains(&id)
                        && e.value.owner.workspace_id == context.workspace_id
                        && e.value.owner.session_id.0.to_string() == context.session_id
                        && e.value.owner.task_id == context.task_id)
                },
                |_, _| {},
            );
        }
    }
    #[cfg(test)]
    pub(crate) fn prepare_search(
        &self,
        owner: &RetrievalOwner,
        query: &HistorySearch,
        backend: &str,
    ) -> Result<HistoryReferenceLease> {
        ensure!(backend.len() <= 256, "history.invalid_cursor");
        self.prepare(
            owner,
            vec![Handle::Search {
                binding: query_digest(query)?,
                backend: backend.into(),
            }],
        )
    }
    pub(crate) fn prepare_search_page(
        &self,
        scope: &HistoryAccessScope,
        query: &HistorySearch,
        anchors: &[HistoryAnchor],
        cursor: Option<&str>,
    ) -> Result<HistoryReferenceLease> {
        ensure!(
            anchors.len() <= 20
                && anchors
                    .iter()
                    .all(|a| scope.allowed_session_ids.contains(&a.session_id)),
            "history.access_denied"
        );
        let mut payloads: Vec<_> = anchors
            .iter()
            .map(|a| Handle::Message { anchor: a.clone() })
            .collect();
        if let Some(backend) = cursor {
            ensure!(backend.len() <= 256, "history.invalid_cursor");
            payloads.push(Handle::Search {
                binding: query_digest(query)?,
                backend: backend.into(),
            });
        }
        self.prepare(&scope.owner, payloads)
    }
    pub(crate) fn prepare_read(
        &self,
        scope: &HistoryAccessScope,
        anchor: &HistoryAnchor,
        query: &HistoryRead,
        backend: &str,
    ) -> Result<HistoryReferenceLease> {
        query.validate()?;
        ensure!(backend.len() <= 256, "history.invalid_cursor");
        self.prepare(
            &scope.owner,
            vec![Handle::Read {
                anchor: anchor.clone(),
                reference: query.reference.clone(),
                before: query.before,
                after: query.after,
                backend: backend.into(),
            }],
        )
    }
    fn prepare(
        &self,
        owner: &RetrievalOwner,
        payloads: Vec<Handle>,
    ) -> Result<HistoryReferenceLease> {
        ensure!(payloads.len() <= 21, "history.reference_capacity_exceeded");
        let owner = compact_owner(owner);
        let mut items = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let payload = compact_handle(payload);
            let bytes = serde_json::to_vec(&(
                owner.user_id.0,
                owner.project_id.map(|id| id.0),
                &owner.workspace_id,
                owner.session_id.0,
                &owner.task_id,
                &owner.turn_id,
                &owner.authorization_digest,
                &payload,
            ))?
            .len()
                + 512;
            items.push(PreparedItem {
                value: HistoryEntry {
                    owner: owner.clone(),
                    payload,
                },
                bytes,
            });
        }
        let mut cache = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("history.reference_unavailable"))?;
        let now = Instant::now();
        let handles = cache
            .prepare_batch(&owner.session_id, items, now, now + TTL, |_, _| {})
            .map_err(map_cache_error)?;
        Ok(HistoryReferenceLease {
            store: self.clone(),
            handles,
            pending: true,
        })
    }
    pub(crate) fn resolve_search(
        &self,
        owner: &RetrievalOwner,
        query: &HistorySearch,
        handle: &str,
    ) -> Result<String> {
        match self.resolve(owner, handle)? {
            Handle::Search { binding, backend } if binding == query_digest(query)? => Ok(backend),
            Handle::Search { .. } => anyhow::bail!("history.cursor_query_mismatch"),
            _ => anyhow::bail!("history.reference_unavailable"),
        }
    }
    pub(crate) fn resolve_anchor(
        &self,
        scope: &HistoryAccessScope,
        handle: &str,
    ) -> Result<HistoryAnchor> {
        match self.resolve(&scope.owner, handle)? {
            Handle::Message { anchor }
                if scope.allowed_session_ids.contains(&anchor.session_id) =>
            {
                Ok(anchor)
            }
            _ => anyhow::bail!("history.reference_unavailable"),
        }
    }
    pub(crate) fn resolve_read(
        &self,
        scope: &HistoryAccessScope,
        anchor: &HistoryAnchor,
        query: &HistoryRead,
        handle: &str,
    ) -> Result<String> {
        match self.resolve(&scope.owner, handle)? {
            Handle::Read {
                anchor: original,
                reference,
                before,
                after,
                backend,
            } if original == *anchor
                && reference == query.reference
                && before == query.before
                && after == query.after =>
            {
                Ok(backend)
            }
            _ => anyhow::bail!("history.reference_unavailable"),
        }
    }
    fn resolve(&self, owner: &RetrievalOwner, handle: &str) -> Result<Handle> {
        let mut cache = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("history.reference_unavailable"))?;
        let entry = cache
            .resolve_mut(
                handle,
                Instant::now(),
                false,
                |e| e.value.owner == *owner,
                |_, _| {},
            )
            .map_err(map_cache_error)?;
        Ok(entry.value.payload.clone())
    }
    pub(crate) fn revoke_session(&self, session: &SessionId) {
        if let Ok(mut cache) = self.0.lock() {
            cache.retain(|_, e| e.bucket != *session, |_, _| {});
        }
    }
}

impl HistoryReferenceLease {
    pub(crate) fn handle(&self) -> &str {
        &self.handles[0]
    }
    pub(crate) fn handles(&self) -> &[String] {
        &self.handles
    }
    pub(crate) fn commit(mut self) -> Result<()> {
        let mut cache = self
            .store
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("history.reference_unavailable"))?;
        cache
            .commit(&self.handles, Instant::now(), |_| true, |_, _| {})
            .map_err(map_cache_error)?;
        self.pending = false;
        Ok(())
    }
}

impl Drop for HistoryReferenceLease {
    fn drop(&mut self) {
        if self.pending {
            if let Ok(mut cache) = self.store.0.lock() {
                cache.rollback(&self.handles, |_, _| {});
            }
        }
    }
}

fn compact_owner(owner: &RetrievalOwner) -> RetrievalOwner {
    let mut compacted = owner.clone();
    compacted.workspace_id.shrink_to_fit();
    compacted.task_id.shrink_to_fit();
    compacted.turn_id.shrink_to_fit();
    compacted.authorization_digest.shrink_to_fit();
    compacted
}

fn compact_handle(mut payload: Handle) -> Handle {
    match &mut payload {
        Handle::Search { binding, backend } => {
            binding.shrink_to_fit();
            backend.shrink_to_fit();
        }
        Handle::Message { anchor } => {
            anchor.source_digest.shrink_to_fit();
        }
        Handle::Read {
            anchor,
            reference,
            backend,
            ..
        } => {
            anchor.source_digest.shrink_to_fit();
            reference.shrink_to_fit();
            backend.shrink_to_fit();
        }
    }
    payload
}

fn query_digest(query: &HistorySearch) -> Result<String> {
    let mut query = query.clone();
    query.cursor = None;
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&query)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner() -> RetrievalOwner {
        RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: "one".into(),
            session_id: SessionId(uuid::Uuid::new_v4()),
            task_id: "task".into(),
            turn_id: "turn".into(),
            authorization_digest: "authority".into(),
        }
    }
    fn query() -> HistorySearch {
        serde_json::from_value(serde_json::json!({"query":"证据"})).unwrap()
    }
    #[test]
    fn history_cursor_prepare_rollback_commit_and_ttl() -> Result<()> {
        let store = HistoryReferenceStore::default();
        let owner = owner();
        let query = query();
        let pending = store.prepare_search(&owner, &query, "backend")?;
        let id = pending.handle().to_owned();
        assert!(store.resolve_search(&owner, &query, &id).is_err());
        drop(pending);
        assert!(store.0.lock().unwrap().is_empty());
        let lease = store.prepare_search(&owner, &query, "backend")?;
        let id = lease.handle().to_owned();
        lease.commit()?;
        assert_eq!(store.resolve_search(&owner, &query, &id)?, "backend");
        store.0.lock().unwrap().entry_mut(&id).unwrap().expires_at =
            Instant::now() - Duration::from_secs(1);
        assert!(store.resolve_search(&owner, &query, &id).is_err());
        Ok(())
    }
    #[test]
    fn history_cursor_capacity_does_not_evict_live_pages() -> Result<()> {
        let store = HistoryReferenceStore::default();
        let owner = owner();
        let query = query();
        let mut first = None;
        for _ in 0..SESSION_HANDLES {
            let lease = store.prepare_search(&owner, &query, "backend")?;
            first.get_or_insert(lease.handle().to_owned());
            lease.commit()?;
        }
        assert!(store.prepare_search(&owner, &query, "overflow").is_err());
        assert_eq!(
            store.resolve_search(&owner, &query, &first.unwrap())?,
            "backend"
        );
        store.revoke_session(&owner.session_id);
        assert!(store.0.lock().unwrap().is_empty());
        Ok(())
    }

    #[test]
    fn history_cursor_global_count_and_bytes_bound_all_sessions() -> Result<()> {
        let store = HistoryReferenceStore::default();
        let query = query();
        let mut owners = Vec::new();
        for _ in 0..GLOBAL_HANDLES / SESSION_HANDLES {
            let owner = owner();
            for _ in 0..SESSION_HANDLES {
                store.prepare_search(&owner, &query, "backend")?.commit()?;
            }
            owners.push(owner);
        }
        assert_eq!(store.0.lock().unwrap().len(), GLOBAL_HANDLES);
        assert!(store.prepare_search(&owner(), &query, "overflow").is_err());
        for owner in owners {
            store.revoke_session(&owner.session_id);
        }
        let mut large = owner();
        large.authorization_digest = "a".repeat(GLOBAL_BYTES);
        assert!(store.prepare_search(&large, &query, "oversized").is_err());
        assert!(store.0.lock().unwrap().is_empty());
        Ok(())
    }

    fn scope() -> HistoryAccessScope {
        let owner = owner();
        HistoryAccessScope {
            allowed_session_ids: vec![owner.session_id.clone()],
            owner,
        }
    }
    fn anchor(scope: &HistoryAccessScope) -> HistoryAnchor {
        HistoryAnchor {
            session_id: scope.owner.session_id.clone(),
            event_id: zen_agent_domain::RuntimeEventId(uuid::Uuid::new_v4()),
            sequence_no: 1,
            source_digest: "a".repeat(64),
        }
    }
    #[test]
    fn history_message_batch_and_read_cursor_share_capacity_and_roll_back_atomically() -> Result<()>
    {
        let store = HistoryReferenceStore::default();
        let scope = scope();
        let anchor = anchor(&scope);
        let pending = store.prepare_search_page(
            &scope,
            &query(),
            std::slice::from_ref(&anchor),
            Some("backend"),
        )?;
        let ids = pending.handles().to_vec();
        assert!(store.resolve_anchor(&scope, &ids[0]).is_err());
        assert!(store
            .resolve_search(&scope.owner, &query(), &ids[1])
            .is_err());
        drop(pending);
        assert!(store.0.lock().unwrap().is_empty());
        let lease = store.prepare_search_page(
            &scope,
            &query(),
            std::slice::from_ref(&anchor),
            Some("backend"),
        )?;
        let ids = lease.handles().to_vec();
        lease.commit()?;
        assert_eq!(store.resolve_anchor(&scope, &ids[0])?, anchor);
        let read: HistoryRead = serde_json::from_value(serde_json::json!({"reference":ids[0]}))?;
        store
            .prepare_read(&scope, &anchor, &read, "read-backend")?
            .commit()?;
        for _ in 3..SESSION_HANDLES - 1 {
            store
                .prepare_search(&scope.owner, &query(), "backend")?
                .commit()?;
        }
        assert_eq!(store.0.lock().unwrap().len(), SESSION_HANDLES - 1);
        assert!(store
            .prepare_search_page(
                &scope,
                &query(),
                std::slice::from_ref(&anchor),
                Some("overflow")
            )
            .is_err());
        assert_eq!(store.0.lock().unwrap().len(), SESSION_HANDLES - 1);
        assert_eq!(store.resolve_anchor(&scope, &ids[0])?, anchor);
        Ok(())
    }
    #[test]
    fn history_message_and_read_cursor_expire_and_cannot_change_handle_kind() -> Result<()> {
        let store = HistoryReferenceStore::default();
        let scope = scope();
        let anchor = anchor(&scope);
        let lease =
            store.prepare_search_page(&scope, &query(), std::slice::from_ref(&anchor), None)?;
        let reference = lease.handle().to_owned();
        lease.commit()?;
        let read: HistoryRead = serde_json::from_value(serde_json::json!({"reference":reference}))?;
        let lease = store.prepare_read(&scope, &anchor, &read, "backend")?;
        let cursor = lease.handle().to_owned();
        lease.commit()?;
        assert_eq!(
            store.resolve_read(&scope, &anchor, &read, &cursor)?,
            "backend"
        );
        assert!(store.resolve_anchor(&scope, &cursor).is_err());
        assert!(store
            .resolve_search(&scope.owner, &query(), &reference)
            .is_err());
        assert!(store
            .resolve_read(&scope, &anchor, &read, &reference)
            .is_err());
        let mut changed = scope.clone();
        changed.owner.authorization_digest = "new-authority".into();
        assert!(store.resolve_anchor(&changed, &reference).is_err());
        for id in [&reference, &cursor] {
            store.0.lock().unwrap().entry_mut(id).unwrap().expires_at =
                Instant::now() - Duration::from_secs(1);
        }
        assert!(store.resolve_anchor(&scope, &reference).is_err());
        assert!(store.resolve_read(&scope, &anchor, &read, &cursor).is_err());
        assert!(store.0.lock().unwrap().is_empty());
        let pending =
            store.prepare_search_page(&scope, &query(), std::slice::from_ref(&anchor), None)?;
        store
            .0
            .lock()
            .unwrap()
            .entry_mut(pending.handle())
            .unwrap()
            .expires_at = Instant::now() - Duration::from_secs(1);
        assert!(pending.commit().is_err());
        assert!(store.0.lock().unwrap().is_empty());
        Ok(())
    }

    fn oversized(text: &str) -> String {
        let mut s = String::with_capacity(4 * 1024 * 1024);
        s.push_str(text);
        s
    }

    fn history_entry_heap_capacity(id: &String, entry: &HistoryEntry) -> usize {
        let owner_cap = entry.owner.workspace_id.capacity()
            + entry.owner.task_id.capacity()
            + entry.owner.turn_id.capacity()
            + entry.owner.authorization_digest.capacity();
        let payload_cap = match &entry.payload {
            Handle::Search { binding, backend } => binding.capacity() + backend.capacity(),
            Handle::Message { anchor } => anchor.source_digest.capacity(),
            Handle::Read {
                anchor,
                reference,
                backend,
                ..
            } => anchor.source_digest.capacity() + reference.capacity() + backend.capacity(),
        };
        id.capacity() + owner_cap + payload_cap
    }

    #[test]
    fn oversized_spare_capacity_strings_in_owner_and_handle_are_bounded_below_charged_bytes(
    ) -> Result<()> {
        let store = HistoryReferenceStore::default();
        let owner = RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: oversized("ws-1"),
            session_id: SessionId(uuid::Uuid::new_v4()),
            task_id: oversized("task-1"),
            turn_id: oversized("turn-1"),
            authorization_digest: oversized(&"a".repeat(64)),
        };
        let handle = Handle::Read {
            anchor: HistoryAnchor {
                session_id: owner.session_id.clone(),
                event_id: zen_agent_domain::RuntimeEventId(uuid::Uuid::new_v4()),
                sequence_no: 7,
                source_digest: oversized(&"b".repeat(64)),
            },
            reference: oversized("ref-123"),
            before: 2,
            after: 2,
            backend: oversized("backend-cursor"),
        };
        let lease = store.prepare(&owner, vec![handle])?;
        let id = lease.handle().to_owned();
        {
            let cache = store.0.lock().unwrap();
            let (stored_id, entry) = cache.entries().get_key_value(&id).expect("prepared entry");
            let retained = history_entry_heap_capacity(stored_id, &entry.value);
            assert!(
                retained <= entry.bytes,
                "retained heap capacity {retained} exceeded charged bytes {}",
                entry.bytes
            );
            assert!(
                retained < 16 * 1024,
                "spare capacity leaked into HistoryReferenceStore: retained={retained}"
            );
        }
        lease.commit()?;
        Ok(())
    }

    #[test]
    fn interleaved_prepare_revoke_and_drop_returns_quota_to_zero() -> Result<()> {
        let store = HistoryReferenceStore::default();
        let scope = scope();
        let anchor = anchor(&scope);

        let committed = store.prepare_search_page(
            &scope,
            &query(),
            std::slice::from_ref(&anchor),
            Some("backend-a"),
        )?;
        let committed_ids = committed.handles().to_vec();
        committed.commit()?;

        let pending = store.prepare_search(&scope.owner, &query(), "backend-pending")?;
        let mut ctx = zen_agent_ports::ToolExecutionContext::test_default();
        ctx.workspace_id = scope.owner.workspace_id.clone();
        ctx.session_id = scope.owner.session_id.0.to_string();
        ctx.task_id = scope.owner.task_id.clone();
        store.revoke_issued(&ctx, &[committed_ids[0].as_str()]);
        store.revoke_turn(
            &scope.owner.session_id.0.to_string(),
            &scope.owner.task_id,
            &scope.owner.turn_id,
        );
        drop(pending);

        let cache = store.0.lock().unwrap();
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
        Ok(())
    }
}
