use super::admission::WebAdmission;
use super::cache::{
    cached_search, saved_search, search_children, search_key, search_ttl, CacheBatch, CachedExtract,
};
use super::contract::{parse_retrieval_input, RetrievalToolInput};
use super::guard::{ensure_active, RetrievalContentGuard};
use super::research_grant::{
    ReservedWebResearchCall, WebResearchCallCredential, WebResearchCoverage,
};
use super::runtime::{safe_error, RetrievalRuntime};
use super::snapshots::RetrievalScope;
use crate::session::cancellation::TurnExecutionContext;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::WebCacheScope;
use zen_agent_domain::{
    RetrievalError, SessionId, ToolCallId, UserId, WebExtractRequest, WebExtractResult,
    WebFetchInput, WebResearchGrant, WebResearchScope, WebSearchRequest, WorkspaceId,
};
use zen_agent_ports::{
    ResearchCallKey, ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult,
};

pub(crate) struct PreparedWebResearchCall {
    credential: Arc<WebResearchCallCredential>,
    tool_call_id: ToolCallId,
    input: RetrievalToolInput,
    turn: TurnExecutionContext,
}

impl PreparedWebResearchCall {
    pub(crate) fn tool_call_id(&self) -> ToolCallId {
        self.tool_call_id.clone()
    }

    pub(crate) fn grant(&self) -> &WebResearchGrant {
        self.credential.grant()
    }
}

pub(crate) enum WebResearchCallOutcome {
    Completed(ToolExecutionResult),
    NeedsApproval(RetrievalError),
}

#[derive(Debug)]
pub(crate) struct WebResearchApprovalFallback {
    pub(crate) reason: RetrievalError,
    pub(crate) next_sequence_no: i64,
}

impl std::fmt::Display for WebResearchApprovalFallback {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.reason.fmt(formatter)
    }
}

impl std::error::Error for WebResearchApprovalFallback {}

impl RetrievalRuntime {
    pub(super) async fn prepare_web_research_call(
        &self,
        context: &ToolExecutionContext,
        owner_id: &UserId,
        name: &str,
        input: &str,
        turn: &TurnExecutionContext,
        tool_call_id: ToolCallId,
        policy_revision: &str,
    ) -> Result<PreparedWebResearchCall, RetrievalError> {
        let proof = turn
            .web_research_turn()
            .ok_or_else(|| RetrievalError::new("web.origin_not_interactive"))?;
        let deps = self
            .web
            .snapshot()
            .filter(|deps| deps.research_snapshot_stable)
            .ok_or_else(|| RetrievalError::new("web.config_changed"))?;
        let deps = &deps;
        let store = self
            .research_store
            .as_ref()
            .ok_or_else(|| RetrievalError::new("web.grant_ledger_unavailable"))?;
        let input = parse_retrieval_input(name, input)?;
        if let RetrievalToolInput::WebSearch(search) = &input {
            if search.search_provider.is_some()
                || deps
                    .config
                    .profile()
                    .search_routing
                    .as_ref()
                    .is_some_and(|routing| routing.uses_brave())
            {
                return Err(RetrievalError::new("web.approval_required"));
            }
        }
        self.knowledge
            .tool_scope(context)
            .await
            .map_err(|_| RetrievalError::new("web.scope_denied"))?;
        let admitted = WebAdmission::new(
            Some(deps.config.profile().clone()),
            deps.credentials.clone(),
        )
        .check(context, &input)
        .await?;
        let scope = WebResearchScope {
            workspace_id: WorkspaceId(context.workspace_id.clone()),
            session_id: SessionId(
                uuid::Uuid::parse_str(&context.session_id)
                    .map_err(|_| RetrievalError::new("web.scope_denied"))?,
            ),
            owner_id: owner_id.clone(),
        };
        let (config_digest, input_digest, _) = admitted.evidence();
        let grant = store
            .current_web_research_grant(&scope, OffsetDateTime::now_utc())
            .await
            .map_err(|_| RetrievalError::new("web.grant_ledger_unavailable"))?
            .ok_or_else(|| RetrievalError::new("web.approval_required"))?;
        let coverage = WebResearchCoverage {
            scope: &scope,
            interactive_verified: true,
            config_digest: &config_digest,
            policy_revision,
            now: OffsetDateTime::now_utc(),
        };
        let credential = coverage.bind_call(
            proof,
            &grant,
            ResearchCallKey::new(turn.turn_id(), tool_call_id.0.to_string()),
            input_digest,
        )?;
        let input = match admitted.input() {
            RetrievalToolInput::WebSearch(input) => {
                RetrievalToolInput::WebSearch(coverage.search(&grant, input.clone())?)
            }
            RetrievalToolInput::WebFetch(input) => {
                coverage.fetch(&grant, &self.research_sources, input)?;
                if let WebFetchInput::Continue { cursor, .. } = input {
                    verify_research_cursor(&self.snapshots, context, cursor, &grant, coverage.now)?;
                }
                RetrievalToolInput::WebFetch(input.clone())
            }
            _ => return Err(zen_agent_domain::invalid_argument()),
        };
        Ok(PreparedWebResearchCall {
            credential: Arc::new(credential),
            tool_call_id,
            input,
            turn: turn.clone(),
        })
    }

    pub(super) fn register_research_result(
        &self,
        prepared: &PreparedWebResearchCall,
        output: &str,
    ) {
        if !matches!(prepared.input, RetrievalToolInput::WebSearch(_)) {
            return;
        }
        let Ok(output) = serde_json::from_str::<serde_json::Value>(output) else {
            return;
        };
        if let Some(items) = output["results"].as_array() {
            self.research_sources.register_delivered(
                prepared.grant(),
                items.iter().filter_map(|item| item["url"].as_str()),
                OffsetDateTime::now_utc(),
            );
        }
    }

    pub(super) async fn run_web_research_call(
        &self,
        request: &ToolExecutionRequest,
        prepared: &PreparedWebResearchCall,
        current_policy: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    ) -> WebResearchCallOutcome {
        let mut charged = 0;
        let outcome = self
            .dispatch_web_research_call(request, prepared, current_policy, &mut charged)
            .await;
        let result = match outcome {
            Err(error) if charged == 0 && approval_can_cover(&error) => {
                return WebResearchCallOutcome::NeedsApproval(error);
            }
            Err(error) => {
                let evidence = serde_json::json!({"state":"failed","reason_code":error.reason_code(),
                    "dispatched":charged > 0 || error.dispatched(),
                    "usage":{"budget_charged_credits":charged,
                        "provider_reported_credits":error.credit_evidence().map(|(_, reported)| reported),
                        "accounting":"conservative"}});
                ToolExecutionResult::failed_with_evidence(
                    error.reason_code(),
                    super::projection::with_cursor_recovery_hint(evidence).to_string(),
                )
            }
            Ok(value) if value["state"] == "failed" => ToolExecutionResult::failed_with_evidence(
                value["reason_code"]
                    .as_str()
                    .unwrap_or("web.provider_response_invalid"),
                value.to_string(),
            ),
            Ok(value) => ToolExecutionResult::succeeded(value.to_string()),
        };
        WebResearchCallOutcome::Completed(result)
    }

    async fn dispatch_web_research_call(
        &self,
        request: &ToolExecutionRequest,
        prepared: &PreparedWebResearchCall,
        current_policy: Arc<dyn Fn() -> Option<String> + Send + Sync>,
        charged: &mut u32,
    ) -> Result<serde_json::Value, RetrievalError> {
        let deps = self
            .web
            .snapshot()
            .filter(|deps| deps.research_snapshot_stable)
            .ok_or_else(|| RetrievalError::new("web.config_changed"))?;
        let deps = &deps;
        let store = self
            .research_store
            .clone()
            .ok_or_else(|| RetrievalError::new("web.grant_ledger_unavailable"))?;
        let deadline = OffsetDateTime::now_utc()
            + Duration::seconds(deps.config.profile().request_timeout_secs as i64);
        let turn = &prepared.turn;
        let cancel = turn.cancellation_token();
        ensure_active(deadline, &cancel)?;
        let original = parse_retrieval_input(&request.tool_name, &request.input_json)?;
        let admitted = WebAdmission::new(
            Some(deps.config.profile().clone()),
            deps.credentials.clone(),
        )
        .check(&request.context, &original)
        .await?;
        let (config_digest, input_digest, _) = admitted.evidence();
        let credential = prepared.credential.clone();
        let scope = &credential.grant().scope;
        if scope.workspace_id.0 != request.context.workspace_id
            || scope.session_id.0.to_string() != request.context.session_id
        {
            return Err(RetrievalError::new("web.actor_mismatch"));
        }
        let key = ResearchCallKey::new(turn.turn_id(), prepared.tool_call_id.0.to_string());
        let check = {
            let credential = credential.clone();
            let turn = turn.clone();
            let cancel = cancel.clone();
            let fetch = match admitted.input() {
                RetrievalToolInput::WebFetch(fetch) => Some(fetch.clone()),
                _ => None,
            };
            let sources = self.research_sources.clone();
            let snapshots = self.snapshots.clone();
            let context = request.context.clone();
            Arc::new(move || {
                ensure_active(deadline, &cancel)?;
                let policy_revision =
                    current_policy().ok_or_else(|| RetrievalError::new("web.policy_changed"))?;
                let proof = turn
                    .web_research_turn()
                    .ok_or_else(|| RetrievalError::new("web.origin_not_interactive"))?;
                let coverage = WebResearchCoverage {
                    scope: &credential.grant().scope,
                    interactive_verified: true,
                    config_digest: &config_digest,
                    policy_revision: &policy_revision,
                    now: OffsetDateTime::now_utc(),
                };
                let now = credential.recheck(&coverage, proof, &key, &input_digest)?;
                if let Some(fetch) = &fetch {
                    coverage.fetch(credential.grant(), &sources, fetch)?;
                    if let WebFetchInput::Continue { cursor, .. } = fetch {
                        verify_research_cursor(
                            &snapshots,
                            &context,
                            cursor,
                            credential.grant(),
                            now,
                        )?;
                    }
                }
                Ok(now)
            })
        };
        check()?;
        let cache_scope = WebCacheScope {
            workspace_id: scope.workspace_id.clone(),
            owner_id: scope.owner_id,
        };
        let input = match &prepared.input {
            RetrievalToolInput::WebSearch(input) => input,
            RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                extract,
                max_output_bytes,
            }) => {
                let mut cache = CachedExtract::load(deps, cache_scope, extract).await?;
                let estimated = super::admission::extract_credits(&cache.misses);
                let (reservation, mut credits) = ReservedWebResearchCall::reserve(
                    store,
                    credential,
                    &self.credits,
                    (estimated > 0).then_some(estimated).into_iter().collect(),
                )
                .await?;
                let result = async {
                    let result = if let Some(credit) = credits.pop() {
                        let slot = self
                            .concurrency
                            .acquire(&request.context.session_id, deadline, &cancel)
                            .await?;
                        let (mut credit, slot) = match reservation
                            .commit_child(0, credit, slot, check.clone())
                            .await
                        {
                            Ok(committed) => committed,
                            Err(error) => {
                                if error.dispatched() {
                                    *charged = estimated;
                                }
                                return Err(error);
                            }
                        };
                        *charged = estimated;
                        let result = within_dispatch_deadline(
                            &cancel,
                            deadline,
                            deps.port.extract(WebExtractRequest {
                                input: cache.misses.clone(),
                                deadline,
                            }),
                        )
                        .await?;
                        credit.settle_reported(result.usage.provider_reported_credits)?;
                        drop(slot);
                        result
                    } else {
                        WebExtractResult {
                            pages: Vec::new(),
                            failures: Vec::new(),
                            usage: Default::default(),
                        }
                    };
                    let result = cache.merge(result);
                    let kind = extract.citation_kind();
                    if result.pages.iter().any(|page| page.citation.kind != kind) {
                        return Err(RetrievalError::new("web.provider_response_invalid"));
                    }
                    let guard = RetrievalContentGuard::new(
                        self.prompt_guard.clone(),
                        request.context.clone(),
                    );
                    let result = guard
                        .web_extract(result, deadline, &cancel)
                        .await?
                        .into_result();
                    cache.save(&result).await;
                    let value = self.project_guarded_extract(
                        &request.context,
                        result,
                        kind,
                        *max_output_bytes,
                        estimated,
                        deadline,
                        &cancel,
                        OffsetDateTime::now_utc(),
                        Some(grant_tag(prepared.grant())),
                        cache.usage(),
                        None,
                    )?;
                    if *charged == 0 {
                        if let Err(error) = reservation.commit_publication(&*check).await {
                            if let Some(id) = value["snapshot_id"].as_str() {
                                let snapshot_scope =
                                    RetrievalScope::from_context(&request.context)?;
                                self.snapshots.revoke_issued(&snapshot_scope, id);
                            }
                            return Err(error);
                        }
                    }
                    Ok(value)
                }
                .await;
                release_research_reservation(reservation, *charged > 0 || result.is_ok()).await?;
                return result;
            }
            RetrievalToolInput::WebFetch(WebFetchInput::Continue {
                cursor,
                max_output_bytes,
            }) => {
                let (reservation, _) =
                    ReservedWebResearchCall::reserve(store, credential, &self.credits, Vec::new())
                        .await?;
                let result = async {
                    let value = self
                        .web_continue(
                            &request.context,
                            cursor,
                            *max_output_bytes,
                            deadline,
                            &cancel,
                            OffsetDateTime::now_utc(),
                        )
                        .await?;
                    reservation.commit_publication(&*check).await?;
                    Ok(value)
                }
                .await;
                release_research_reservation(reservation, result.is_ok()).await?;
                return result;
            }
            _ => return Err(zen_agent_domain::invalid_argument()),
        };
        let queries = input
            .queries
            .as_deref()
            .unwrap_or_else(|| std::slice::from_ref(&input.query));
        let cost = if input.search_depth == zen_agent_domain::SearchDepth::Advanced {
            2
        } else {
            1
        };
        let inputs = search_children(input).collect::<Vec<_>>();
        let keys = inputs.iter().map(|child| search_key(deps, child)).collect();
        let mut cache = CacheBatch::load(deps, cache_scope, keys, search_ttl(deps, input)).await;
        let misses = cache.hits.iter().filter(|entry| entry.is_none()).count();
        let (reservation, credits) =
            ReservedWebResearchCall::reserve(store, credential, &self.credits, vec![cost; misses])
                .await?;
        let mut credits = credits.into_iter().enumerate();
        let guard = RetrievalContentGuard::new(self.prompt_guard.clone(), request.context.clone());
        let children = inputs
            .into_iter()
            .zip(cache.hits.iter_mut().map(Option::take))
            .map(|(child_input, hit)| {
                let credit = hit
                    .is_none()
                    .then(|| credits.next().expect("reserved miss"));
                let check = check.clone();
                let (reservation, cancel, guard) = (&reservation, &cancel, &guard);
                async move {
                    let mut child_charged = 0;
                    let result = async {
                        if let Some(hit) = hit {
                            let result = cached_search(hit)
                                .ok_or_else(|| RetrievalError::new("web.cache_unavailable"))?;
                            return guard.web_search(result, deadline, cancel).await;
                        }
                        let (index, credit) = credit.expect("reserved miss");
                        let slot = self
                            .concurrency
                            .acquire(&request.context.session_id, deadline, cancel)
                            .await?;
                        let (mut credit, slot) = match reservation
                            .commit_child(index as u8, credit, slot, check)
                            .await
                        {
                            Ok(committed) => committed,
                            Err(error) => {
                                if error.dispatched() {
                                    child_charged = cost;
                                }
                                return Err(error);
                            }
                        };
                        child_charged = cost;
                        let result = within_dispatch_deadline(
                            cancel,
                            deadline,
                            deps.port.search(WebSearchRequest {
                                input: child_input,
                                deadline,
                            }),
                        )
                        .await?;
                        credit.settle_reported(result.usage.provider_reported_credits)?;
                        drop(slot);
                        guard.web_search(result, deadline, cancel).await
                    }
                    .await;
                    (result, child_charged)
                }
            });
        let mut outcomes = futures::future::join_all(children).await;
        *charged = outcomes.iter().map(|(_, credits)| credits).sum();
        cache
            .write(
                outcomes
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (outcome, charged))| {
                        let guarded = outcome.as_ref().ok()?;
                        (*charged > 0).then(|| (index, saved_search(&guarded.result)))
                    }),
            )
            .await;
        let result = async {
            if *charged == 0 {
                let mut errors = outcomes
                    .iter()
                    .filter_map(|(result, _)| result.as_ref().err());
                if let Some(error) = errors
                    .clone()
                    .find(|error| !approval_can_cover(error))
                    .or_else(|| errors.next())
                {
                    return Err(error.clone());
                }
            }
            let value = if input.queries.is_some() {
                super::projection::project_web_search_batch_with_cache(
                    input,
                    queries,
                    outcomes,
                    &cache.usage,
                )?
            } else {
                let (result, credits) = outcomes.pop().expect("single search child");
                let guarded = result?;
                super::projection::project_web_search_with_cache(
                    input,
                    &guarded.result,
                    credits,
                    guarded.blocked,
                    &guarded.reasons,
                    &cache.usage,
                )?
            };
            if *charged == 0 {
                reservation.commit_publication(&*check).await?;
            }
            Ok(value)
        }
        .await;
        release_research_reservation(reservation, *charged > 0 || result.is_ok()).await?;
        result
    }
}

fn grant_tag(grant: &WebResearchGrant) -> (uuid::Uuid, u64) {
    (grant.grant_id, grant.authorization_revision)
}

fn verify_research_cursor(
    snapshots: &super::snapshots::WebSnapshotStore,
    context: &ToolExecutionContext,
    cursor: &str,
    grant: &WebResearchGrant,
    now: OffsetDateTime,
) -> Result<(), RetrievalError> {
    let scope = RetrievalScope::from_context(context)?;
    let (view, _) = snapshots.resolve_cursor(&scope, cursor, now)?;
    if view.research_grant != Some(grant_tag(grant)) {
        return Err(RetrievalError::new("web.grant_cursor_mismatch"));
    }
    Ok(())
}

async fn within_dispatch_deadline<T>(
    cancel: &tokio_util::sync::CancellationToken,
    deadline: OffsetDateTime,
    work: impl std::future::Future<Output = anyhow::Result<T>>,
) -> Result<T, RetrievalError> {
    ensure_active(deadline, cancel)?;
    let remaining = (deadline - OffsetDateTime::now_utc())
        .try_into()
        .unwrap_or_default();
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(RetrievalError::new("retrieval.cancelled")),
        result = tokio::time::timeout(remaining, work) => {
            result.map_err(|_| RetrievalError::new("web.timeout"))?.map_err(safe_error)
        }
    }
}

async fn release_research_reservation(
    reservation: ReservedWebResearchCall,
    committed: bool,
) -> Result<(), RetrievalError> {
    match reservation.release().await {
        Err(error) if committed => {
            tracing::warn!(
                reason_code = error.reason_code(),
                "could not release remaining research reservation"
            );
            Ok(())
        }
        result => result,
    }
}

fn approval_can_cover(error: &RetrievalError) -> bool {
    matches!(
        error.reason_code(),
        "web.actor_mismatch"
            | "web.config_changed"
            | "web.policy_changed"
            | "web.grant_revoked"
            | "web.grant_expired"
            | "web.grant_exhausted_calls"
            | "web.grant_exhausted_credits"
            | "web.grant_input_changed"
            | "web.grant_cursor_mismatch"
            | "web.url_not_from_results"
            | "web.domain_out_of_scope"
            | "web.origin_not_interactive"
    )
}
