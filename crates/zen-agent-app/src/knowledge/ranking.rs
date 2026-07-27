use std::collections::{BTreeMap, BTreeSet};

use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeContentDigest, KnowledgeDocumentId,
    KnowledgeHit, KnowledgeReasonCode, KnowledgeSourceId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KnowledgeTrustTier {
    Unverified,
    Reviewed,
    Trusted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeHitPolicyDecision {
    Allow { trust_tier: KnowledgeTrustTier },
    Block { reason_code: KnowledgeReasonCode },
}

pub trait KnowledgeHitPolicy: Send + Sync {
    fn evaluate(
        &self,
        descriptor: &KnowledgeBackendDescriptor,
        hit: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision;
}

pub(crate) struct KnowledgeCandidate {
    pub descriptor: KnowledgeBackendDescriptor,
    pub hit: KnowledgeHit,
}

pub(crate) struct KnowledgeSelectionOutcome {
    pub hits: Vec<KnowledgeHit>,
    pub candidate_count: usize,
    pub deduplicated_count: usize,
    pub selected_counts: BTreeMap<KnowledgeBackendId, usize>,
    pub blocked: Vec<(KnowledgeBackendId, KnowledgeReasonCode)>,
    pub truncated: bool,
}

pub(crate) fn select_knowledge_candidates(
    candidates: Vec<KnowledgeCandidate>,
    policy: &dyn KnowledgeHitPolicy,
    ranking_at: OffsetDateTime,
    top_k: usize,
    token_budget: usize,
) -> KnowledgeSelectionOutcome {
    let candidate_count = candidates.len();
    let mut blocked = Vec::new();
    let mut allowed = candidates
        .into_iter()
        .filter_map(
            |candidate| match policy.evaluate(&candidate.descriptor, &candidate.hit) {
                KnowledgeHitPolicyDecision::Allow { trust_tier } => Some((candidate, trust_tier)),
                KnowledgeHitPolicyDecision::Block { reason_code } => {
                    blocked.push((candidate.descriptor.backend_id, reason_code));
                    None
                }
            },
        )
        .collect::<Vec<_>>();
    allowed.sort_by(|(left, left_trust), (right, right_trust)| {
        left.hit
            .relevance
            .backend_rank
            .cmp(&right.hit.relevance.backend_rank)
            .then_with(|| right_trust.cmp(left_trust))
            .then_with(|| match_rank(&left.hit).cmp(&match_rank(&right.hit)))
            .then_with(|| {
                freshness_rank(&left.hit, ranking_at).cmp(&freshness_rank(&right.hit, ranking_at))
            })
            .then_with(|| left.descriptor.backend_id.cmp(&right.descriptor.backend_id))
            .then_with(|| {
                left.hit
                    .citation
                    .reference
                    .source_id
                    .cmp(&right.hit.citation.reference.source_id)
            })
            .then_with(|| {
                left.hit
                    .citation
                    .reference
                    .document_id
                    .cmp(&right.hit.citation.reference.document_id)
            })
            .then_with(|| {
                left.hit
                    .citation
                    .reference
                    .chunk_id
                    .cmp(&right.hit.citation.reference.chunk_id)
            })
    });

    let allowed_count = allowed.len();
    let mut seen_uris = BTreeSet::new();
    let mut seen_identities =
        BTreeSet::<(KnowledgeBackendId, KnowledgeSourceId, KnowledgeDocumentId)>::new();
    let mut seen_digests = BTreeSet::<KnowledgeContentDigest>::new();
    let mut unique = Vec::with_capacity(allowed_count);
    for candidate in allowed {
        let reference = &candidate.0.hit.citation.reference;
        let uri = reference
            .uri
            .as_ref()
            .map(|value| canonical_uri(value.as_str()));
        let identity = (
            reference.backend_id.clone(),
            reference.source_id.clone(),
            reference.document_id.clone(),
        );
        let digest = reference.content_digest.clone();
        let duplicate = uri.as_ref().is_some_and(|value| seen_uris.contains(value))
            || seen_identities.contains(&identity)
            || digest
                .as_ref()
                .is_some_and(|value| seen_digests.contains(value));
        if duplicate {
            continue;
        }
        if let Some(uri) = uri {
            seen_uris.insert(uri);
        }
        seen_identities.insert(identity);
        if let Some(digest) = digest {
            seen_digests.insert(digest);
        }
        unique.push(candidate);
    }

    let deduplicated_count = allowed_count.saturating_sub(unique.len());
    let unique_count = unique.len();
    let mut used_tokens = 0usize;
    let mut hits = Vec::new();
    let mut selected_counts = BTreeMap::new();
    for (candidate, _) in unique {
        if hits.len() >= top_k {
            break;
        }
        let tokens = estimated_tokens(&candidate.hit);
        if used_tokens.saturating_add(tokens) > token_budget {
            continue;
        }
        used_tokens += tokens;
        *selected_counts
            .entry(candidate.descriptor.backend_id)
            .or_default() += 1;
        hits.push(candidate.hit);
    }
    let truncated = !blocked.is_empty() || deduplicated_count > 0 || hits.len() < unique_count;
    KnowledgeSelectionOutcome {
        hits,
        candidate_count,
        deduplicated_count,
        selected_counts,
        blocked,
        truncated,
    }
}

fn match_rank(hit: &KnowledgeHit) -> u8 {
    match hit.metadata.as_map().get("match_kind").map(String::as_str) {
        Some("exact") => 0,
        Some("keyword") => 1,
        _ => 2,
    }
}

fn freshness_rank(hit: &KnowledgeHit, ranking_at: OffsetDateTime) -> u8 {
    let Some(updated_at) = hit.freshness.updated_at else {
        return 2;
    };
    let age = ranking_at - updated_at;
    if age <= Duration::days(30) {
        0
    } else if age <= Duration::days(365) {
        1
    } else {
        2
    }
}

fn canonical_uri(uri: &str) -> String {
    let without_fragment = uri.split('#').next().unwrap_or(uri);
    let Some((scheme, remainder)) = without_fragment.split_once("://") else {
        return strip_one_non_root_trailing_slash(without_fragment).to_owned();
    };
    let (host, path) = remainder
        .split_once('/')
        .map_or((remainder, None), |(host, path)| (host, Some(path)));
    let mut canonical = format!(
        "{}://{}",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase()
    );
    if let Some(path) = path {
        canonical.push('/');
        canonical.push_str(path);
    }
    strip_one_non_root_trailing_slash(&canonical).to_owned()
}

fn strip_one_non_root_trailing_slash(value: &str) -> &str {
    if !value.ends_with('/') {
        return value;
    }
    let is_root = value
        .split_once("://")
        .is_some_and(|(_, remainder)| remainder.matches('/').count() == 1);
    if is_root {
        value
    } else {
        &value[..value.len() - 1]
    }
}

fn estimated_tokens(hit: &KnowledgeHit) -> usize {
    let reference = &hit.citation.reference;
    let characters = hit.citation.title.as_str().chars().count()
        + hit.excerpt.as_str().chars().count()
        + reference
            .uri
            .as_ref()
            .map_or(0, |uri| uri.as_str().chars().count())
        + hit
            .metadata
            .as_map()
            .iter()
            .map(|(key, value)| key.chars().count() + value.chars().count())
            .sum::<usize>();
    characters.div_ceil(4).max(1)
}
