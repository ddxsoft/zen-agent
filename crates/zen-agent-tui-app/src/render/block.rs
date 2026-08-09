use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{ConversationBlock, FoldPolicy};
use crate::scrollback::{RenderSegment, SegmentId, SegmentLayout};
use crate::theme::{ColorDepth, Theme, ThemeRole};

use super::fallback::layout_plain_text;
use super::markdown::layout_markdown_segment;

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
    pub spans: Vec<RenderedSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedSpan {
    pub text: String,
    pub role: ThemeRole,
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
            paint_row(&row, ctx.theme, ctx.color_depth).render(row_area, buf);
        }
    }
}

pub fn paint_row(row: &RenderedRow, theme: Theme, depth: ColorDepth) -> Line<'static> {
    if row.spans.is_empty() {
        Line::styled(row.text.clone(), theme.style(row.role, depth))
    } else {
        Line::from(
            row.spans
                .iter()
                .map(|span| Span::styled(span.text.clone(), theme.style(span.role, depth)))
                .collect::<Vec<_>>(),
        )
    }
}

pub fn layout_segment(
    block: &ConversationBlock,
    segment: &RenderSegment,
    ctx: &BlockRenderContext,
) -> BlockLayout {
    if ctx.folded && block.fold_policy() != FoldPolicy::NeverCollapse {
        if segment.source_range.start > 0 {
            return empty_layout();
        }
        let summary = collapsed_summary(block);
        let mut layout = layout_plain_text(
            &summary,
            segment.source_range.start,
            ctx.width,
            "",
            block.semantic_role(),
        );
        layout.rows.truncate(usize::from(ctx.width > 0));
        for row in &mut layout.rows {
            row.source_byte_offset = segment.source_range.start;
        }
        layout.metrics = SegmentLayout::new(
            layout
                .rows
                .iter()
                .map(|row| row.source_byte_offset)
                .collect(),
        );
        return layout;
    }
    if matches!(
        block,
        ConversationBlock::ToolCall(_)
            | ConversationBlock::ToolResult(_)
            | ConversationBlock::Approval(_)
            | ConversationBlock::TaskStatus(_)
            | ConversationBlock::Status(_)
            | ConversationBlock::Diagnostics(_)
    ) {
        return layout_structured(block, segment, ctx);
    }
    if matches!(block, ConversationBlock::Unknown(_)) && segment.source_range.start == 0 {
        let mut header = layout_plain_text(
            block.semantic_label(),
            segment.source_range.start,
            ctx.width,
            "",
            block.semantic_role(),
        );
        for row in &mut header.rows {
            row.source_byte_offset = segment.source_range.start;
        }
        let body = layout_plain_text(
            &block.safe_text()[segment.source_range.clone()],
            segment.source_range.start,
            ctx.width,
            "",
            block.semantic_role(),
        );
        header.rows.extend(body.rows);
        header.metrics = SegmentLayout::new(
            header
                .rows
                .iter()
                .map(|row| row.source_byte_offset)
                .collect(),
        );
        return header;
    }
    if matches!(
        block,
        ConversationBlock::Assistant(_) | ConversationBlock::Reasoning(_)
    ) {
        if let Some(rich) = &segment.rich {
            return layout_markdown_segment(rich, ctx, block.semantic_role());
        }
    }
    let text = &block.safe_text()[segment.source_range.clone()];
    let prefix = if segment.source_range.start == 0 {
        block.semantic_label()
    } else {
        ""
    };
    layout_plain_text(
        text,
        segment.source_range.start,
        ctx.width,
        prefix,
        block.semantic_role(),
    )
}

fn collapsed_summary(block: &ConversationBlock) -> String {
    match block {
        ConversationBlock::ToolCall(block) => {
            format!("tool {} · {}", block.tool_name, block.state)
        }
        ConversationBlock::ToolResult(block) => {
            let suffix = if block.truncated { " · truncated" } else { "" };
            format!("tool result · {} bytes{suffix}", block.original_bytes)
        }
        _ => format!("{} · collapsed", block.semantic_label()),
    }
}

fn layout_structured(
    block: &ConversationBlock,
    segment: &RenderSegment,
    ctx: &BlockRenderContext,
) -> BlockLayout {
    let start = segment.source_range.start;
    let end = segment.source_range.end;
    let first = start == 0;
    let last = end == block.safe_text().len();
    let mut rows = Vec::new();
    match block {
        ConversationBlock::ToolCall(block) => {
            if first {
                append_generated(
                    &mut rows,
                    format!("tool {} · {}", block.tool_name, block.state),
                    start,
                    ctx,
                    ThemeRole::Tool,
                );
            }
            append_source(
                block.summary.as_str(),
                segment,
                ctx,
                ThemeRole::Tool,
                &mut rows,
            );
        }
        ConversationBlock::ToolResult(block) => {
            if first {
                let suffix = if block.truncated { " · truncated" } else { "" };
                append_generated(
                    &mut rows,
                    format!("tool result · {} bytes{suffix}", block.original_bytes),
                    start,
                    ctx,
                    ThemeRole::ToolResult,
                );
            }
            append_source(
                block.text.as_str(),
                segment,
                ctx,
                ThemeRole::ToolResult,
                &mut rows,
            );
        }
        ConversationBlock::Approval(block) => {
            if first {
                append_generated(
                    &mut rows,
                    format!("approval · {}", block.state),
                    start,
                    ctx,
                    ThemeRole::Approval,
                );
            }
            append_source(
                block.summary.as_str(),
                segment,
                ctx,
                ThemeRole::Approval,
                &mut rows,
            );
            if last {
                append_fields(&mut rows, &block.fields, end, ctx, ThemeRole::Approval);
                if let Some(reason) = &block.reason_code {
                    append_generated(
                        &mut rows,
                        format!("reason: {reason}"),
                        end,
                        ctx,
                        ThemeRole::Approval,
                    );
                }
            }
        }
        ConversationBlock::TaskStatus(block) => {
            if first {
                append_generated(
                    &mut rows,
                    format!("task {} · {}", block.task_id, block.state),
                    start,
                    ctx,
                    ThemeRole::Task,
                );
            }
            if last {
                append_fields(&mut rows, &block.fields, end, ctx, ThemeRole::Task);
            }
        }
        ConversationBlock::Status(block) => {
            if first {
                append_generated(
                    &mut rows,
                    format!("status {} · {}", block.category, block.state),
                    start,
                    ctx,
                    ThemeRole::Status,
                );
            }
            append_source(
                block.summary.as_str(),
                segment,
                ctx,
                ThemeRole::Status,
                &mut rows,
            );
            if last {
                append_fields(&mut rows, &block.fields, end, ctx, ThemeRole::Status);
                for reason in &block.reason_codes {
                    append_generated(
                        &mut rows,
                        format!("reason: {reason}"),
                        end,
                        ctx,
                        ThemeRole::Status,
                    );
                }
            }
        }
        ConversationBlock::Diagnostics(block) => {
            if first {
                append_generated(
                    &mut rows,
                    "diagnostics".to_owned(),
                    start,
                    ctx,
                    ThemeRole::Diagnostics,
                );
            }
            if last {
                for code in &block.codes {
                    append_generated(
                        &mut rows,
                        format!("code: {code}"),
                        end,
                        ctx,
                        ThemeRole::Diagnostics,
                    );
                }
                append_fields(&mut rows, &block.fields, end, ctx, ThemeRole::Diagnostics);
            }
        }
        _ => unreachable!("structured layout called with textual block"),
    }
    layout_from_rows(rows)
}

fn append_source(
    text: &str,
    segment: &RenderSegment,
    ctx: &BlockRenderContext,
    role: ThemeRole,
    rows: &mut Vec<RenderedRow>,
) {
    let source = &text[segment.source_range.clone()];
    rows.extend(layout_plain_text(source, segment.source_range.start, ctx.width, "", role).rows);
}

fn append_fields(
    rows: &mut Vec<RenderedRow>,
    fields: &[zen_agent_presentation::PresentationField],
    offset: usize,
    ctx: &BlockRenderContext,
    role: ThemeRole,
) {
    for field in fields {
        append_generated(
            rows,
            format!("{}: {}", field.key, field.value),
            offset,
            ctx,
            role,
        );
    }
}

fn append_generated(
    rows: &mut Vec<RenderedRow>,
    text: String,
    offset: usize,
    ctx: &BlockRenderContext,
    role: ThemeRole,
) {
    let mut generated = layout_plain_text(&text, offset, ctx.width, "", role).rows;
    for row in &mut generated {
        row.source_byte_offset = offset;
    }
    rows.extend(generated);
}

fn layout_from_rows(rows: Vec<RenderedRow>) -> BlockLayout {
    let offsets = rows.iter().map(|row| row.source_byte_offset).collect();
    BlockLayout {
        metrics: SegmentLayout::new(offsets),
        rows,
    }
}

fn empty_layout() -> BlockLayout {
    BlockLayout {
        metrics: SegmentLayout::new(Vec::new()),
        rows: Vec::new(),
    }
}
