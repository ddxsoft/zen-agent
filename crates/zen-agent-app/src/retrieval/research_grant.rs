use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use time::OffsetDateTime;
use zen_agent_adapters::normalize_web_url;
use zen_agent_domain::{
    domain_matches, ExecutionOrigin, ExtractDepth, RetrievalError, SearchDepth, WebFetchInput,
    WebResearchGrant, WebResearchScope, WebSearchInput,
};
use zen_agent_ports::{ResearchCallKey, ResearchDispatchCheck, WebResearchGrantStorePort};

use super::budget::{WebConcurrencyLease, WebCreditBudget, WebCreditReservation};

#[derive(Default)]
pub struct WebResearchSources {
    entries: Mutex<HashMap<uuid::Uuid, GrantSources>>,
}

struct GrantSources {
    scope: WebResearchScope,
    revision: u64,
    expires_at: OffsetDateTime,
    urls: HashSet<String>,
    revoked: bool,
}

impl GrantSources {
    fn new(grant: &WebResearchGrant) -> Self {
        Self {
            scope: grant.scope.clone(),
            revision: grant.authorization_revision,
            expires_at: grant.expires_at,
            urls: HashSet::new(),
            revoked: false,
        }
    }
}

impl WebResearchSources {
    /// Accept URLs only from the guarded and delivered projection of this grant.
    pub fn register_delivered<'a>(
        &self,
        grant: &WebResearchGrant,
        urls: impl IntoIterator<Item = &'a str>,
        now: OffsetDateTime,
    ) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        entries.retain(|_, entry| entry.expires_at > now);
        if grant.expires_at <= now {
            return;
        }
        let entry = entries
            .entry(grant.grant_id)
            .or_insert_with(|| GrantSources::new(grant));
        if entry.scope != grant.scope || entry.revision != grant.authorization_revision {
            return;
        }
        if grant.status == zen_agent_domain::WebResearchGrantStatus::Revoked {
            entry.revoked = true;
            entry.urls.clear();
        }
        if entry.revoked {
            return;
        }
        for raw in urls {
            if entry.urls.len() == 256 {
                break;
            }
            if let Ok(url) = allowed_url(grant, raw) {
                entry.urls.insert(url);
            }
        }
    }

    pub fn clear_grant(&self, grant: &WebResearchGrant) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = entries
            .entry(grant.grant_id)
            .or_insert_with(|| GrantSources::new(grant));
        if entry.scope == grant.scope && entry.revision == grant.authorization_revision {
            entry.revoked = true;
            entry.urls.clear();
        }
    }

    fn contains(&self, grant: &WebResearchGrant, url: &str, now: OffsetDateTime) -> bool {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        entries.get(&grant.grant_id).is_some_and(|entry| {
            entry.scope == grant.scope
                && entry.revision == grant.authorization_revision
                && entry.expires_at > now
                && entry.urls.contains(url)
        })
    }
}

pub struct WebResearchCoverage<'a> {
    pub scope: &'a WebResearchScope,
    pub interactive_verified: bool,
    pub config_digest: &'a str,
    pub policy_revision: &'a str,
    pub now: OffsetDateTime,
}

/// Proof issued by a verified control plane and consumed when its turn is accepted.
#[derive(Debug)]
pub struct VerifiedWebResearchTurn {
    scope: WebResearchScope,
    turn_id: String,
    origin: ExecutionOrigin,
    expires_at: OffsetDateTime,
}

impl VerifiedWebResearchTurn {
    #[cfg(feature = "web-test-fixture")]
    pub fn for_fixture(
        scope: WebResearchScope,
        turn_id: String,
        origin: ExecutionOrigin,
        expires_at: OffsetDateTime,
    ) -> Self {
        Self {
            scope,
            turn_id,
            origin,
            expires_at,
        }
    }

    pub(crate) fn matches_session(
        &self,
        session: &zen_agent_domain::SessionRecord,
        turn_id: &str,
        origin: ExecutionOrigin,
        now: OffsetDateTime,
    ) -> bool {
        self.scope.session_id == session.session_id
            && self.scope.workspace_id.0 == session.workspace_id
            && self.scope.owner_id == session.owner_id
            && self.turn_id == turn_id
            && self.origin == origin
            && now < self.expires_at
    }

    fn check(&self, scope: &WebResearchScope, key: &ResearchCallKey) -> Result<(), RetrievalError> {
        if self.scope != *scope || self.turn_id != key.turn_id {
            return Err(RetrievalError::new("web.origin_not_interactive"));
        }
        Ok(())
    }
}

/// In-process credential for one turn and tool call. The durable reservation
/// and each child dispatch use its call key.
pub struct WebResearchCallCredential {
    grant: WebResearchGrant,
    key: ResearchCallKey,
    input_digest: String,
}

impl WebResearchCallCredential {
    pub fn grant(&self) -> &WebResearchGrant {
        &self.grant
    }

    pub fn key(&self) -> &ResearchCallKey {
        &self.key
    }

    pub fn recheck(
        &self,
        current: &WebResearchCoverage<'_>,
        proof: &VerifiedWebResearchTurn,
        key: &ResearchCallKey,
        input_digest: &str,
    ) -> Result<OffsetDateTime, RetrievalError> {
        current.check_identity(&self.grant)?;
        proof.check(current.scope, key)?;
        if key != &self.key || input_digest != self.input_digest {
            return Err(RetrievalError::new("web.grant_input_changed"));
        }
        current.check_revisions(&self.grant)?;
        Ok(current.now)
    }
}

/// Owns the durable reservation until all children have finished. Each child
/// carries its local quota and concurrency slot through the dispatch commit.
pub(crate) struct ReservedWebResearchCall {
    store: Arc<dyn WebResearchGrantStorePort>,
    credential: Arc<WebResearchCallCredential>,
    released: bool,
}

impl ReservedWebResearchCall {
    pub(crate) async fn reserve(
        store: Arc<dyn WebResearchGrantStorePort>,
        credential: Arc<WebResearchCallCredential>,
        budget: &WebCreditBudget,
        estimates: Vec<u32>,
    ) -> Result<(Self, Vec<WebCreditReservation>), RetrievalError> {
        let scope = &credential.grant().scope;
        let credits = if estimates.is_empty() {
            Vec::new()
        } else {
            budget.try_reserve_batch(
                &scope.workspace_id.0,
                &scope.session_id.0.to_string(),
                &estimates,
            )?
        };
        // The result owns the reservation even if its receiver drops while the
        // store is committing. Drop then releases it without touching calls
        // whose reservations were rejected as duplicates.
        tokio::spawn(async move {
            store
                .reserve_web_research_call(
                    credential.grant(),
                    credential.key(),
                    &estimates,
                    OffsetDateTime::now_utc(),
                )
                .await
                .map_err(research_ledger_error)?;
            Ok((
                Self {
                    store,
                    credential,
                    released: false,
                },
                credits,
            ))
        })
        .await
        .map_err(|_| RetrievalError::new("web.grant_ledger_unavailable"))?
    }

    pub(crate) async fn commit_child(
        &self,
        index: u8,
        mut credit: WebCreditReservation,
        slot: WebConcurrencyLease,
        check: Arc<ResearchDispatchCheck<'static>>,
    ) -> Result<(WebCreditReservation, WebConcurrencyLease), RetrievalError> {
        let store = self.store.clone();
        let credential = self.credential.clone();
        let abandoned = tokio_util::sync::CancellationToken::new();
        let _cancel_if_dropped = abandoned.clone().drop_guard();
        tokio::spawn(async move {
            let checked = || {
                if abandoned.is_cancelled() {
                    return Err(RetrievalError::new("retrieval.cancelled"));
                }
                credit.ensure_dispatch_available()?;
                check()
            };
            match store
                .commit_web_research_dispatch(credential.grant(), credential.key(), index, &checked)
                .await
            {
                Ok(true) => {
                    credit.mark_dispatched();
                    Ok((credit, slot))
                }
                Ok(false) => Err(RetrievalError::new("web.grant_duplicate_call")),
                Err(error) => {
                    let error = research_ledger_error(error);
                    if error.dispatched() {
                        // A storage error may leave the commit outcome unknown.
                        // Keep the local charge until startup reconciliation.
                        credit.mark_dispatched();
                    }
                    Err(error)
                }
            }
        })
        .await
        .map_err(|_| RetrievalError::new("web.grant_ledger_unavailable").with_dispatched(true))?
    }

    pub(crate) async fn commit_publication(
        &self,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<(), RetrievalError> {
        if !self
            .store
            .commit_web_research_publication(self.credential.grant(), self.credential.key(), check)
            .await
            .map_err(research_ledger_error)?
        {
            return Err(RetrievalError::new("web.grant_duplicate_call"));
        }
        Ok(())
    }

    pub(crate) async fn release(mut self) -> Result<(), RetrievalError> {
        self.store
            .release_web_research_call(self.credential.grant(), self.credential.key())
            .await
            .map_err(research_ledger_error)?;
        self.released = true;
        Ok(())
    }
}

impl Drop for ReservedWebResearchCall {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let store = self.store.clone();
        let credential = self.credential.clone();
        handle.spawn(async move {
            if store
                .release_web_research_call(credential.grant(), credential.key())
                .await
                .is_err()
            {
                tracing::warn!(reason_code = "web.grant_reservation_release_failed");
            }
        });
    }
}

fn research_ledger_error(error: anyhow::Error) -> RetrievalError {
    match error.downcast::<RetrievalError>() {
        Ok(error) => error,
        Err(error) => {
            let message = error.to_string();
            let code = match message.as_str() {
                "web.actor_mismatch"
                | "web.config_changed"
                | "web.policy_changed"
                | "web.grant_revoked"
                | "web.grant_expired"
                | "web.grant_exhausted_calls"
                | "web.grant_exhausted_credits"
                | "web.grant_duplicate_call"
                | "web.grant_call_replayed"
                | "web.grant_reservation_missing" => &message,
                _ => "web.grant_ledger_unavailable",
            };
            RetrievalError::new(code)
        }
    }
}

impl WebResearchCoverage<'_> {
    fn check(&self, grant: &WebResearchGrant) -> Result<(), RetrievalError> {
        self.check_identity(grant)?;
        grant.check_active(self.now)?;
        self.check_revisions(grant)
    }

    fn check_identity(&self, grant: &WebResearchGrant) -> Result<(), RetrievalError> {
        if self.scope != &grant.scope {
            return Err(RetrievalError::new("web.actor_mismatch"));
        }
        if !self.interactive_verified {
            return Err(RetrievalError::new("web.origin_not_interactive"));
        }
        Ok(())
    }

    fn check_revisions(&self, grant: &WebResearchGrant) -> Result<(), RetrievalError> {
        if self.config_digest != grant.config_digest {
            return Err(RetrievalError::new("web.config_changed"));
        }
        if self.policy_revision != grant.policy_revision {
            return Err(RetrievalError::new("web.policy_changed"));
        }
        Ok(())
    }

    pub fn bind_call(
        &self,
        proof: &VerifiedWebResearchTurn,
        grant: &WebResearchGrant,
        key: ResearchCallKey,
        input_digest: String,
    ) -> Result<WebResearchCallCredential, RetrievalError> {
        self.check(grant)?;
        proof.check(self.scope, &key)?;
        if input_digest.len() != 64 || !input_digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(zen_agent_domain::invalid_argument());
        }
        Ok(WebResearchCallCredential {
            grant: grant.clone(),
            key,
            input_digest,
        })
    }

    /// Narrow the supplier filters within the grant. Bind the original input
    /// separately in the runtime before applying this effective filter set.
    pub fn search(
        &self,
        grant: &WebResearchGrant,
        input: WebSearchInput,
    ) -> Result<WebSearchInput, RetrievalError> {
        self.check(grant)?;
        let mut input = input.normalized()?;
        check_depth(grant, input.search_depth == SearchDepth::Advanced)?;
        if input.query.len() > 512
            || input
                .queries
                .iter()
                .flatten()
                .any(|query| query.len() > 512)
        {
            return Err(RetrievalError::new("web.query_too_long"));
        }
        let mut included = match (
            input.include_domains.is_empty(),
            grant.include_domains.is_empty(),
        ) {
            (true, _) => grant.include_domains.clone(),
            (_, true) => input.include_domains.clone(),
            (false, false) => input
                .include_domains
                .iter()
                .flat_map(|requested| {
                    grant.include_domains.iter().filter_map(|approved| {
                        if domain_matches(requested, approved) {
                            Some(requested.clone())
                        } else if domain_matches(approved, requested) {
                            Some(approved.clone())
                        } else {
                            None
                        }
                    })
                })
                .collect(),
        };
        let is_restricted = !input.include_domains.is_empty() || !grant.include_domains.is_empty();
        let mut excluded = input.exclude_domains;
        excluded.extend(grant.exclude_domains.iter().cloned());
        prune_redundant_domains(&mut excluded);
        prune_redundant_domains(&mut included);
        included.retain(|domain| {
            !excluded
                .iter()
                .any(|blocked| domain_matches(domain, blocked))
        });
        if (is_restricted && included.is_empty()) || included.len() > 20 || excluded.len() > 20 {
            return Err(RetrievalError::new("web.domain_out_of_scope"));
        }
        // The current supplier adapter validates that include/exclude never
        // overlap. For an effective include with excluded descendants, a
        // narrower input or single-call approval is needed.
        if included.iter().any(|domain| {
            excluded
                .iter()
                .any(|blocked| domain_matches(blocked, domain))
        }) {
            return Err(RetrievalError::new("web.domain_out_of_scope"));
        }
        input.include_domains = included;
        input.exclude_domains = excluded;
        Ok(input)
    }

    pub fn fetch(
        &self,
        grant: &WebResearchGrant,
        sources: &WebResearchSources,
        input: &WebFetchInput,
    ) -> Result<(), RetrievalError> {
        self.check(grant)?;
        let WebFetchInput::Initial { extract, .. } = input else {
            // Runtime must bind cursor publication to its issuing grant.
            return Ok(());
        };
        check_depth(grant, extract.extract_depth == ExtractDepth::Advanced)?;
        if extract
            .focus
            .as_ref()
            .is_some_and(|focus| focus.query.trim().len() > 512)
        {
            return Err(RetrievalError::new("web.query_too_long"));
        }
        extract.validate()?;
        for raw in &extract.urls {
            let url = allowed_url(grant, raw)?;
            if !sources.contains(grant, &url, self.now) {
                return Err(RetrievalError::new("web.url_not_from_results"));
            }
        }
        Ok(())
    }
}

fn check_depth(grant: &WebResearchGrant, advanced: bool) -> Result<(), RetrievalError> {
    if advanced && !grant.allow_advanced {
        return Err(RetrievalError::new("web.advanced_not_granted"));
    }
    Ok(())
}

fn allowed_url(grant: &WebResearchGrant, raw: &str) -> Result<String, RetrievalError> {
    let normalized = normalize_web_url(raw)?;
    let allowed = url::Url::parse(&normalized)
        .ok()
        .is_some_and(|url| url.host_str().is_some_and(|host| grant.allows_host(host)));
    if !allowed {
        return Err(RetrievalError::new("web.domain_out_of_scope"));
    }
    Ok(normalized)
}

fn prune_redundant_domains(domains: &mut Vec<String>) {
    domains.sort();
    domains.dedup();
    let distinct = domains.clone();
    domains.retain(|host| {
        !distinct
            .iter()
            .any(|parent| host != parent && domain_matches(host, parent))
    });
}
