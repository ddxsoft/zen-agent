use serde::{Deserialize, Serialize};
use zen_agent_domain::{
    default_output_bytes, ExtractDepth, ExtractFormat, RetrievalError, WebExtractInput,
    WebFetchInput, WebSearchInput,
};

fn five() -> usize {
    5
}
fn tokens() -> usize {
    2048
}
fn fetch_bytes() -> usize {
    32768
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnowledgeToolSearchInput {
    pub query: String,
    #[serde(default)]
    pub backend_ids: Vec<String>,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default = "five")]
    pub top_k: usize,
    #[serde(default = "tokens")]
    pub token_budget: usize,
    #[serde(default = "default_output_bytes")]
    pub max_output_bytes: usize,
}
impl KnowledgeToolSearchInput {
    pub fn validate(&self) -> Result<(), RetrievalError> {
        zen_agent_domain::validate_retrieval_query(&self.query)?;
        zen_agent_domain::validate_output_bytes(self.max_output_bytes)?;
        if !(1..=20).contains(&self.top_k) || !(1..=8192).contains(&self.token_budget) {
            return Err(zen_agent_domain::invalid_argument());
        }
        validate_ids(&self.backend_ids)?;
        validate_ids(&self.source_ids)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnowledgeToolFetchInput {
    pub reference_id: String,
    #[serde(default = "fetch_bytes")]
    pub max_bytes: usize,
    #[serde(default = "default_output_bytes")]
    pub max_output_bytes: usize,
}
impl KnowledgeToolFetchInput {
    pub fn validate(&self) -> Result<(), RetrievalError> {
        validate_handle(&self.reference_id)?;
        zen_agent_domain::validate_output_bytes(self.max_output_bytes)?;
        if !(4..=32768).contains(&self.max_bytes) {
            return Err(zen_agent_domain::invalid_argument());
        }
        Ok(())
    }
}
fn validate_ids(ids: &[String]) -> Result<(), RetrievalError> {
    let mut unique = std::collections::BTreeSet::new();
    if ids.len() > 32 {
        return Err(zen_agent_domain::invalid_argument());
    }
    for id in ids {
        zen_agent_domain::KnowledgeBackendId::new(id.clone())
            .map_err(|_| zen_agent_domain::invalid_argument())?;
        if !unique.insert(id) {
            return Err(zen_agent_domain::invalid_argument());
        }
    }
    Ok(())
}
fn validate_handle(value: &str) -> Result<(), RetrievalError> {
    if value.trim().is_empty() || value.len() > 128 {
        Err(zen_agent_domain::invalid_argument())
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) enum RetrievalToolInput {
    WebSearch(WebSearchInput),
    WebFetch(WebFetchInput),
    KnowledgeSearch(KnowledgeToolSearchInput),
    KnowledgeFetch(KnowledgeToolFetchInput),
    KnowledgeFeedback(zen_agent_domain::KnowledgeFeedbackInput),
    KnowledgeUsage(zen_agent_domain::KnowledgeUsageInput),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFetch {
    urls: Option<Vec<String>>,
    cursor: Option<String>,
    extract_depth: Option<ExtractDepth>,
    format: Option<ExtractFormat>,
    focus: Option<zen_agent_domain::WebExtractFocus>,
    #[serde(default = "default_output_bytes")]
    max_output_bytes: usize,
}
pub(crate) fn parse_retrieval_input(
    name: &str,
    json: &str,
) -> Result<RetrievalToolInput, RetrievalError> {
    let invalid = || RetrievalError::new("retrieval.invalid_argument");
    let value: serde_json::Value = serde_json::from_str(json).map_err(|_| invalid())?;
    let object = value.as_object().ok_or_else(invalid)?;
    if object.values().any(serde_json::Value::is_null) {
        return Err(invalid());
    }
    match name {
        "knowledge.feedback" => {
            let input: zen_agent_domain::KnowledgeFeedbackInput =
                serde_json::from_str(json).map_err(|_| invalid())?;
            input.validate().map_err(|_| invalid())?;
            Ok(RetrievalToolInput::KnowledgeFeedback(input))
        }
        "knowledge.usage_report" => {
            let input: zen_agent_domain::KnowledgeUsageInput =
                serde_json::from_str(json).map_err(|_| invalid())?;
            if !(1..=30).contains(&input.days) {
                return Err(invalid());
            }
            Ok(RetrievalToolInput::KnowledgeUsage(input))
        }
        "native.web.search" => {
            let input: WebSearchInput = serde_json::from_str(json).map_err(|_| invalid())?;
            let input = input.normalized()?;
            Ok(RetrievalToolInput::WebSearch(input))
        }
        "native.web.fetch" => {
            let input: RawFetch = serde_json::from_str(json).map_err(|_| invalid())?;
            zen_agent_domain::validate_output_bytes(input.max_output_bytes)?;
            if let Some(cursor) = input.cursor {
                if input.urls.is_some()
                    || input.extract_depth.is_some()
                    || input.format.is_some()
                    || input.focus.is_some()
                {
                    return Err(invalid());
                }
                validate_handle(&cursor)?;
                Ok(RetrievalToolInput::WebFetch(WebFetchInput::Continue {
                    cursor,
                    max_output_bytes: input.max_output_bytes,
                }))
            } else {
                let extract = WebExtractInput {
                    urls: input.urls.ok_or_else(invalid)?,
                    extract_depth: input.extract_depth.unwrap_or_default(),
                    format: input.format.unwrap_or_default(),
                    focus: input.focus,
                }
                .normalized()?;
                Ok(RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                    extract,
                    max_output_bytes: input.max_output_bytes,
                }))
            }
        }
        "knowledge.search" => {
            let mut input: KnowledgeToolSearchInput =
                serde_json::from_str(json).map_err(|_| invalid())?;
            input.query = input.query.trim().to_owned();
            input.validate()?;
            Ok(RetrievalToolInput::KnowledgeSearch(input))
        }
        "knowledge.fetch" => {
            let input: KnowledgeToolFetchInput =
                serde_json::from_str(json).map_err(|_| invalid())?;
            input.validate()?;
            Ok(RetrievalToolInput::KnowledgeFetch(input))
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn accepts(name: &str, value: serde_json::Value) -> bool {
        parse_retrieval_input(name, &value.to_string()).is_ok()
    }
    #[test]
    fn retrieval_contract_minimal_defaults() {
        for (name, input) in [
            ("native.web.search", json!({"query":"中文"})),
            ("native.web.fetch", json!({"urls":["https://docs.rs/"]})),
            ("native.web.fetch", json!({"cursor":"issued"})),
            ("knowledge.search", json!({"query":"知识库"})),
            ("knowledge.fetch", json!({"reference_id":"issued"})),
        ] {
            assert!(accepts(name, input));
        }
    }
    #[test]
    fn retrieval_contract_null_unknown_and_non_object() {
        assert!(
            !accepts(
                "native.web.search",
                json!({"query":"Rust","start_date":null})
            ),
            "accepted explicit null start_date"
        );
        for (name, base) in [
            ("native.web.search", json!({"query":"Rust"})),
            ("native.web.fetch", json!({"urls":["https://docs.rs/"]})),
            ("knowledge.search", json!({"query":"Rust"})),
            ("knowledge.fetch", json!({"reference_id":"issued"})),
        ] {
            for value in [json!(null), json!([]), json!("string")] {
                assert!(!accepts(name, value));
            }
            for field in [
                "credential_ref",
                "endpoint",
                "session_id",
                "authorization_root",
            ] {
                let mut value = base.clone();
                value[field] = json!("secret");
                assert!(!accepts(name, value));
            }
            let schema = zen_agent_domain::retrieval_input_schema(name)
                .unwrap()
                .raw_json_schema
                .unwrap();
            for field in schema["properties"].as_object().unwrap().keys() {
                let mut value = base.clone();
                value[field] = json!(null);
                assert!(!accepts(name, value), "accepted null {name}.{field}");
            }
        }
    }
    #[test]
    fn retrieval_contract_fetch_xor_and_bounds() {
        for value in [
            json!({}),
            json!({"urls":["https://docs.rs/"],"cursor":"forged"}),
            json!({"cursor":"forged","format":"markdown"}),
            json!({"cursor":"forged","extract_depth":"basic"}),
            json!({"cursor":"forged","focus":{"query":"relevant excerpt"}}),
            json!({"urls":["https://docs.rs/"],"focus":{"query":"relevant excerpt","unknown":1}}),
            json!({"cursor":""}),
            json!({"cursor":"中".repeat(43)}),
            json!({"cursor":"issued","max_output_bytes":4095}),
            json!({"cursor":"issued","max_output_bytes":65537}),
        ] {
            assert!(
                !accepts("native.web.fetch", value.clone()),
                "accepted {value}"
            );
        }
    }
    #[test]
    fn retrieval_contract_knowledge_ids_and_ranges() {
        for value in [
            json!({"query":" "}),
            json!({"query":"中".repeat(1366)}),
            json!({"query":"Rust","backend_ids":["a","a"]}),
            json!({"query":"Rust","source_ids":["bad id"]}),
            json!({"query":"Rust","backend_ids":(0..33).map(|i|format!("a{i}")).collect::<Vec<_>>()}),
            json!({"query":"Rust","top_k":21}),
            json!({"query":"Rust","top_k":0}),
            json!({"query":"Rust","token_budget":0}),
            json!({"query":"Rust","token_budget":8193}),
            json!({"query":"Rust","max_output_bytes":65537}),
        ] {
            assert!(
                !accepts("knowledge.search", value.clone()),
                "accepted {value}"
            );
        }
        for value in [
            json!({"reference_id":""}),
            json!({"reference_id":"中".repeat(43)}),
            json!({"reference_id":"issued","max_bytes":3}),
            json!({"reference_id":"issued","max_bytes":32769}),
        ] {
            assert!(
                !accepts("knowledge.fetch", value.clone()),
                "accepted {value}"
            );
        }
        assert!(accepts(
            "knowledge.fetch",
            json!({"reference_id":"issued","max_bytes":4})
        ));
        assert!(accepts(
            "knowledge.search",
            json!({"query":"Rust","top_k":20,"token_budget":8192})
        ));
    }
    #[test]
    fn retrieval_contract_error_does_not_echo_input() {
        let err = parse_retrieval_input(
            "knowledge.fetch",
            r#"{"reference_id":"issued","authorization_root":"secret"}"#,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "retrieval.invalid_argument");
        assert!(!err.retryable());
        assert!(!err.dispatched());
    }
}

pub(crate) fn knowledge_failure_reason(
    reason: zen_agent_domain::KnowledgeReasonCode,
) -> &'static str {
    use zen_agent_domain::KnowledgeReasonCode as R;
    match reason {
        R::BackendTimeout => "knowledge.timeout",
        R::BackendTrustBlocked | R::BackendCredentialMissing => "knowledge.scope_denied",
        R::BackendResponseLimitExceeded => "knowledge.backend_response_limit",
        _ => "knowledge.backend_unavailable",
    }
}
