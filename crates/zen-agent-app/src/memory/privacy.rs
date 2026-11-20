use serde::{Deserialize, Serialize};
use zen_agent_domain::{ContextBudgetPolicy, MemoryRecallDegradedReason};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryEmbeddingContentSourceKind {
    CommittedMemory,
    RawPrompt,
    SessionReplay,
    ToolOutput,
    DepositionCandidate,
}

impl MemoryEmbeddingContentSourceKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::CommittedMemory => "committed_memory",
            Self::RawPrompt => "raw_prompt",
            Self::SessionReplay => "session_replay",
            Self::ToolOutput => "tool_output",
            Self::DepositionCandidate => "deposition_candidate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEmbeddingContentPrivacyInput {
    pub source_kind: MemoryEmbeddingContentSourceKind,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEmbeddingPrivacyDiagnostics {
    pub source_state: String,
    pub content_state: String,
    pub redaction_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEmbeddingPrivacyDecision {
    pub allowed: bool,
    pub degraded_reason: Option<MemoryRecallDegradedReason>,
    pub diagnostics: MemoryEmbeddingPrivacyDiagnostics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingQueryPrivacyInput {
    pub query_text: String,
    pub remote: bool,
    pub policy: ContextBudgetPolicy,
    pub provider_boundary_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddingQueryPrivacyDiagnostics {
    pub query_state: String,
    pub transport_boundary: String,
    pub provider_boundary_ref: Option<String>,
    pub redaction_state: String,
    pub max_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddingQueryPrivacyDecision {
    pub allowed: bool,
    pub degraded_reason: Option<MemoryRecallDegradedReason>,
    pub sanitized_query: Option<String>,
    pub query_hash: Option<String>,
    pub diagnostics: EmbeddingQueryPrivacyDiagnostics,
}

pub fn evaluate_memory_embedding_content_privacy(
    input: MemoryEmbeddingContentPrivacyInput,
) -> MemoryEmbeddingPrivacyDecision {
    let content_present = !input.content.trim().is_empty();
    let allowed = input.source_kind == MemoryEmbeddingContentSourceKind::CommittedMemory
        && content_present
        && !contains_secret_like(&input.content);
    MemoryEmbeddingPrivacyDecision {
        allowed,
        degraded_reason: (!allowed).then_some(MemoryRecallDegradedReason::VectorPrivacyDenied),
        diagnostics: MemoryEmbeddingPrivacyDiagnostics {
            source_state: input.source_kind.as_str().to_owned(),
            content_state: if content_present { "present" } else { "empty" }.to_owned(),
            redaction_state: if contains_secret_like(&input.content) {
                "redacted"
            } else {
                "not_required"
            }
            .to_owned(),
        },
    }
}

pub fn evaluate_embedding_query_privacy(
    input: EmbeddingQueryPrivacyInput,
) -> EmbeddingQueryPrivacyDecision {
    let bounded = sanitize_query(&input.query_text, input.policy.embedding_query_max_chars);
    let secret_like = contains_secret_like(&input.query_text);
    let provider_boundary_ref = input
        .provider_boundary_ref
        .filter(|value| !value.trim().is_empty());
    let remote_allowed =
        !input.remote || (input.policy.remote_embedding_enabled && provider_boundary_ref.is_some());
    let allowed = remote_allowed && !bounded.is_empty() && !secret_like;
    EmbeddingQueryPrivacyDecision {
        allowed,
        degraded_reason: (!allowed).then_some(MemoryRecallDegradedReason::VectorPrivacyDenied),
        sanitized_query: allowed.then_some(bounded.clone()),
        query_hash: allowed.then(|| stable_hash(&bounded)),
        diagnostics: EmbeddingQueryPrivacyDiagnostics {
            query_state: if bounded.is_empty() {
                "empty"
            } else {
                "bounded"
            }
            .to_owned(),
            transport_boundary: if input.remote { "remote" } else { "local" }.to_owned(),
            provider_boundary_ref,
            redaction_state: if secret_like {
                "redacted"
            } else {
                "not_required"
            }
            .to_owned(),
            max_chars: input.policy.embedding_query_max_chars,
        },
    }
}

fn sanitize_query(value: &str, max_chars: usize) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

fn contains_secret_like(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("sk-")
        || lower.contains("api_key")
        || lower.contains("api-key")
        || lower.contains("secret=")
        || lower.contains("token=")
}

fn stable_hash(value: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(value.as_bytes());
    format!("sha256:{:x}", digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn embedding_privacy_boundary_denies_uncommitted_and_secret_remote_queries() -> Result<()> {
        let committed =
            evaluate_memory_embedding_content_privacy(MemoryEmbeddingContentPrivacyInput {
                source_kind: MemoryEmbeddingContentSourceKind::CommittedMemory,
                content: "committed sanitized memory".to_owned(),
            });
        assert!(committed.allowed);
        assert_eq!(committed.diagnostics.source_state, "committed_memory");

        for source_kind in [
            MemoryEmbeddingContentSourceKind::RawPrompt,
            MemoryEmbeddingContentSourceKind::SessionReplay,
            MemoryEmbeddingContentSourceKind::ToolOutput,
            MemoryEmbeddingContentSourceKind::DepositionCandidate,
        ] {
            let denied =
                evaluate_memory_embedding_content_privacy(MemoryEmbeddingContentPrivacyInput {
                    source_kind,
                    content: "raw prompt token=raw-secret".to_owned(),
                });
            assert!(!denied.allowed);
            assert_eq!(
                denied.degraded_reason.expect("reason").as_str(),
                "vector_privacy_denied"
            );
            assert!(!serde_json::to_string(&denied)?.contains("raw-secret"));
        }

        let policy = ContextBudgetPolicy::legacy_default();
        let remote_disabled = evaluate_embedding_query_privacy(EmbeddingQueryPrivacyInput {
            query_text: "explain release plan".to_owned(),
            remote: true,
            policy: policy.clone(),
            provider_boundary_ref: Some("provider.embedding.local-test".to_owned()),
        });
        assert!(!remote_disabled.allowed);
        assert_eq!(
            remote_disabled.degraded_reason.expect("reason").as_str(),
            "vector_privacy_denied"
        );

        let mut remote_policy = policy;
        remote_policy.remote_embedding_enabled = true;
        let secret = evaluate_embedding_query_privacy(EmbeddingQueryPrivacyInput {
            query_text: "use token=raw-secret in embedding".to_owned(),
            remote: true,
            policy: remote_policy,
            provider_boundary_ref: Some("provider.embedding.remote-test".to_owned()),
        });
        assert!(!secret.allowed);
        let rendered = serde_json::to_string(&secret)?;
        assert!(!rendered.contains("raw-secret"));
        assert!(!rendered.contains("token="));
        assert!(rendered.contains("redacted"));
        Ok(())
    }
}
