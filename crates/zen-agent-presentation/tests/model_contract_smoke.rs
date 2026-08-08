use zen_agent_presentation::{
    block_id_from_parts, semantic_digest_of_redacted_fields, stream_key_from_parts, ApprovalBlock,
    BlockId, BlockMeta, CollapsePosture, DiagnosticsBlock, ErrorBlock, MessageBlock, NoticeBlock,
    PresentationBlock, PresentationDocument, PresentationField, ProjectionRevisionTracker,
    ProjectionSession, ProjectionWarning, ReasoningBlock, Sensitivity, StatusBlock,
    TaskStatusBlock, ToolCallBlock, ToolResultBlock, UnknownBlock, PRESENTATION_SCHEMA_VERSION,
    UNKNOWN_PAYLOAD_OMITTED_MARKER,
};

#[test]
fn presentation_document_carries_schema_blocks_and_warnings() {
    let doc = PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: Vec::new(),
        warnings: vec![ProjectionWarning::UnknownEventType {
            event_type: "TotallyNewEvent".to_owned(),
        }],
    };
    assert_eq!(doc.schema_version, 1);
    assert!(doc.blocks.is_empty());
    assert_eq!(doc.warnings.len(), 1);
}

#[test]
fn presentation_block_variants_exist_without_terminal_types() {
    let blocks = vec![
        PresentationBlock::UserMessage(MessageBlock {
            meta: dummy_meta(),
            text: "u".into(),
        }),
        PresentationBlock::AssistantMessage(MessageBlock {
            meta: dummy_meta(),
            text: "a".into(),
        }),
        PresentationBlock::Reasoning(ReasoningBlock {
            meta: dummy_meta(),
            text: "r".into(),
        }),
        PresentationBlock::ToolCall(ToolCallBlock {
            meta: dummy_meta(),
            tool_name: "tool".into(),
            state: "running".into(),
            summary: "safe".into(),
        }),
        PresentationBlock::ToolResult(ToolResultBlock {
            meta: dummy_meta(),
            text: "result".into(),
            truncated: false,
            original_bytes: 6,
        }),
        PresentationBlock::Approval(ApprovalBlock {
            meta: dummy_meta(),
            request_digest: "00".repeat(16),
            state: "pending".into(),
            summary: "approval required".into(),
            reason_code: Some("policy".into()),
            fields: vec![PresentationField {
                key: "target_kind",
                value: "command".into(),
            }],
        }),
        PresentationBlock::TaskStatus(TaskStatusBlock {
            meta: dummy_meta(),
            task_id: "task-1".into(),
            state: "running".into(),
            fields: vec![PresentationField {
                key: "session_id",
                value: "session-1".into(),
            }],
        }),
        PresentationBlock::Status(StatusBlock {
            meta: dummy_meta(),
            category: "readiness",
            state: "ready".into(),
            summary: "ok".into(),
            fields: vec![PresentationField {
                key: "provider",
                value: "openai".into(),
            }],
            reason_codes: vec!["READY".into()],
        }),
        PresentationBlock::Diagnostics(DiagnosticsBlock {
            meta: dummy_meta(),
            codes: vec!["SAFE_CODE".into()],
            fields: vec![PresentationField {
                key: "budget",
                value: "1/10".into(),
            }],
        }),
        PresentationBlock::Notice(NoticeBlock {
            meta: dummy_meta(),
            code: "NOTICE".into(),
        }),
        PresentationBlock::Error(ErrorBlock {
            meta: dummy_meta(),
            code: "ERROR".into(),
        }),
        PresentationBlock::Unknown(UnknownBlock {
            meta: dummy_meta(),
            event_type: "X".into(),
            omission_marker: UNKNOWN_PAYLOAD_OMITTED_MARKER.into(),
        }),
    ];
    assert_eq!(blocks.len(), 12);
    let _ = Sensitivity::OperatorSafe;
    let _ = Sensitivity::RestrictedOmitted;
    let _ = CollapsePosture::Expanded;
    let _ = CollapsePosture::Collapsed;
    let _ = CollapsePosture::NeverCollapse;
}

#[test]
fn presentation_fields_preserve_projector_defined_order() {
    let fields = [
        PresentationField {
            key: "service",
            value: "zen-agent".to_owned(),
        },
        PresentationField {
            key: "version",
            value: "0.18.0".to_owned(),
        },
    ];
    assert_eq!(fields[0].key, "service");
    assert_eq!(fields[1].key, "version");
}

fn dummy_meta() -> BlockMeta {
    BlockMeta {
        id: BlockId("00".repeat(16)),
        revision: 0,
        stream_key: None,
        sequence_no: Some(1),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::NeverCollapse,
    }
}

#[test]
fn projection_revision_tracker_is_a_named_session_owned_contract() {
    assert!(std::mem::size_of::<ProjectionRevisionTracker>() > 0);
}

#[test]
fn multi_delta_shares_stable_stream_key_and_block_id() {
    let key = stream_key_from_parts(&["sess-1", "assistant", "turn-9"]).unwrap();
    let id1 = block_id_from_parts(&[key.0.as_str()]);
    let id2 = block_id_from_parts(&[key.0.as_str()]);
    assert_eq!(id1, id2);
    assert_eq!(id1.0.len(), 32);
}

#[test]
fn stream_revision_is_monotonic_with_max_and_duplicates() {
    let mut session = ProjectionSession::new("sess-1");
    let key = stream_key_from_parts(&["sess-1", "assistant", "turn-9"]).unwrap();
    let digest = semantic_digest_of_redacted_fields(&["hello"]);
    let a = session.observe_stream_delta(&key, 3, &digest);
    let b = session.observe_stream_delta(&key, 2, &digest);
    let c = session.observe_stream_delta(&key, 3, &digest);
    let d = session.observe_stream_delta(&key, 4, &digest);
    assert_eq!(a.revision, 3);
    assert!(a.content_changed);
    assert_eq!(b.revision, 3);
    assert_eq!(c.revision, 3);
    assert!(!c.content_changed);
    assert_eq!(d.revision, 4);
}

#[test]
fn stale_or_same_revision_conflict_cannot_replace_latest_semantics() {
    let mut session = ProjectionSession::new("sess-1");
    let key = stream_key_from_parts(&["sess-1", "assistant", "turn-9"]).unwrap();
    let latest = semantic_digest_of_redacted_fields(&["latest"]);
    let stale = semantic_digest_of_redacted_fields(&["stale"]);
    let first = session.observe_stream_delta(&key, 4, &latest);
    let older = session.observe_stream_delta(&key, 3, &stale);
    let conflict = session.observe_stream_delta(&key, 4, &stale);
    let duplicate = session.observe_stream_delta(&key, 4, &latest);
    let next_revision_same_semantics = session.observe_stream_delta(&key, 5, &latest);
    assert_eq!(first.revision, 4);
    assert_eq!(older.revision, 4);
    assert!(!older.content_changed);
    assert_eq!(conflict.revision, 4);
    assert!(!conflict.content_changed);
    assert!(!duplicate.content_changed);
    assert_eq!(next_revision_same_semantics.revision, 5);
    assert!(!next_revision_same_semantics.content_changed);
}

#[test]
fn cross_stream_block_ids_do_not_collide() {
    let a = block_id_from_parts(&["sess-1", "assistant", "turn-1"]);
    let b = block_id_from_parts(&["sess-1", "assistant", "turn-2"]);
    assert_ne!(a, b);
}

#[test]
fn transcript_refresh_keeps_stable_id_and_revision_when_content_unchanged() {
    let mut session = ProjectionSession::new("sess-1");
    let id = block_id_from_parts(&["transcript", "item", "7"]);
    let digest = semantic_digest_of_redacted_fields(&["final text"]);
    let first = session.observe_snapshot_block(&id, &digest);
    let second = session.observe_snapshot_block(&id, &digest);
    assert_eq!(first.block_id, second.block_id);
    assert_eq!(first.revision, second.revision);
    assert!(!second.content_changed);
}

#[test]
fn mutable_snapshot_increments_revision_when_semantic_content_changes() {
    let mut session = ProjectionSession::new("view:status");
    let id = block_id_from_parts(&["status", "service"]);
    let a = session.observe_snapshot_block(&id, &semantic_digest_of_redacted_fields(&["ok"]));
    let b = session.observe_snapshot_block(&id, &semantic_digest_of_redacted_fields(&["degraded"]));
    assert!(a.content_changed);
    assert_eq!(a.revision + 1, b.revision);
    assert!(b.content_changed);
}

#[test]
fn semantic_digest_excludes_block_meta_fields() {
    let d1 = semantic_digest_of_redacted_fields(&["msg", "hello"]);
    let d2 = semantic_digest_of_redacted_fields(&["msg", "hello"]);
    let d3 = semantic_digest_of_redacted_fields(&["msg", "hello!"]);
    assert_eq!(d1, d2);
    assert_ne!(d1, d3);
}

#[test]
fn framed_digest_preserves_field_boundaries() {
    let split = semantic_digest_of_redacted_fields(&["a", "b"]);
    let embedded_separator = semantic_digest_of_redacted_fields(&["a\u{1f}b"]);
    assert_ne!(split, embedded_separator);

    let id_split = block_id_from_parts(&["a", "b"]);
    let id_embedded_separator = block_id_from_parts(&["a\u{1f}b"]);
    assert_ne!(id_split, id_embedded_separator);
}

#[test]
fn missing_stable_identity_falls_back_to_sequence_based_non_stream_block() {
    assert!(stream_key_from_parts(&["sess-1", "assistant", ""]).is_none());
    let id = block_id_from_parts(&["nonstream", "sess-1", "assistant", "42"]);
    assert_eq!(id.0.len(), 32);
}

#[test]
fn session_reset_clears_tracker_state_and_advances_epoch() {
    let mut session = ProjectionSession::new("sess-1");
    let id = block_id_from_parts(&["status", "service"]);
    let digest = semantic_digest_of_redacted_fields(&["ok"]);
    let before = session.observe_snapshot_block(&id, &digest);
    session.reset();
    let again = session.observe_snapshot_block(&id, &digest);
    assert_eq!(again.revision, 0);
    assert!(again.local_epoch > before.local_epoch);
}

#[test]
fn lru_eviction_notifies_at_default_capacity() {
    let mut session = ProjectionSession::new("sess-1");
    let first_id = block_id_from_parts(&["b", "0"]);
    for index in 0..ProjectionSession::DEFAULT_CAPACITY {
        let value = index.to_string();
        let id = block_id_from_parts(&["b", &value]);
        let digest = semantic_digest_of_redacted_fields(&[&value]);
        let update = session.observe_snapshot_block(&id, &digest);
        assert!(update.evicted_block_ids.is_empty());
    }
    let overflow_value = ProjectionSession::DEFAULT_CAPACITY.to_string();
    let overflow_id = block_id_from_parts(&["b", &overflow_value]);
    let overflow_digest = semantic_digest_of_redacted_fields(&[&overflow_value]);
    let overflow = session.observe_snapshot_block(&overflow_id, &overflow_digest);
    assert_eq!(overflow.evicted_block_ids, vec![first_id]);
    assert!(overflow.local_epoch >= 1);
}

#[test]
fn lru_access_refreshes_recency_before_eviction() {
    let mut session = ProjectionSession::new("sess-1");
    let first_id = block_id_from_parts(&["recent", "0"]);
    let second_id = block_id_from_parts(&["recent", "1"]);
    for index in 0..ProjectionSession::DEFAULT_CAPACITY {
        let value = index.to_string();
        let id = block_id_from_parts(&["recent", &value]);
        let digest = semantic_digest_of_redacted_fields(&[&value]);
        session.observe_snapshot_block(&id, &digest);
    }

    let first_digest = semantic_digest_of_redacted_fields(&["0"]);
    let refresh = session.observe_snapshot_block(&first_id, &first_digest);
    assert!(!refresh.content_changed);

    let overflow_value = ProjectionSession::DEFAULT_CAPACITY.to_string();
    let overflow_id = block_id_from_parts(&["recent", &overflow_value]);
    let overflow_digest = semantic_digest_of_redacted_fields(&[&overflow_value]);
    let overflow = session.observe_snapshot_block(&overflow_id, &overflow_digest);
    assert_eq!(overflow.evicted_block_ids, vec![second_id]);
}
