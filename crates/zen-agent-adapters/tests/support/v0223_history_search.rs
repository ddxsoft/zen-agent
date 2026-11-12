use super::*;

fn scope(f: &Fixture) -> HistoryAccessScope {
    HistoryAccessScope {
        owner: RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: "one".into(),
            session_id: f.session.clone(),
            task_id: "task".into(),
            turn_id: "turn".into(),
            authorization_digest: "test-authority".into(),
        },
        allowed_session_ids: vec![f.session.clone()],
    }
}
fn query(text: &str) -> HistorySearch {
    serde_json::from_value(serde_json::json!({"query":text,"limit":20})).unwrap()
}
async fn message(f: &Fixture, text: &str) -> Result<RuntimeEventRecord> {
    append(
        f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":text}),
    )
    .await
}

#[tokio::test]
async fn history_natural_chinese_question_recalls_contiguous_terms() -> Result<()> {
    let f = fixture().await?;
    let good = message(&f, "为降低写锁占用，我们使用短事务更新数据库。").await?;
    message(&f, "数 据 库 与 事 务").await?;
    drain(&f.store).await?;
    for text in [
        "为什么要缩短数据库事务？",
        "transaction 为什么要缩短数据库事务",
    ] {
        let page = f.store.search(&scope(&f), &query(text)).await?;
        assert_eq!(page.hits.len(), 1, "{text}: {:?}", page.hits);
        assert_eq!(page.hits[0].anchor.event_id, good.event_id);
        assert_eq!(
            page.hits[0].excerpt,
            "为降低写锁占用，我们使用短事务更新数据库。"
        );
    }
    Ok(())
}

#[tokio::test]
async fn history_question_excerpt_locates_original_terms_after_long_unrelated_prefix() -> Result<()>
{
    let f = fixture().await?;
    let body = format!(
        "{}为降低写锁占用，我们使用短事务更新数据库。",
        "无关填充。".repeat(500)
    );
    let good = message(&f, &body).await?;
    drain(&f.store).await?;
    let page = f
        .store
        .search(&scope(&f), &query("为什么要缩短数据库事务？"))
        .await?;
    assert_eq!(page.hits.len(), 1);
    let hit = &page.hits[0];
    assert_eq!(hit.anchor.event_id, good.event_id);
    assert!(hit.start_byte > 0);
    assert!(hit.excerpt.contains("短事务"));
    assert_eq!(
        hit.excerpt,
        body[hit.start_byte as usize..hit.end_byte as usize]
    );
    // Fixture labels that were never in the original message are not evidence.
    assert!(f
        .store
        .search(&scope(&f), &query("missing_fixture_id 的约定是什么"))
        .await?
        .hits
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn history_mixed_identifier_excerpt_locates_adjacent_cjk_after_long_prefix() -> Result<()> {
    let f = fixture().await?;
    let body = format!("{}请用source_digest核对原文版本", "背景资料。".repeat(500));
    let good = message(&f, &body).await?;
    drain(&f.store).await?;
    let page = f.store.search(&scope(&f), &query("source_digest")).await?;
    assert_eq!(page.hits.len(), 1);
    let hit = &page.hits[0];
    assert_eq!(hit.anchor.event_id, good.event_id);
    assert!(hit.excerpt.contains("source_digest"), "{hit:?}");
    assert!(hit.start_byte > 0);
    assert_eq!(
        hit.excerpt,
        body[hit.start_byte as usize..hit.end_byte as usize]
    );
    Ok(())
}

#[tokio::test]
async fn history_natural_question_at_query_budget_remains_searchable() -> Result<()> {
    let f = fixture().await?;
    let good = message(&f, "检查原文").await?;
    drain(&f.store).await?;
    let prefix: String = (0x4e00..0x4e00 + 660).filter_map(char::from_u32).collect();
    let text = format!("{prefix}怎么检查？");
    let page = f.store.search(&scope(&f), &query(&text)).await?;
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].anchor.event_id, good.event_id);
    Ok(())
}

#[tokio::test]
async fn history_search_chinese_mixed_identifiers_and_operators_are_literal() -> Result<()> {
    let f = fixture().await?;
    let good = message(&f, "Rust 知识库使用 source_digest 校验原文版本。").await?;
    let spaced = message(&f, "知 识 库 uses trust and other_source_digest").await?;
    let op = message(&f, "单独的 OR 是普通文字").await?;
    drain(&f.store).await?;
    for text in ["知识库", "知", "rust知识库", "source_digest", "Ｒｕｓｔ"] {
        let page = f.store.search(&scope(&f), &query(text)).await?;
        assert!(
            page.hits.iter().any(|h| h.anchor.event_id == good.event_id),
            "{text}"
        );
        if text != "知" {
            assert!(
                !page
                    .hits
                    .iter()
                    .any(|h| h.anchor.event_id == spaced.event_id),
                "{text}"
            );
        }
    }
    let page = f.store.search(&scope(&f), &query("\"OR\" ()")).await?;
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].anchor.event_id, op.event_id);
    assert!(f
        .store
        .search(&scope(&f), &query("*** : ()"))
        .await
        .unwrap_err()
        .to_string()
        .contains("history.invalid_query"));
    Ok(())
}

#[tokio::test]
async fn history_search_filters_before_topk_and_deduplicates_only_event_ids() -> Result<()> {
    let f = fixture().await?;
    let good = message(&f, "授权证据").await?;
    let mut outsider = f.store.get_session(&f.session).await?.unwrap();
    outsider.session_id = SessionId(Uuid::new_v4());
    f.store.create_session(outsider.clone()).await?;
    for _ in 0..205 {
        f.store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: outsider.session_id.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::json!({"prompt_text":"授权证据 授权证据"}).to_string(),
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }
    for _ in 0..3 {
        f.store.project_page(100).await?;
    }
    let page = f.store.search(&scope(&f), &query("授权证据")).await?;
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].anchor.event_id, good.event_id);
    assert!(page.complete);
    let mut forbidden = query("授权证据");
    forbidden.session_id = Some(outsider.session_id.clone());
    assert!(f.store.search(&scope(&f), &forbidden).await.is_err());
    let duplicate = f
        .store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: outsider.session_id.clone(),
            sequence_no: 0,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: serde_json::json!({"prompt_text":"授权证据"}).to_string(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    drain(&f.store).await?;
    let mut allowed = scope(&f);
    allowed.allowed_session_ids.push(outsider.session_id);
    let mut only = query("授权证据");
    only.session_id = Some(duplicate.session_id.clone());
    let page = f.store.search(&allowed, &only).await?;
    assert!(page
        .hits
        .iter()
        .any(|h| h.anchor.event_id == duplicate.event_id));
    assert!(!page.complete); // this authorized session really exceeds the 200 candidate bound
    Ok(())
}

#[tokio::test]
async fn history_search_rereads_authority_and_never_returns_deleted_or_modified_sources(
) -> Result<()> {
    let f = fixture().await?;
    let original = message(&f, "原始证据必须核对").await?;
    drain(&f.store).await?;
    sqlx::query("UPDATE history_messages SET body='forged-cache-sentinel',role='assistant' WHERE event_id=?")
        .bind(original.event_id.0.to_string()).execute(&f.raw).await?;
    let page = f.store.search(&scope(&f), &query("原始证据")).await?;
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].excerpt, "原始证据必须核对");
    assert_eq!(page.hits[0].role, HistoryRole::User);
    sqlx::query("UPDATE runtime_events SET payload_json=? WHERE event_id=?")
        .bind(serde_json::json!({"prompt_text":"changed-sentinel"}).to_string())
        .bind(original.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    let page = f.store.search(&scope(&f), &query("原始证据")).await?;
    assert!(page.hits.is_empty());
    assert!(!page.complete);
    sqlx::query("DELETE FROM runtime_events WHERE event_id=?")
        .bind(original.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    assert!(f
        .store
        .search(&scope(&f), &query("原始证据"))
        .await?
        .hits
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn history_search_cursors_bind_scope_query_and_index_watermark() -> Result<()> {
    let f = fixture().await?;
    for _ in 0..7 {
        message(&f, "分页证据").await?;
    }
    drain(&f.store).await?;
    let mut q = query("分页证据");
    q.limit = 2;
    let mut ids = std::collections::HashSet::new();
    loop {
        let page = f.store.search(&scope(&f), &q).await?;
        for h in page.hits {
            assert!(ids.insert(h.anchor.event_id.0));
        }
        q.cursor = page.next_cursor;
        if q.cursor.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 7);
    let mut q = query("分页证据");
    q.limit = 2;
    q.cursor = f.store.search(&scope(&f), &q).await?.next_cursor;
    let mut forged = scope(&f);
    forged.owner.turn_id = "another".into();
    assert!(f.store.search(&forged, &q).await.is_err());
    let mut changed = q.clone();
    changed.query = "different".into();
    assert!(f.store.search(&scope(&f), &changed).await.is_err());
    message(&f, "分页证据新消息").await?;
    drain(&f.store).await?;
    assert!(f.store.search(&scope(&f), &q).await.is_err());
    Ok(())
}

#[tokio::test]
async fn history_search_filters_role_time_and_retains_distinct_sources() -> Result<()> {
    let f = fixture().await?;
    let user = message(&f, "同一正文").await?;
    let assistant = append(
        &f,
        RuntimeEventKind::AssistantTurnCompleted,
        serde_json::json!({"assistant_text":"同一正文"}),
    )
    .await?;
    sqlx::query(
        "UPDATE runtime_events SET recorded_at='2020-01-01T01:00:00+01:00' WHERE event_id=?",
    )
    .bind(user.event_id.0.to_string())
    .execute(&f.raw)
    .await?;
    drain(&f.store).await?;
    let page = f.store.search(&scope(&f), &query("同一正文")).await?;
    assert_eq!(page.hits.len(), 2);
    assert_eq!(page.hits[0].anchor.event_id, assistant.event_id);
    let mut q = query("同一正文");
    q.role = Some(HistoryRole::Assistant);
    assert_eq!(f.store.search(&scope(&f), &q).await?.hits.len(), 1);
    q.role = None;
    q.before = Some(OffsetDateTime::from_unix_timestamp(1_577_836_801)?);
    let page = f.store.search(&scope(&f), &q).await?;
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].anchor.event_id, user.event_id);
    let mut other = f.store.get_session(&f.session).await?.unwrap();
    other.session_id = SessionId(Uuid::new_v4());
    f.store.create_session(other.clone()).await?;
    let other_event = f
        .store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: other.session_id.clone(),
            sequence_no: 0,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: serde_json::json!({"prompt_text":"同一正文"}).to_string(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    drain(&f.store).await?;
    let mut both = scope(&f);
    both.allowed_session_ids.push(other.session_id.clone());
    let page = f.store.search(&both, &query("同一正文")).await?;
    assert_eq!(page.hits.len(), 3);
    assert!(page.hits.iter().any(|h| {
        h.anchor.event_id == other_event.event_id && h.anchor.session_id == other.session_id
    }));
    Ok(())
}

#[tokio::test]
async fn history_search_reports_index_lag_fts_unavailable_and_enforces_json_budget() -> Result<()> {
    let f = fixture().await?;
    assert!(!f.store.search(&scope(&f), &query("证据")).await?.complete);
    for _ in 0..20 {
        message(
            &f,
            &format!("{}证据{}", "\u{0001}".repeat(150), "\u{0002}".repeat(150)),
        )
        .await?;
    }
    drain(&f.store).await?;
    let page = f.store.search(&scope(&f), &query("证据")).await?;
    assert!(!page.hits.is_empty());
    assert!(serde_json::to_vec(&page)?.len() <= HISTORY_SEARCH_BYTES);
    for hit in &page.hits {
        let source = format!("{}证据{}", "\u{0001}".repeat(150), "\u{0002}".repeat(150));
        assert_eq!(
            &source[hit.start_byte as usize..hit.end_byte as usize],
            hit.excerpt
        );
    }
    message(&f, "证据尚未投影").await?;
    assert!(!f.store.search(&scope(&f), &query("证据")).await?.complete);
    let disabled = SqliteRuntimeStateStore::connect_with_fts_recall_enabled(&f.url, false).await?;
    assert!(disabled
        .search(&scope(&f), &query("证据"))
        .await
        .unwrap_err()
        .to_string()
        .contains("history.fts_setup_needed"));
    sqlx::query("DROP TABLE history_messages_fts_v2")
        .execute(&f.raw)
        .await?;
    assert!(f
        .store
        .search(&scope(&f), &query("证据"))
        .await
        .unwrap_err()
        .to_string()
        .contains("history.fts_setup_needed"));
    Ok(())
}

#[tokio::test]
async fn history_search_excerpt_is_a_late_unicode_source_slice() -> Result<()> {
    let f = fixture().await?;
    let body = format!(
        "{} ＳＯＵＲＣＥ＿ＤＩＧＥＳＴ 需要核对 🦀",
        "背景文字。".repeat(300)
    );
    message(&f, &body).await?;
    drain(&f.store).await?;
    let page = f.store.search(&scope(&f), &query("source_digest")).await?;
    assert_eq!(page.hits.len(), 1);
    let hit = &page.hits[0];
    assert!(hit.start_byte > 1000);
    assert!(hit.excerpt.contains("ＳＯＵＲＣＥ＿ＤＩＧＥＳＴ"));
    assert_eq!(
        hit.excerpt,
        &body[hit.start_byte as usize..hit.end_byte as usize]
    );
    Ok(())
}

#[tokio::test]
async fn history_search_reserves_half_source_budget_for_return_boundary_revalidation() -> Result<()>
{
    let f = fixture().await?;
    for _ in 0..3 {
        message(&f, &format!("预算证据{}", "x".repeat(120_000))).await?;
    }
    drain(&f.store).await?;
    let page = f.store.search(&scope(&f), &query("预算证据")).await?;
    assert_eq!(page.hits.len(), 2);
    assert!(page.next_cursor.is_some());
    assert!(!page.complete);
    Ok(())
}
