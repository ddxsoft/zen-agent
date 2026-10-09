#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Term {
    Han(String),
    Word(String),
}

pub(super) struct QueryTerms {
    terms: Vec<Term>,
    mixed: bool,
}

fn is_han(character: char) -> bool {
    matches!(character as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF
    )
}

fn ascii_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
}

impl QueryTerms {
    pub(super) fn parse(query: &str) -> Self {
        let query = query.trim().to_lowercase();
        let mixed = query.chars().any(is_han);
        let mut terms = Vec::new();
        if !mixed {
            terms.extend(
                query
                    .split_whitespace()
                    .map(|word| Term::Word(word.to_owned())),
            );
        } else {
            let mut buffer = String::new();
            let mut kind = None;
            for character in query.chars().chain(std::iter::once(' ')) {
                let next = if is_han(character) {
                    Some(true)
                } else if ascii_word(character) {
                    Some(false)
                } else {
                    None
                };
                if next != kind || next.is_none() {
                    if !buffer.is_empty() {
                        let word = std::mem::take(&mut buffer);
                        terms.push(if kind == Some(true) {
                            Term::Han(word)
                        } else {
                            Term::Word(word)
                        });
                    }
                    kind = next;
                }
                if next.is_some() {
                    buffer.push(character);
                }
            }
        }
        terms.sort();
        terms.dedup();
        Self { terms, mixed }
    }

    /// Count in the title/body already lowercased by the ranker, reusing its
    /// normalization for exact matching and allocating word tokens only once.
    pub(super) fn counts(&self, title: &str, body: &str) -> (usize, usize) {
        let tokens = if self.terms.iter().any(|term| matches!(term, Term::Word(_))) {
            if self.mixed {
                title
                    .split(|character| !ascii_word(character))
                    .chain(body.split(|character| !ascii_word(character)))
                    .filter(|token| !token.is_empty())
                    .collect::<Vec<_>>()
            } else {
                title
                    .split_whitespace()
                    .chain(body.split_whitespace())
                    .collect::<Vec<_>>()
            }
        } else {
            Vec::new()
        };
        self.terms.iter().fold((0, 0), |(distinct, total), term| {
            let count = match term {
                Term::Han(word) => {
                    title.match_indices(word).count() + body.match_indices(word).count()
                }
                Term::Word(word) => tokens.iter().filter(|token| **token == word).count(),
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
    fn no_han_queries_keep_legacy_whitespace_and_punctuation_rules() {
        assert_eq!(
            QueryTerms::parse("agent").counts("", "agents agent,"),
            (0, 0)
        );
        assert_eq!(
            QueryTerms::parse("agent,").counts("", "agent, agent"),
            (1, 1)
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
