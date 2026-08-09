use std::collections::VecDeque;

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::render::fallback::layout_pending_text;
use crate::render::{layout_segment, BlockRenderContext};
use crate::scrollback::HeightCacheKey;
use crate::theme::ThemeRole;

use super::{panel, RenderContext};
use crate::app::AppState;

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let block = panel("Conversation", context);
    let inner = block.inner(area);
    let capacity = usize::from(inner.height);
    let mut lines = VecDeque::with_capacity(capacity);
    let scrollback = &state.conversation.scrollback;
    let visible = scrollback.viewport.visible_range(&scrollback.index);
    let segments = &scrollback.store.segments()[visible.paint_segments.clone()];
    let render_context = BlockRenderContext {
        width: inner.width,
        theme: context.theme,
        color_depth: context.capabilities.color_depth,
        folded: false,
    };

    'segments: for (visible_segment_index, segment) in segments.iter().enumerate() {
        let conversation_block = scrollback
            .store
            .block(segment.block_index)
            .expect("segment block index is validated");
        let key = HeightCacheKey {
            segment_id: segment.id.clone(),
            revision: segment.revision,
            layout: scrollback.layout,
        };
        let cached_metrics = scrollback
            .heights
            .get(&key)
            .expect("visible layout is prepared");
        let mut segment_context = render_context;
        segment_context.folded = scrollback.viewport.is_folded(conversation_block.block_id());
        let layout = layout_segment(conversation_block, segment, &segment_context);
        debug_assert_eq!(&layout.metrics, cached_metrics);
        for (row_index, row) in layout.rows.into_iter().enumerate() {
            if visible_segment_index == 0 && row_index < visible.first_row_offset as usize {
                continue;
            }
            if lines.len() == capacity {
                break 'segments;
            }
            lines.push_back(Line::styled(
                row.text,
                context
                    .theme
                    .style(row.role, context.capabilities.color_depth),
            ));
        }
    }

    if scrollback.viewport.follow() {
        if let Some(pending) = &state.conversation.pending_user {
            for row in layout_pending_text(&pending.text, inner.width).rows {
                push_line(
                    &mut lines,
                    Line::styled(
                        row.text,
                        context
                            .theme
                            .style(row.role, context.capabilities.color_depth),
                    ),
                    capacity,
                );
            }
        }
    }
    if lines.is_empty() && capacity > 0 {
        lines.push_back(Line::styled(
            "No conversation yet",
            context
                .theme
                .style(ThemeRole::Muted, context.capabilities.color_depth),
        ));
    }

    frame.render_widget(
        Paragraph::new(lines.into_iter().collect::<Vec<_>>()).block(block),
        area,
    );
}

fn push_line(lines: &mut VecDeque<Line<'static>>, line: Line<'static>, capacity: usize) {
    if capacity == 0 {
        return;
    }
    if lines.len() == capacity {
        lines.pop_front();
    }
    lines.push_back(line);
}
