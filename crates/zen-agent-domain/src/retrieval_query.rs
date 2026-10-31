//! Query-only projection over the existing lexical index. Index terms stay at
//! revision 2; strict keyword and memory-recall contracts remain unchanged.
use crate::{is_retrieval_cjk, literal_fts_query, normalize_retrieval_text, retrieval_fragments};
use std::collections::BTreeSet;

pub const RETRIEVAL_QUERY_REVISION: u16 = 1;

/// Preserve literal fragments, adding contiguous bigrams of long CJK runs only
/// when a query is recognizably a question. Short phrases and identifiers keep
/// their original boundaries; no source IDs, synonyms or single-character fuzz.
pub fn retrieval_query_fragments(query: &str) -> Vec<String> {
    let normalized = normalize_retrieval_text(query);
    let fragments = retrieval_fragments(&normalized);
    let ending = normalized.trim_end();
    let question = ending.ends_with('?')
        || ending.ends_with('？')
        || ending
            .trim_end_matches(['。', '!', '！', '.'])
            .ends_with(['吗', '呢'])
        || [
            "什么", "为何", "怎么", "如何", "哪", "是否", "多少", "怎样", "何时", "谁", "为啥",
        ]
        .iter()
        .any(|marker| normalized.contains(marker));
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for fragment in fragments {
        if seen.insert(fragment.clone()) {
            result.push(fragment.clone());
        }
        if question && fragment.chars().all(is_retrieval_cjk) {
            let chars: Vec<_> = fragment.chars().collect();
            if chars.len() >= 4 {
                for pair in chars.windows(2) {
                    let term: String = pair.iter().collect();
                    if seen.insert(term.clone()) {
                        result.push(term);
                    }
                }
            }
        }
    }
    result
}

/// The existing literal generator quotes every fragment. Additional bigrams
/// are OR alternatives, never raw FTS syntax supplied by a caller.
pub fn retrieval_fts_query(query: &str) -> Option<String> {
    literal_fts_query(&retrieval_query_fragments(query).join(" "))
}

pub fn matches_retrieval_query(document: &str, query: &str) -> bool {
    let document = normalize_retrieval_text(document);
    let words = retrieval_fragments(&document);
    retrieval_query_fragments(query).iter().any(|fragment| {
        if fragment.chars().all(is_retrieval_cjk) {
            document.contains(fragment)
        } else {
            words.contains(fragment)
        }
    })
}
