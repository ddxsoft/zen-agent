use super::{
    bindings::{ZenKbBinding, ZenKbBindingStore},
    transport::failure,
    ValidatedZenKbConfig, ZenKbSearchHit, ZenKbSearchResponse, ZenKbSearchStatus,
};
use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::*;

pub(crate) fn reference_from_hit(
    config: &ValidatedZenKbConfig,
    hit: &ZenKbSearchHit,
) -> Result<KnowledgeReference> {
    Ok(KnowledgeReference {
        backend_id: config.backend_id.clone(),
        source_id: KnowledgeSourceId::new(hit.collection_id.to_string())?,
        document_id: KnowledgeDocumentId::new(hit.document_id.to_string())?,
        chunk_id: Some(KnowledgeChunkId::new(hit.chunk_id.to_string())?),
        uri: Some(KnowledgeUri::new(hit.citation.version_uri.clone())?),
        content_digest: Some(KnowledgeContentDigest::from_sha256_hex(&hit.text_hash)?),
    })
}
pub(crate) fn truncate_utf8(text: &str, maximum: usize) -> (&str, bool) {
    let mut end = text.len().min(maximum);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], end < text.len())
}
#[cfg(test)]
pub(crate) fn map_search(
    config: &ValidatedZenKbConfig,
    response: ZenKbSearchResponse,
    bindings: &ZenKbBindingStore,
    now: OffsetDateTime,
) -> Result<KnowledgeSearchResult> {
    map_search_scoped(config, response, bindings, now, "")
}
pub(crate) fn map_search_scoped(
    config: &ValidatedZenKbConfig,
    response: ZenKbSearchResponse,
    bindings: &ZenKbBindingStore,
    now: OffsetDateTime,
    namespace: &str,
) -> Result<KnowledgeSearchResult> {
    response.validate()?;
    if response.status == ZenKbSearchStatus::Degraded && !config.allow_degraded {
        return Err(failure(KnowledgeBackendFailureKind::IndexNotReady));
    }
    let candidate_count = response.hits.len();
    let mut prepared = Vec::new();
    let mut truncated = response.truncated;
    for hit in response.hits {
        if hit.citation.instance_id != config.expected_instance_id
            || !config.collection_ids.contains(&hit.collection_id)
            || hit.collection_id.is_nil()
            || hit.document_id.is_nil()
            || hit.revision_id.is_nil()
            || hit.chunk_id.is_nil()
            || hit.chunk_set_id.is_nil()
        {
            return Err(failure(KnowledgeBackendFailureKind::InvalidResponse));
        }
        let reference = reference_from_hit(config, &hit)
            .map_err(|_| failure(KnowledgeBackendFailureKind::InvalidResponse))?;
        let (title, title_truncated) = truncate_utf8(&hit.title, 512);
        // Domain excerpts are single-line display text; the full evidence hash remains unchanged.
        let display_text = hit.text.replace(['\r', '\n', '\t'], " ");
        let (excerpt, excerpt_truncated) = truncate_utf8(&display_text, 16384);
        let mut metadata = vec![
            (
                "instance_id".to_owned(),
                hit.citation.instance_id.to_string(),
            ),
            ("revision_id".into(), hit.revision_id.to_string()),
            ("ranking_method".into(), hit.ranking_method.as_str().into()),
            ("title_truncated".into(), title_truncated.to_string()),
            (
                "excerpt_truncated".into(),
                (excerpt_truncated || hit.truncated).to_string(),
            ),
        ];
        if hit.locator.generated_description {
            metadata.push(("generated_description".into(), "true".into()));
        }
        if let Some(identity) = &hit.reranker {
            if let serde_json::Value::Object(fields) = serde_json::to_value(identity)? {
                for (key, value) in fields {
                    if !value.is_null() {
                        let value = value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string());
                        metadata.push((format!("reranker_{key}"), value));
                    }
                }
            }
        }
        for (key, score) in [
            ("rerank_score", hit.rerank_score),
            ("semantic_score", hit.semantic_score),
            ("lexical_score", hit.lexical_score),
            ("fusion_score", hit.fusion_score),
        ] {
            if let Some(score) = score {
                metadata.push((key.into(), score.to_string()));
            }
        }
        let mapped = KnowledgeHit {
            citation: KnowledgeCitation {
                reference: reference.clone(),
                title: KnowledgeTitle::new(title)
                    .map_err(|_| failure(KnowledgeBackendFailureKind::InvalidResponse))?,
            },
            excerpt: KnowledgeExcerpt::new(excerpt)
                .map_err(|_| failure(KnowledgeBackendFailureKind::InvalidResponse))?,
            relevance: KnowledgeRelevance::new(hit.rank, None)?,
            freshness: KnowledgeFreshness { updated_at: None },
            metadata: KnowledgeMetadata::try_from_iter(metadata)?,
        };
        truncated |= title_truncated || excerpt_truncated || hit.truncated;
        let binding = ZenKbBinding {
            reference,
            citation: hit.citation,
            chunk_set_id: hit.chunk_set_id,
            expires_at: now + Duration::minutes(15),
        };
        prepared.push((mapped, binding));
    }
    let (state, reason_code) = match response.status {
        ZenKbSearchStatus::Ok => (
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
        ),
        ZenKbSearchStatus::NoMatch => (
            KnowledgeSearchState::ZeroMatch,
            KnowledgeReasonCode::SearchZeroMatch,
        ),
        ZenKbSearchStatus::Degraded => (
            KnowledgeSearchState::Degraded,
            KnowledgeReasonCode::SearchDegraded,
        ),
    };
    if prepared.len() > config.max_result_count {
        prepared.truncate(config.max_result_count);
        truncated = true;
    }
    let mut result = KnowledgeSearchResult {
        hits: prepared.iter().map(|(hit, _)| hit.clone()).collect(),
        diagnostics: KnowledgeSearchDiagnostics {
            backend_request_id: KnowledgeBackendFailure::allowed_request_id(&response.request_id)
                .then(|| response.request_id.clone()),
            state,
            reason_code,
            message: None,
            candidate_count,
            returned_count: prepared.len(),
            truncated,
        },
    };
    loop {
        let bytes = serde_json::to_vec(&result)
            .map_err(|_| failure(KnowledgeBackendFailureKind::InvalidResponse))?
            .len();
        if bytes <= config.max_result_bytes {
            break;
        }
        if result.hits.pop().is_none() {
            return Err(failure(KnowledgeBackendFailureKind::ResponseLimit));
        }
        prepared.pop();
        result.diagnostics.returned_count = result.hits.len();
        result.diagnostics.truncated = true;
    }
    if candidate_count > 0 && result.hits.is_empty() {
        return Err(failure(KnowledgeBackendFailureKind::ResponseLimit));
    }
    let result = KnowledgeSearchResult::new(result.hits, result.diagnostics)
        .map_err(|_| failure(KnowledgeBackendFailureKind::InvalidResponse))?;
    bindings.remember_batch_scoped(
        namespace,
        prepared
            .into_iter()
            .map(|(hit, binding)| (hit.citation.reference, binding))
            .collect(),
        now,
    )?;
    Ok(result)
}

pub(crate) fn validate_resolved(
    reference: &KnowledgeReference,
    binding: &ZenKbBinding,
    response: super::ZenKbResolveResponse,
) -> Result<KnowledgeDocument> {
    use sha2::{Digest, Sha256};
    if response.truncated || response.text.len() > 65536 {
        return Err(failure(KnowledgeBackendFailureKind::ResponseLimit));
    }
    let changed = || anyhow::Error::from(KnowledgeFetchError::ResourceChanged);
    if reference != &binding.reference
        || response.validate().is_err()
        || response.citation != binding.citation
        || response.chunk_set_id != binding.chunk_set_id
        || response.text.is_empty()
        || !response.neighbors.is_empty()
        || response.locator.end_char - response.locator.start_char
            != response.text.chars().count() as u64
        || format!("{:x}", Sha256::digest(response.text.as_bytes())) != binding.citation.text_hash
    {
        return Err(changed());
    }
    Ok(KnowledgeDocument {
        citation: KnowledgeCitation {
            reference: reference.clone(),
            title: KnowledgeTitle::new(response.document_id.to_string())?,
        },
        content: KnowledgeDocumentContent::new(response.text).map_err(|_| changed())?,
        content_type: Some(KnowledgeContentType::new("text/plain; charset=utf-8")?),
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::try_from_iter({
            let mut fields = vec![("superseded", response.superseded.to_string())];
            if response.locator.generated_description {
                fields.push(("generated_description", "true".to_owned()));
            }
            if KnowledgeBackendFailure::allowed_request_id(&response.request_id) {
                fields.push(("backend_request_id", response.request_id));
            }
            fields
        })?,
    })
}
