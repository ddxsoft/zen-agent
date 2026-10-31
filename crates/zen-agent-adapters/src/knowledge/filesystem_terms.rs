use zen_agent_domain::{
    is_retrieval_cjk, normalize_retrieval_text, retrieval_fragments, retrieval_query_fragments,
};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Term {
    Han(String),
    Word(String),
}

pub(super) struct QueryTerms {
    terms: Vec<Term>,
}

impl QueryTerms {
    pub(super) fn parse(query: &str) -> Self {
        let mut terms: Vec<_> = retrieval_query_fragments(query)
            .into_iter()
            .map(|word| {
                if word.chars().all(is_retrieval_cjk) {
                    Term::Han(word)
                } else {
                    Term::Word(word)
                }
            })
            .collect();
        terms.sort();
        terms.dedup();
        Self { terms }
    }

    pub(super) fn counts(&self, title: &str, body: &str) -> (usize, usize) {
        let title = normalize_retrieval_text(title);
        let body = normalize_retrieval_text(body);
        let tokens: Vec<_> = retrieval_fragments(&title)
            .into_iter()
            .chain(retrieval_fragments(&body))
            .collect();
        self.terms.iter().fold((0, 0), |(distinct, total), term| {
            let count = match term {
                Term::Han(word) => {
                    title.match_indices(word).count() + body.match_indices(word).count()
                }
                Term::Word(word) => tokens.iter().filter(|token| *token == word).count(),
            };
            (distinct + usize::from(count > 0), total + count)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::QueryTerms;

    #[test]
    fn continuous_han_matches_inside_sentences_but_not_separated_characters() {
        let terms = QueryTerms::parse("知识库");
        assert_eq!(terms.counts("说明", "知识库支持检索。"), (1, 1));
        assert_eq!(terms.counts("说明", "知识……库"), (0, 0));
        assert_eq!(terms.counts("说明", "知识 库"), (0, 0));
    }

    #[test]
    fn full_width_punctuation_delimits_query_terms() {
        assert_eq!(
            QueryTerms::parse("知识库，检索！引用。")
                .counts("知识库说明", "检索与引用追踪；知识库支持检索。"),
            (3, 5)
        );
    }

    #[test]
    fn adjacent_and_spaced_scripts_have_the_same_terms() {
        for query in ["Rust知识库", "Rust 知识库", "RUST，知识库"] {
            assert_eq!(
                QueryTerms::parse(query).counts("说明", "rust知识库支持检索"),
                (2, 2)
            );
        }
    }

    #[test]
    fn mixed_ascii_terms_require_whole_words() {
        let terms = QueryTerms::parse("Rust agent 知识库");
        assert_eq!(terms.counts("", "rusty trust agents 知识库"), (1, 1));
        assert_eq!(terms.counts("", "rust知识库，agent！"), (3, 3));
        assert_eq!(
            QueryTerms::parse("zen-agent foo_bar 知识库").counts("", "zen-agent知识库，foo_bar！"),
            (3, 3)
        );
    }

    #[test]
    fn repeated_terms_do_not_inflate_distinct_count() {
        assert_eq!(
            QueryTerms::parse("知识库 知识库 RUST rust").counts("知识库说明", "rust知识库与知识库"),
            (2, 4)
        );
        assert_eq!(QueryTerms::parse("哈哈").counts("", "哈哈哈"), (1, 1));
    }

    #[test]
    fn no_han_queries_share_word_boundaries_with_memory() {
        assert_eq!(
            QueryTerms::parse("agent").counts("", "agents agent,"),
            (1, 1)
        );
        assert_eq!(
            QueryTerms::parse("agent,").counts("", "agent, agent"),
            (1, 2)
        );
        assert_eq!(
            QueryTerms::parse("ALPHA beta alpha").counts("alpha", "beta\talpha"),
            (2, 3)
        );
        assert_eq!(QueryTerms::parse("café").counts("", "cafés café"), (1, 1));
        assert_eq!(QueryTerms::parse(" ").counts("", ""), (0, 0));
    }

    #[test]
    fn supplementary_han_is_a_continuous_term() {
        assert_eq!(
            QueryTerms::parse("𠀀知识库").counts("", "𠀀知识库支持检索"),
            (1, 1)
        );
        assert_eq!(
            QueryTerms::parse("𠀀知识库").counts("", "𠀀 知识库"),
            (0, 0)
        );
    }
}
