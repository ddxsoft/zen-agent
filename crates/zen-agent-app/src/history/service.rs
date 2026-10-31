use crate::history::{
    access::{HistoryAccessService, HistoryTurnGrant},
    references::HistoryReferenceStore,
};
use crate::retrieval::guard::RetrievalContentGuard;
use anyhow::{ensure, Result};
use serde::Serialize;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::*;
use zen_agent_ports::{HistoryStorePort, PromptGuardPort, SessionStorePort};

#[derive(Debug, Serialize)]
pub(crate) struct HistorySearchHit {
    #[serde(flatten)]
    pub hit: HistoryHit,
    pub reference: String,
}
#[derive(Debug, Serialize)]
pub(crate) struct HistorySearchOutput {
    pub hits: Vec<HistorySearchHit>,
    pub next_cursor: Option<String>,
    pub complete: bool,
    pub indexed_through: i64,
    pub incomplete_reason: Option<String>,
    pub blocked_sources: Vec<HistoryUnavailableSource>,
}

pub(crate) struct HistoryEvidenceService {
    access: HistoryAccessService,
    store: Arc<dyn HistoryStorePort>,
    references: HistoryReferenceStore,
    prompt_guard: Arc<dyn PromptGuardPort>,
}
impl HistoryEvidenceService {
    pub(crate) async fn read(
        &self,
        grant: &HistoryTurnGrant,
        query: &HistoryRead,
    ) -> Result<HistoryReadPage> {
        grant.track_references(self.references.clone())?;
        let token = grant.cancellation_token()?;
        tokio::select! { biased;
            _ = token.cancelled() => anyhow::bail!("history.cancelled"),
            result = tokio::time::timeout(std::time::Duration::from_secs(2), self.read_inner(grant, query)) => result.map_err(|_|anyhow::anyhow!("history.timeout"))?,
        }
    }
    async fn read_inner(
        &self,
        grant: &HistoryTurnGrant,
        query: &HistoryRead,
    ) -> Result<HistoryReadPage> {
        query.validate()?;
        let deadline = OffsetDateTime::now_utc() + Duration::seconds(2);
        let scope = self.access.resolve(grant).await?;
        let token = grant.cancellation_token()?;
        let anchor = self.references.resolve_anchor(&scope, &query.reference)?;
        let backend_cursor = query
            .cursor
            .as_deref()
            .map(|c| self.references.resolve_read(&scope, &anchor, query, c))
            .transpose()?;
        let mut page = self
            .store
            .read_anchor(
                &scope,
                &anchor,
                query.before,
                query.after,
                backend_cursor.as_deref(),
            )
            .await?;
        ensure!(
            !page.sources.is_empty()
                && page.sources.len() <= 21
                && page.messages.len() <= 21
                && page.sources.iter().any(|s| s.anchor == anchor)
                && page.sources.iter().all(|s| scope
                    .allowed_session_ids
                    .contains(&s.anchor.session_id)
                    && s.content.len() <= HISTORY_SOURCE_BYTES
                    && s.payload_json.len() <= HISTORY_SOURCE_BYTES)
                && page
                    .sources
                    .iter()
                    .map(|s| s.payload_json.len())
                    .sum::<usize>()
                    <= HISTORY_SOURCE_PAGE_BYTES,
            "history.source_verification_unavailable"
        );
        for hit in &page.messages {
            let source = page
                .sources
                .iter()
                .find(|s| s.anchor == hit.anchor)
                .ok_or_else(|| anyhow::anyhow!("history.source_verification_unavailable"))?;
            ensure!(
                hit.excerpt.len() <= HISTORY_MESSAGE_BYTES
                    && hit.source_bytes as usize == source.content.len()
                    && source
                        .content
                        .get(hit.start_byte as usize..hit.end_byte as usize)
                        == Some(hit.excerpt.as_str()),
                "history.source_verification_unavailable"
            );
        }
        let guard = RetrievalContentGuard::new(self.prompt_guard.clone(), grant.guard_context());
        for source in &page.sources {
            if let Err(error) = guard
                .check(
                    "Historical message evidence",
                    &source.content,
                    deadline,
                    &token,
                )
                .await
            {
                if terminal(&error) {
                    anyhow::bail!(error.reason_code().to_owned());
                }
                page.messages.retain(|m| m.anchor != source.anchor);
                page.unavailable_sources.push(HistoryUnavailableSource {
                    anchor: source.anchor.clone(),
                    reason_code: error.reason_code().into(),
                });
                page.unavailable_count += 1;
                if let Some(continuation) = &page.continuation {
                    if continuation.event_id == source.anchor.event_id {
                        page.next_cursor = continuation.skip_cursor.clone();
                    }
                }
            }
        }
        let lease = page
            .next_cursor
            .as_deref()
            .map(|backend| {
                self.references
                    .prepare_read(&scope, &anchor, query, backend)
            })
            .transpose()?;
        page.next_cursor = lease.as_ref().map(|l| l.handle().to_owned());
        ensure!(
            serde_json::to_vec(&page)?.len() <= HISTORY_READ_BYTES,
            "history.response_capacity_exceeded"
        );
        ensure!(
            self.access.resolve(grant).await? == scope,
            "history.authorization_changed"
        );
        self.store
            .verify_read_sources(&scope, &page.sources)
            .await?;
        ensure!(
            self.access.resolve(grant).await? == scope,
            "history.authorization_changed"
        );
        grant.ensure_active()?;
        ensure!(
            OffsetDateTime::now_utc() < deadline && !token.is_cancelled(),
            "history.cancelled_or_timed_out"
        );
        if let Some(lease) = lease {
            lease.commit()?;
        }
        page.sources.clear();
        page.continuation = None;
        Ok(page)
    }
    pub(crate) fn new(
        sessions: Arc<dyn SessionStorePort>,
        store: Arc<dyn HistoryStorePort>,
        prompt_guard: Arc<dyn PromptGuardPort>,
    ) -> Self {
        Self {
            access: HistoryAccessService::new(sessions),
            store,
            references: HistoryReferenceStore::default(),
            prompt_guard,
        }
    }
    pub(crate) fn with_references(mut self, references: HistoryReferenceStore) -> Self {
        self.references = references;
        self
    }
    pub(crate) async fn search(
        &self,
        grant: &HistoryTurnGrant,
        query: &HistorySearch,
    ) -> Result<HistorySearchOutput> {
        grant.track_references(self.references.clone())?;
        let token = grant.cancellation_token()?;
        tokio::select! { biased;
            _ = token.cancelled() => anyhow::bail!("history.cancelled"),
            result = tokio::time::timeout(std::time::Duration::from_secs(2), self.search_inner(grant, query)) => result.map_err(|_|anyhow::anyhow!("history.timeout"))?,
        }
    }
    async fn search_inner(
        &self,
        grant: &HistoryTurnGrant,
        query: &HistorySearch,
    ) -> Result<HistorySearchOutput> {
        query.validate()?;
        let deadline = OffsetDateTime::now_utc() + Duration::seconds(2);
        let scope = self.access.resolve(grant).await?;
        let token = grant.cancellation_token()?;
        let mut input = query.clone();
        if let Some(cursor) = &query.cursor {
            input.cursor = Some(
                self.references
                    .resolve_search(&scope.owner, query, cursor)?,
            );
        }
        let mut page = self.store.search(&scope, &input).await?;
        let anchors: Vec<_> = page.hits.iter().map(|h| h.anchor.clone()).collect();
        let guard = RetrievalContentGuard::new(self.prompt_guard.clone(), grant.guard_context());
        let mut retained = Vec::new();
        let mut blocked_sources = Vec::new();
        for hit in page.hits {
            match guard
                .check("Historical message excerpt", &hit.excerpt, deadline, &token)
                .await
            {
                Ok(_) => retained.push(hit),
                Err(error) if terminal(&error) => anyhow::bail!(error.reason_code().to_owned()),
                Err(error) => blocked_sources.push(HistoryUnavailableSource {
                    anchor: hit.anchor,
                    reason_code: error.reason_code().into(),
                }),
            }
        }
        page.hits = retained;
        self.store.verify_anchors(&scope, &anchors).await?;
        let latest = self.access.resolve(grant).await?;
        ensure!(latest == scope, "history.authorization_changed");
        let anchors: Vec<_> = page.hits.iter().map(|h| h.anchor.clone()).collect();
        let lease = self.references.prepare_search_page(
            &scope,
            query,
            &anchors,
            page.next_cursor.as_deref(),
        )?;
        let next_cursor = page
            .next_cursor
            .as_ref()
            .map(|_| lease.handles()[anchors.len()].clone());
        let output = HistorySearchOutput {
            hits: page
                .hits
                .into_iter()
                .zip(lease.handles())
                .map(|(hit, id)| HistorySearchHit {
                    hit,
                    reference: id.clone(),
                })
                .collect(),
            next_cursor,
            complete: page.complete && blocked_sources.is_empty(),
            indexed_through: page.indexed_through,
            incomplete_reason: if blocked_sources.is_empty() {
                page.incomplete_reason
            } else {
                Some("history.content_blocked".into())
            },
            blocked_sources,
        };
        ensure!(
            serde_json::to_vec(&output)?.len() <= HISTORY_SEARCH_BYTES,
            "history.response_capacity_exceeded"
        );
        grant.ensure_active()?;
        ensure!(
            OffsetDateTime::now_utc() < deadline && !token.is_cancelled(),
            "history.cancelled_or_timed_out"
        );
        lease.commit()?;
        Ok(output)
    }
}
fn terminal(error: &RetrievalError) -> bool {
    matches!(
        error.reason_code(),
        "retrieval.cancelled" | "retrieval.guard_timeout"
    )
}
