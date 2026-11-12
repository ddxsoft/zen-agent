//! Shared in-process history handle quota. Only committed handles can resolve.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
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

#[derive(Clone, Default)]
pub(crate) struct HistoryReferenceStore(Arc<Mutex<HashMap<String, Entry>>>);
struct Entry {
    owner: RetrievalOwner,
    payload: Handle,
    expires: Instant,
    bytes: usize,
    committed: bool,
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
impl HistoryReferenceStore {
    pub(crate) fn same_store(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub(crate) fn clear(&self) {
        if let Ok(mut entries) = self.0.lock() {
            entries.clear();
        }
    }
    pub(crate) fn revoke_turn(&self, session: &str, task: &str, turn: &str) {
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|_, e| {
                !(e.owner.session_id.0.to_string() == session
                    && e.owner.task_id == task
                    && e.owner.turn_id == turn)
            });
        }
    }
    pub(crate) fn revoke_issued(
        &self,
        context: &zen_agent_ports::ToolExecutionContext,
        ids: &[&str],
    ) {
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|id, e| {
                !(ids.contains(&id.as_str())
                    && e.owner.workspace_id == context.workspace_id
                    && e.owner.session_id.0.to_string() == context.session_id
                    && e.owner.task_id == context.task_id)
            });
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
        let sizes: Vec<usize> = payloads
            .iter()
            .map(|payload| {
                serde_json::to_vec(&(
                    owner.user_id.0,
                    owner.project_id.map(|id| id.0),
                    &owner.workspace_id,
                    owner.session_id.0,
                    &owner.task_id,
                    &owner.turn_id,
                    &owner.authorization_digest,
                    payload,
                ))
                .map(|v| v.len() + 512)
            })
            .collect::<std::result::Result<_, _>>()?;
        let bytes: usize = sizes.iter().sum();
        let mut entries = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("history.reference_unavailable"))?;
        let now = Instant::now();
        entries.retain(|_, e| e.expires > now);
        ensure!(
            entries.len() + payloads.len() <= GLOBAL_HANDLES
                && entries
                    .values()
                    .filter(|e| e.owner.session_id == owner.session_id)
                    .count()
                    + payloads.len()
                    <= SESSION_HANDLES
                && entries
                    .values()
                    .map(|e| e.bytes)
                    .sum::<usize>()
                    .checked_add(bytes)
                    .is_some_and(|total| total <= GLOBAL_BYTES),
            "history.reference_capacity_exceeded"
        );
        let mut handles = Vec::new();
        for (payload, bytes) in payloads.into_iter().zip(sizes) {
            let handle = loop {
                let id = uuid::Uuid::new_v4().to_string();
                if !entries.contains_key(&id) {
                    break id;
                }
            };
            entries.insert(
                handle.clone(),
                Entry {
                    owner: owner.clone(),
                    payload,
                    expires: now + TTL,
                    bytes,
                    committed: false,
                },
            );
            handles.push(handle);
        }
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
        let mut entries = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("history.reference_unavailable"))?;
        let now = Instant::now();
        entries.retain(|_, e| e.expires > now);
        let entry = entries
            .get(handle)
            .ok_or_else(|| anyhow::anyhow!("history.reference_unavailable"))?;
        ensure!(
            entry.committed && entry.owner == *owner,
            "history.reference_unavailable"
        );
        Ok(entry.payload.clone())
    }
    pub(crate) fn revoke_session(&self, session: &SessionId) {
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|_, e| e.owner.session_id != *session);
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
        let mut entries = self
            .store
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("history.reference_unavailable"))?;
        ensure!(
            self.handles
                .iter()
                .all(|id| entries.get(id).is_some_and(|e| e.expires > Instant::now())),
            "history.reference_unavailable"
        );
        for handle in &self.handles {
            entries.get_mut(handle).unwrap().committed = true;
        }
        self.pending = false;
        Ok(())
    }
}
impl Drop for HistoryReferenceLease {
    fn drop(&mut self) {
        if self.pending {
            if let Ok(mut entries) = self.store.0.lock() {
                for handle in &self.handles {
                    entries.remove(handle);
                }
            }
        }
    }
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
        store.0.lock().unwrap().get_mut(&id).unwrap().expires =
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
            store.0.lock().unwrap().get_mut(id).unwrap().expires =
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
            .get_mut(pending.handle())
            .unwrap()
            .expires = Instant::now() - Duration::from_secs(1);
        assert!(pending.commit().is_err());
        assert!(store.0.lock().unwrap().is_empty());
        Ok(())
    }
}
