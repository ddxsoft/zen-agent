use unicode_width::UnicodeWidthStr;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, DiagnosticsBlock, ErrorBlock, MessageBlock,
    NoticeBlock, PresentationField, ReasoningBlock, Sensitivity, StatusBlock, TaskStatusBlock,
    ToolCallBlock, ToolResultBlock, UnknownBlock,
};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{layout_segment, BlockRenderContext};
use zen_agent_tui_app::scrollback::{RenderSegment, ScrollbackStore, SegmentId, SegmentLayout};
use zen_agent_tui_app::theme::{ColorDepth, Theme, ThemeRole};

const SECRET_SENTINEL: &str = "M2_RENDER_SECRET_MUST_NOT_RENDER";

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

fn fixtures() -> Vec<(ConversationBlock, &'static str, ThemeRole)> {
    vec![
        (
            ConversationBlock::User(MessageBlock {
                meta: meta("user"),
                text: "hello".to_owned(),
            }),
            "you",
            ThemeRole::User,
        ),
        (
            ConversationBlock::Assistant(MessageBlock {
                meta: meta("assistant"),
                text: "answer".to_owned(),
            }),
            "assistant",
            ThemeRole::Assistant,
        ),
        (
            ConversationBlock::Reasoning(ReasoningBlock {
                meta: meta("reason"),
                text: "safe reason".to_owned(),
            }),
            "reason",
            ThemeRole::Reasoning,
        ),
        (
            ConversationBlock::Notice(NoticeBlock {
                meta: meta("notice"),
                code: "SAFE_NOTICE".to_owned(),
            }),
            "notice",
            ThemeRole::Notice,
        ),
        (
            ConversationBlock::Error(ErrorBlock {
                meta: meta("error"),
                code: "SAFE_ERROR".to_owned(),
            }),
            "error",
            ThemeRole::Error,
        ),
        (
            ConversationBlock::Unknown(UnknownBlock {
                meta: meta("unknown"),
                event_type: format!("raw-{SECRET_SENTINEL}"),
                omission_marker: "[omitted:unknown_or_malformed_payload]".to_owned(),
            }),
            "omitted",
            ThemeRole::Unknown,
        ),
    ]
}

fn segment(block: &ConversationBlock) -> RenderSegment {
    RenderSegment {
        id: SegmentId {
            block_id: block.block_id().clone(),
            sanitized_content_start_byte: 0,
        },
        revision: block.revision(),
        block_index: 0,
        source_range: 0..block.safe_text().len(),
        rich: None,
    }
}

fn layout(block: &ConversationBlock, width: u16, folded: bool, depth: ColorDepth) -> String {
    layout_segment(
        block,
        &segment(block),
        &BlockRenderContext {
            width,
            theme: Theme::default_dark(),
            color_depth: depth,
            folded,
        },
    )
    .rows
    .into_iter()
    .map(|row| row.text)
    .collect::<Vec<_>>()
    .join("\n")
}

fn rich_layout(
    block: ConversationBlock,
    width: u16,
    depth: ColorDepth,
) -> zen_agent_tui_app::render::BlockLayout {
    let mut store = ScrollbackStore::default();
    store.upsert(block);
    let context = BlockRenderContext {
        width,
        theme: Theme::default_dark(),
        color_depth: depth,
        folded: false,
    };
    let mut rows = Vec::new();
    for segment in store.segments() {
        let block = store.block(segment.block_index).expect("segment block");
        rows.extend(layout_segment(block, segment, &context).rows);
    }
    let offsets = rows.iter().map(|row| row.source_byte_offset).collect();
    zen_agent_tui_app::render::BlockLayout {
        metrics: SegmentLayout::new(offsets),
        rows,
    }
}

#[test]
fn textual_core_blocks_keep_semantic_labels_and_roles() {
    for (block, label, role) in fixtures() {
        assert_eq!(block.semantic_label(), label);
        assert_eq!(block.semantic_role(), role);
        let color = layout(&block, 32, false, ColorDepth::Ansi16);
        let plain = layout(&block, 32, false, ColorDepth::NoColor);
        assert!(color.contains(label), "{label}: {color:?}");
        assert_eq!(color, plain);
        assert!(!color.contains(SECRET_SENTINEL));
    }
}

#[test]
fn reasoning_collapses_but_error_never_hides_its_code() {
    let fixtures = fixtures();
    let reasoning = &fixtures[2].0;
    let error = &fixtures[4].0;
    assert_eq!(
        layout(reasoning, 32, true, ColorDepth::Ansi16),
        "reason · collapsed"
    );
    assert!(layout(error, 32, true, ColorDepth::Ansi16).contains("SAFE_ERROR"));
}

#[test]
fn unknown_uses_only_safe_omission_marker() {
    let unknown = fixtures().pop().expect("unknown fixture").0;
    let rendered = layout(&unknown, 40, false, ColorDepth::Ansi16);
    assert!(rendered.contains("omitted"));
    assert!(rendered.contains("[omitted:unknown_or_malformed_payload]"));
    assert!(!rendered.contains(SECRET_SENTINEL));
}

#[test]
fn widths_zero_through_three_hundred_never_overrun_textual_blocks() {
    for (mut block, _, _) in fixtures() {
        match &mut block {
            ConversationBlock::User(block) | ConversationBlock::Assistant(block) => {
                block.text = "你e\u{301}\ncontrol\u{7}tail".to_owned();
            }
            ConversationBlock::Reasoning(block) => {
                block.text = "你e\u{301}\ncontrol\u{7}tail".to_owned();
            }
            _ => {}
        }
        for width in 0..=300 {
            let segment = segment(&block);
            let layout = layout_segment(
                &block,
                &segment,
                &BlockRenderContext {
                    width,
                    theme: Theme::default_dark(),
                    color_depth: ColorDepth::Ansi16,
                    folded: false,
                },
            );
            assert_eq!(layout.metrics.height as usize, layout.rows.len());
            assert!(layout
                .rows
                .iter()
                .all(|row| row.text.width() <= width as usize));
        }
    }
}

fn structured_fixtures() -> Vec<ConversationBlock> {
    vec![
        ConversationBlock::ToolCall(ToolCallBlock {
            meta: meta("tool"),
            tool_name: "shell".to_owned(),
            state: "RUNNING".to_owned(),
            summary: "safe tool summary".to_owned(),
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
            fields: vec![PresentationField {
                key: "mode",
                value: "preview".to_owned(),
            }],
            reason_codes: vec!["READY".to_owned()],
        }),
        ConversationBlock::Diagnostics(DiagnosticsBlock {
            meta: meta("diagnostics"),
            codes: vec!["SAFE_CODE".to_owned()],
            fields: vec![PresentationField {
                key: "budget",
                value: "1/10".to_owned(),
            }],
        }),
    ]
}

#[test]
fn structured_blocks_render_typed_expanded_rows() {
    let rendered = structured_fixtures()
        .iter()
        .map(|block| layout(block, 80, false, ColorDepth::NoColor))
        .collect::<Vec<_>>();
    assert_eq!(rendered[0], "tool shell · RUNNING\nsafe tool summary");
    assert_eq!(
        rendered[1],
        "tool result · 99 bytes · truncated\nsafe result"
    );
    assert_eq!(
        rendered[2],
        "approval · PENDING\nsafe approval\ntarget_kind: command\nreason: POLICY"
    );
    assert_eq!(rendered[3], "task task-1 · RUNNING\nfrom_state: PENDING");
    assert_eq!(
        rendered[4],
        "status readiness · READY\nsafe status\nmode: preview\nreason: READY"
    );
    assert_eq!(rendered[5], "diagnostics\ncode: SAFE_CODE\nbudget: 1/10");
}

#[test]
fn structured_fold_summaries_are_one_row_and_never_collapse_is_honored() {
    let fixtures = structured_fixtures();
    for index in [0, 1] {
        assert_eq!(
            layout(&fixtures[index], 80, true, ColorDepth::Ansi16)
                .lines()
                .count(),
            1
        );
    }
    let approval = layout(&fixtures[2], 80, true, ColorDepth::Ansi16);
    assert!(approval.contains("safe approval"));
    assert!(approval.contains("target_kind: command"));
}

#[test]
fn structured_rows_stay_bounded_and_source_offsets_are_nondecreasing() {
    for block in structured_fixtures() {
        let segment = segment(&block);
        for width in 0..=300 {
            for folded in [false, true] {
                let layout = layout_segment(
                    &block,
                    &segment,
                    &BlockRenderContext {
                        width,
                        theme: Theme::default_dark(),
                        color_depth: ColorDepth::Ansi256,
                        folded,
                    },
                );
                assert!(layout
                    .rows
                    .iter()
                    .all(|row| row.text.width() <= width as usize));
                assert!(
                    layout
                        .metrics
                        .row_source_offsets
                        .windows(2)
                        .all(|pair| pair[0] <= pair[1]),
                    "block={} width={width} folded={folded} offsets={:?}",
                    block.block_id().0,
                    layout.metrics.row_source_offsets
                );
            }
        }
    }
}

#[test]
fn markdown_blocks_keep_semantics_in_color_and_no_color() {
    let source = "# Heading\n\n- item\n\n> quote\n\n`inline` and **strong**\n\n| a | b |\n|---|---|\n| 1 | 2 |";
    for depth in [ColorDepth::Ansi16, ColorDepth::NoColor] {
        let layout = rich_layout(
            ConversationBlock::Assistant(MessageBlock {
                meta: meta("markdown"),
                text: source.to_owned(),
            }),
            40,
            depth,
        );
        let rendered = layout
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("# Heading"));
        assert!(rendered.contains("- item"));
        assert!(rendered.contains("> quote"));
        assert!(rendered.contains("inline"));
        assert!(rendered.contains("a | b"));
        assert!(layout.rows.iter().any(|row| !row.spans.is_empty()));
        assert!(!rendered.contains(SECRET_SENTINEL));
    }
}

#[test]
fn unsafe_markdown_link_target_is_not_rendered() {
    let layout = rich_layout(
        ConversationBlock::Assistant(MessageBlock {
            meta: meta("link"),
            text: format!("[safe label](https://example.com/{SECRET_SENTINEL})"),
        }),
        80,
        ColorDepth::NoColor,
    );
    let rendered = layout
        .rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("safe label"));
    assert!(!rendered.contains(SECRET_SENTINEL));
}

#[test]
fn markdown_control_character_falls_back_to_complete_safe_plain_text() {
    let layout = rich_layout(
        ConversationBlock::Assistant(MessageBlock {
            meta: meta("fallback"),
            text: "prefix\u{7}suffix".to_owned(),
        }),
        40,
        ColorDepth::Ansi16,
    );
    let rendered = layout
        .rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("prefix�"));
    assert!(rendered.contains("suffix"));
    assert!(layout
        .metrics
        .row_source_offsets
        .iter()
        .all(|offset| *offset <= "prefix\u{7}suffix".len()));
}
