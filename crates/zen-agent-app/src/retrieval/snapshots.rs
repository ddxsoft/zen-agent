//! Immutable, scoped snapshots. Prepared entries are private until payload commit.
use crate::shared::handle_cache::{
    CacheEntry, CacheError, CacheQuotas, EvictionPolicy, ScopedLeaseCache,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
};
use time::OffsetDateTime;
use zen_agent_domain::{RetrievalError, WebCitationKind, WebExtractResult, WEB_EXTRACT_URL_MAX};
use zen_agent_ports::ToolExecutionContext;

const SESSION_SNAPSHOTS: usize = 8;
const GLOBAL_SNAPSHOTS: usize = 128;
const SESSION_BYTES: usize = 8388608;
const GLOBAL_BYTES: usize = 67108864;
const CURSOR_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RetrievalScope {
    workspace_id: String,
    session_id: String,
}
impl RetrievalScope {
    pub fn from_context(context: &ToolExecutionContext) -> Result<Self, RetrievalError> {
        if [&context.workspace_id, &context.session_id]
            .iter()
            .any(|id| id.trim().is_empty() || id.len() > 128)
        {
            return Err(zen_agent_domain::invalid_argument());
        }
        Ok(Self {
            workspace_id: context.workspace_id.clone(),
            session_id: context.session_id.clone(),
        })
    }

    #[cfg(test)]
    pub(crate) fn heap_capacity(&self) -> usize {
        self.workspace_id.capacity() + self.session_id.capacity()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotId(String);
impl SnapshotId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PagePosition {
    pub(crate) page_index: usize,
    pub(crate) offset_bytes: usize,
}
impl PagePosition {
    pub(crate) fn start() -> Self {
        Self {
            page_index: 0,
            offset_bytes: 0,
        }
    }
    pub fn page_index(&self) -> usize {
        self.page_index
    }
    pub fn offset_bytes(&self) -> usize {
        self.offset_bytes
    }
}

#[derive(Clone)]
pub struct SnapshotView {
    pub(crate) id: SnapshotId,
    pub(crate) result: Arc<WebExtractResult>,
    pub(crate) expires_at: OffsetDateTime,
    pub(crate) charged: u32,
    pub(crate) focused: bool,
    pub(crate) research_grant: Option<(uuid::Uuid, u64)>,
}
impl SnapshotView {
    pub fn snapshot_id(&self) -> &str {
        self.id.as_str()
    }
    pub fn result(&self) -> &WebExtractResult {
        &self.result
    }
}

struct SnapshotEntry {
    view: SnapshotView,
    positions: BTreeMap<PagePosition, String>,
}

type Cache = ScopedLeaseCache<RetrievalScope, SnapshotEntry, OffsetDateTime>;

struct State {
    cache: Cache,
    cursors: BTreeMap<String, (String, PagePosition)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            cache: ScopedLeaseCache::new(
                CacheQuotas {
                    session_handles: Some(SESSION_SNAPSHOTS),
                    session_bytes: Some(SESSION_BYTES),
                    global_handles: GLOBAL_SNAPSHOTS,
                    global_bytes: GLOBAL_BYTES,
                },
                EvictionPolicy::ScopedLru,
            ),
            cursors: BTreeMap::new(),
        }
    }
}

fn cascade_cursors(
    cursors: &mut BTreeMap<String, (String, PagePosition)>,
    entry: CacheEntry<RetrievalScope, SnapshotEntry, OffsetDateTime>,
) {
    for token in entry.value.positions.values() {
        cursors.remove(token);
    }
}

#[derive(Default, Clone)]
pub struct WebSnapshotStore {
    state: Arc<Mutex<State>>,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotUsage {
    pub snapshots: usize,
    pub cursors: usize,
    pub bytes: usize,
}

pub struct PreparedSnapshot {
    store: WebSnapshotStore,
    scope: RetrievalScope,
    id: SnapshotId,
    active: bool,
}

fn expired() -> RetrievalError {
    RetrievalError::new("web.cursor_expired")
}
fn limit() -> RetrievalError {
    RetrievalError::new("web.snapshot_limit_exceeded")
}
fn map_cache_error(err: CacheError) -> RetrievalError {
    match err {
        CacheError::Unavailable => expired(),
        CacheError::CapacityExceeded | CacheError::ClockOverflow => limit(),
    }
}

impl PreparedSnapshot {
    pub(crate) fn view_for(
        &self,
        scope: &RetrievalScope,
        now: OffsetDateTime,
    ) -> Result<SnapshotView, RetrievalError> {
        self.store.get(scope, self.id(), now, true)
    }
    pub fn id(&self) -> &str {
        self.id.as_str()
    }
    pub fn view(&self, now: OffsetDateTime) -> Result<SnapshotView, RetrievalError> {
        self.store.get(&self.scope, self.id(), now, true)
    }
    pub fn commit(mut self, now: OffsetDateTime) -> Result<SnapshotId, RetrievalError> {
        {
            let mut state = self.store.lock();
            let State { cache, cursors } = &mut *state;
            cache
                .commit(
                    std::slice::from_ref(&self.id.0),
                    now,
                    |e| e.bucket == self.scope,
                    |_, entry| cascade_cursors(cursors, entry),
                )
                .map_err(map_cache_error)?;
        }
        self.active = false;
        Ok(self.id.clone())
    }
}

impl Drop for PreparedSnapshot {
    fn drop(&mut self) {
        if self.active {
            let mut state = self.store.lock();
            let State { cache, cursors } = &mut *state;
            cache.rollback(std::slice::from_ref(&self.id.0), |_, entry| {
                cascade_cursors(cursors, entry)
            });
        }
    }
}

impl WebSnapshotStore {
    pub(crate) fn revoke_issued(&self, scope: &RetrievalScope, id: &str) {
        let mut state = self.lock();
        let State { cache, cursors } = &mut *state;
        if cache.get(id).is_some_and(|entry| entry.bucket == *scope) {
            cache.remove(id, |_, entry| cascade_cursors(cursors, entry));
        }
    }
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn prepare(
        &self,
        scope: &RetrievalScope,
        result: WebExtractResult,
        charged: u32,
        now: OffsetDateTime,
    ) -> Result<PreparedSnapshot, RetrievalError> {
        self.prepare_with_research_grant(scope, result, charged, now, None)
    }

    pub(crate) fn prepare_with_research_grant(
        &self,
        scope: &RetrievalScope,
        result: WebExtractResult,
        charged: u32,
        now: OffsetDateTime,
        research_grant: Option<(uuid::Uuid, u64)>,
    ) -> Result<PreparedSnapshot, RetrievalError> {
        validate_result(&result)?;
        // Bounds precede round-trip, which removes caller spare capacities.
        let encoded = serde_json::to_vec(&result).map_err(|_| limit())?;
        let mut result: WebExtractResult = serde_json::from_slice(&encoded).map_err(|_| limit())?;
        let focused = result
            .pages
            .first()
            .is_some_and(|page| page.citation.kind == WebCitationKind::ExtractedExcerpt);
        result.pages.shrink_to_fit();
        result.failures.shrink_to_fit();
        let bytes = retained_charge(&result)? + scope.workspace_id.len() + scope.session_id.len();
        let expires_at = now
            .checked_add(time::Duration::minutes(15))
            .ok_or_else(limit)?;
        let mut state = self.lock();
        let State { cache, cursors } = &mut *state;
        let id = cache
            .prepare_one_with(
                scope,
                bytes,
                now,
                expires_at,
                |id| SnapshotEntry {
                    view: SnapshotView {
                        id: SnapshotId(id.to_owned()),
                        result: Arc::new(result),
                        expires_at,
                        charged,
                        focused,
                        research_grant,
                    },
                    positions: BTreeMap::new(),
                },
                |_, entry| cascade_cursors(cursors, entry),
            )
            .map_err(map_cache_error)?;
        Ok(PreparedSnapshot {
            store: self.clone(),
            scope: scope.clone(),
            id: SnapshotId(id),
            active: true,
        })
    }
    fn get(
        &self,
        scope: &RetrievalScope,
        id: &str,
        now: OffsetDateTime,
        allow_prepared: bool,
    ) -> Result<SnapshotView, RetrievalError> {
        let mut state = self.lock();
        let State { cache, cursors } = &mut *state;
        let entry = cache
            .resolve_mut(
                id,
                now,
                allow_prepared,
                |e| &e.bucket == scope,
                |_, entry| cascade_cursors(cursors, entry),
            )
            .map_err(map_cache_error)?;
        Ok(entry.value.view.clone())
    }
    pub fn lookup(
        &self,
        scope: &RetrievalScope,
        id: &str,
        now: OffsetDateTime,
    ) -> Result<SnapshotView, RetrievalError> {
        self.get(scope, id, now, false)
    }
    pub(crate) fn issue_cursor(
        &self,
        scope: &RetrievalScope,
        id: &str,
        position: PagePosition,
        now: OffsetDateTime,
    ) -> Result<String, RetrievalError> {
        let mut state = self.lock();
        let State { cache, cursors } = &mut *state;
        cache.purge(now, |_, entry| cascade_cursors(cursors, entry));
        let entry = cache
            .get(id)
            .filter(|e| &e.bucket == scope)
            .ok_or_else(expired)?;
        let page = entry
            .value
            .view
            .result
            .pages
            .get(position.page_index)
            .ok_or_else(zen_agent_domain::invalid_argument)?;
        if position.offset_bytes >= page.content.len()
            || !page.content.is_char_boundary(position.offset_bytes)
        {
            return Err(zen_agent_domain::invalid_argument());
        }
        if let Some(token) = entry.value.positions.get(&position) {
            return Ok(token.clone());
        }
        if entry.value.positions.len() >= 512 || cursors.len() >= 65536 {
            return Err(RetrievalError::new("web.cursor_limit_exceeded"));
        }
        let token = uuid::Uuid::new_v4().to_string();
        if cursors.contains_key(&token) {
            return Err(RetrievalError::new("web.cursor_limit_exceeded"));
        }
        let entry = cache
            .charge_additional_bytes(id, scope, CURSOR_BYTES, |_, entry| {
                cascade_cursors(cursors, entry)
            })
            .map_err(map_cache_error)?;
        entry.value.positions.insert(position, token.clone());
        cursors.insert(token.clone(), (id.into(), position));
        Ok(token)
    }
    pub fn resolve_cursor(
        &self,
        scope: &RetrievalScope,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<(SnapshotView, PagePosition), RetrievalError> {
        if token.len() > 128 {
            return Err(expired());
        }
        let mut state = self.lock();
        let State { cache, cursors } = &mut *state;
        let (id, position) = cursors.get(token).cloned().ok_or_else(|| {
            cache.purge(now, |_, entry| cascade_cursors(cursors, entry));
            expired()
        })?;
        let entry = cache
            .resolve_mut(
                &id,
                now,
                false,
                |e| &e.bucket == scope,
                |_, entry| cascade_cursors(cursors, entry),
            )
            .map_err(map_cache_error)?;
        Ok((entry.value.view.clone(), position))
    }
    pub fn usage(&self) -> SnapshotUsage {
        let s = self.lock();
        SnapshotUsage {
            snapshots: s.cache.len(),
            cursors: s.cursors.len(),
            bytes: s.cache.total_bytes(),
        }
    }
}

pub(crate) fn validate_result(result: &WebExtractResult) -> Result<(), RetrievalError> {
    if result.pages.len() + result.failures.len() > WEB_EXTRACT_URL_MAX
        || result.pages.is_empty() && result.failures.is_empty()
        || result
            .usage
            .provider_request_id
            .as_ref()
            .is_some_and(|id| id.len() > 128)
    {
        return Err(limit());
    }
    let mut total = 0usize;
    let mut urls = BTreeSet::new();
    let kind = result.pages.first().map(|page| page.citation.kind);
    for page in &result.pages {
        let reference = &page.citation.reference;
        if page.content.is_empty()
            || page.content.len() > 262144
            || page.url.len() > 2048
            || !urls.insert(&page.url)
            || page.citation.provider != "tavily"
            || page.citation.title.as_str().len() > 512
            || !matches!(
                page.citation.kind,
                WebCitationKind::ExtractedPage | WebCitationKind::ExtractedExcerpt
            )
            || Some(page.citation.kind) != kind
            || reference.backend_id.as_str().len() > 128
            || reference.source_id.as_str().len() > 128
            || reference.document_id.as_str().len() > 128
            || reference
                .chunk_id
                .as_ref()
                .is_some_and(|id| id.as_str().len() > 128)
            || reference
                .uri
                .as_ref()
                .is_some_and(|uri| uri.as_str().len() > 2048)
            || reference
                .content_digest
                .as_ref()
                .is_some_and(|id| id.as_str().len() > 128)
        {
            return Err(limit());
        }
        total = total.checked_add(page.content.len()).ok_or_else(limit)?;
    }
    if total > 1048576 {
        return Err(limit());
    }
    for failure in &result.failures {
        if failure.url.len() > 2048 || failure.reason_code.len() > 128 || !urls.insert(&failure.url)
        {
            return Err(limit());
        }
    }
    Ok(())
}

fn retained_charge(result: &WebExtractResult) -> Result<usize, RetrievalError> {
    // Actual owned buffer capacities plus conservative opaque citation and map-node
    // allowance. JSON escaping belongs to transient projection, not retained text.
    let mut bytes = 4096
        + result.pages.capacity() * std::mem::size_of::<zen_agent_domain::WebPageSource>()
        + result.failures.capacity() * std::mem::size_of::<zen_agent_domain::WebFailure>();
    for page in &result.pages {
        bytes += page.content.capacity()
            + page.url.capacity()
            + 2 * serde_json::to_vec(&page.citation)
                .map_err(|_| limit())?
                .len()
            + 256;
    }
    for failure in &result.failures {
        bytes += failure.url.capacity() + failure.reason_code.capacity() + 128;
    }
    bytes += result
        .usage
        .provider_request_id
        .as_ref()
        .map_or(0, String::capacity);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{
        ExtractFormat, KnowledgeBackendId, KnowledgeChunkId, KnowledgeContentDigest,
        KnowledgeDocumentId, KnowledgeReference, KnowledgeSourceId, KnowledgeTitle, KnowledgeUri,
        ProviderUsage, WebCitation, WebFailure, WebPageSource,
    };

    fn oversized(text: &str) -> String {
        let mut s = String::with_capacity(4 * 1024 * 1024);
        s.push_str(text);
        s
    }

    fn snapshot_result_heap_capacity(result: &WebExtractResult) -> usize {
        let mut bytes = result.pages.capacity() * std::mem::size_of::<WebPageSource>()
            + result.failures.capacity() * std::mem::size_of::<WebFailure>();
        for page in &result.pages {
            bytes += page.url.capacity()
                + page.content.capacity()
                + page.citation.provider.capacity()
                + page.citation.title.heap_capacity()
                + page.citation.reference.heap_capacity();
        }
        for failure in &result.failures {
            bytes += failure.url.capacity() + failure.reason_code.capacity();
        }
        bytes += result
            .usage
            .provider_request_id
            .as_ref()
            .map_or(0, String::capacity);
        bytes
    }

    fn snapshot_buffer_capacity(
        id: &String,
        entry: &CacheEntry<RetrievalScope, SnapshotEntry, OffsetDateTime>,
    ) -> usize {
        id.capacity()
            + entry.value.view.id.0.capacity()
            + entry.bucket.heap_capacity()
            + snapshot_result_heap_capacity(entry.value.view.result())
    }

    fn oversized_extract_result(now: OffsetDateTime) -> WebExtractResult {
        let mut pages = Vec::with_capacity(1024);
        pages.push(WebPageSource {
            url: oversized("https://example.invalid/page-1"),
            content: oversized("compact page content"),
            format: ExtractFormat::Markdown,
            citation: WebCitation {
                reference: KnowledgeReference {
                    backend_id: KnowledgeBackendId::new(oversized("tavily")).unwrap(),
                    source_id: KnowledgeSourceId::new(oversized("web")).unwrap(),
                    document_id: KnowledgeDocumentId::new(oversized("doc-1")).unwrap(),
                    chunk_id: Some(KnowledgeChunkId::new(oversized("chunk-1")).unwrap()),
                    uri: Some(
                        KnowledgeUri::new(oversized("https://example.invalid/page-1")).unwrap(),
                    ),
                    content_digest: Some(
                        KnowledgeContentDigest::new(oversized("digest-1")).unwrap(),
                    ),
                },
                title: KnowledgeTitle::new(oversized("Example Page")).unwrap(),
                kind: WebCitationKind::ExtractedPage,
                fetched_at: now,
                provider: oversized("tavily"),
            },
            source_truncated: false,
        });
        let mut failures = Vec::with_capacity(1024);
        failures.push(WebFailure {
            url: oversized("https://example.invalid/failed"),
            reason_code: oversized("web.timeout"),
            retryable: true,
        });
        WebExtractResult {
            pages,
            failures,
            usage: ProviderUsage {
                provider_reported_credits: Some(1),
                provider_request_id: Some(oversized("req-123")),
            },
        }
    }

    fn scope_for(workspace: &str, session: &str) -> RetrievalScope {
        let mut ctx = ToolExecutionContext::test_default();
        ctx.workspace_id = oversized(workspace);
        ctx.session_id = oversized(session);
        RetrievalScope::from_context(&ctx).unwrap()
    }

    #[test]
    fn oversized_spare_capacity_snapshot_and_vec_buffers_stay_tight_and_bounded() {
        let store = WebSnapshotStore::default();
        let now = OffsetDateTime::now_utc();
        let scope = scope_for("ws-1", "sess-1");
        let result = oversized_extract_result(now);
        assert!(snapshot_result_heap_capacity(&result) >= 40 * 1024 * 1024);

        let prepared = store.prepare(&scope, result, 1, now).unwrap();
        let id = prepared.commit(now).unwrap();

        let state = store.lock();
        let (stored_id, entry) = state
            .cache
            .entries()
            .get_key_value(id.as_str())
            .expect("snapshot");
        let stored = entry.value.view.result();
        assert_eq!(stored.pages.capacity(), stored.pages.len());
        assert_eq!(stored.failures.capacity(), stored.failures.len());
        let retained = snapshot_buffer_capacity(stored_id, entry);
        assert!(
            retained <= entry.bytes,
            "retained heap capacity {retained} exceeded charged bytes {}",
            entry.bytes
        );
        assert!(
            retained < 32 * 1024,
            "spare capacity leaked into WebSnapshotStore: retained={retained}"
        );
    }

    #[test]
    fn global_65536_cursor_indices_are_charged_and_parent_eviction_removes_them() {
        let store = WebSnapshotStore::default();
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut result = oversized_extract_result(now);
        result.pages[0].content = "x".repeat(1024);
        let entries: Vec<_> = (0..128)
            .map(|i| {
                let scope = RetrievalScope {
                    workspace_id: "workspace".into(),
                    session_id: format!("session-{}", i / 8),
                };
                let id = store
                    .prepare(&scope, result.clone(), 1, now)
                    .unwrap()
                    .commit(now)
                    .unwrap();
                (scope, id)
            })
            .collect();
        let mut first = None;
        for (scope, id) in &entries {
            for offset_bytes in 0..512 {
                let position = PagePosition {
                    page_index: 0,
                    offset_bytes,
                };
                let token = store
                    .issue_cursor(scope, id.as_str(), position, now)
                    .unwrap();
                if first.is_none() {
                    first = Some(token);
                }
            }
        }

        {
            let state = store.lock();
            assert_eq!(state.cursors.len(), 65536);
            let mut cursor_count = 0;
            let mut retained = 0;
            for (id, entry) in state.cache.entries() {
                let positions = &entry.value.positions;
                let mut cursor_capacity = 0;
                for (position, token) in positions {
                    let (reverse_token, (parent_id, reverse_position)) =
                        state.cursors.get_key_value(token).expect("reverse cursor");
                    assert_eq!(parent_id, id);
                    assert_eq!(reverse_position, position);
                    cursor_capacity +=
                        token.capacity() + reverse_token.capacity() + parent_id.capacity();
                }
                let cursor_charge = positions.len() * CURSOR_BYTES;
                let base_capacity = snapshot_buffer_capacity(id, entry);
                assert!(cursor_capacity <= cursor_charge);
                assert!(base_capacity <= entry.bytes - cursor_charge);
                cursor_count += positions.len();
                retained += base_capacity + cursor_capacity;
            }
            assert_eq!(cursor_count, state.cursors.len());
            let charged = state.cache.total_bytes();
            assert!(retained <= charged && charged <= GLOBAL_BYTES);
        }

        let (scope, id) = entries.last().unwrap();
        let err = store
            .issue_cursor(
                scope,
                id.as_str(),
                PagePosition {
                    page_index: 0,
                    offset_bytes: 512,
                },
                now,
            )
            .unwrap_err();
        assert_eq!(err.reason_code(), "web.cursor_limit_exceeded");
        store
            .prepare(&scope_for("workspace", "new"), result, 1, now)
            .unwrap()
            .commit(now)
            .unwrap();
        assert_eq!(store.usage().cursors, 65024);
        let err = store
            .resolve_cursor(&entries[0].0, &first.unwrap(), now)
            .err()
            .expect("oldest snapshot was evicted");
        assert_eq!(err.reason_code(), "web.cursor_expired");
    }

    #[test]
    fn interleaved_prepare_cursor_revoke_and_drop_returns_usage_to_zero() {
        let store = WebSnapshotStore::default();
        let now = OffsetDateTime::now_utc();
        let scope = scope_for("ws-1", "sess-1");

        let committed = store
            .prepare(&scope, oversized_extract_result(now), 1, now)
            .unwrap()
            .commit(now)
            .unwrap();
        let cursor = store
            .issue_cursor(&scope, committed.as_str(), PagePosition::start(), now)
            .unwrap();
        let pending = store
            .prepare(&scope, oversized_extract_result(now), 1, now)
            .unwrap();
        assert_eq!(store.usage().snapshots, 2);
        assert_eq!(store.usage().cursors, 1);

        store.revoke_issued(&scope, committed.as_str());
        assert!(store.resolve_cursor(&scope, &cursor, now).is_err());
        drop(pending);

        let usage = store.usage();
        assert_eq!(usage.snapshots, 0);
        assert_eq!(usage.cursors, 0);
        assert_eq!(usage.bytes, 0);
    }
}
