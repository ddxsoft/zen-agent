use std::collections::{HashMap, VecDeque};

use sha2::{Digest, Sha256};

const BLOCK_ID_DOMAIN: &str = "zen-agent-presentation:block-id:v1";
const STREAM_KEY_DOMAIN: &str = "zen-agent-presentation:stream-key:v1";
const SEMANTIC_DIGEST_DOMAIN: &str = "zen-agent-presentation:semantic-digest:v1";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StreamKey(pub String);

#[derive(Debug)]
pub struct ProjectionSession {
    _scope_key: String,
    tracker: ProjectionRevisionTracker,
}

#[derive(Debug)]
pub struct ProjectionRevisionTracker {
    entries: HashMap<BlockId, RevisionEntry>,
    recency: VecDeque<BlockId>,
    capacity: usize,
    local_epoch: u64,
}

#[derive(Debug)]
struct RevisionEntry {
    semantic_digest: String,
    revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionUpdate {
    pub block_id: BlockId,
    pub revision: u64,
    pub content_changed: bool,
    pub evicted_block_ids: Vec<BlockId>,
    pub local_epoch: u64,
}

impl ProjectionSession {
    pub const DEFAULT_CAPACITY: usize = 4096;

    pub fn new(scope_key: impl Into<String>) -> Self {
        Self {
            _scope_key: scope_key.into(),
            tracker: ProjectionRevisionTracker::new(Self::DEFAULT_CAPACITY),
        }
    }

    pub fn observe_stream_delta(
        &mut self,
        stream_key: &StreamKey,
        incoming_revision: u64,
        semantic_digest: &str,
    ) -> RevisionUpdate {
        let block_id = block_id_from_parts(&[stream_key.0.as_str()]);
        self.tracker
            .observe_stream_delta(block_id, incoming_revision, semantic_digest)
    }

    pub fn observe_snapshot_block(
        &mut self,
        block_id: &BlockId,
        semantic_digest: &str,
    ) -> RevisionUpdate {
        self.tracker
            .observe_snapshot_block(block_id.clone(), semantic_digest)
    }

    pub fn reset(&mut self) {
        self.tracker.reset();
    }
}

impl ProjectionRevisionTracker {
    fn new(capacity: usize) -> Self {
        debug_assert!(capacity > 0);
        Self {
            entries: HashMap::with_capacity(capacity),
            recency: VecDeque::with_capacity(capacity),
            capacity,
            local_epoch: 0,
        }
    }

    fn observe_stream_delta(
        &mut self,
        block_id: BlockId,
        incoming_revision: u64,
        semantic_digest: &str,
    ) -> RevisionUpdate {
        if self.entries.contains_key(&block_id) {
            let (revision, content_changed) = {
                let entry = self
                    .entries
                    .get_mut(&block_id)
                    .expect("entry existence checked above");
                if incoming_revision > entry.revision {
                    let changed = entry.semantic_digest != semantic_digest;
                    entry.revision = incoming_revision;
                    if changed {
                        entry.semantic_digest = semantic_digest.to_owned();
                    }
                    (entry.revision, changed)
                } else {
                    // Stale updates and same-revision conflicts cannot replace accepted semantics.
                    (entry.revision, false)
                }
            };
            self.touch(&block_id);
            return self.update(block_id, revision, content_changed, Vec::new());
        }

        let evicted_block_ids = self.prepare_insert();
        self.entries.insert(
            block_id.clone(),
            RevisionEntry {
                semantic_digest: semantic_digest.to_owned(),
                revision: incoming_revision,
            },
        );
        self.recency.push_back(block_id.clone());
        self.update(block_id, incoming_revision, true, evicted_block_ids)
    }

    fn observe_snapshot_block(
        &mut self,
        block_id: BlockId,
        semantic_digest: &str,
    ) -> RevisionUpdate {
        if self.entries.contains_key(&block_id) {
            let (revision, content_changed) = {
                let entry = self
                    .entries
                    .get_mut(&block_id)
                    .expect("entry existence checked above");
                if entry.semantic_digest == semantic_digest {
                    (entry.revision, false)
                } else {
                    entry.semantic_digest = semantic_digest.to_owned();
                    entry.revision = entry.revision.saturating_add(1);
                    (entry.revision, true)
                }
            };
            self.touch(&block_id);
            return self.update(block_id, revision, content_changed, Vec::new());
        }

        let evicted_block_ids = self.prepare_insert();
        self.entries.insert(
            block_id.clone(),
            RevisionEntry {
                semantic_digest: semantic_digest.to_owned(),
                revision: 0,
            },
        );
        self.recency.push_back(block_id.clone());
        self.update(block_id, 0, true, evicted_block_ids)
    }

    fn prepare_insert(&mut self) -> Vec<BlockId> {
        let mut evicted = Vec::new();
        while self.entries.len() >= self.capacity {
            let Some(block_id) = self.recency.pop_front() else {
                break;
            };
            if self.entries.remove(&block_id).is_some() {
                evicted.push(block_id);
                self.local_epoch = self.local_epoch.saturating_add(1);
            }
        }
        evicted
    }

    fn touch(&mut self, block_id: &BlockId) {
        if let Some(position) = self
            .recency
            .iter()
            .position(|candidate| candidate == block_id)
        {
            self.recency.remove(position);
        }
        self.recency.push_back(block_id.clone());
    }

    fn reset(&mut self) {
        self.entries.clear();
        self.recency.clear();
        self.local_epoch = self.local_epoch.saturating_add(1);
    }

    fn update(
        &self,
        block_id: BlockId,
        revision: u64,
        content_changed: bool,
        evicted_block_ids: Vec<BlockId>,
    ) -> RevisionUpdate {
        RevisionUpdate {
            block_id,
            revision,
            content_changed,
            evicted_block_ids,
            local_epoch: self.local_epoch,
        }
    }
}

pub fn block_id_from_parts(parts: &[&str]) -> BlockId {
    BlockId(hex_prefix(&framed_digest(BLOCK_ID_DOMAIN, parts), 16))
}

pub fn stream_key_from_parts(parts: &[&str]) -> Option<StreamKey> {
    if parts.is_empty() || parts.iter().any(|part| part.trim().is_empty()) {
        return None;
    }
    let digest = framed_digest(STREAM_KEY_DOMAIN, parts);
    Some(StreamKey(format!(
        "v1:{}",
        hex_prefix(&digest, digest.len())
    )))
}

pub fn semantic_digest_of_redacted_fields(fields: &[&str]) -> String {
    hex_prefix(&framed_digest(SEMANTIC_DIGEST_DOMAIN, fields), 16)
}

fn framed_digest(domain: &str, parts: &[&str]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    append_framed(&mut hasher, domain.as_bytes());
    hasher.update((parts.len() as u64).to_be_bytes());
    for part in parts {
        append_framed(&mut hasher, part.as_bytes());
    }
    hasher.finalize().into()
}

fn append_framed(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn hex_prefix(bytes: &[u8], byte_count: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = &bytes[..byte_count];
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}
