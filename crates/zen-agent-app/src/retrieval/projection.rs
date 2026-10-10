//! Projection budgets include the full serialized envelope, citations and cursors.
use super::snapshots::*;
use serde_json::{json, Value};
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
fn search_value(
    result: &WebSearchResult,
    count: usize,
    charged: u32,
    blocked: usize,
    reasons: &[String],
) -> Value {
    let limited = count < result.items.len();
    let truncated = limited || result.truncated || blocked > 0;
    let mut value = json!({"provider":"tavily","state":if result.items.is_empty(){if blocked>0 {"failed"}else{"zero_match"}}else if truncated{"degraded"}else{"ready"},
        "dispatched":true,"reason_code":if result.items.is_empty() && blocked>0 {Some("retrieval.content_blocked")} else {None},"results":&result.items[..count],"returned_count":count,"filtered_count":result.filtered_count,"truncated":truncated,
        "partial_reason":if result.truncated{Some("source_limit")}else if blocked>0 {Some("content_blocked")}else if limited{Some("output_limit")}else{None},
        "usage":usage(&result.usage,charged),"provider_request_id":result.usage.provider_request_id});
    if blocked > 0 {
        value["guard_blocked_count"] = json!(blocked);
        value["guard_reason_codes"] = json!(reasons);
    }
    value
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
    input.validate()?;
    if result.items.len() > 10 {
        return Err(RetrievalError::new("web.provider_response_invalid"));
    }
    let mut count = 0;
    for next in 1..=result.items.len() {
        if size(&search_value(result, next, charged, blocked, reasons))? > input.max_output_bytes {
            break;
        }
        count = next;
    }
    if count == 0 && !result.items.is_empty() {
        return Err(too_small());
    }
    let value = search_value(result, count, charged, blocked, reasons);
    if size(&value)? > input.max_output_bytes {
        return Err(too_small());
    }
    Ok(value)
}
pub(crate) fn project_web_failed(
    result: &WebExtractResult,
    charged: u32,
    budget: usize,
) -> Result<Value, RetrievalError> {
    validate_output_bytes(budget)?;
    let blocked = result
        .failures
        .iter()
        .filter(|f| f.reason_code.starts_with("retrieval."))
        .count();
    let value = json!({"provider":"tavily","state":"failed","reason_code":if blocked>0 {"retrieval.content_blocked"}else{"web.extract_failed"},"dispatched":true,"snapshot_id":null,"pages":[],"failures":result.failures,"failure_count":result.failures.len(),"guard_blocked_count":blocked,"returned_bytes":0,"truncated":false,"partial_reason":if blocked>0 {"content_blocked"}else{"extract_failed"},"next_cursor":null,"expires_at":null,"usage":usage(&result.usage,charged),"provider_request_id":result.usage.provider_request_id});
    if size(&value)? > budget {
        return Err(too_small());
    }
    Ok(value)
}
pub fn project_initial_web_fetch(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    prepared: &PreparedSnapshot,
    budget: usize,
    now: OffsetDateTime,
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
    project_fetch(store, scope, &view, position, budget, false, now)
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
fn fetch_value(
    view: &SnapshotView,
    position: PagePosition,
    take: usize,
    initial: bool,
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
        vec![
            json!({"url":page.url,"citation":page.citation,"content":&page.content[position.offset_bytes..end],
            "content_digest":page.citation.reference.content_digest,"offset_bytes":position.offset_bytes,"returned_bytes":take,
            "next_offset_bytes":end,"content_truncated":page.source_truncated||end<page.content.len()}),
        ]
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
    Ok(
        json!({"provider":"tavily","snapshot_id":view.snapshot_id(),"state":state,"dispatched":initial,"pages":pages,
        "failures":if initial{result.failures.as_slice()}else{&[]},"failure_count":result.failures.len(),
        "returned_bytes":take,"truncated":truncated,"partial_reason":partial_reason,
        "next_cursor":next.map(|_|CURSOR_PLACEHOLDER),"expires_at":view.expires_at.format(&Rfc3339).map_err(|_|too_small())?,
        "usage":usage(&result.usage,if initial{view.charged}else{0}),"provider_request_id":result.usage.provider_request_id}),
    )
}
fn project_fetch(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    view: &SnapshotView,
    position: PagePosition,
    budget: usize,
    initial: bool,
    now: OffsetDateTime,
) -> Result<Value, RetrievalError> {
    let Some(page) = view.result.pages.get(position.page_index) else {
        // A legitimate all-failed extraction has no page; its full failure list remains.
        if !view.result.pages.is_empty() {
            return Err(RetrievalError::new("web.cursor_expired"));
        }
        let value = fetch_value(view, position, 0, initial)?;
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
        Some(fetch_value(view, position, text.len(), initial)?)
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
            if size(&fetch_value(view, position, end, initial)?)? <= budget {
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
    let mut value = fetch_value(view, position, take, initial)?;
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
