//! Projection budgets include the full serialized envelope, citations and cursors.
use super::snapshots::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_domain::*;

fn too_small() -> RetrievalError {
    RetrievalError::new("retrieval.output_budget_too_small")
}
fn size(value: &Value) -> Result<usize, RetrievalError> {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .map_err(|_| too_small())
}
fn usage(provider: &ProviderUsage, charged: u32) -> Value {
    json!({"budget_charged_credits":charged,"provider_reported_credits":provider.provider_reported_credits,"accounting":"conservative"})
}
fn search_item_value(item: &WebSearchItem, now: OffsetDateTime) -> Value {
    let class = url::Url::parse(&item.url)
        .ok()
        .and_then(|url| url.host_str().map(classify_web_source))
        .unwrap_or(WebSourceClass::Other);
    let mut value = json!(item);
    value["source_class"] = json!(class);
    value["age_days"] = json!(web_source_age_days(item.published_at.as_deref(), now));
    value
}

fn search_value(
    result: &WebSearchResult,
    items: &[Value],
    charged: u32,
    blocked: usize,
    reasons: &[String],
    provider: WebSearchProvider,
) -> Value {
    let count = items.len();
    let limited = count < result.items.len();
    let truncated = limited || result.truncated || blocked > 0;
    let mut value = json!({"provider":"tavily","state":if result.items.is_empty(){if blocked>0 {"failed"}else{"zero_match"}}else if truncated{"degraded"}else{"ready"},
        "dispatched":true,"reason_code":if result.items.is_empty() && blocked>0 {Some("retrieval.content_blocked")} else {None},"results":items,"returned_count":count,"filtered_count":result.filtered_count,"truncated":truncated,
        "partial_reason":if result.truncated{Some("source_limit")}else if blocked>0 {Some("content_blocked")}else if limited{Some("output_limit")}else{None},
        "usage":usage(&result.usage,charged),"provider_request_id":result.usage.provider_request_id});
    if blocked > 0 {
        value["guard_blocked_count"] = json!(blocked);
        value["guard_reason_codes"] = json!(reasons);
    }
    if provider == WebSearchProvider::Brave {
        attach_candidate_usage(&mut value, charged);
    }
    value
}

pub(super) fn attach_candidate_usage(value: &mut Value, dispatched: u32) {
    value["provider"] = json!("brave");
    value["usage"] = json!({
        "local_budget_units": dispatched,
        "provider_requests": dispatched,
        "provider_reported_usage": null,
        "accounting": "conservative"
    });
    value["dispatched"] = json!(dispatched > 0);
}
pub(crate) fn with_cursor_recovery_hint(mut evidence: Value) -> Value {
    if evidence["reason_code"] == "web.cursor_expired" {
        evidence["recovery_hint"] = serde_json::json!(
            "Run native.web.fetch again with the original URLs and extraction options, then follow the current approval requirements."
        );
    }
    evidence
}

pub fn project_web_search(
    input: &WebSearchInput,
    result: &WebSearchResult,
    charged: u32,
) -> Result<Value, RetrievalError> {
    project_web_search_with_guard(input, result, charged, 0, &[])
}
pub(crate) fn project_web_search_with_guard(
    input: &WebSearchInput,
    result: &WebSearchResult,
    charged: u32,
    blocked: usize,
    reasons: &[String],
) -> Result<Value, RetrievalError> {
    project_web_search_with_cache(
        input,
        result,
        charged,
        blocked,
        reasons,
        &Default::default(),
    )
}
pub(super) fn project_web_search_with_cache(
    input: &WebSearchInput,
    result: &WebSearchResult,
    charged: u32,
    blocked: usize,
    reasons: &[String],
    cache: &super::cache::CacheUsage,
) -> Result<Value, RetrievalError> {
    project_web_search_with_route(input, result, charged, blocked, reasons, cache, WebSearchProvider::Tavily, false)
}

pub(super) fn project_web_search_with_route(
    input: &WebSearchInput,
    result: &WebSearchResult,
    charged: u32,
    blocked: usize,
    reasons: &[String],
    cache: &super::cache::CacheUsage,
    provider: WebSearchProvider,
    delegated: bool,
) -> Result<Value, RetrievalError> {
    if delegated {
        input.validate_for_delegation()?;
    } else {
        input.validate()?;
    }
    if result.items.len() > 10 {
        return Err(RetrievalError::new("web.provider_response_invalid"));
    }
    let now = OffsetDateTime::now_utc();
    let items: Vec<_> = result
        .items
        .iter()
        .map(|item| {
            let mut value = search_item_value(item, now);
            value["matched_queries"] = json!([input.query.trim()]);
            value
        })
        .collect();
    let format = |items| {
        let mut value = search_value(result, items, charged, blocked, reasons, provider);
        cache.include_in(&mut value, charged > 0);
        value
    };
    let mut count = 0;
    for next in 1..=result.items.len() {
        if size(&format(&items[..next]))? > input.max_output_bytes {
            break;
        }
        count = next;
    }
    if count == 0 && !result.items.is_empty() {
        return Err(too_small());
    }
    let value = format(&items[..count]);
    if size(&value)? > input.max_output_bytes {
        return Err(too_small());
    }
    Ok(value)
}
pub(crate) fn project_web_failed(
    result: &WebExtractResult,
    charged: u32,
    budget: usize,
    focused: bool,
) -> Result<Value, RetrievalError> {
    validate_output_bytes(budget)?;
    let blocked = result
        .failures
        .iter()
        .filter(|f| f.reason_code.starts_with("retrieval."))
        .count();
    let mut value = json!({"provider":"tavily","state":"failed","reason_code":if blocked>0 {"retrieval.content_blocked"}else{"web.extract_failed"},"dispatched":true,"snapshot_id":null,"pages":[],"failures":result.failures,"failure_count":result.failures.len(),"guard_blocked_count":blocked,"returned_bytes":0,"truncated":false,"partial_reason":if blocked>0 {"content_blocked"}else{"extract_failed"},"next_cursor":null,"expires_at":null,"usage":usage(&result.usage,charged),"provider_request_id":result.usage.provider_request_id});
    add_extract_scope(&mut value, focused);
    if size(&value)? > budget {
        return Err(too_small());
    }
    Ok(value)
}

#[derive(serde::Serialize)]
struct SearchQueryOutcome {
    state: &'static str,
    reason_code: Option<String>,
    returned_count: usize,
    budget_charged_credits: u32,
    provider_reported_credits: Option<u32>,
    provider_request_id: Option<String>,
}

pub(crate) fn project_web_search_batch(
    input: &WebSearchInput,
    queries: &[String],
    outcomes: Vec<(Result<super::guard::GuardedWebSearch, RetrievalError>, u32)>,
) -> Result<Value, RetrievalError> {
    project_web_search_batch_with_cache(input, queries, outcomes, &Default::default())
}

pub(super) fn project_web_search_batch_with_cache(
    input: &WebSearchInput,
    queries: &[String],
    outcomes: Vec<(Result<super::guard::GuardedWebSearch, RetrievalError>, u32)>,
    cache: &super::cache::CacheUsage,
) -> Result<Value, RetrievalError> {
    project_web_search_batch_with_route(input, queries, outcomes, cache, WebSearchProvider::Tavily)
}

pub(super) fn project_web_search_batch_with_route(
    input: &WebSearchInput,
    queries: &[String],
    outcomes: Vec<(Result<super::guard::GuardedWebSearch, RetrievalError>, u32)>,
    cache: &super::cache::CacheUsage,
    provider: WebSearchProvider,
) -> Result<Value, RetrievalError> {
    let mut sources = Vec::with_capacity(queries.len());
    let mut query_results = Vec::with_capacity(queries.len());
    let mut blocked = 0;
    let mut reasons = Vec::new();
    let mut filtered_count = 0;
    let mut source_truncated = false;
    for (outcome, charged) in outcomes {
        let (state, reason, usage, items) = match outcome {
            Ok(guarded) => {
                blocked += guarded.blocked;
                filtered_count += guarded.result.filtered_count;
                source_truncated |= guarded.result.truncated;
                for reason in guarded.reasons {
                    if !reasons.contains(&reason) {
                        reasons.push(reason);
                    }
                }
                let (state, reason) = match (guarded.result.items.is_empty(), guarded.blocked) {
                    (true, 0) => ("zero_match", None),
                    (true, _) => ("failed", Some("retrieval.content_blocked")),
                    (false, 0) if !guarded.result.truncated => ("ready", None),
                    (false, 0) => ("degraded", Some("web.source_limit")),
                    (false, _) => ("degraded", Some("retrieval.content_blocked")),
                };
                (
                    state,
                    reason.map(str::to_owned),
                    guarded.result.usage,
                    guarded.result.items,
                )
            }
            Err(error) => (
                "failed",
                Some(error.reason_code().to_owned()),
                ProviderUsage {
                    provider_reported_credits: error
                        .credit_evidence()
                        .map(|(_, reported)| reported),
                    provider_request_id: None,
                },
                Vec::new(),
            ),
        };
        sources.push(VecDeque::from(items));
        query_results.push(SearchQueryOutcome {
            state,
            reason_code: reason,
            returned_count: 0,
            budget_charged_credits: charged,
            provider_reported_credits: usage.provider_reported_credits,
            provider_request_id: usage.provider_request_id,
        });
    }

    // Round-robin selection preserves provider order within each query and gives
    // every query a turn. Construct all associations before applying output limits.
    let mut items = Vec::<WebSearchItem>::new();
    let mut associations = Vec::<Vec<usize>>::new();
    let mut index_by_url = BTreeMap::new();
    while sources.iter().any(|source| !source.is_empty()) {
        for (query, source) in sources.iter_mut().enumerate() {
            let Some(mut item) = source.pop_front() else {
                continue;
            };
            let url = zen_agent_adapters::normalize_web_url(&item.url)?;
            if let Some(&index) = index_by_url.get(&url) {
                let matched: &mut Vec<usize> = &mut associations[index];
                if !matched.contains(&query) {
                    matched.push(query);
                }
            } else {
                index_by_url.insert(url, items.len());
                item.rank = (items.len() + 1) as u32;
                items.push(item);
                associations.push(vec![query]);
            }
        }
    }
    for matched in &mut associations {
        matched.sort_unstable();
    }
    let charged = query_results
        .iter()
        .map(|query| query.budget_charged_credits)
        .sum();
    let reported = query_results
        .iter()
        .filter(|query| query.budget_charged_credits > 0)
        .map(|query| query.provider_reported_credits)
        .try_fold(0u32, |sum, value| sum.checked_add(value?));
    let max_results = items.len().min(input.max_results);
    let merged = WebSearchResult {
        items,
        filtered_count,
        truncated: source_truncated || max_results < associations.len(),
        usage: ProviderUsage {
            provider_reported_credits: reported.filter(|_| charged > 0),
            provider_request_id: None,
        },
    };
    let failed = query_results
        .iter()
        .filter(|query| query.state == "failed")
        .count();
    let now = OffsetDateTime::now_utc();
    let items: Vec<_> = merged
        .items
        .iter()
        .zip(&associations)
        .take(max_results)
        .map(|(item, matched)| {
            let mut value = search_item_value(item, now);
            value["matched_queries"] = json!(matched
                .iter()
                .map(|&index| &queries[index])
                .collect::<Vec<_>>());
            value
        })
        .collect();
    for count in (0..=max_results).rev() {
        let mut value = search_value(&merged, &items[..count], charged, blocked, &reasons, provider);
        value["dispatched"] = json!(charged > 0);
        cache.include_in(&mut value, charged > 0);
        for outcome in &mut query_results {
            outcome.returned_count = 0;
        }
        for &index in associations.iter().take(count).flatten() {
            query_results[index].returned_count += 1;
        }
        value["query_results"] = json!(&query_results);
        if provider == WebSearchProvider::Brave {
            for query in value["query_results"].as_array_mut().expect("query results") {
                let fields = query.as_object_mut().expect("serialized query outcome");
                let dispatched = fields.remove("budget_charged_credits").unwrap_or(Value::Null);
                fields.remove("provider_reported_credits");
                fields.insert("local_budget_units".into(), dispatched.clone());
                fields.insert("provider_requests".into(), dispatched);
                fields.insert("provider_reported_usage".into(), Value::Null);
            }
        }
        if failed == queries.len() {
            value["state"] = json!("failed");
            value["reason_code"] =
                json!(query_results.iter().find_map(|q| q.reason_code.as_deref()));
        } else if failed > 0 {
            value["state"] = json!("degraded");
            if value["partial_reason"].is_null() {
                value["partial_reason"] = json!("query_failed");
            }
        }
        if size(&value)? <= input.max_output_bytes {
            if count == 0 && !merged.items.is_empty() {
                return Err(too_small());
            }
            return Ok(value);
        }
    }
    Err(too_small())
}
pub fn project_initial_web_fetch(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    prepared: &PreparedSnapshot,
    budget: usize,
    now: OffsetDateTime,
) -> Result<Value, RetrievalError> {
    project_initial_web_fetch_with_cache(store, scope, prepared, budget, now, &Default::default(), None)
}
pub(super) fn project_initial_web_fetch_with_cache(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    prepared: &PreparedSnapshot,
    budget: usize,
    now: OffsetDateTime,
    cache: &super::cache::CacheUsage,
    evidence_id: Option<&str>,
) -> Result<Value, RetrievalError> {
    validate_output_bytes(budget)?;
    let view = prepared.view_for(scope, now)?;
    project_fetch(
        store,
        scope,
        &view,
        PagePosition::start(),
        budget,
        true,
        now,
        cache,
        evidence_id,
    )
}
pub fn project_web_fetch(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    token: &str,
    budget: usize,
    now: OffsetDateTime,
) -> Result<Value, RetrievalError> {
    validate_output_bytes(budget)?;
    let (view, position) = store.resolve_cursor(scope, token, now)?;
    project_web_fetch_view(store, scope, &view, position, budget, now, None)
}

pub(super) fn project_web_fetch_view(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    view: &SnapshotView,
    position: PagePosition,
    budget: usize,
    now: OffsetDateTime,
    evidence_id: Option<&str>,
) -> Result<Value, RetrievalError> {
    project_fetch(
        store,
        scope,
        view,
        position,
        budget,
        false,
        now,
        &Default::default(),
        evidence_id,
    )
}
fn prefix_end(text: &str, limit: usize) -> usize {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}
fn next_position(view: &SnapshotView, position: PagePosition, take: usize) -> Option<PagePosition> {
    let end = position.offset_bytes + take;
    if end < view.result.pages[position.page_index].content.len() {
        Some(PagePosition {
            page_index: position.page_index,
            offset_bytes: end,
        })
    } else if position.page_index + 1 < view.result.pages.len() {
        Some(PagePosition {
            page_index: position.page_index + 1,
            offset_bytes: 0,
        })
    } else {
        None
    }
}
const CURSOR_PLACEHOLDER: &str = "00000000-0000-4000-8000-000000000000";
fn add_extract_scope(value: &mut Value, focused: bool) {
    if focused {
        value["content_scope"] = json!("focused_excerpts");
        value["coverage_note"] =
            json!("Contains passages selected for the query. Cite them as excerpts.");
    }
}

fn fetch_value(
    view: &SnapshotView,
    position: PagePosition,
    take: usize,
    initial: bool,
    cache: &super::cache::CacheUsage,
    evidence_id: Option<&str>,
) -> Result<Value, RetrievalError> {
    let result = &view.result;
    let has_page = position.page_index < result.pages.len();
    let next = if has_page {
        next_position(view, position, take)
    } else {
        None
    };
    let source_limit = result.pages.iter().any(|p| p.source_truncated)
        || result
            .failures
            .iter()
            .any(|f| f.reason_code == "web.source_limit");
    let truncated = source_limit || next.is_some();
    let pages = if let Some(page) = result.pages.get(position.page_index) {
        let end = position.offset_bytes + take;
        let mut projected = json!({"url":page.url,"citation":page.citation,"content":&page.content[position.offset_bytes..end],
            "content_digest":page.citation.reference.content_digest,"offset_bytes":position.offset_bytes,"returned_bytes":take,
            "next_offset_bytes":end,"content_truncated":page.source_truncated||end<page.content.len()});
        if let Some(id) = evidence_id {
            projected["evidence_id"] = json!(id);
        }
        vec![projected]
    } else {
        Vec::new()
    };
    let state = if result.pages.is_empty() {
        "failed"
    } else if truncated || !result.failures.is_empty() {
        "partial"
    } else {
        "ready"
    };
    let partial_reason = if source_limit {
        Some("source_limit")
    } else if !result.failures.is_empty() {
        Some("extract_failed")
    } else if next.is_some() {
        Some("output_limit")
    } else {
        None
    };
    let mut value = json!({"provider":"tavily","snapshot_id":view.snapshot_id(),"state":state,"dispatched":initial,"pages":pages,
        "failures":if initial{result.failures.as_slice()}else{&[]},"failure_count":result.failures.len(),
        "returned_bytes":take,"truncated":truncated,"partial_reason":partial_reason,
        "next_cursor":next.map(|_|CURSOR_PLACEHOLDER),"expires_at":view.expires_at.format(&Rfc3339).map_err(|_|too_small())?,
        "usage":usage(&result.usage,if initial{view.charged}else{0}),"provider_request_id":result.usage.provider_request_id});
    add_extract_scope(&mut value, view.focused);
    cache.include_in(&mut value, initial && view.charged > 0);
    Ok(value)
}
fn project_fetch(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    view: &SnapshotView,
    position: PagePosition,
    budget: usize,
    initial: bool,
    now: OffsetDateTime,
    cache: &super::cache::CacheUsage,
    evidence_id: Option<&str>,
) -> Result<Value, RetrievalError> {
    let Some(page) = view.result.pages.get(position.page_index) else {
        // A legitimate all-failed extraction has no page; its full failure list remains.
        if !view.result.pages.is_empty() {
            return Err(RetrievalError::new("web.cursor_expired"));
        }
        let value = fetch_value(view, position, 0, initial, cache, evidence_id)?;
        return if size(&value)? <= budget {
            Ok(value)
        } else {
            Err(too_small())
        };
    };
    if position.offset_bytes >= page.content.len()
        || !page.content.is_char_boundary(position.offset_bytes)
    {
        return Err(RetrievalError::new("web.cursor_expired"));
    }
    let text = &page.content[position.offset_bytes..];
    // EOF removes the cursor field's 36-byte string. Check full completion first so
    // that this envelope discontinuity does not invalidate the monotone search.
    let full = if text.len() <= budget {
        Some(fetch_value(view, position, text.len(), initial, cache, evidence_id)?)
    } else {
        None
    };
    let take = if full
        .as_ref()
        .is_some_and(|value| size(value).is_ok_and(|len| len <= budget))
    {
        text.len()
    } else {
        let (mut low, mut high) = (0, text.len().min(budget));
        while low < high {
            let middle = low + (high - low).div_ceil(2);
            let end = prefix_end(text, middle);
            if size(&fetch_value(view, position, end, initial, cache, evidence_id)?)? <= budget {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        let end = prefix_end(text, low);
        if end == 0 {
            return Err(too_small());
        }
        end
    };
    let mut value = fetch_value(view, position, take, initial, cache, evidence_id)?;
    if size(&value)? > budget {
        return Err(too_small());
    }
    if let Some(next) = next_position(view, position, take) {
        value["next_cursor"] = json!(store.issue_cursor(scope, view.snapshot_id(), next, now)?);
    }
    // Opaque UUID v4 tokens have exactly the placeholder's serialized width.
    if size(&value)? > budget {
        return Err(too_small());
    }
    Ok(value)
}
