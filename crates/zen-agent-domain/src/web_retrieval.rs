//! Shared, bounded retrieval contracts. Inputs never carry authority or credentials.
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{KnowledgeReference, KnowledgeTitle, ToolInputSchema};

pub const RETRIEVAL_QUERY_BYTES: usize = 4096;
pub const RETRIEVAL_OUTPUT_MIN: usize = 4096;
pub const RETRIEVAL_OUTPUT_MAX: usize = 65536;
pub fn default_output_bytes() -> usize {
    RETRIEVAL_OUTPUT_MAX
}
fn default_results() -> usize {
    5
}

macro_rules! choice {
    ($name:ident, $default:ident, $other:ident) => {
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            #[default]
            $default,
            $other,
        }
    };
}
choice!(SearchDepth, Basic, Advanced);
choice!(ExtractDepth, Basic, Advanced);
choice!(SearchTopic, General, News);
choice!(ExtractFormat, Markdown, Text);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeRange {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebSearchInput {
    pub query: String,
    #[serde(default = "default_results")]
    pub max_results: usize,
    #[serde(default)]
    pub search_depth: SearchDepth,
    #[serde(default)]
    pub topic: SearchTopic,
    #[serde(default)]
    pub include_domains: Vec<String>,
    #[serde(default)]
    pub exclude_domains: Vec<String>,
    #[serde(default)]
    pub time_range: Option<TimeRange>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default = "default_output_bytes")]
    pub max_output_bytes: usize,
}
impl WebSearchInput {
    pub fn validate(&self) -> Result<(), RetrievalError> {
        validate_retrieval_query(&self.query)?;
        validate_output_bytes(self.max_output_bytes)?;
        if !(1..=10).contains(&self.max_results) {
            return Err(invalid_argument());
        }
        let include = normalize_domains(&self.include_domains)?;
        let exclude = normalize_domains(&self.exclude_domains)?;
        if include.iter().any(|a| {
            exclude
                .iter()
                .any(|b| domain_matches(a, b) || domain_matches(b, a))
        }) {
            return Err(invalid_argument());
        }
        if self.time_range.is_some() && (self.start_date.is_some() || self.end_date.is_some()) {
            return Err(invalid_argument());
        }
        let start = self.start_date.as_deref().map(parse_date).transpose()?;
        let end = self.end_date.as_deref().map(parse_date).transpose()?;
        if start.zip(end).is_some_and(|(a, b)| a > b) {
            return Err(invalid_argument());
        }
        Ok(())
    }
    pub fn normalized(mut self) -> Result<Self, RetrievalError> {
        self.validate()?;
        self.query = self.query.trim().to_owned();
        self.include_domains = normalize_domains(&self.include_domains)?;
        self.exclude_domains = normalize_domains(&self.exclude_domains)?;
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebExtractInput {
    pub urls: Vec<String>,
    #[serde(default)]
    pub extract_depth: ExtractDepth,
    #[serde(default)]
    pub format: ExtractFormat,
}
impl WebExtractInput {
    pub fn validate(&self) -> Result<(), RetrievalError> {
        if !(1..=5).contains(&self.urls.len()) {
            return Err(invalid_argument());
        }
        let mut unique = std::collections::BTreeSet::new();
        for url in &self.urls {
            if url.is_empty() || url.len() > 2048 || !unique.insert(url) {
                return Err(invalid_argument());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebFetchInput {
    Initial {
        extract: WebExtractInput,
        max_output_bytes: usize,
    },
    Continue {
        cursor: String,
        max_output_bytes: usize,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchRequest {
    pub input: WebSearchInput,
    pub deadline: OffsetDateTime,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebExtractRequest {
    pub input: WebExtractInput,
    pub deadline: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebCitationKind {
    SearchExcerpt,
    ExtractedPage,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebCitation {
    pub reference: KnowledgeReference,
    pub title: KnowledgeTitle,
    pub kind: WebCitationKind,
    pub fetched_at: OffsetDateTime,
    pub provider: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSearchItem {
    pub rank: u32,
    pub title: String,
    pub url: String,
    pub excerpt: String,
    pub published_at: Option<String>,
    pub citation: WebCitation,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPageSource {
    pub url: String,
    pub content: String,
    pub format: ExtractFormat,
    pub citation: WebCitation,
    pub source_truncated: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebFailure {
    pub url: String,
    pub reason_code: String,
    pub retryable: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUsage {
    pub provider_reported_credits: Option<u32>,
    pub provider_request_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSearchResult {
    pub items: Vec<WebSearchItem>,
    pub filtered_count: usize,
    pub truncated: bool,
    pub usage: ProviderUsage,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebExtractResult {
    pub pages: Vec<WebPageSource>,
    pub failures: Vec<WebFailure>,
    pub usage: ProviderUsage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrievalError {
    knowledge_backend: Option<(
        crate::KnowledgeBackendId,
        crate::KnowledgeAdapterKind,
        Option<String>,
    )>,
    reason_code: String,
    retryable: bool,
    dispatched: bool,
    retry_after_secs: Option<u32>,
    credit_evidence: Option<(u32, u32)>,
}
impl RetrievalError {
    pub fn with_knowledge_backend(
        mut self,
        id: crate::KnowledgeBackendId,
        kind: crate::KnowledgeAdapterKind,
        request_id: Option<&str>,
    ) -> Self {
        self.knowledge_backend = Some((
            id,
            kind,
            request_id
                .filter(|s| crate::KnowledgeBackendFailure::allowed_request_id(s))
                .map(str::to_owned),
        ));
        self
    }
    pub fn knowledge_backend(
        &self,
    ) -> Option<&(
        crate::KnowledgeBackendId,
        crate::KnowledgeAdapterKind,
        Option<String>,
    )> {
        self.knowledge_backend.as_ref()
    }
    pub fn retry_after_secs(&self) -> Option<u32> {
        self.retry_after_secs
    }
    /// Reserved and provider-reported credits, without upstream text or secrets.
    pub fn credit_evidence(&self) -> Option<(u32, u32)> {
        self.credit_evidence
    }
    pub fn with_retry_after_secs(mut self, value: Option<u32>) -> Self {
        self.retry_after_secs = value.filter(|seconds| *seconds <= 3600);
        self
    }
    pub fn with_credit_evidence(mut self, reserved: u32, reported: u32) -> Self {
        self.credit_evidence = Some((reserved, reported));
        self
    }
    pub fn new(code: &str) -> Self {
        Self {
            knowledge_backend: None,
            reason_code: code.to_owned(),
            retryable: false,
            dispatched: false,
            retry_after_secs: None,
            credit_evidence: None,
        }
    }
    pub fn reason_code(&self) -> &str {
        &self.reason_code
    }
    pub fn retryable(&self) -> bool {
        self.retryable
    }
    pub fn dispatched(&self) -> bool {
        self.dispatched
    }
    pub fn with_retryable(mut self, value: bool) -> Self {
        self.retryable = value;
        self
    }
    pub fn with_dispatched(mut self, value: bool) -> Self {
        self.dispatched = value;
        self
    }
}
impl std::fmt::Display for RetrievalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason_code)
    }
}
impl std::error::Error for RetrievalError {}

/// The canonical schema will be consumed by the static registry in M4.
pub fn retrieval_input_schema(name: &str) -> Result<ToolInputSchema, RetrievalError> {
    use serde_json::json;
    let query = json!({"type":"string","minLength":1,"maxLength":4096,"description":"Nonempty after trim; maximum 4096 UTF-8 bytes."});
    let output = json!({"type":"integer","minimum":4096,"maximum":65536,"default":65536});
    let depth = json!({"type":"string","enum":["basic","advanced"],"default":"basic"});
    let ids = json!({"type":"array","items":{"type":"string","minLength":1,"maxLength":128,"pattern":"^[A-Za-z0-9_.-]+$","description":"Valid ID, at most 128 UTF-8 bytes."},"maxItems":32,"uniqueItems":true,"default":[]});
    let domains = json!({"type":"array","items":{"type":"string","maxLength":253},"maxItems":20,"uniqueItems":true,"default":[],"description":"Normalized unique public DNS domains; no URL, IP, port or wildcard; include/exclude must not overlap."});
    let (properties, required) = match name {
        "native.web.search" => (
            json!({
                "query":query,"max_results":{"type":"integer","minimum":1,"maximum":10,"default":5},
                "search_depth":depth,"topic":{"type":"string","enum":["general","news"],"default":"general"},
                "include_domains":domains,"exclude_domains":domains,
                "time_range":{"type":"string","enum":["day","week","month","year"],"description":"Mutually exclusive with start_date/end_date."},
                "start_date":{"type":"string","format":"date","description":"Real YYYY-MM-DD calendar date, no later than end_date."},
                "end_date":{"type":"string","format":"date","description":"Real YYYY-MM-DD calendar date."},"max_output_bytes":output
            }),
            json!(["query"]),
        ),
        "native.web.fetch" => (
            json!({
                "urls":{"type":"array","items":{"type":"string","minLength":1,"maxLength":2048,"description":"Public HTTP(S) URL, at most 2048 UTF-8 bytes."},"minItems":1,"maxItems":5,"uniqueItems":true,"description":"Initial extraction only; mutually exclusive with cursor."},
                "cursor":{"type":"string","minLength":1,"maxLength":128,"description":"Continuation only; at most 128 UTF-8 bytes. Mutually exclusive with urls/extract_depth/format."},
                "extract_depth":depth,"format":{"type":"string","enum":["markdown","text"],"default":"markdown"},"max_output_bytes":output
            }),
            json!([]),
        ),
        "knowledge.search" => (
            json!({"query":query,"backend_ids":ids,"source_ids":ids,
            "top_k":{"type":"integer","minimum":1,"maximum":20,"default":5},
            "token_budget":{"type":"integer","minimum":1,"maximum":8192,"default":2048},"max_output_bytes":output}),
            json!(["query"]),
        ),
        "knowledge.fetch" => (
            json!({"reference_id":{"type":"string","minLength":1,"maxLength":128,"description":"Issued reference handle, at most 128 UTF-8 bytes."},
            "max_bytes":{"type":"integer","minimum":4,"maximum":32768,"default":32768},"max_output_bytes":output}),
            json!(["reference_id"]),
        ),
        _ => return Err(invalid_argument()),
    };
    ToolInputSchema::from_json_schema(json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}))
        .map_err(|_|invalid_argument())
}

pub fn invalid_argument() -> RetrievalError {
    RetrievalError::new("retrieval.invalid_argument")
}
pub fn validate_output_bytes(value: usize) -> Result<(), RetrievalError> {
    if (RETRIEVAL_OUTPUT_MIN..=RETRIEVAL_OUTPUT_MAX).contains(&value) {
        Ok(())
    } else {
        Err(invalid_argument())
    }
}
pub fn validate_retrieval_query(value: &str) -> Result<(), RetrievalError> {
    let text = value.trim();
    if text.is_empty() || text.len() > RETRIEVAL_QUERY_BYTES {
        Err(invalid_argument())
    } else {
        Ok(())
    }
}
pub fn normalize_retrieval_domain(raw: &str) -> Result<String, RetrievalError> {
    let domain = raw.strip_suffix('.').unwrap_or(raw).to_ascii_lowercase();
    if domain.len() > 253
        || !domain.contains('.')
        || domain.parse::<std::net::IpAddr>().is_ok()
        || domain.ends_with(".localhost")
        || domain.ends_with(".local")
        || domain.ends_with(".internal")
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || domain
            .rsplit('.')
            .next()
            .is_none_or(|label| label.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(invalid_argument());
    }
    Ok(domain)
}
pub fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}
fn normalize_domains(domains: &[String]) -> Result<Vec<String>, RetrievalError> {
    if domains.len() > 20 {
        return Err(invalid_argument());
    }
    let mut seen = std::collections::BTreeSet::new();
    domains
        .iter()
        .map(|raw| {
            let domain = normalize_retrieval_domain(raw)?;
            if !seen.insert(domain.clone()) {
                return Err(invalid_argument());
            }
            Ok(domain)
        })
        .collect()
}
fn parse_date(raw: &str) -> Result<time::Date, RetrievalError> {
    if raw.len() != 10
        || raw.as_bytes()[4] != b'-'
        || raw.as_bytes()[7] != b'-'
        || !raw
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return Err(invalid_argument());
    }
    time::Date::parse(
        raw,
        time::macros::format_description!("[year]-[month]-[day]"),
    )
    .map_err(|_| invalid_argument())
}

/// Narrow model-visible web options to the enabled runtime policy.
pub fn apply_web_depth_policy(tool: &mut crate::ToolSpec, allow_advanced: bool) {
    let field = match tool.name.as_str() {
        "native.web.search" => "search_depth",
        "native.web.fetch" => "extract_depth",
        _ => return,
    };
    // Regenerate from the canonical schema so repeated projection is idempotent.
    tool.input_schema = retrieval_input_schema(&tool.name).expect("known web tool schema");
    if !allow_advanced {
        if let Some(schema) = tool.input_schema.raw_json_schema.as_mut() {
            schema["properties"][field]["enum"] = serde_json::json!(["basic"]);
            schema["properties"][field]["description"] = serde_json::json!(
                "Advanced mode is disabled for this service. Use basic or omit this field."
            );
        }
    }
}
