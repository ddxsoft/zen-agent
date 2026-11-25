use super::{transport::failure, ZenKbCitation};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Mutex};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{KnowledgeBackendFailureKind as Kind, KnowledgeReference};

const MAX_ENTRIES: usize = 2048;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 32 * 1024;

// No Debug/Serialize and no document body. The native token stays inside this adapter.
#[derive(Clone)]
pub(crate) struct ZenKbBinding {
    pub(crate) reference: KnowledgeReference,
    pub(crate) citation: ZenKbCitation,
    pub(crate) chunk_set_id: Uuid,
    pub(crate) expires_at: OffsetDateTime,
}
impl ZenKbBinding {
    fn matches_reference(&self, reference: &KnowledgeReference) -> bool {
        self.reference == *reference
            && reference.source_id.as_str() == self.citation.collection_id.to_string()
            && reference.document_id.as_str() == self.citation.document_id.to_string()
            && reference
                .chunk_id
                .as_ref()
                .is_some_and(|id| id.as_str() == self.citation.chunk_id.to_string())
            && reference
                .uri
                .as_ref()
                .is_some_and(|uri| uri.as_str() == self.citation.version_uri)
            && reference.content_digest.as_ref().is_some_and(|digest| {
                digest.as_str() == format!("sha256:{}", self.citation.text_hash)
            })
    }
    fn same_evidence(&self, other: &Self) -> bool {
        let a = &self.citation;
        let b = &other.citation;
        self.reference == other.reference
            && self.chunk_set_id == other.chunk_set_id
            && a.schema_version == b.schema_version
            && a.instance_id == b.instance_id
            && a.collection_id == b.collection_id
            && a.document_id == b.document_id
            && a.revision_id == b.revision_id
            && a.chunk_id == b.chunk_id
            && a.text_hash == b.text_hash
            && a.locator == b.locator
            && a.version_uri == b.version_uri
    }
    fn compact(&self) -> Self {
        let mut compacted = self.clone();
        compacted.citation.reference.shrink_to_fit();
        compacted.citation.key_id.shrink_to_fit();
        compacted.citation.text_hash.shrink_to_fit();
        compacted.citation.version_uri.shrink_to_fit();
        compacted
    }
}
struct Entry {
    binding: ZenKbBinding,
    last_used: u64,
    bytes: usize,
}
#[derive(Default)]
struct State {
    entries: BTreeMap<[u8; 32], Entry>,
    total_bytes: usize,
    clock: u64,
}
impl State {
    fn tick(&mut self) -> u64 {
        if self.clock == u64::MAX {
            for entry in self.entries.values_mut() {
                entry.last_used = 0;
            }
            self.clock = 0;
        }
        self.clock += 1;
        self.clock
    }
    fn purge(&mut self, now: OffsetDateTime) {
        self.entries
            .retain(|_, entry| entry.binding.expires_at > now);
        self.total_bytes = self.entries.values().map(|entry| entry.bytes).sum();
    }
    fn evict_oldest(&mut self) {
        if let Some(key) = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| *key)
        {
            if let Some(entry) = self.entries.remove(&key) {
                self.total_bytes -= entry.bytes;
            }
        }
    }
}
#[derive(Default)]
pub(crate) struct ZenKbBindingStore {
    state: Mutex<State>,
}
impl ZenKbBindingStore {
    #[cfg(test)]
    pub(crate) fn remember(
        &self,
        reference: KnowledgeReference,
        native: ZenKbBinding,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.remember_batch(vec![(reference, native)], now)
    }
    #[cfg(test)]
    pub(crate) fn remember_batch(
        &self,
        bindings: Vec<(KnowledgeReference, ZenKbBinding)>,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.remember_batch_scoped("", bindings, now)
    }
    pub(crate) fn remember_batch_scoped(
        &self,
        namespace: &str,
        bindings: Vec<(KnowledgeReference, ZenKbBinding)>,
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut prepared = BTreeMap::new();
        for (reference, binding) in bindings {
            binding.citation.validate()?;
            if !binding.matches_reference(&reference) || binding.chunk_set_id.is_nil() {
                return Err(failure(Kind::InvalidResponse));
            }
            let key = scoped_reference_key(namespace, &reference)?;
            // Compact to explicitly bound retained String capacities, including callers with spare allocations.
            let mut binding = binding.compact();
            binding.expires_at = now + Duration::minutes(15);
            let bytes =
                serde_json::to_vec(&(&binding.reference, &binding.citation, binding.chunk_set_id))
                    .map_err(|_| failure(Kind::InvalidResponse))?
                    .len()
                    + std::mem::size_of::<Entry>()
                    + std::mem::size_of::<[u8; 32]>()
                    + 64;
            if bytes > MAX_ENTRY_BYTES {
                return Err(failure(Kind::ResponseLimit));
            }
            if prepared.insert(key, (binding, bytes)).is_some() {
                return Err(failure(Kind::InvalidResponse));
            }
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| failure(Kind::BackendUnavailable))?;
        state.purge(now);
        for (key, (binding, _)) in &prepared {
            if state
                .entries
                .get(key)
                .is_some_and(|existing| !existing.binding.same_evidence(binding))
            {
                return Err(failure(Kind::InvalidResponse));
            }
        }
        // No new binding is published until the complete batch and all existing bindings agree.
        for (key, (binding, bytes)) in prepared {
            let tick = state.tick();
            if let Some(existing) = state.entries.get_mut(&key) {
                existing.last_used = tick;
                existing.binding.expires_at = existing.binding.expires_at.max(binding.expires_at);
                continue;
            }
            while state.entries.len() >= MAX_ENTRIES
                || state.total_bytes.saturating_add(bytes) > MAX_BYTES
            {
                state.evict_oldest();
            }
            state.total_bytes += bytes;
            state.entries.insert(
                key,
                Entry {
                    binding,
                    last_used: tick,
                    bytes,
                },
            );
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn lookup(
        &self,
        reference: &KnowledgeReference,
        now: OffsetDateTime,
    ) -> Result<ZenKbBinding> {
        self.lookup_scoped("", reference, now)
    }
    pub(crate) fn lookup_scoped(
        &self,
        namespace: &str,
        reference: &KnowledgeReference,
        now: OffsetDateTime,
    ) -> Result<ZenKbBinding> {
        let key = scoped_reference_key(namespace, reference)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| failure(Kind::BackendUnavailable))?;
        state.purge(now);
        let tick = state.tick();
        let entry = state
            .entries
            .get_mut(&key)
            .filter(|entry| entry.binding.reference == *reference)
            .ok_or_else(|| failure(Kind::BindingUnavailable))?;
        entry.last_used = tick;
        Ok(entry.binding.clone())
    }
    #[cfg(test)]
    pub(crate) fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = State::default();
        }
    }
}
fn scoped_reference_key(namespace: &str, reference: &KnowledgeReference) -> Result<[u8; 32]> {
    Ok(Sha256::digest(
        serde_json::to_vec(&(namespace, reference)).map_err(|_| failure(Kind::InvalidResponse))?,
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::super::{ZenKbCitation, ZenKbLocator};
    use super::*;
    use time::{Duration, OffsetDateTime};
    use uuid::Uuid;
    use zen_agent_domain::*;
    fn binding(index: u128, now: OffsetDateTime) -> (KnowledgeReference, ZenKbBinding) {
        let instance = Uuid::from_u128(1);
        let collection = Uuid::from_u128(2);
        let document = Uuid::from_u128(index + 100);
        let revision = Uuid::from_u128(4);
        let chunk = Uuid::from_u128(6);
        let uri =
            format!("zenkb://{instance}/documents/{document}/revisions/{revision}#chunk={chunk}");
        let hash = "a".repeat(64);
        let reference = KnowledgeReference {
            backend_id: KnowledgeBackendId::new("fixture").unwrap(),
            source_id: KnowledgeSourceId::new(collection.to_string()).unwrap(),
            document_id: KnowledgeDocumentId::new(document.to_string()).unwrap(),
            chunk_id: Some(KnowledgeChunkId::new(chunk.to_string()).unwrap()),
            uri: Some(KnowledgeUri::new(uri.clone()).unwrap()),
            content_digest: Some(KnowledgeContentDigest::from_sha256_hex(&hash).unwrap()),
        };
        let native = ZenKbCitation {
            reference: format!("fixture.{}", "x".repeat(1024)),
            key_id: "fixture-key".into(),
            schema_version: 1,
            instance_id: instance,
            collection_id: collection,
            document_id: document,
            revision_id: revision,
            chunk_id: chunk,
            text_hash: hash,
            locator: ZenKbLocator {
                start_char: 0,
                end_char: 10,
                start_line: 1,
                end_line: 1,
                page_start: None,
                page_end: None,
                generated_description: false,
            },
            version_uri: uri,
        };
        let binding = ZenKbBinding {
            reference: reference.clone(),
            citation: native,
            chunk_set_id: Uuid::from_u128(5),
            expires_at: now + Duration::minutes(15),
        };
        (reference, binding)
    }
    #[test]
    fn long_native_token_survives_and_lookup_does_not_extend_ttl() {
        let store = ZenKbBindingStore::default();
        let now = OffsetDateTime::now_utc();
        let (reference, binding) = binding(0, now);
        let expected = binding.citation.reference.clone();
        store.remember(reference.clone(), binding, now).unwrap();
        let found = store
            .lookup(&reference, now + Duration::minutes(14))
            .unwrap();
        assert!(found.citation.reference == expected);
        assert!(store
            .lookup(&reference, now + Duration::minutes(15))
            .is_err());
    }
    #[test]
    fn duplicate_search_preserves_first_token_and_extends_expiry_but_rejects_changed_binding() {
        let store = ZenKbBindingStore::default();
        let now = OffsetDateTime::now_utc();
        let (reference, first) = binding(0, now);
        let expected = first.citation.reference.clone();
        store
            .remember(reference.clone(), first.clone(), now)
            .unwrap();
        let mut rotated = first.clone();
        rotated.citation.reference = "new-token".into();
        rotated.citation.key_id = "rotated-key".into();
        store
            .remember(reference.clone(), rotated, now + Duration::minutes(10))
            .unwrap();
        assert!(
            store
                .lookup(&reference, now + Duration::minutes(20))
                .unwrap()
                .citation
                .reference
                == expected
        );
        let mut changed = first;
        changed.chunk_set_id = Uuid::from_u128(999);
        assert!(store
            .remember(reference.clone(), changed, now + Duration::minutes(20))
            .is_err());
        assert!(
            store
                .lookup(&reference, now + Duration::minutes(20))
                .unwrap()
                .citation
                .reference
                == expected
        );
    }
    #[test]
    fn capacity_is_bounded_and_lru_uses_access_order() {
        let store = ZenKbBindingStore::default();
        let now = OffsetDateTime::now_utc();
        for i in 0..2048 {
            let (r, b) = binding(i, now);
            store.remember(r, b, now).unwrap();
        }
        let (first, _) = binding(0, now);
        let (second, _) = binding(1, now);
        store.lookup(&first, now).unwrap();
        let (r, b) = binding(2048, now);
        store.remember(r, b, now).unwrap();
        assert!(store.lookup(&first, now).is_ok());
        assert!(store.lookup(&second, now).is_err());
        let state = store.state.lock().unwrap();
        assert!(state.entries.len() <= 2048);
        assert!(state.total_bytes <= 16 * 1024 * 1024);
    }
    #[test]
    fn byte_limit_single_entry_limit_and_clear_are_enforced() {
        let store = ZenKbBindingStore::default();
        let now = OffsetDateTime::now_utc();
        for i in 0..1500 {
            let (r, mut b) = binding(i, now);
            b.citation.reference = "x".repeat(16000);
            store.remember(r, b, now).unwrap();
        }
        {
            let state = store.state.lock().unwrap();
            assert!(state.entries.len() < 1500);
            assert!(state.total_bytes <= 16 * 1024 * 1024);
        }
        let (r, mut b) = binding(2000, now);
        b.citation.reference = "\0".repeat(16000);
        assert!(store.remember(r, b, now).is_err());
        store.clear();
        assert!(store.state.lock().unwrap().entries.is_empty());
    }
    #[test]
    fn a_batch_is_validated_before_any_binding_is_written() {
        let store = ZenKbBindingStore::default();
        let now = OffsetDateTime::now_utc();
        let (r1, b1) = binding(1, now);
        let (r2, mut b2) = binding(2, now);
        b2.citation.version_uri = "changed".into();
        assert!(store.remember_batch(vec![(r1, b1), (r2, b2)], now).is_err());
        assert!(store.state.lock().unwrap().entries.is_empty());
    }

    fn oversized(text: &str) -> String {
        let mut s = String::with_capacity(4 * 1024 * 1024);
        s.push_str(text);
        s
    }

    fn binding_heap_capacity(binding: &ZenKbBinding) -> usize {
        binding.reference.heap_capacity()
            + binding.citation.reference.capacity()
            + binding.citation.key_id.capacity()
            + binding.citation.text_hash.capacity()
            + binding.citation.version_uri.capacity()
    }

    #[test]
    fn oversized_spare_capacity_binding_fields_are_compacted_below_charged_bytes() {
        let store = ZenKbBindingStore::default();
        let now = OffsetDateTime::now_utc();
        let instance = Uuid::from_u128(1);
        let collection = Uuid::from_u128(2);
        let document = Uuid::from_u128(300);
        let revision = Uuid::from_u128(4);
        let chunk = Uuid::from_u128(6);
        let uri_text =
            format!("zenkb://{instance}/documents/{document}/revisions/{revision}#chunk={chunk}");
        let hash_text = "a".repeat(64);
        let reference = KnowledgeReference {
            backend_id: KnowledgeBackendId::new(oversized("fixture")).unwrap(),
            source_id: KnowledgeSourceId::new(oversized(&collection.to_string())).unwrap(),
            document_id: KnowledgeDocumentId::new(oversized(&document.to_string())).unwrap(),
            chunk_id: Some(KnowledgeChunkId::new(oversized(&chunk.to_string())).unwrap()),
            uri: Some(KnowledgeUri::new(oversized(&uri_text)).unwrap()),
            content_digest: Some(KnowledgeContentDigest::from_sha256_hex(&hash_text).unwrap()),
        };
        let native = ZenKbCitation {
            reference: oversized("fixture.compact-token"),
            key_id: oversized("fixture-key"),
            schema_version: 1,
            instance_id: instance,
            collection_id: collection,
            document_id: document,
            revision_id: revision,
            chunk_id: chunk,
            text_hash: oversized(&hash_text),
            locator: ZenKbLocator {
                start_char: 0,
                end_char: 10,
                start_line: 1,
                end_line: 1,
                page_start: None,
                page_end: None,
                generated_description: false,
            },
            version_uri: oversized(&uri_text),
        };
        let binding = ZenKbBinding {
            reference: reference.clone(),
            citation: native,
            chunk_set_id: Uuid::from_u128(5),
            expires_at: now + Duration::minutes(15),
        };
        assert!(binding_heap_capacity(&binding) >= 16 * 1024 * 1024);

        store
            .remember_batch_scoped("ns-1", vec![(reference.clone(), binding)], now)
            .unwrap();
        let state = store.state.lock().unwrap();
        assert_eq!(state.entries.len(), 1);
        let entry = state.entries.values().next().unwrap();
        let retained = binding_heap_capacity(&entry.binding);
        assert!(
            retained <= entry.bytes,
            "retained heap capacity {retained} exceeded charged bytes {}",
            entry.bytes
        );
        assert!(
            retained < 16 * 1024,
            "spare capacity leaked into ZenKbBindingStore: retained={retained}"
        );
    }
}
