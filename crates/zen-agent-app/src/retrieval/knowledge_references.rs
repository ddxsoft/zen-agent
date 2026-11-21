//! Opaque references with fixed TTL, bounded retained metadata, and rollback.
use super::snapshots::RetrievalScope;
use crate::shared::handle_cache::{
    CacheError, CacheQuotas, EvictionPolicy, PreparedItem, ScopedLeaseCache,
};
use std::sync::{Arc, Mutex, MutexGuard};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{KnowledgeReference, RetrievalError};

const SESSION_HANDLES: usize = 128;
const GLOBAL_HANDLES: usize = 2048;
const SESSION_BYTES: usize = 1048576;
const GLOBAL_BYTES: usize = 16777216;

type Cache = ScopedLeaseCache<RetrievalScope, KnowledgeReference, OffsetDateTime>;

#[derive(Clone)]
pub struct KnowledgeReferenceStore(Arc<Mutex<Cache>>);

impl Default for KnowledgeReferenceStore {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(SESSION_HANDLES),
                session_bytes: Some(SESSION_BYTES),
                global_handles: GLOBAL_HANDLES,
                global_bytes: GLOBAL_BYTES,
            },
            EvictionPolicy::ScopedLru,
        ))))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ReferenceUsage {
    pub handles: usize,
    pub bytes: usize,
}

pub struct ReferenceLease {
    store: KnowledgeReferenceStore,
    pub(crate) ids: Vec<String>,
    active: bool,
}

fn unavailable() -> RetrievalError {
    RetrievalError::new("knowledge.reference_unavailable")
}

fn limit() -> RetrievalError {
    RetrievalError::new("knowledge.reference_limit")
}

fn map_cache_error(err: CacheError) -> RetrievalError {
    match err {
        CacheError::Unavailable => unavailable(),
        CacheError::CapacityExceeded | CacheError::ClockOverflow => limit(),
    }
}

impl ReferenceLease {
    pub fn commit(mut self, now: OffsetDateTime) -> Result<(), RetrievalError> {
        {
            let mut state = self.store.lock()?;
            state
                .commit(&self.ids, now, |_| true, |_, _| {})
                .map_err(map_cache_error)?;
        }
        self.active = false;
        Ok(())
    }
}

impl Drop for ReferenceLease {
    fn drop(&mut self) {
        if self.active {
            if let Ok(mut s) = self.store.0.lock() {
                s.rollback(&self.ids, |_, _| {});
            }
        }
    }
}

impl KnowledgeReferenceStore {
    fn lock(&self) -> Result<MutexGuard<'_, Cache>, RetrievalError> {
        self.0.lock().map_err(|_| limit())
    }

    pub fn issue(
        &self,
        scope: &RetrievalScope,
        r: &KnowledgeReference,
        now: OffsetDateTime,
    ) -> Result<String, RetrievalError> {
        let lease = self.prepare(scope, std::slice::from_ref(r), now)?;
        let id = lease.ids[0].clone();
        lease.commit(now)?;
        Ok(id)
    }

    pub fn prepare(
        &self,
        scope: &RetrievalScope,
        refs: &[KnowledgeReference],
        now: OffsetDateTime,
    ) -> Result<ReferenceLease, RetrievalError> {
        if refs.len() > 20 {
            return Err(limit());
        }
        // Validate borrowed lengths before serialization/cloning; roundtrip removes caller spare capacity.
        let mut owned = Vec::with_capacity(refs.len());
        for r in refs {
            let ids = [
                Some(r.backend_id.as_str()),
                Some(r.source_id.as_str()),
                Some(r.document_id.as_str()),
                r.chunk_id.as_ref().map(|x| x.as_str()),
                r.content_digest.as_ref().map(|x| x.as_str()),
            ];
            if ids
                .into_iter()
                .flatten()
                .any(|s| s.is_empty() || s.len() > 128)
                || r.uri.as_ref().is_some_and(|u| u.as_str().len() > 2048)
            {
                return Err(limit());
            }
            let json = serde_json::to_vec(r).map_err(|_| limit())?;
            let bytes = json
                .len()
                .checked_mul(2)
                .and_then(|n| n.checked_add(4096))
                .ok_or_else(limit)?;
            owned.push(PreparedItem {
                value: serde_json::from_slice::<KnowledgeReference>(&json).map_err(|_| limit())?,
                bytes,
            });
        }
        let mut state = self.lock()?;
        let ids = state
            .prepare_batch(scope, owned, now, now + Duration::minutes(15), |_, _| {})
            .map_err(map_cache_error)?;
        Ok(ReferenceLease {
            store: self.clone(),
            ids,
            active: true,
        })
    }

    pub fn resolve(
        &self,
        scope: &RetrievalScope,
        id: &str,
        now: OffsetDateTime,
    ) -> Result<KnowledgeReference, RetrievalError> {
        let mut state = self.lock()?;
        let entry = state
            .resolve_mut(id, now, false, |e| e.bucket == *scope, |_, _| {})
            .map_err(map_cache_error)?;
        Ok(entry.value.clone())
    }

    pub fn revoke_session(&self, scope: &RetrievalScope) {
        if let Ok(mut state) = self.0.lock() {
            state.retain(|_, e| e.bucket != *scope, |_, _| {});
        }
    }

    pub(crate) fn revoke_issued(
        &self,
        scope: &RetrievalScope,
        ids: impl IntoIterator<Item = String>,
    ) {
        let mut state = self.0.lock().unwrap_or_else(|p| p.into_inner());
        for id in ids {
            if state.get(&id).is_some_and(|entry| entry.bucket == *scope) {
                state.remove(&id, |_, _| {});
            }
        }
    }

    pub fn usage(&self) -> ReferenceUsage {
        let s = self.0.lock().expect("reference store lock");
        ReferenceUsage {
            handles: s.len(),
            bytes: s.total_bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{
        KnowledgeBackendId, KnowledgeChunkId, KnowledgeContentDigest, KnowledgeDocumentId,
        KnowledgeSourceId, KnowledgeUri,
    };

    fn oversized(text: &str) -> String {
        let mut s = String::with_capacity(4 * 1024 * 1024);
        s.push_str(text);
        s
    }

    fn oversized_reference() -> KnowledgeReference {
        KnowledgeReference {
            backend_id: KnowledgeBackendId::new(oversized("zenkb")).unwrap(),
            source_id: KnowledgeSourceId::new(oversized("col-1")).unwrap(),
            document_id: KnowledgeDocumentId::new(oversized("doc-1")).unwrap(),
            chunk_id: Some(KnowledgeChunkId::new(oversized("chunk-1")).unwrap()),
            uri: Some(KnowledgeUri::new(oversized("https://example.invalid/doc#1")).unwrap()),
            content_digest: Some(KnowledgeContentDigest::new(oversized("abc123def456")).unwrap()),
        }
    }

    fn scope_for(workspace: &str, session: &str) -> RetrievalScope {
        let mut ctx = zen_agent_ports::ToolExecutionContext::test_default();
        ctx.workspace_id = oversized(workspace);
        ctx.session_id = oversized(session);
        RetrievalScope::from_context(&ctx).unwrap()
    }

    #[test]
    fn oversized_spare_capacity_reference_and_scope_stay_within_charged_bytes() {
        let store = KnowledgeReferenceStore::default();
        let scope = scope_for("ws-1", "sess-1");
        let reference = oversized_reference();
        assert!(reference.heap_capacity() >= 20 * 1024 * 1024);
        let now = OffsetDateTime::now_utc();
        let id = store.issue(&scope, &reference, now).unwrap();

        let state = store.0.lock().unwrap();
        let (stored_id, entry) = state
            .entries()
            .get_key_value(&id)
            .expect("committed reference");
        let retained =
            stored_id.capacity() + entry.bucket.heap_capacity() + entry.value.heap_capacity();
        assert!(
            retained <= entry.bytes,
            "retained heap capacity {retained} exceeded charged bytes {}",
            entry.bytes
        );
        assert!(
            retained < 16 * 1024,
            "spare capacity leaked into KnowledgeReferenceStore: retained={retained}"
        );
    }

    #[test]
    fn interleaved_prepare_revoke_and_drop_returns_usage_to_zero() {
        let store = KnowledgeReferenceStore::default();
        let scope = scope_for("ws-1", "sess-1");
        let reference = oversized_reference();
        let now = OffsetDateTime::now_utc();

        let committed_id = store.issue(&scope, &reference, now).unwrap();
        let pending = store
            .prepare(&scope, std::slice::from_ref(&reference), now)
            .unwrap();
        let second_id = store.issue(&scope, &reference, now).unwrap();
        assert_eq!(store.usage().handles, 3);

        store.revoke_issued(&scope, [committed_id]);
        drop(pending);
        store.revoke_session(&scope);
        assert!(store.resolve(&scope, &second_id, now).is_err());

        let usage = store.usage();
        assert_eq!(usage.handles, 0);
        assert_eq!(usage.bytes, 0);
    }
}
