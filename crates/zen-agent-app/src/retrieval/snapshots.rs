//! Immutable, scoped snapshots. Prepared entries are private until payload commit.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
};
use time::OffsetDateTime;
use zen_agent_domain::{RetrievalError, WebCitationKind, WebExtractResult};
use zen_agent_ports::ToolExecutionContext;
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
}
impl SnapshotView {
    pub fn snapshot_id(&self) -> &str {
        self.id.as_str()
    }
    pub fn result(&self) -> &WebExtractResult {
        &self.result
    }
}
struct Entry {
    scope: RetrievalScope,
    view: SnapshotView,
    bytes: usize,
    access: u64,
    prepared: bool,
    positions: BTreeMap<PagePosition, String>,
}
#[derive(Default)]
struct State {
    entries: BTreeMap<String, Entry>,
    cursors: BTreeMap<String, (String, PagePosition)>,
    access: u64,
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
impl State {
    fn remove(&mut self, id: &str) {
        if let Some(entry) = self.entries.remove(id) {
            for token in entry.positions.values() {
                self.cursors.remove(token);
            }
        }
    }
    fn purge(&mut self, now: OffsetDateTime) {
        let ids: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| now >= e.view.expires_at)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.remove(&id);
        }
    }
    fn touch(&mut self, id: &str) -> Result<(), RetrievalError> {
        self.access = self.access.checked_add(1).ok_or_else(limit)?;
        self.entries.get_mut(id).ok_or_else(expired)?.access = self.access;
        Ok(())
    }
    fn capacity(
        &mut self,
        scope: &RetrievalScope,
        bytes: usize,
        new_entry: bool,
        protected: Option<&str>,
    ) -> Result<(), RetrievalError> {
        if bytes > SESSION_BYTES {
            return Err(limit());
        }
        loop {
            let local: Vec<_> = self
                .entries
                .iter()
                .filter(|(_, e)| &e.scope == scope)
                .collect();
            let local_full = local.len() + usize::from(new_entry) > 8
                || local.iter().map(|(_, e)| e.bytes).sum::<usize>() + bytes > SESSION_BYTES;
            let global_full = self.entries.len() + usize::from(new_entry) > 128
                || self.entries.values().map(|e| e.bytes).sum::<usize>() + bytes > GLOBAL_BYTES;
            if !local_full && !global_full {
                return Ok(());
            }
            let victim = self
                .entries
                .iter()
                .filter(|(id, e)| {
                    !e.prepared
                        && Some(id.as_str()) != protected
                        && (!local_full || &e.scope == scope)
                })
                .min_by_key(|(_, e)| e.access)
                .map(|(id, _)| id.clone())
                .ok_or_else(limit)?;
            self.remove(&victim);
        }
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
            state.purge(now);
            let entry = state
                .entries
                .get_mut(self.id())
                .filter(|e| e.scope == self.scope && e.prepared)
                .ok_or_else(expired)?;
            entry.prepared = false;
        }
        self.active = false;
        Ok(self.id.clone())
    }
}
impl Drop for PreparedSnapshot {
    fn drop(&mut self) {
        if self.active {
            self.store.lock().remove(self.id());
        }
    }
}
impl WebSnapshotStore {
    pub(crate) fn revoke_issued(&self, scope: &RetrievalScope, id: &str) {
        let mut state = self.lock();
        if state
            .entries
            .get(id)
            .is_some_and(|entry| entry.scope == *scope)
        {
            state.remove(id);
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
        validate_result(&result)?;
        // Bounds precede round-trip, which removes caller spare capacities.
        let encoded = serde_json::to_vec(&result).map_err(|_| limit())?;
        let result: WebExtractResult = serde_json::from_slice(&encoded).map_err(|_| limit())?;
        let bytes = retained_charge(&result)? + scope.workspace_id.len() + scope.session_id.len();
        let mut state = self.lock();
        state.purge(now);
        state.capacity(scope, bytes, true, None)?;
        let id = SnapshotId(uuid::Uuid::new_v4().to_string());
        if state.entries.contains_key(id.as_str()) {
            return Err(limit());
        }
        let expires_at = now
            .checked_add(time::Duration::minutes(15))
            .ok_or_else(limit)?;
        state.entries.insert(
            id.0.clone(),
            Entry {
                scope: scope.clone(),
                view: SnapshotView {
                    id: id.clone(),
                    result: Arc::new(result),
                    expires_at,
                    charged,
                },
                bytes,
                access: 0,
                prepared: true,
                positions: BTreeMap::new(),
            },
        );
        state.touch(id.as_str())?;
        Ok(PreparedSnapshot {
            store: self.clone(),
            scope: scope.clone(),
            id,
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
        state.purge(now);
        let view = state
            .entries
            .get(id)
            .filter(|e| &e.scope == scope && (allow_prepared || !e.prepared))
            .ok_or_else(expired)?
            .view
            .clone();
        state.touch(id)?;
        Ok(view)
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
        state.purge(now);
        let entry = state
            .entries
            .get(id)
            .filter(|e| &e.scope == scope)
            .ok_or_else(expired)?;
        let page = entry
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
        if let Some(token) = entry.positions.get(&position) {
            return Ok(token.clone());
        }
        if entry.positions.len() >= 512 || state.cursors.len() >= 65536 {
            return Err(RetrievalError::new("web.cursor_limit_exceeded"));
        }
        state.capacity(scope, CURSOR_BYTES, false, Some(id))?;
        let token = uuid::Uuid::new_v4().to_string();
        if state.cursors.contains_key(&token) {
            return Err(RetrievalError::new("web.cursor_limit_exceeded"));
        }
        let entry = state.entries.get_mut(id).ok_or_else(expired)?;
        entry.bytes += CURSOR_BYTES;
        entry.positions.insert(position, token.clone());
        state.cursors.insert(token.clone(), (id.into(), position));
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
        state.purge(now);
        let (id, position) = state.cursors.get(token).cloned().ok_or_else(expired)?;
        let view = state
            .entries
            .get(&id)
            .filter(|e| &e.scope == scope && !e.prepared)
            .ok_or_else(expired)?
            .view
            .clone();
        state.touch(&id)?;
        Ok((view, position))
    }
    pub fn usage(&self) -> SnapshotUsage {
        let s = self.lock();
        SnapshotUsage {
            snapshots: s.entries.len(),
            cursors: s.cursors.len(),
            bytes: s.entries.values().map(|e| e.bytes).sum(),
        }
    }
}
pub(crate) fn validate_result(result: &WebExtractResult) -> Result<(), RetrievalError> {
    if result.pages.len() + result.failures.len() > 5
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
    for page in &result.pages {
        let reference = &page.citation.reference;
        if page.content.is_empty()
            || page.content.len() > 262144
            || page.url.len() > 2048
            || !urls.insert(&page.url)
            || page.citation.provider != "tavily"
            || page.citation.title.as_str().len() > 512
            || page.citation.kind != WebCitationKind::ExtractedPage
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
