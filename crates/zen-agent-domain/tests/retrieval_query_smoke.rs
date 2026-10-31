use zen_agent_domain::*;

#[test]
fn natural_chinese_questions_recall_literal_bigrams_without_single_character_fuzz() {
    let question = "为什么要缩短数据库事务？";
    assert!(matches_retrieval_query(
        "为降低写锁占用，我们使用短事务更新数据库。",
        question
    ));
    assert!(!matches_retrieval_query("数 据 库 与 事 务", question));
    assert!(!matches_retrieval_query("数与事", question));
    assert!(matches_retrieval_query(
        "我们使用短事务更新数据库。",
        "数据库事务要采用哪种写法"
    ));
    assert!(matches_retrieval_query(
        "事务更新数据库",
        "transaction 为什么要缩短数据库事务"
    ));
    assert!(retrieval_fts_query(question)
        .unwrap()
        .contains("OR \"事务\""));
}

#[test]
fn precise_queries_keep_contiguous_phrases_identifiers_and_literal_operators() {
    for query in ["知识库", "𠀀知识库", "连续授权证据", "source_digest", "库"] {
        assert_eq!(retrieval_query_fragments(query), retrieval_fragments(query));
        assert_eq!(retrieval_fts_query(query), literal_fts_query(query));
    }
    assert!(!matches_retrieval_query("知识 库", "知识库"));
    assert!(!matches_retrieval_query("𠀀 知识库", "𠀀知识库"));
    assert!(!matches_retrieval_query(
        "other_source_digest",
        "source_digest"
    ));
    assert!(!matches_retrieval_query("source_digests", "source_digest"));
    assert_eq!(retrieval_fts_query("\" OR *"), literal_fts_query("\" OR *"));
    assert!(retrieval_fts_query("*** : ()").is_none());
    assert!(retrieval_query_fragments("🙂").is_empty());
}

#[test]
fn question_projection_is_normalized_deduplicated_and_preserves_short_keywords() {
    let terms = retrieval_query_fragments("ＲＵＳＴ 知识库，为何取消任务？为何取消任务？");
    assert!(terms.contains(&"rust".into()));
    assert!(terms.contains(&"取消".into()));
    assert_eq!(terms.iter().filter(|t| t.as_str() == "取消").count(), 1);
    assert!(terms.contains(&"知识库".into()));
    assert!(!terms.contains(&"知识".into()));
    assert!(!terms.contains(&"库".into()));
    assert!(matches_retrieval_query("任务已取消", "怎么取消"));
    assert!(matches_retrieval_query("任务已取消", "取消任务吗"));
    assert!(retrieval_query_fragments("𠀀知识应该如何检索").contains(&"𠀀知".into()));
}
