use std::collections::{BTreeMap, BTreeSet};

use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeCandidateIdentity, KnowledgeDedupKey,
    KnowledgeHit, KnowledgeReasonCode, KnowledgeSearchState, RecallDecisionReason,
    RecallFusionReasonCount,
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
    /// Fetch has no search excerpt. Implementations must explicitly authorize references.
    fn authorize_reference(
        &self,
        _descriptor: &KnowledgeBackendDescriptor,
        _reference: &zen_agent_domain::KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Block {
            reason_code: KnowledgeReasonCode::BackendTrustBlocked,
        }
    }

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

#[derive(Clone, Copy)]
pub(super) enum SelectionMode {
    Manual,
    Prompt { score_threshold: Option<f64> },
}

impl SelectionMode {
    // Do not reserve the shared budget for evidence the prompt's existing
    // score filter will discard. Unscored hits remain eligible.
    fn reserves_slot(self, candidate: &KnowledgeCandidate) -> bool {
        let Self::Prompt { score_threshold } = self else {
            return false;
        };
        candidate.descriptor.policy.required
            && match (score_threshold, candidate.hit.relevance.score_millis) {
                (Some(threshold), Some(score)) if threshold.is_finite() => {
                    f64::from(score) / 1000.0 >= threshold
                }
                _ => true,
            }
    }
}

pub(crate) struct KnowledgeSelectionOutcome {
    pub hits: Vec<KnowledgeHit>,
    pub candidate_count: usize,
    pub deduplicated_count: usize,
    pub selected_counts: BTreeMap<KnowledgeBackendId, usize>,
    pub blocked: Vec<(KnowledgeBackendId, KnowledgeReasonCode)>,
    pub unmet_required: BTreeMap<KnowledgeBackendId, (KnowledgeSearchState, KnowledgeReasonCode)>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeIdentitySelection {
    pub hits: Vec<KnowledgeHit>,
    pub reason_counts: Vec<RecallFusionReasonCount>,
}

pub fn normalize_knowledge_hits(hits: Vec<KnowledgeHit>) -> KnowledgeIdentitySelection {
    let (hits, reason_counts) = normalize_knowledge_items(hits, |hit| hit, |_| false);
    KnowledgeIdentitySelection {
        hits,
        reason_counts,
    }
}

pub(crate) fn select_knowledge_candidates(
    candidates: Vec<KnowledgeCandidate>,
    policy: &dyn KnowledgeHitPolicy,
    mode: SelectionMode,
    top_k: usize,
    token_budget: usize,
) -> KnowledgeSelectionOutcome {
    let candidate_count = candidates.len();
    let mut blocked = Vec::new();
    let mut unmet_required = BTreeMap::new();
    let required = |candidate: &KnowledgeCandidate| mode.reserves_slot(candidate);
    let allowed = candidates
        .into_iter()
        .filter_map(
            |candidate| match policy.evaluate(&candidate.descriptor, &candidate.hit) {
                KnowledgeHitPolicyDecision::Allow { .. } => {
                    if required(&candidate) {
                        unmet_required.insert(
                            candidate.descriptor.backend_id.clone(),
                            (
                                KnowledgeSearchState::Degraded,
                                KnowledgeReasonCode::SearchDegraded,
                            ),
                        );
                    }
                    Some(candidate)
                }
                KnowledgeHitPolicyDecision::Block { reason_code } => {
                    // Only a policy-allowed hit that clears the same threshold
                    // can supersede a denial, regardless of response order.
                    if required(&candidate) {
                        unmet_required
                            .entry(candidate.descriptor.backend_id.clone())
                            .or_insert((KnowledgeSearchState::Blocked, reason_code));
                    }
                    blocked.push((candidate.descriptor.backend_id, reason_code));
                    None
                }
            },
        )
        .collect::<Vec<_>>();
    let allowed_count = allowed.len();
    let (mut unique, _) = normalize_knowledge_items(allowed, |candidate| &candidate.hit, required);

    // Give each required source one turn before spending the shared budget
    // on further hits from the same source. Preserve rank within both groups.
    if unmet_required.len() > 1 {
        let mut seen = BTreeSet::new();
        let (mut first, rest): (Vec<_>, Vec<_>) = unique.into_iter().partition(|candidate| {
            required(candidate) && seen.insert(candidate.descriptor.backend_id.clone())
        });
        first.extend(rest);
        unique = first;
    }

    let deduplicated_count = allowed_count.saturating_sub(unique.len());
    let unique_count = unique.len();
    let mut used_tokens = 0usize;
    let mut hits = Vec::new();
    let mut selected_counts = BTreeMap::new();
    for candidate in unique {
        if hits.len() >= top_k && unmet_required.is_empty() {
            break;
        }
        // A lower-scoring hit from the same backend cannot stand in for
        // eligible evidence denied by policy, identity checks or the budget.
        if unmet_required.contains_key(&candidate.descriptor.backend_id) && !required(&candidate) {
            continue;
        }
        let tokens = estimated_tokens(&candidate.hit);
        if hits.len() >= top_k || used_tokens.saturating_add(tokens) > token_budget {
            if let Some((_, reason)) = unmet_required.get_mut(&candidate.descriptor.backend_id) {
                *reason = KnowledgeReasonCode::BackendResponseLimitExceeded;
            }
            continue;
        }
        used_tokens += tokens;
        unmet_required.remove(&candidate.descriptor.backend_id);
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
        unmet_required,
        truncated,
    }
}

fn normalize_knowledge_items<T>(
    mut items: Vec<T>,
    hit_of: impl Fn(&T) -> &KnowledgeHit,
    required: impl Fn(&T) -> bool,
) -> (Vec<T>, Vec<RecallFusionReasonCount>) {
    let mut counts = [0_u32; RecallDecisionReason::ALL.len()];
    items.retain(|item| {
        let relevance = &hit_of(item).relevance;
        let valid =
            relevance.backend_rank > 0 && relevance.score_millis.is_none_or(|score| score <= 1_000);
        if !valid {
            increment_reason(&mut counts, RecallDecisionReason::InvalidChannelScore);
        }
        valid
    });
    // Choose a required representative for an alias without changing which
    // identities conflict or which references share a deduplication key.
    items.sort_by(|left, right| {
        required(right)
            .cmp(&required(left))
            .then_with(|| knowledge_hit_order(hit_of(left), hit_of(right)))
    });

    let mut digests_by_identity = BTreeMap::<KnowledgeCandidateIdentity, BTreeSet<_>>::new();
    for item in &items {
        let reference = &hit_of(item).citation.reference;
        if let Some(digest) = reference.content_digest.clone() {
            digests_by_identity
                .entry(KnowledgeCandidateIdentity::from_reference(reference))
                .or_default()
                .insert(digest);
        }
    }
    let conflicts = digests_by_identity
        .into_iter()
        .filter_map(|(identity, digests)| (digests.len() > 1).then_some(identity))
        .collect::<BTreeSet<_>>();

    let mut seen = BTreeMap::<KnowledgeDedupKey, KnowledgeCandidateIdentity>::new();
    let mut unique = Vec::with_capacity(items.len());
    for item in items {
        let reference = &hit_of(&item).citation.reference;
        let identity = KnowledgeCandidateIdentity::from_reference(reference);
        if conflicts.contains(&identity) {
            increment_reason(&mut counts, RecallDecisionReason::KnowledgeIdentityConflict);
            continue;
        }
        let key = if let Some(digest) = reference.content_digest.clone() {
            KnowledgeDedupKey::ContentDigest(digest)
        } else if let Some(uri) = reference.uri.as_ref() {
            KnowledgeDedupKey::CanonicalUri(canonical_uri(uri.as_str()))
        } else {
            KnowledgeDedupKey::StableTuple(identity.clone())
        };
        if let Some(representative) = seen.get(&key) {
            let reason = if matches!(key, KnowledgeDedupKey::ContentDigest(_))
                && representative != &identity
            {
                RecallDecisionReason::KnowledgeContentAlias
            } else {
                RecallDecisionReason::DuplicateMerged
            };
            increment_reason(&mut counts, reason);
            continue;
        }
        seen.insert(key, identity);
        unique.push(item);
    }

    (
        unique,
        RecallDecisionReason::ALL
            .into_iter()
            .zip(counts)
            .map(|(reason, count)| RecallFusionReasonCount { reason, count })
            .collect(),
    )
}

fn knowledge_hit_order(left: &KnowledgeHit, right: &KnowledgeHit) -> std::cmp::Ordering {
    right
        .relevance
        .score_millis
        .cmp(&left.relevance.score_millis)
        .then_with(|| {
            left.relevance
                .backend_rank
                .cmp(&right.relevance.backend_rank)
        })
        .then_with(|| {
            KnowledgeCandidateIdentity::from_reference(&left.citation.reference).cmp(
                &KnowledgeCandidateIdentity::from_reference(&right.citation.reference),
            )
        })
}

fn canonical_uri(uri: &str) -> String {
    let suffix_at = uri
        .char_indices()
        .find_map(|(index, ch)| matches!(ch, '?' | '#').then_some(index))
        .unwrap_or(uri.len());
    let (base, suffix) = uri.split_at(suffix_at);
    let Some((scheme, remainder)) = base.split_once("://") else {
        return format!("{}{suffix}", strip_one_non_root_trailing_slash(base));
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
    format!("{}{suffix}", strip_one_non_root_trailing_slash(&canonical))
}

fn increment_reason(
    counts: &mut [u32; RecallDecisionReason::ALL.len()],
    reason: RecallDecisionReason,
) {
    let index = RecallDecisionReason::ALL
        .iter()
        .position(|candidate| *candidate == reason)
        .expect("all knowledge selection reasons have a stable counter");
    counts[index] = counts[index].saturating_add(1);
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
