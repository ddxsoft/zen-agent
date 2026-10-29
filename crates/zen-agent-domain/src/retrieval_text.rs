//! Versioned lexical boundaries shared by local retrieval adapters.
pub const RETRIEVAL_LEXICAL_REVISION: u16 = 2;

pub fn normalize_retrieval_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| {
            let folded = match c as u32 {
                0xff01..=0xff5e => char::from_u32(c as u32 - 0xfee0).unwrap(),
                0x3000 => ' ',
                _ => c,
            };
            folded.to_ascii_lowercase()
        })
        .collect()
}

pub fn is_retrieval_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff |
        0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x323af)
}

/// Full CJK runs and complete words/identifiers, retaining query order.
pub fn retrieval_fragments(text: &str) -> Vec<String> {
    let text = normalize_retrieval_text(text);
    let mut result = Vec::new();
    let mut buffer = String::new();
    let mut previous = 0;
    for c in text.chars().chain(std::iter::once(' ')) {
        let kind = if is_retrieval_cjk(c) {
            1
        } else if c.is_alphanumeric() || matches!(c, '_' | '-') {
            2
        } else {
            0
        };
        if kind != previous || kind == 0 {
            if !buffer.is_empty() {
                result.push(std::mem::take(&mut buffer));
            }
            previous = kind;
        }
        if kind != 0 {
            buffer.push(c);
        }
    }
    result.retain(|part| part.chars().any(char::is_alphanumeric));
    result
}

pub fn retrieval_terms(text: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    for fragment in retrieval_fragments(text) {
        if fragment.chars().all(is_retrieval_cjk) {
            let chars: Vec<_> = fragment.chars().collect();
            for c in &chars {
                seen.insert(c.to_string());
            }
            for pair in chars.windows(2) {
                seen.insert(pair.iter().collect::<String>());
            }
        } else {
            seen.insert(fragment);
        }
    }
    seen.into_iter().collect()
}

pub fn literal_fts_query(text: &str) -> Option<String> {
    let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let groups: Vec<_> = retrieval_fragments(text)
        .into_iter()
        .map(|part| {
            let chars: Vec<_> = part.chars().collect();
            if chars.len() > 2 && chars.iter().all(|c| is_retrieval_cjk(*c)) {
                format!(
                    "({})",
                    chars
                        .windows(2)
                        .map(|pair| quote(&pair.iter().collect::<String>()))
                        .collect::<Vec<_>>()
                        .join(" AND ")
                )
            } else {
                quote(&part)
            }
        })
        .collect();
    (!groups.is_empty()).then(|| groups.join(" OR "))
}

/// Lexical recall uses OR across fragments, but each matched fragment must be
/// contiguous CJK or a complete identifier. It does not require every word in
/// a natural-language question to occur in the source.
pub fn matches_literal_constraints(document: &str, query: &str) -> bool {
    let document = normalize_retrieval_text(document);
    let words = retrieval_fragments(&document);
    retrieval_fragments(query).iter().any(|fragment| {
        if fragment.chars().all(is_retrieval_cjk) {
            document.contains(fragment)
        } else {
            words.contains(fragment)
        }
    })
}
