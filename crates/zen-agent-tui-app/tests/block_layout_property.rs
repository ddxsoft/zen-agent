use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;
use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{
    layout_segment, BlockRenderContext, RenderableBlock, SemanticBlock,
};
use zen_agent_tui_app::scrollback::{RenderSegment, SegmentId};
use zen_agent_tui_app::theme::{ColorDepth, Theme};

fn assistant(id: &str, text: &str) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: Some(1),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        text: text.to_owned(),
    })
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
