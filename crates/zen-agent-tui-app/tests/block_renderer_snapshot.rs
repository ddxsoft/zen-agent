use unicode_width::UnicodeWidthStr;
use zen_agent_presentation::{
    BlockId, BlockMeta, CollapsePosture, ErrorBlock, MessageBlock, NoticeBlock, ReasoningBlock,
    Sensitivity, UnknownBlock,
};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{layout_segment, BlockRenderContext};
use zen_agent_tui_app::scrollback::{RenderSegment, SegmentId};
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
