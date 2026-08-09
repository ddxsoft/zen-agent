use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Widget;

use crate::app::ConversationBlock;
use crate::scrollback::{RenderSegment, SegmentId, SegmentLayout};
use crate::theme::{ColorDepth, Theme, ThemeRole};

use super::fallback::layout_plain_text;

#[derive(Debug, Clone, Copy)]
pub struct BlockRenderContext {
    pub width: u16,
    pub theme: Theme,
    pub color_depth: ColorDepth,
    pub folded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedRow {
    pub text: String,
    pub role: ThemeRole,
    pub source_byte_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLayout {
    pub metrics: SegmentLayout,
    pub rows: Vec<RenderedRow>,
}

pub trait RenderableBlock {
    fn id(&self) -> &SegmentId;
    fn revision(&self) -> u64;
    fn desired_height(&self, ctx: &BlockRenderContext) -> u16;
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: &BlockRenderContext);
}

pub struct SemanticBlock<'a> {
    block: &'a ConversationBlock,
    segment: &'a RenderSegment,
    folded: bool,
}

impl<'a> SemanticBlock<'a> {
    pub const fn new(
        block: &'a ConversationBlock,
        segment: &'a RenderSegment,
        folded: bool,
    ) -> Self {
        Self {
            block,
            segment,
            folded,
        }
    }

    fn layout(&self, ctx: &BlockRenderContext) -> BlockLayout {
        let mut effective = *ctx;
        effective.folded |= self.folded;
        layout_segment(self.block, self.segment, &effective)
    }
}

impl RenderableBlock for SemanticBlock<'_> {
    fn id(&self) -> &SegmentId {
        &self.segment.id
    }

    fn revision(&self) -> u64 {
        self.segment.revision
    }

    fn desired_height(&self, ctx: &BlockRenderContext) -> u16 {
        u16::try_from(self.layout(ctx).metrics.height).expect("segment height contract exceeded")
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: &BlockRenderContext) {
        for (index, row) in self
            .layout(ctx)
            .rows
            .into_iter()
            .take(usize::from(area.height))
            .enumerate()
        {
            let row_area = Rect::new(area.x, area.y + index as u16, area.width, 1);
            Line::styled(row.text, ctx.theme.style(row.role, ctx.color_depth))
                .render(row_area, buf);
        }
    }
}

pub fn layout_segment(
    block: &ConversationBlock,
    segment: &RenderSegment,
    ctx: &BlockRenderContext,
) -> BlockLayout {
    let text = &block.safe_text()[segment.source_range.clone()];
    let prefix = if segment.source_range.start == 0 {
        basic_label(block)
    } else {
        ""
    };
    layout_plain_text(
        text,
        segment.source_range.start,
        ctx.width,
        prefix,
        ThemeRole::Text,
    )
}

fn basic_label(block: &ConversationBlock) -> &'static str {
    match block {
        ConversationBlock::User(_) => "you",
        ConversationBlock::Assistant(_) => "assistant",
        ConversationBlock::Reasoning(_) => "reason",
        ConversationBlock::Notice(_) => "notice",
        ConversationBlock::Error(_) => "error",
        ConversationBlock::Unknown(_) => "omitted",
    }
}
