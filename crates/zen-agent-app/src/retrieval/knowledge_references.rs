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
