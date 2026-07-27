use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeCitation, KnowledgeFreshness, KnowledgeHit,
    KnowledgeMetadata, KnowledgeQuery, KnowledgeReference, KnowledgeRelevance,
};

use super::filesystem_scan::FilesystemChunk;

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
    let query_text = query.text.as_str().to_lowercase();
    chunks.retain(|chunk| {
        (query.source_ids.is_empty() || query.source_ids.contains(&chunk.source_id))
            && (chunk.title.as_str().to_lowercase().contains(&query_text)
                || chunk.excerpt.as_str().to_lowercase().contains(&query_text))
    });
    chunks.sort_by(|left, right| {
        left.relative_path
            .cmp(&right.relative_path)
            .then(left.chunk_ordinal.cmp(&right.chunk_ordinal))
    });
    let candidate_count = chunks.len();
    let truncated = candidate_count > query.top_k;
    let hits = chunks
        .into_iter()
        .take(query.top_k)
        .enumerate()
        .map(|(index, chunk)| KnowledgeHit {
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
