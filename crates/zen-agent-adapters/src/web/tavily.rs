use super::{transport::Transport, ValidatedWebConfig};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Arc};
use time::OffsetDateTime;
use zen_agent_domain::*;
use zen_agent_ports::{CredentialPoolPort, WebDispatchAuthorization, WebRetrievalPort};

pub struct TavilyWebRetrieval {
    pub(super) transport: Transport,
}
impl TavilyWebRetrieval {
    pub fn new(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
    ) -> Result<Self> {
        Ok(Self {
            transport: Transport::new(config, credentials, "https://api.tavily.com")?,
        })
    }

    pub fn new_with_endpoint(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        endpoint: &str,
    ) -> Result<Self> {
        let normalized = super::normalize_workbench_web_search_endpoint(endpoint)?;
        Ok(Self {
            transport: Transport::new(config, credentials, &normalized)?,
        })
    }
    #[cfg(feature = "web-test-fixture")]
    pub fn new_for_fixture(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        endpoint: &str,
    ) -> Result<Self> {
        Ok(Self {
            transport: Transport::for_fixture(config, credentials, endpoint)?,
        })
    }
}
#[async_trait]
impl WebRetrievalPort for TavilyWebRetrieval {
    async fn search(&self, request: WebSearchRequest) -> Result<WebSearchResult> {
        self.search_inner(request, None).await
    }

    async fn extract(&self, request: WebExtractRequest) -> Result<WebExtractResult> {
        self.extract_inner(request, None).await
    }

    async fn search_authorized(
        &self,
        request: WebSearchRequest,
        authorize: WebDispatchAuthorization<'_>,
    ) -> Result<WebSearchResult> {
        self.search_inner(request, Some(authorize)).await
    }

    async fn extract_authorized(
        &self,
        request: WebExtractRequest,
        authorize: WebDispatchAuthorization<'_>,
    ) -> Result<WebExtractResult> {
        self.extract_inner(request, Some(authorize)).await
    }
}

impl TavilyWebRetrieval {
    async fn search_inner(
        &self,
        request: WebSearchRequest,
        authorize: Option<WebDispatchAuthorization<'_>>,
    ) -> Result<WebSearchResult> {
        let input = if authorize.is_some() {
            request.input.normalized_for_delegation()?
        } else {
            request.input.normalized()?
        };
        if input.search_provider == Some(WebSearchProvider::Brave) {
            return Err(RetrievalError::new("web.provider_unsupported_input").into());
        }
        if input.queries.is_some()
            || (input.search_depth == SearchDepth::Advanced
                && !self.transport.config.profile().allow_advanced)
        {
            return Err(invalid_argument().into());
        }
        let response = self
            .transport
            .post_bounded("/search", search_body(&input), request.deadline, authorize)
            .await?;
        normalize_search_response(&input, response, OffsetDateTime::now_utc(), "tavily")
    }
    async fn extract_inner(
        &self,
        request: WebExtractRequest,
        authorize: Option<WebDispatchAuthorization<'_>>,
    ) -> Result<WebExtractResult> {
        let mut input = request.input.normalized()?;
        if input.extract_depth == ExtractDepth::Advanced
            && !self.transport.config.profile().allow_advanced
        {
            return Err(invalid_argument().into());
        }
        input.urls = input
            .urls
            .iter()
            .map(|url| super::normalize_web_url(url))
            .collect::<Result<Vec<_>, _>>()?;
        if input.urls.iter().collect::<BTreeSet<_>>().len() != input.urls.len() {
            return Err(invalid_argument().into());
        }
        let remaining = (request.deadline - OffsetDateTime::now_utc())
            .as_seconds_f64()
            .min(self.transport.config.profile().request_timeout_secs as f64);
        // Tavily requires timeout >= 1 second; do not raise it beyond our deadline.
        if remaining < 1.0 {
            return Err(super::transport::failure("web.timeout").into());
        }
        let timeout = remaining.min(match input.extract_depth {
            ExtractDepth::Basic => 10.0,
            ExtractDepth::Advanced => 20.0,
        });
        let mut body = json!({"urls":input.urls,"extract_depth":input.extract_depth,"format":input.format,
            "include_images":false,"include_usage":true,"timeout":timeout});
        if let Some(focus) = &input.focus {
            body["query"] = json!(&focus.query);
            body["chunks_per_source"] = json!(focus.chunks_per_source);
        }
        let response = self
            .transport
            .post_bounded("/extract", body, request.deadline, authorize)
            .await?;
        normalize_extract_response(&input, response, OffsetDateTime::now_utc())
    }
}

fn search_body(input: &WebSearchInput) -> Value {
    let mut body = json!({"query":input.query,"max_results":input.max_results,"search_depth":input.search_depth,"topic":input.topic,
        "include_domains":input.include_domains,"exclude_domains":input.exclude_domains,
        "auto_parameters":false,"include_answer":false,"include_raw_content":false,"include_images":false,"include_usage":true});
    if !input.include_domains.is_empty() {
        body["include_domains_mode"] = json!("restrict");
    }
    if let Some(country) = &input.country {
        body["country"] = json!(country);
    }
    if let Some(chunks) = input.chunks_per_source {
        body["chunks_per_source"] = json!(chunks);
    }
    if let Some(value) = input.time_range {
        body["time_range"] = json!(value);
    }
    if let Some(value) = &input.start_date {
        body["start_date"] = json!(value);
    }
    if let Some(value) = &input.end_date {
        body["end_date"] = json!(value);
    }
    if input.time_range.is_some() || input.start_date.is_some() || input.end_date.is_some() {
        body["include_published_date"] = json!(true);
        body["filter_by_published_date"] = json!(true);
    }
    body
}
fn invalid_response() -> RetrievalError {
    super::transport::failure("web.provider_response_invalid")
}
fn required_text<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid_response().into())
}
fn utf8_prefix(text: &str, max: usize, truncated: &mut bool) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    *truncated |= end < text.len();
    text[..end].to_owned()
}
fn optional_text(
    value: Option<&Value>,
    max: usize,
    truncated: &mut bool,
) -> Result<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.chars().any(char::is_control) => {
            Ok(Some(utf8_prefix(s, max, truncated)))
        }
        _ => Err(invalid_response().into()),
    }
}
fn outside_date_window(input: &WebSearchInput, raw: &str, received_at: OffsetDateTime) -> bool {
    let Some(date) = parse_web_publication_date(raw) else {
        return false;
    };
    if input
        .start_date
        .as_deref()
        .and_then(parse_web_publication_date)
        .is_some_and(|start| date < start)
        || input
            .end_date
            .as_deref()
            .and_then(parse_web_publication_date)
            .is_some_and(|end| date > end)
    {
        return true;
    }
    if let Some(range) = input.time_range {
        let days = match range {
            TimeRange::Day => 1,
            TimeRange::Week => 7,
            TimeRange::Month => 30,
            TimeRange::Year => 365,
        };
        let oldest = received_at - time::Duration::days(days);
        return if let Some(stamp) = parse_web_publication_timestamp(raw) {
            stamp < oldest || stamp > received_at
        } else {
            date < oldest.date() || date > received_at.date()
        };
    }
    false
}
pub(super) fn normalize_search_response(
    input: &WebSearchInput,
    response: Value,
    received_at: OffsetDateTime,
    provider: &str,
) -> Result<WebSearchResult> {
    let candidates = response
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(invalid_response)?;
    let mut truncated = false;
    let request_id = optional_text(response.get("request_id"), 128, &mut truncated)?;
    let usage = ProviderUsage {
        provider_reported_credits: reported_credits(&response)?,
        provider_request_id: request_id,
    };
    let mut items = Vec::new();
    let mut filtered_count = 0;
    let mut seen = BTreeSet::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let raw_url = required_text(candidate, "url")?;
        let raw_title = required_text(candidate, "title")?;
        let raw_excerpt = required_text(candidate, "content")?;
        if raw_title.chars().any(char::is_control) {
            return Err(invalid_response().into());
        }
        let mut item_truncated = false;
        let title = utf8_prefix(raw_title, 512, &mut item_truncated);
        let excerpt = utf8_prefix(raw_excerpt, 8192, &mut item_truncated);
        let published_at =
            optional_text(candidate.get("published_date"), 128, &mut item_truncated)?;
        let Ok(url) = super::normalize_web_url(raw_url) else {
            filtered_count += 1;
            continue;
        };
        let host = url::Url::parse(&url)
            .map_err(|_| invalid_response())?
            .host_str()
            .ok_or_else(invalid_response)?
            .to_owned();
        if (!input.include_domains.is_empty()
            && !input
                .include_domains
                .iter()
                .any(|domain| domain_matches(&host, domain)))
            || input
                .exclude_domains
                .iter()
                .any(|domain| domain_matches(&host, domain))
            || published_at
                .as_deref()
                .is_some_and(|date| outside_date_window(input, date, received_at))
            || !seen.insert(url.clone())
        {
            filtered_count += 1;
            continue;
        }
        if items.len() == input.max_results {
            truncated = true;
            continue;
        }
        truncated |= item_truncated;
        let url_hash = format!("{:x}", Sha256::digest(url.as_bytes()));
        let text_hash = format!("{:x}", Sha256::digest(excerpt.as_bytes()));
        let citation = WebCitation {
            reference: KnowledgeReference {
                backend_id: KnowledgeBackendId::new(format!("web.{provider}"))
                    .map_err(|_| invalid_response())?,
                source_id: KnowledgeSourceId::new(format!("web.{url_hash}"))
                    .map_err(|_| invalid_response())?,
                document_id: KnowledgeDocumentId::new(format!("url.{url_hash}"))
                    .map_err(|_| invalid_response())?,
                chunk_id: Some(
                    KnowledgeChunkId::new(format!("excerpt.{text_hash}"))
                        .map_err(|_| invalid_response())?,
                ),
                uri: Some(KnowledgeUri::new(&url).map_err(|_| invalid_response())?),
                content_digest: Some(
                    KnowledgeContentDigest::from_sha256_hex(&text_hash)
                        .map_err(|_| invalid_response())?,
                ),
            },
            title: KnowledgeTitle::new(&title).map_err(|_| invalid_response())?,
            kind: WebCitationKind::SearchExcerpt,
            fetched_at: received_at,
            provider: provider.into(),
        };
        items.push(WebSearchItem {
            rank: u32::try_from(index + 1).map_err(|_| invalid_response())?,
            title,
            url,
            excerpt,
            published_at,
            citation,
        });
    }
    Ok(WebSearchResult {
        items,
        filtered_count,
        truncated,
        usage,
    })
}
fn reported_credits(response: &Value) -> Result<Option<u32>> {
    match response.get("usage") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(usage)) => match usage.get("credits") {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| invalid_response().into()),
        },
        _ => Err(invalid_response().into()),
    }
}

fn normalize_extract_response(
    input: &WebExtractInput,
    response: Value,
    received_at: OffsetDateTime,
) -> Result<WebExtractResult> {
    let results = response
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(invalid_response)?;
    let failed = response
        .get("failed_results")
        .and_then(Value::as_array)
        .ok_or_else(invalid_response)?;
    let requested: BTreeSet<_> = input.urls.iter().cloned().collect();
    let mut entries = std::collections::BTreeMap::new();
    for (items, success) in [(results, true), (failed, false)] {
        for item in items {
            let url = super::normalize_web_url(required_text(item, "url")?)
                .map_err(|_| invalid_response())?;
            if !requested.contains(&url) || entries.insert(url, (item, success)).is_some() {
                return Err(invalid_response().into());
            }
        }
    }
    let mut truncated = false;
    let usage = ProviderUsage {
        provider_reported_credits: reported_credits(&response)?,
        provider_request_id: optional_text(response.get("request_id"), 128, &mut truncated)?,
    };
    let mut result = WebExtractResult {
        pages: Vec::new(),
        failures: Vec::new(),
        usage,
    };
    let mut batch_remaining = 1048576usize;
    for url in &input.urls {
        let code = match entries.get(url) {
            Some((_, false)) => Some("web.extract_failed"),
            None => Some("web.provider_response_invalid"),
            Some((item, true)) if required_text(item, "raw_content").is_err() => {
                Some("web.provider_response_invalid")
            }
            Some(_) if batch_remaining == 0 => Some("web.source_limit"),
            _ => None,
        };
        if let Some(code) = code {
            result.failures.push(WebFailure {
                url: url.clone(),
                reason_code: code.into(),
                retryable: false,
            });
            continue;
        }
        let (item, _) = entries.get(url).ok_or_else(invalid_response)?;
        let raw = required_text(item, "raw_content")?;
        let mut source_truncated = false;
        let content = utf8_prefix(raw, 262144.min(batch_remaining), &mut source_truncated);
        if content.is_empty() {
            result.failures.push(WebFailure {
                url: url.clone(),
                reason_code: "web.source_limit".into(),
                retryable: false,
            });
            continue;
        }
        batch_remaining -= content.len();
        let url_hash = format!("{:x}", Sha256::digest(url.as_bytes()));
        let text_hash = format!("{:x}", Sha256::digest(content.as_bytes()));
        let title = utf8_prefix(url, 512, &mut truncated);
        let citation = WebCitation {
            reference: KnowledgeReference {
                backend_id: KnowledgeBackendId::new("web.tavily")
                    .map_err(|_| invalid_response())?,
                source_id: KnowledgeSourceId::new(format!("web.{url_hash}"))
                    .map_err(|_| invalid_response())?,
                document_id: KnowledgeDocumentId::new(format!("url.{url_hash}"))
                    .map_err(|_| invalid_response())?,
                chunk_id: Some(
                    KnowledgeChunkId::new(format!("extract.{text_hash}"))
                        .map_err(|_| invalid_response())?,
                ),
                uri: Some(KnowledgeUri::new(url).map_err(|_| invalid_response())?),
                content_digest: Some(
                    KnowledgeContentDigest::from_sha256_hex(&text_hash)
                        .map_err(|_| invalid_response())?,
                ),
            },
            title: KnowledgeTitle::new(title).map_err(|_| invalid_response())?,
            kind: input.citation_kind(),
            fetched_at: received_at,
            provider: "tavily".into(),
        };
        result.pages.push(WebPageSource {
            url: url.clone(),
            content,
            format: input.format,
            citation,
            source_truncated,
        });
    }
    Ok(result)
}
