use std::collections::BTreeMap;

use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeHit, KnowledgeReasonCode,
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

pub(crate) fn select_knowledge_candidates(
    candidates: Vec<KnowledgeCandidate>,
    policy: &dyn KnowledgeHitPolicy,
    _ranking_at: OffsetDateTime,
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
    let mut used_tokens = 0usize;
    let mut hits = Vec::new();
    let mut selected_counts = BTreeMap::new();
    for (candidate, _) in allowed {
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
    let truncated = !blocked.is_empty() || hits.len() < allowed_count;
    KnowledgeSelectionOutcome {
        hits,
        candidate_count,
        deduplicated_count: 0,
        selected_counts,
        blocked,
        truncated,
    }
}
