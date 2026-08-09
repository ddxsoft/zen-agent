use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, DiagnosticsBlock, ErrorBlock, MessageBlock,
    NoticeBlock, PresentationField, ReasoningBlock, Sensitivity, StatusBlock, TaskStatusBlock,
    ToolCallBlock, ToolResultBlock, UnknownBlock,
};
use zen_agent_tui_app::app::{ConversationBlock, FoldPolicy};
use zen_agent_tui_app::render::{
    layout_segment, BlockRenderContext, RenderableBlock, SemanticBlock,
};
use zen_agent_tui_app::scrollback::{RenderSegment, SegmentId};
use zen_agent_tui_app::theme::{ColorDepth, Theme};

fn meta(id: &str) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision: 1,
        stream_key: None,
        sequence_no: Some(1),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn assistant(id: &str, text: &str) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: meta(id),
        text: text.to_owned(),
    })
}

fn all_twelve_conversation_blocks() -> Vec<ConversationBlock> {
    vec![
        ConversationBlock::User(MessageBlock {
            meta: meta("user"),
            text: "你e\u{301}\ncontrol\u{7}tail".to_owned(),
        }),
        assistant("assistant", "你e\u{301}\ncontrol\u{7}tail"),
        ConversationBlock::Reasoning(ReasoningBlock {
            meta: meta("reason"),
            text: "safe reason".to_owned(),
        }),
        ConversationBlock::ToolCall(ToolCallBlock {
            meta: meta("tool"),
            tool_name: "shell".to_owned(),
            state: "RUNNING".to_owned(),
            summary: "safe summary".to_owned(),
        }),
        ConversationBlock::ToolResult(ToolResultBlock {
            meta: meta("result"),
            text: "safe result".to_owned(),
            truncated: true,
            original_bytes: 99,
        }),
        ConversationBlock::Approval(ApprovalBlock {
            meta: meta("approval"),
            request_digest: "00".repeat(16),
            state: "PENDING".to_owned(),
            summary: "safe approval".to_owned(),
            reason_code: Some("POLICY".to_owned()),
            fields: vec![PresentationField {
                key: "target_kind",
                value: "command".to_owned(),
            }],
        }),
        ConversationBlock::TaskStatus(TaskStatusBlock {
            meta: meta("task"),
            task_id: "task-1".to_owned(),
            state: "RUNNING".to_owned(),
            fields: vec![PresentationField {
                key: "from_state",
                value: "PENDING".to_owned(),
            }],
        }),
        ConversationBlock::Status(StatusBlock {
            meta: meta("status"),
            category: "readiness",
            state: "READY".to_owned(),
            summary: "safe status".to_owned(),
            fields: vec![],
            reason_codes: vec!["READY".to_owned()],
        }),
        ConversationBlock::Diagnostics(DiagnosticsBlock {
            meta: meta("diagnostics"),
            codes: vec!["SAFE_CODE".to_owned()],
            fields: vec![],
        }),
        ConversationBlock::Notice(NoticeBlock {
            meta: meta("notice"),
            code: "SAFE_NOTICE".to_owned(),
        }),
        ConversationBlock::Error(ErrorBlock {
            meta: meta("error"),
            code: "SAFE_ERROR".to_owned(),
        }),
        ConversationBlock::Unknown(UnknownBlock {
            meta: meta("unknown"),
            event_type: "RAW_SENTINEL".to_owned(),
            omission_marker: "[omitted:unknown_or_malformed_payload]".to_owned(),
        }),
    ]
}

fn only_segment(block: &ConversationBlock) -> RenderSegment {
    RenderSegment {
        id: SegmentId {
            block_id: block.block_id().clone(),
            sanitized_content_start_byte: 0,
        },
        revision: block.revision(),
        block_index: 0,
        source_range: 0..block.safe_text().len(),
    }
}

fn context(width: u16) -> BlockRenderContext {
    BlockRenderContext {
        width,
        theme: Theme::default_dark(),
        color_depth: ColorDepth::Ansi16,
        folded: false,
    }
}

#[test]
fn fallback_rows_are_utf8_safe_cell_bounded_and_height_exact() {
    let block = assistant("a", "你e\u{301}\ncontrol\u{7}tail");
    let segment = only_segment(&block);
    for width in 0..=300 {
        let layout = layout_segment(&block, &segment, &context(width));
        assert_eq!(layout.metrics.height as usize, layout.rows.len());
        assert!(layout
            .rows
            .iter()
            .all(|row| row.text.width() <= width as usize));
        assert!(layout
            .metrics
            .row_source_offsets
            .iter()
            .all(|offset| block.safe_text().is_char_boundary(*offset)));
    }
}

#[test]
fn renderable_desired_height_matches_rows_written_to_buffer() {
    let block = assistant("a", "line one\nline two");
    let segment = only_segment(&block);
    let semantic = SemanticBlock::new(&block, &segment, false);
    let ctx = context(20);
    let mut buffer = Buffer::empty(Rect::new(0, 0, 20, 10));
    semantic.render(Rect::new(0, 0, 20, 10), &mut buffer, &ctx);
    assert_eq!(semantic.desired_height(&ctx), 2);
    let non_blank_rows = (0..10)
        .filter(|row| (0..20).any(|column| buffer[(column, *row)].symbol() != " "))
        .count();
    assert_eq!(non_blank_rows, 2);
}

#[test]
fn every_core_block_matches_height_and_render_for_all_widths_and_profiles() {
    let mut contexts = 0_usize;
    for block in all_twelve_conversation_blocks() {
        let segment = only_segment(&block);
        for width in 0..=300 {
            for depth in [
                ColorDepth::NoColor,
                ColorDepth::Ansi16,
                ColorDepth::Ansi256,
                ColorDepth::TrueColor,
            ] {
                for requested_fold in [false, true] {
                    contexts += 1;
                    let effective_fold =
                        block.fold_policy() != FoldPolicy::NeverCollapse && requested_fold;
                    let ctx = BlockRenderContext {
                        width,
                        theme: Theme::default_dark(),
                        color_depth: depth,
                        folded: effective_fold,
                    };
                    let layout = layout_segment(&block, &segment, &ctx);
                    assert_eq!(layout.metrics.height as usize, layout.rows.len());
                    assert!(layout
                        .rows
                        .iter()
                        .all(|row| row.text.width() <= width as usize));
                    assert!(layout.metrics.row_source_offsets.iter().all(|offset| {
                        *offset <= block.safe_text().len()
                            && block.safe_text().is_char_boundary(*offset)
                    }));
                    if width > 0 && block.fold_policy() == FoldPolicy::NeverCollapse {
                        assert!(layout.metrics.height >= 1);
                    }
                    let height = u16::try_from(layout.rows.len()).expect("bounded segment height");
                    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
                    SemanticBlock::new(&block, &segment, effective_fold).render(
                        Rect::new(0, 0, width, height),
                        &mut buffer,
                        &ctx,
                    );
                    let mut expected = Buffer::empty(Rect::new(0, 0, width, height));
                    for (row_index, row) in layout.rows.iter().enumerate() {
                        Line::styled(row.text.clone(), ctx.theme.style(row.role, depth))
                            .render(Rect::new(0, row_index as u16, width, 1), &mut expected);
                    }
                    assert_eq!(buffer, expected, "block={}", block.block_id().0);
                }
            }
        }
    }
    assert_eq!(contexts, 12 * 301 * 4 * 2);
}
