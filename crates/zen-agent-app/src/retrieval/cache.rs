use sha2::{Digest, Sha256};
use std::collections::HashMap;
use time::OffsetDateTime;
use zen_agent_adapters::{SqliteWebResultCache, WebCacheScope, WebCacheValue};
use zen_agent_domain::{
    default_output_bytes, ProviderUsage, RetrievalError, SearchTopic, TimeRange, WebExtractInput,
    WebExtractResult, WebPageSource, WebSearchInput, WebSearchResult,
};

#[derive(Default)]
pub(super) struct CacheUsage {
    hit_count: usize,
    oldest_hit: Option<i64>,
    unavailable: bool,
}

impl CacheUsage {
    pub(super) fn include_in(&self, value: &mut serde_json::Value, dispatched: bool) {
        if self.hit_count == 0 && !self.unavailable {
            return;
        }
        let age = self.oldest_hit.map(|stored_at| {
            OffsetDateTime::now_utc()
                .unix_timestamp()
                .saturating_sub(stored_at)
                .max(0)
        });
        value["usage"]["cache"] = serde_json::json!({
            "hit":self.hit_count > 0,
            "age_secs":age,
            "hit_count": self.hit_count,
            "unavailable":self.unavailable,
            "reason_code":self.unavailable.then_some("web.cache_unavailable"),
        });
        value["dispatched"] = serde_json::json!(dispatched);
    }
}

pub(super) struct CacheBatch<'a> {
    store: Option<&'a SqliteWebResultCache>,
    scope: WebCacheScope,
    keys: Vec<String>,
    generation: Option<i64>,
    pub(super) hits: Vec<Option<WebCacheValue>>,
    pub(super) usage: CacheUsage,
    ttl_secs: u64,
}

impl<'a> CacheBatch<'a> {
    pub(super) async fn load(
        deps: &'a crate::RuntimeWebRetrievalDeps,
        scope: WebCacheScope,
        keys: Vec<String>,
        ttl_secs: u64,
    ) -> Self {
        let mut batch = Self {
            store: deps
                .config
                .profile()
                .cache
                .enabled
                .then_some(deps.result_cache.as_deref())
                .flatten(),
            scope,
            hits: vec![None; keys.len()],
            keys,
            generation: None,
            usage: CacheUsage {
                unavailable: deps.config.profile().cache.enabled && deps.result_cache_unavailable,
                ..Default::default()
            },
            ttl_secs,
        };
        if let Some(store) = batch.store {
            let now = OffsetDateTime::now_utc();
            match store.lookup(&batch.scope, &batch.keys, now).await {
                Ok((generation, hits)) => {
                    batch.generation = Some(generation);
                    for (target, hit) in batch.hits.iter_mut().zip(hits) {
                        if let Some((value, stored_at)) = hit {
                            let age = now.unix_timestamp().saturating_sub(stored_at);
                            if age >= 0 && (age as u64) < ttl_secs {
                                *target = Some(value);
                                batch.usage.hit_count += 1;
                                batch.usage.oldest_hit = Some(
                                    batch
                                        .usage
                                        .oldest_hit
                                        .map_or(stored_at, |oldest| oldest.min(stored_at)),
                                );
                            }
                        }
                    }
                }
                Err(_) => batch.usage.unavailable = true,
            }
        }
        batch
    }

    pub(super) fn without_storage(scope: WebCacheScope, count: usize) -> Self {
        Self {
            store: None,
            scope,
            keys: Vec::new(),
            generation: None,
            hits: vec![None; count],
            usage: CacheUsage::default(),
            ttl_secs: 0,
        }
    }

    pub(super) async fn write(
        &mut self,
        entries: impl IntoIterator<Item = (usize, WebCacheValue)>,
    ) {
        if let (Some(store), Some(generation)) = (self.store, self.generation) {
            let entries = entries
                .into_iter()
                .map(|(index, value)| (self.keys[index].clone(), value, self.ttl_secs))
                .collect::<Vec<_>>();
            if !entries.is_empty()
                && store
                    .put(&self.scope, generation, &entries, OffsetDateTime::now_utc())
                    .await
                    .is_err()
            {
                self.usage.unavailable = true;
            }
        }
    }
}

fn key(
    deps: &crate::RuntimeWebRetrievalDeps,
    operation: &str,
    input: &impl serde::Serialize,
) -> String {
    let profile = deps.config.profile();
    let bytes = serde_json::to_vec(&(
        1u8,
        &profile.provider,
        profile.max_response_bytes,
        operation,
        input,
    ))
    .expect("validated web parameters serialize");
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn search_key(deps: &crate::RuntimeWebRetrievalDeps, input: &WebSearchInput) -> String {
    let mut input = input.clone();
    input.max_output_bytes = default_output_bytes();
    key(deps, "search", &input)
}

pub(super) fn search_children(input: &WebSearchInput) -> impl Iterator<Item = WebSearchInput> + '_ {
    input
        .queries
        .as_deref()
        .unwrap_or_else(|| std::slice::from_ref(&input.query))
        .iter()
        .map(|query| {
            let mut child = input.clone();
            child.queries = None;
            child.query.clone_from(query);
            child
        })
}

pub(super) fn extract_key(
    deps: &crate::RuntimeWebRetrievalDeps,
    input: &WebExtractInput,
    url: &str,
) -> String {
    key(
        deps,
        "extract",
        &(url, input.extract_depth, input.format, &input.focus),
    )
}

pub(super) fn search_ttl(deps: &crate::RuntimeWebRetrievalDeps, input: &WebSearchInput) -> u64 {
    let ttl = deps.config.profile().cache.search_ttl_secs;
    if input.topic == SearchTopic::News || input.time_range == Some(TimeRange::Day) {
        ttl.min(30 * 60)
    } else {
        ttl
    }
}

pub(super) fn saved_search(result: &WebSearchResult) -> WebCacheValue {
    WebCacheValue::Search {
        items: result
            .items
            .iter()
            .filter(|item| !item.excerpt.trim().is_empty())
            .cloned()
            .collect(),
        filtered_count: result.filtered_count,
        truncated: result.truncated,
    }
}

pub(super) fn cached_search(value: WebCacheValue) -> Option<WebSearchResult> {
    let WebCacheValue::Search {
        items,
        filtered_count,
        truncated,
    } = value
    else {
        return None;
    };
    Some(WebSearchResult {
        items,
        filtered_count,
        truncated,
        usage: ProviderUsage::default(),
    })
}

pub(super) struct CachedExtract<'a> {
    cache: CacheBatch<'a>,
    positions: HashMap<&'a str, usize>,
    pages: Vec<WebPageSource>,
    pub(super) misses: WebExtractInput,
}

impl<'a> CachedExtract<'a> {
    pub(super) async fn load(
        deps: &'a crate::RuntimeWebRetrievalDeps,
        scope: WebCacheScope,
        input: &'a WebExtractInput,
    ) -> Result<Self, RetrievalError> {
        let keys = input
            .urls
            .iter()
            .map(|url| extract_key(deps, input, url))
            .collect();
        let mut cache = CacheBatch::load(
            deps,
            scope,
            keys,
            deps.config.profile().cache.extract_ttl_secs,
        )
        .await;
        let mut misses = input.clone();
        misses.urls.clear();
        let mut pages = Vec::new();
        for (url, hit) in input.urls.iter().zip(&mut cache.hits) {
            match hit.take() {
                None => misses.urls.push(url.clone()),
                Some(WebCacheValue::Extract(page)) if page.url == *url => pages.push(page),
                _ => return Err(RetrievalError::new("web.cache_unavailable")),
            }
        }
        let positions = input
            .urls
            .iter()
            .enumerate()
            .map(|(index, url)| (url.as_str(), index))
            .collect();
        Ok(Self {
            cache,
            positions,
            pages,
            misses,
        })
    }

    pub(super) fn merge(&mut self, mut result: WebExtractResult) -> WebExtractResult {
        result.pages.append(&mut self.pages);
        result.pages.sort_by_key(|page| {
            self.positions
                .get(page.url.as_str())
                .copied()
                .unwrap_or(usize::MAX)
        });
        result
    }

    pub(super) async fn save(&mut self, result: &WebExtractResult) {
        self.cache
            .write(
                result
                    .pages
                    .iter()
                    .filter(|page| {
                        self.misses.urls.contains(&page.url) && !page.content.trim().is_empty()
                    })
                    .map(|page| {
                        (
                            self.positions[page.url.as_str()],
                            WebCacheValue::Extract(page.clone()),
                        )
                    }),
            )
            .await;
    }

    pub(super) fn usage(&self) -> &CacheUsage {
        &self.cache.usage
    }
}
