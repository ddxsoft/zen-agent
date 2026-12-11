//! Offline evaluation of the Brave Web Search POST contract.
use super::{tavily::normalize_search_response, transport::Transport, ValidatedWebConfig};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    CredentialReference, RetrievalError, SearchDepth, SearchTopic, TimeRange, WebExtractRequest,
    WebExtractResult, WebSearchInput, WebSearchProvider, WebSearchRequest, WebSearchResult,
};
use zen_agent_ports::{CredentialPoolPort, WebRetrievalPort};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BraveSearchLanguage {
    English,
    SimplifiedChinese,
    TraditionalChinese,
}

impl BraveSearchLanguage {
    fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::SimplifiedChinese => "zh-hans",
            Self::TraditionalChinese => "zh-hant",
        }
    }
}

/// Available only with `web-test-fixture`. The transport rejects public endpoints.
pub struct BraveSearchFixture {
    transport: Transport,
    credential_ref: CredentialReference,
    language: BraveSearchLanguage,
}

impl BraveSearchFixture {
    pub fn new(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        credential_ref: &str,
        endpoint: &str,
        language: BraveSearchLanguage,
    ) -> Result<Self> {
        anyhow::ensure!(
            credential_ref != config.profile().credential_ref,
            "web.credential_reference_conflict"
        );
        Ok(Self {
            transport: Transport::for_fixture(config, credentials, endpoint)?,
            credential_ref: CredentialReference::new(credential_ref)
                .map_err(|_| RetrievalError::new("web.credential_rejected"))?,
            language,
        })
    }

    /// Used by routing experiments to reject incompatible input before approval.
    pub fn preflight(&self, input: &WebSearchInput) -> Result<(), RetrievalError> {
        search_body(&input.clone().normalized()?, self.language).map(|_| ())
    }

    pub fn credential_ref(&self) -> &CredentialReference {
        &self.credential_ref
    }

    pub fn language_code(&self) -> &'static str {
        self.language.code()
    }
}

#[async_trait]
impl WebRetrievalPort for BraveSearchFixture {
    async fn search(&self, request: WebSearchRequest) -> Result<WebSearchResult> {
        let input = request.input.normalized()?;
        let body = search_body(&input, self.language)?;
        let response = self
            .transport
            .brave_fixture_search(body, request.deadline, &self.credential_ref)
            .await?;
        let result = translate_response(&response)?;
        normalize_search_response(&input, result, OffsetDateTime::now_utc(), "brave")
    }

    async fn extract(&self, _: WebExtractRequest) -> Result<WebExtractResult> {
        Err(unsupported().into())
    }
}

fn search_body(
    input: &WebSearchInput,
    language: BraveSearchLanguage,
) -> Result<Value, RetrievalError> {
    if input.search_depth != SearchDepth::Basic
        || input.topic != SearchTopic::General
        || input.search_provider == Some(WebSearchProvider::Tavily)
        || !input.include_domains.is_empty()
        || !input.exclude_domains.is_empty()
        || input.country.is_some()
        || input.chunks_per_source.is_some()
        || input.queries.is_some()
        || input.query.chars().count() > 600
        || input.query.split_whitespace().count() > 75
    {
        return Err(unsupported());
    }
    let freshness = match (
        input.time_range,
        input.start_date.as_deref(),
        input.end_date.as_deref(),
    ) {
        (Some(TimeRange::Day), None, None) => Some("pd".to_owned()),
        (Some(TimeRange::Week), None, None) => Some("pw".to_owned()),
        (Some(TimeRange::Year), None, None) => Some("py".to_owned()),
        (None, Some(start), Some(end)) => Some(format!("{start}to{end}")),
        (None, None, None) => None,
        // Brave's month is 31 days and its date range requires both endpoints.
        _ => return Err(unsupported()),
    };
    let mut body = json!({
        "q": input.query,
        "count": input.max_results,
        "country": "ALL",
        "search_lang": language.code(),
        "result_filter": ["web"],
        "spellcheck": false,
        "text_decorations": false
    });
    if let Some(freshness) = freshness {
        body["freshness"] = freshness.into();
    }
    Ok(body)
}

fn translate_response(response: &Value) -> Result<Value, RetrievalError> {
    let invalid = || super::transport::failure("web.provider_response_invalid");
    if response["type"] != "search" {
        return Err(invalid());
    }
    let items = match response.get("web") {
        None | Some(Value::Null) => Vec::new(),
        Some(web) => web["results"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|item| {
                json!({
                    "url": item["url"],
                    "title": item["title"],
                    "content": item["description"]
                })
            })
            .collect(),
    };
    // Brave's page age can describe a modification date. Do not relabel it as publication.
    Ok(json!({"results": items}))
}

fn unsupported() -> RetrievalError {
    RetrievalError::new("web.provider_unsupported_input")
}
