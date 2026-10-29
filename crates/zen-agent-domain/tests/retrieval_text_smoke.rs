use zen_agent_domain::*;

#[test]
fn literal_boundaries_and_cjk() {
    assert!(matches_literal_constraints("Rust 知识库", "rust知识库"));
    assert!(!matches_literal_constraints("trust", "rust"));
    assert!(!matches_literal_constraints("知 识", "知识"));
    assert!(matches_literal_constraints(
        "检查 source_digest",
        "source_digest"
    ));
    assert!(!matches_literal_constraints(
        "source_digests",
        "source_digest"
    ));
    assert!(literal_fts_query("\" *").is_none());
}

#[test]
fn normalization_preserves_identifiers_and_unicode() {
    assert_eq!(
        normalize_retrieval_text("ＲＵＳＴ\r\nＡ_Ｂ-Ｃ！繁體🙂"),
        "rust\na_b-c!繁體🙂"
    );
    assert_eq!(
        retrieval_fragments("Rust知识库，source_digest"),
        vec!["rust", "知识库", "source_digest"]
    );
    let terms = retrieval_terms("𠀀知识库 Rust rust");
    for expected in ["𠀀知", "知识", "识库", "库", "rust"] {
        assert!(terms.contains(&expected.to_owned()));
    }
    assert_eq!(terms.iter().filter(|v| *v == "rust").count(), 1);
    assert!(matches_literal_constraints("cafés café", "café"));
    assert!(!matches_literal_constraints("", ""));
}

#[test]
fn fts_input_is_generated_from_literals_not_operators() {
    assert_eq!(
        literal_fts_query("Rust 知识库"),
        Some("\"rust\" OR (\"知识\" AND \"识库\")".into())
    );
    assert_eq!(literal_fts_query("\" OR *"), Some("\"or\"".into()));
    assert_eq!(literal_fts_query("库"), Some("\"库\"".into()));
    assert_eq!(
        literal_fts_query("source_digest"),
        Some("\"source_digest\"".into())
    );
}
