use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, DiagnosticsBlock, ErrorBlock, MessageBlock,
    NoticeBlock, PresentationBlock, PresentationDocument, ProjectionWarning, ReasoningBlock,
    Sensitivity, StatusBlock, TaskStatusBlock, ToolCallBlock, ToolResultBlock, UnknownBlock,
    PRESENTATION_SCHEMA_VERSION, UNKNOWN_PAYLOAD_OMITTED_MARKER,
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
        }),
        PresentationBlock::TaskStatus(TaskStatusBlock {
            meta: dummy_meta(),
            task_id: "task-1".into(),
            state: "running".into(),
        }),
        PresentationBlock::Status(StatusBlock {
            meta: dummy_meta(),
            summary: "ok".into(),
        }),
        PresentationBlock::Diagnostics(DiagnosticsBlock {
            meta: dummy_meta(),
            codes: vec!["SAFE_CODE".into()],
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
