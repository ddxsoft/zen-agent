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
            authorization_digest: "authority".into(),
        },
        allowed_session_ids: vec![f.session.clone()],
    }
}
async fn message(f: &Fixture, text: &str) -> Result<RuntimeEventRecord> {
    append(
        f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":text}),
    )
    .await
}
async fn anchor(f: &Fixture, text: &str) -> Result<HistoryAnchor> {
    drain(&f.store).await?;
    let query = serde_json::from_value(serde_json::json!({"query":text}))?;
    Ok(f.store
        .search(&scope(f), &query)
        .await?
        .hits
        .remove(0)
        .anchor)
}

#[tokio::test]
async fn history_read_uses_visible_neighbors_and_source_order_with_zero_and_ten_bounds(
) -> Result<()> {
    let f = fixture().await?;
    for i in 0..12 {
        message(&f, &format!("之前 {i}")).await?;
    }
    append(
        &f,
        RuntimeEventKind::AssistantThinkingDelta,
        serde_json::json!({"delta":"hidden-neighbor"}),
    )
    .await?;
    message(&f, "唯一锚点").await?;
    for i in 0..12 {
        append(
            &f,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::json!({"assistant_text":format!("之后 {i}")}),
        )
        .await?;
    }
    let a = anchor(&f, "唯一锚点").await?;
    let page = f.store.read_anchor(&scope(&f), &a, 0, 0, None).await?;
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].excerpt, "唯一锚点");
    let page = f.store.read_anchor(&scope(&f), &a, 10, 10, None).await?;
    assert_eq!(page.messages.len(), 21);
    let mut anchors: Vec<_> = page.messages.iter().map(|hit| hit.anchor.clone()).collect();
    f.store.verify_read_anchors(&scope(&f), &anchors).await?;
    assert!(f.store.verify_anchors(&scope(&f), &anchors).await.is_err());
    anchors.push(a.clone());
    assert!(f
        .store
        .verify_read_anchors(&scope(&f), &anchors)
        .await
        .is_err());
    assert_eq!(page.messages[0].excerpt, "之前 2");
    assert_eq!(page.messages[20].excerpt, "之后 9");
    assert!(page
        .messages
        .windows(2)
        .all(|m| m[0].anchor.sequence_no < m[1].anchor.sequence_no));
    assert!(page
        .messages
        .iter()
        .all(|m| m.lineage == "unknown" && !m.excerpt.contains("hidden-neighbor")));
    assert!(f
        .store
        .read_anchor(&scope(&f), &a, 11, 0, None)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn history_read_pages_unicode_and_json_escaping_without_gaps() -> Result<()> {
    let f = fixture().await?;
    let body = format!("巨型锚点{}", "汉🦀\u{0001}\"\\".repeat(7000));
    message(&f, &body).await?;
    let a = anchor(&f, "巨型锚点").await?;
    let mut cursor = None;
    let mut text = String::new();
    let mut pages = 0;
    loop {
        let page = f
            .store
            .read_anchor(&scope(&f), &a, 0, 0, cursor.as_deref())
            .await?;
        assert!(serde_json::to_vec(&page)?.len() <= HISTORY_READ_BYTES);
        assert_eq!(page.messages.len(), 1);
        let hit = &page.messages[0];
        assert_eq!(hit.start_byte as usize, text.len());
        assert_eq!(
            hit.excerpt,
            body[hit.start_byte as usize..hit.end_byte as usize]
        );
        assert!(hit.excerpt.len() <= HISTORY_MESSAGE_BYTES);
        assert!(!hit.excerpt.is_empty());
        text.push_str(&hit.excerpt);
        cursor = page.next_cursor;
        pages += 1;
        assert!(pages < 100);
        if cursor.is_none() {
            break;
        }
        assert!(page.truncated);
    }
    assert!(pages > 2);
    assert_eq!(text, body);
    Ok(())
}

#[tokio::test]
async fn history_read_rejects_changed_deleted_and_oversized_anchor_sources() -> Result<()> {
    let f = fixture().await?;
    let event = message(&f, "权威锚点").await?;
    let a = anchor(&f, "权威锚点").await?;
    sqlx::query("UPDATE history_messages SET body='forged-read-cache' WHERE event_id=?")
        .bind(event.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    assert_eq!(
        f.store
            .read_anchor(&scope(&f), &a, 0, 0, None)
            .await?
            .messages[0]
            .excerpt,
        "权威锚点"
    );
    sqlx::query("UPDATE runtime_events SET payload_json=? WHERE event_id=?")
        .bind(serde_json::json!({"prompt_text":"changed-source"}).to_string())
        .bind(event.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    assert_eq!(
        f.store
            .read_anchor(&scope(&f), &a, 0, 0, None)
            .await
            .unwrap_err()
            .to_string(),
        "history.source_changed"
    );
    sqlx::query("UPDATE runtime_events SET payload_json=? WHERE event_id=?")
        .bind("x".repeat(HISTORY_SOURCE_BYTES + 1))
        .bind(event.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    assert_eq!(
        f.store
            .read_anchor(&scope(&f), &a, 0, 0, None)
            .await
            .unwrap_err()
            .to_string(),
        "history.source_unavailable"
    );
    sqlx::query("DELETE FROM runtime_events WHERE event_id=?")
        .bind(event.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    assert_eq!(
        f.store
            .read_anchor(&scope(&f), &a, 0, 0, None)
            .await
            .unwrap_err()
            .to_string(),
        "history.source_changed"
    );
    Ok(())
}

#[tokio::test]
async fn history_read_cursors_bind_anchor_filters_scope_and_index_watermark() -> Result<()> {
    let f = fixture().await?;
    message(&f, &format!("分页锚点{}", "字".repeat(10000))).await?;
    let a = anchor(&f, "分页锚点").await?;
    let page = f.store.read_anchor(&scope(&f), &a, 0, 0, None).await?;
    let cursor = page.next_cursor.as_deref().unwrap();
    assert!(f
        .store
        .read_anchor(&scope(&f), &a, 1, 0, Some(cursor))
        .await
        .is_err());
    let mut other = scope(&f);
    other.owner.turn_id = "another-turn".into();
    assert!(f
        .store
        .read_anchor(&other, &a, 0, 0, Some(cursor))
        .await
        .is_err());
    let mut wrong = a.clone();
    wrong.source_digest = "0".repeat(64);
    assert!(f
        .store
        .read_anchor(&scope(&f), &wrong, 0, 0, Some(cursor))
        .await
        .is_err());
    message(&f, "新增事件").await?;
    drain(&f.store).await?;
    assert!(f
        .store
        .read_anchor(&scope(&f), &a, 0, 0, Some(cursor))
        .await
        .is_err());
    let mut forbidden = scope(&f);
    forbidden.allowed_session_ids.clear();
    assert!(f
        .store
        .read_anchor(&forbidden, &a, 0, 0, None)
        .await
        .is_err());
    f.store
        .restrict_session_ingress(&f.session, Some(ExecutionOrigin::Channel))
        .await?;
    assert!(f
        .store
        .read_anchor(&scope(&f), &a, 0, 0, None)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn history_read_large_neighbors_make_progress_within_source_page_budget() -> Result<()> {
    let f = fixture().await?;
    for i in 0..3 {
        message(&f, &format!("邻居{i} {}", "x".repeat(180_000))).await?;
    }
    message(&f, &format!("中心锚点 {}", "x".repeat(180_000))).await?;
    let a = anchor(&f, "中心锚点").await?;
    let mut cursor = None;
    let mut sizes = std::collections::HashMap::new();
    for _ in 0..150 {
        let page = f
            .store
            .read_anchor(&scope(&f), &a, 3, 0, cursor.as_deref())
            .await?;
        assert!(!page.messages.is_empty());
        for hit in &page.messages {
            let size = sizes.entry(hit.anchor.event_id.clone()).or_insert(0);
            assert_eq!(hit.start_byte as usize, *size);
            *size = hit.end_byte as usize;
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert!(cursor.is_none());
    assert_eq!(sizes.len(), 4);
    assert!(sizes.values().all(|n| *n >= 180_000));
    Ok(())
}

#[tokio::test]
async fn history_read_replay_checks_one_full_page_and_preserves_search_budget() -> Result<()> {
    let f = fixture().await?;
    // Two complete events fill the read budget exactly, including JSON framing.
    for word in ["azalea", "juniper"] {
        let prefix = format!("{word} ");
        let bytes = serde_json::json!({"prompt_text":prefix}).to_string().len();
        let text = prefix + &"x".repeat(HISTORY_SOURCE_BYTES - bytes);
        let event = message(&f, &text).await?;
        assert_eq!(event.payload_json.len(), HISTORY_SOURCE_PAGE_BYTES / 2);
    }
    message(&f, "cedar").await?;
    let mut anchors = Vec::new();
    for word in ["azalea", "juniper", "cedar"] {
        anchors.push(anchor(&f, word).await?);
    }
    let scope = scope(&f);
    f.store.verify_read_anchors(&scope, &anchors[..2]).await?;
    assert!(f.store.verify_anchors(&scope, &anchors[..2]).await.is_err());
    assert!(f.store.verify_read_anchors(&scope, &anchors).await.is_err());
    anchors[1].source_digest = "0".repeat(64);
    assert!(f
        .store
        .verify_read_anchors(&scope, &anchors[..2])
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn history_read_receipts_are_private_and_rechecked_at_return_boundary() -> Result<()> {
    let f = fixture().await?;
    let event = append(&f, RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"凭据锚点", "internal_only":"raw-payload-private-sentinel"})).await?;
    let a = anchor(&f, "凭据锚点").await?;
    let page = f.store.read_anchor(&scope(&f), &a, 0, 0, None).await?;
    assert_eq!(page.sources.len(), 1);
    assert!(page.sources[0]
        .payload_json
        .contains("raw-payload-private-sentinel"));
    assert!(!serde_json::to_string(&page)?.contains("raw-payload-private-sentinel"));
    assert!(!format!("{:?}", page.sources[0]).contains("raw-payload-private-sentinel"));
    f.store
        .verify_read_sources(&scope(&f), &page.sources)
        .await?;
    sqlx::query("UPDATE runtime_events SET payload_json=? WHERE event_id=?")
        .bind(serde_json::json!({"prompt_text":"changed-after-read"}).to_string())
        .bind(event.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    assert_eq!(
        f.store
            .verify_read_sources(&scope(&f), &page.sources)
            .await
            .unwrap_err()
            .to_string(),
        "history.source_changed"
    );
    Ok(())
}

#[tokio::test]
async fn history_read_sensitive_neighbor_is_reported_without_cached_body() -> Result<()> {
    let f = fixture().await?;
    let neighbor = message(&f, "普通邻居").await?;
    message(&f, "安全锚点").await?;
    let a = anchor(&f, "安全锚点").await?;
    sqlx::query("UPDATE runtime_events SET payload_json=? WHERE event_id=?")
        .bind(serde_json::json!({"prompt_text":"token=private-neighbor-sentinel"}).to_string())
        .bind(neighbor.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    let page = f.store.read_anchor(&scope(&f), &a, 1, 0, None).await?;
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.unavailable_count, 1);
    assert_eq!(
        page.unavailable_sources[0].anchor.event_id,
        neighbor.event_id
    );
    assert_eq!(
        page.unavailable_sources[0].reason_code,
        "history.sensitive_source"
    );
    assert!(!serde_json::to_string(&page)?.contains("private-neighbor-sentinel"));
    assert!(
        page.sources
            .iter()
            .map(|s| s.payload_json.len())
            .sum::<usize>()
            <= HISTORY_SOURCE_PAGE_BYTES
    );
    Ok(())
}
