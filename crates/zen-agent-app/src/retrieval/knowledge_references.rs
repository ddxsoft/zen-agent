//! Opaque references with fixed TTL, bounded retained metadata, and rollback.
use super::snapshots::RetrievalScope;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{KnowledgeReference, RetrievalError};
const SESSION_BYTES: usize = 1048576;
const GLOBAL_BYTES: usize = 16777216;
#[derive(Clone, Default)]
pub struct KnowledgeReferenceStore(Arc<Mutex<State>>);
#[derive(Default)]
struct State {
    entries: BTreeMap<String, Entry>,
    clock: u64,
}
struct Entry {
    scope: RetrievalScope,
    reference: KnowledgeReference,
    expires: OffsetDateTime,
    access: u64,
    bytes: usize,
    prepared: bool,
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
impl State {
    fn purge(&mut self, now: OffsetDateTime) {
        self.entries.retain(|_, e| now < e.expires);
    }
    fn tick(&mut self) -> Result<u64, RetrievalError> {
        self.clock = self.clock.checked_add(1).ok_or_else(limit)?;
        Ok(self.clock)
    }
    fn make_room(&mut self, scope: &RetrievalScope, bytes: usize) -> Result<(), RetrievalError> {
        if bytes > SESSION_BYTES {
            return Err(limit());
        }
        loop {
            let owned = self
                .entries
                .values()
                .filter(|e| e.scope == *scope)
                .collect::<Vec<_>>();
            let session_full = owned.len() >= 128
                || owned
                    .iter()
                    .map(|e| e.bytes)
                    .sum::<usize>()
                    .checked_add(bytes)
                    .ok_or_else(limit)?
                    > SESSION_BYTES;
            let global_full = self.entries.len() >= 2048
                || self
                    .entries
                    .values()
                    .map(|e| e.bytes)
                    .sum::<usize>()
                    .checked_add(bytes)
                    .ok_or_else(limit)?
                    > GLOBAL_BYTES;
            if !session_full && !global_full {
                return Ok(());
            }
            let victim = self
                .entries
                .iter()
                .filter(|(_, e)| !e.prepared && (!session_full || e.scope == *scope))
                .min_by_key(|(_, e)| e.access)
                .map(|(id, _)| id.clone())
                .ok_or_else(limit)?;
            self.entries.remove(&victim);
        }
    }
}
impl ReferenceLease {
    pub fn commit(mut self, now: OffsetDateTime) -> Result<(), RetrievalError> {
        {
            let mut state = self.store.lock()?;
            state.purge(now);
            if self
                .ids
                .iter()
                .any(|id| !state.entries.get(id).is_some_and(|e| e.prepared))
            {
                return Err(unavailable());
            }
            for id in &self.ids {
                state
                    .entries
                    .get_mut(id)
                    .expect("checked under same lock")
                    .prepared = false;
            }
        }
        self.active = false;
        Ok(())
    }
}
impl Drop for ReferenceLease {
    fn drop(&mut self) {
        if self.active {
            if let Ok(mut s) = self.store.0.lock() {
                for id in &self.ids {
                    s.entries.remove(id);
                }
            }
        }
    }
}
impl KnowledgeReferenceStore {
    fn lock(&self) -> Result<MutexGuard<'_, State>, RetrievalError> {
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
        let mut owned = Vec::new();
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
            owned.push((
                serde_json::from_slice::<KnowledgeReference>(&json).map_err(|_| limit())?,
                bytes,
            ));
        }
        let mut state = self.lock()?;
        state.purge(now);
        let mut ids = Vec::new();
        let inserted = (|| {
            for (reference, bytes) in owned {
                state.make_room(scope, bytes)?;
                let access = state.tick()?;
                let id = loop {
                    let id = uuid::Uuid::new_v4().to_string();
                    if !state.entries.contains_key(&id) {
                        break id;
                    }
                };
                state.entries.insert(
                    id.clone(),
                    Entry {
                        scope: scope.clone(),
                        reference,
                        expires: now + Duration::minutes(15),
                        access,
                        bytes,
                        prepared: true,
                    },
                );
                ids.push(id);
            }
            Ok::<(), RetrievalError>(())
        })();
        if let Err(e) = inserted {
            for id in &ids {
                state.entries.remove(id);
            }
            return Err(e);
        }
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
        state.purge(now);
        if !state
            .entries
            .get(id)
            .is_some_and(|e| !e.prepared && e.scope == *scope)
        {
            return Err(unavailable());
        }
        let access = state.tick()?;
        let entry = state.entries.get_mut(id).ok_or_else(unavailable)?;
        entry.access = access;
        Ok(entry.reference.clone())
    }
    pub fn revoke_session(&self, scope: &RetrievalScope) {
        if let Ok(mut state) = self.0.lock() {
            state.entries.retain(|_, e| e.scope != *scope);
        }
    }
    pub(crate) fn revoke_issued(
        &self,
        scope: &RetrievalScope,
        ids: impl IntoIterator<Item = String>,
    ) {
        let mut state = self.0.lock().unwrap_or_else(|p| p.into_inner());
        for id in ids {
            if state
                .entries
                .get(&id)
                .is_some_and(|entry| entry.scope == *scope)
            {
                state.entries.remove(&id);
            }
        }
    }
    pub fn usage(&self) -> ReferenceUsage {
        let s = self.0.lock().expect("reference store lock");
        ReferenceUsage {
            handles: s.entries.len(),
            bytes: s.entries.values().map(|e| e.bytes).sum(),
        }
    }
}
