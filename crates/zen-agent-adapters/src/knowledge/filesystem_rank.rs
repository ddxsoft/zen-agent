use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeCitation, KnowledgeFreshness, KnowledgeHit,
    KnowledgeMetadata, KnowledgeQuery, KnowledgeReference, KnowledgeRelevance,
};

use super::filesystem_scan::FilesystemChunk;

struct FilesystemRankKey {
    title_exact: bool,
    body_exact: bool,
    distinct_terms: usize,
    total_occurrences: usize,
    relative_path: String,
    chunk_ordinal: usize,
}

pub(super) struct FilesystemRankedSearch {
    pub hits: Vec<KnowledgeHit>,
    pub candidate_count: usize,
    pub truncated: bool,
}

pub(super) fn rank_filesystem_chunks(
    descriptor: &KnowledgeBackendDescriptor,
    mut chunks: Vec<FilesystemChunk>,
    query: &KnowledgeQuery,
) -> FilesystemRankedSearch {
    let query_text = query.text.as_str().trim().to_lowercase();
    let mut terms = query_text
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    terms.sort();
    terms.dedup();
    let mut candidates = chunks
        .drain(..)
        .filter(|chunk| query.source_ids.is_empty() || query.source_ids.contains(&chunk.source_id))
        .filter_map(|chunk| {
            let title = chunk.title.as_str().trim().to_lowercase();
            let body = chunk.excerpt.as_str().trim().to_lowercase();
            let searchable_tokens = title
                .split_whitespace()
                .chain(body.split_whitespace())
                .collect::<Vec<_>>();
            let distinct_terms = terms
                .iter()
                .filter(|term| searchable_tokens.iter().any(|token| token == term))
                .count();
            if distinct_terms == 0 {
                return None;
            }
            let total_occurrences = terms
                .iter()
                .map(|term| {
                    searchable_tokens
                        .iter()
                        .filter(|token| **token == term)
                        .count()
                })
                .sum();
            let key = FilesystemRankKey {
                title_exact: title == query_text,
                body_exact: body == query_text,
                distinct_terms,
                total_occurrences,
                relative_path: chunk.relative_path.clone(),
                chunk_ordinal: chunk.chunk_ordinal,
            };
            Some((key, chunk))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|(left, _), (right, _)| {
        right
            .title_exact
            .cmp(&left.title_exact)
            .then(right.body_exact.cmp(&left.body_exact))
            .then(right.distinct_terms.cmp(&left.distinct_terms))
            .then(right.total_occurrences.cmp(&left.total_occurrences))
            .then(left.relative_path.cmp(&right.relative_path))
            .then(left.chunk_ordinal.cmp(&right.chunk_ordinal))
    });
    let candidate_count = candidates.len();
    let truncated = candidate_count > query.top_k;
    let hits = candidates
        .into_iter()
        .take(query.top_k)
        .enumerate()
        .map(|(index, (_, chunk))| KnowledgeHit {
            citation: KnowledgeCitation {
                reference: KnowledgeReference {
                    backend_id: descriptor.backend_id.clone(),
                    source_id: chunk.source_id,
                    document_id: chunk.document_id,
                    chunk_id: Some(chunk.chunk_id),
                    uri: Some(chunk.uri),
                    content_digest: Some(chunk.digest),
                },
                title: chunk.title,
            },
            excerpt: chunk.excerpt,
            relevance: KnowledgeRelevance::new((index + 1) as u32, None)
                .expect("bounded rank is valid"),
            freshness: KnowledgeFreshness {
                updated_at: chunk.updated_at,
            },
            metadata: KnowledgeMetadata::try_from_iter([("relative_path", chunk.relative_path)])
                .expect("bounded relative path metadata"),
        })
        .collect();
    FilesystemRankedSearch {
        hits,
        candidate_count,
        truncated,
    }
}
