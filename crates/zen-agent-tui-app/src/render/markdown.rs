use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser};

use crate::scrollback::MAX_SEGMENT_BYTES;
use crate::theme::ThemeRole;

use super::code::layout_code_fence_segment;
use super::diff::layout_diff_fence_segment;
use super::fallback::layout_plain_text;
use super::{BlockLayout, BlockRenderContext, RenderedSpan};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StreamPosture {
    #[default]
    Streaming,
    Completed,
    Interrupted,
}

pub const INTERRUPTED_VISIBLE_PREFIX: &str = "interrupted · partial";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RichKind {
    Paragraph,
    Heading(u8),
    ListItem,
    Quote,
    TableRow,
    CodeFence,
    DiffFence,
    PlainFallback,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkdownContinuation {
    pub fence_language: Option<String>,
    pub list_depth: u8,
    pub quote_depth: u8,
    pub in_table: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichSpan {
    pub text: String,
    pub role: ThemeRole,
    pub source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichLine {
    pub spans: Vec<RichSpan>,
    pub source_byte_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichSegment {
    pub kind: RichKind,
    pub source_range: Range<usize>,
    pub lines: Vec<RichLine>,
    pub continuation: MarkdownContinuation,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkdownUpdateStats {
    pub parsed_bytes: usize,
    pub reused_frozen_segments: usize,
    pub rebuilt_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownUpdate {
    pub changed_from: usize,
    pub stats: MarkdownUpdateStats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticDocument {
    pub segments: Vec<RichSegment>,
    pub posture: StreamPosture,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkdownStreamState {
    revision: u64,
    text: String,
    posture: StreamPosture,
    frozen: Vec<RichSegment>,
    mutable: Option<RichSegment>,
}

impl MarkdownStreamState {
    pub fn from_streaming(text: &str) -> Self {
        let mut state = Self::default();
        state.update(1, text, StreamPosture::Streaming);
        state
    }

    pub fn from_final(text: &str) -> Self {
        let mut state = Self::default();
        state.update(1, text, StreamPosture::Completed);
        state
    }

    pub fn update(&mut self, revision: u64, text: &str, posture: StreamPosture) -> MarkdownUpdate {
        if revision <= self.revision {
            return MarkdownUpdate {
                changed_from: text.len(),
                stats: MarkdownUpdateStats::default(),
            };
        }
        if text == self.text && posture == self.posture {
            return MarkdownUpdate {
                changed_from: text.len(),
                stats: MarkdownUpdateStats::default(),
            };
        }

        let append_only = self.posture == StreamPosture::Streaming && text.starts_with(&self.text);
        let can_reuse = append_only && posture == StreamPosture::Streaming;
        let changed_from = if can_reuse {
            self.frozen_prefix_end()
        } else {
            0
        };
        let retained = if can_reuse {
            self.frozen.clone()
        } else {
            Vec::new()
        };
        let parsed_bytes = text.len().saturating_sub(changed_from);
        let (mut parsed_frozen, mutable) =
            parse_segments(text, changed_from, posture != StreamPosture::Streaming);

        self.revision = revision;
        self.text.clear();
        self.text.push_str(text);
        self.posture = posture;
        self.frozen = retained;
        let reused_frozen_segments = self.frozen.len();
        self.frozen.append(&mut parsed_frozen);
        self.mutable = mutable;

        MarkdownUpdate {
            changed_from,
            stats: MarkdownUpdateStats {
                parsed_bytes,
                reused_frozen_segments,
                rebuilt_all: !append_only && revision > 1,
            },
        }
    }

    pub fn update_next(&mut self, text: &str, posture: StreamPosture) -> MarkdownUpdate {
        self.update(self.revision.saturating_add(1).max(1), text, posture)
    }

    pub fn semantic_document(&self) -> SemanticDocument {
        let mut segments = self.frozen.clone();
        if let Some(segment) = &self.mutable {
            segments.push(segment.clone());
        }
        if self.posture == StreamPosture::Interrupted {
            prepend_interrupted_marker(&mut segments);
        }
        SemanticDocument {
            segments,
            posture: self.posture,
        }
    }

    pub fn frozen_prefix_end(&self) -> usize {
        self.frozen
            .last()
            .map_or(0, |segment| segment.source_range.end)
    }

    pub fn mutable_tail_start(&self) -> usize {
        self.mutable.as_ref().map_or_else(
            || self.frozen_prefix_end(),
            |segment| segment.source_range.start,
        )
    }

    pub fn mutable_tail_len(&self) -> usize {
        self.mutable
            .as_ref()
            .map_or(0, |segment| segment.source_range.len())
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        self.text.len()
            + self
                .frozen
                .iter()
                .chain(self.mutable.iter())
                .map(estimate_segment_bytes)
                .sum::<usize>()
    }
}

fn parse_segments(
    text: &str,
    source_start: usize,
    freeze_all: bool,
) -> (Vec<RichSegment>, Option<RichSegment>) {
    let tail = &text[source_start..];
    if tail.is_empty() {
        if freeze_all {
            return (vec![rich_segment(text, source_start..source_start)], None);
        }
        return (
            Vec::new(),
            Some(rich_segment(text, source_start..source_start)),
        );
    }

    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut depth = 0_u32;
    let mut checkpoints = Vec::new();
    for (event, range) in Parser::new_ext(tail, options).into_offset_iter() {
        match event {
            Event::Start(_) => depth = depth.saturating_add(1),
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 && (freeze_all || range.end < tail.len()) {
                    checkpoints.push(source_start + range.end);
                }
            }
            _ => {}
        }
    }

    checkpoints.sort_unstable();
    checkpoints.dedup();
    let mut frozen = Vec::new();
    let mut cursor = source_start;
    for checkpoint in checkpoints {
        push_forced_segments(text, &mut cursor, checkpoint, &mut frozen);
        if checkpoint > cursor {
            frozen.push(rich_segment(text, cursor..checkpoint));
            cursor = checkpoint;
        }
    }

    if freeze_all {
        push_forced_segments(text, &mut cursor, text.len(), &mut frozen);
        if cursor < text.len() {
            frozen.push(rich_segment(text, cursor..text.len()));
        }
        return (frozen, None);
    }

    push_forced_segments(text, &mut cursor, text.len(), &mut frozen);
    let mutable = rich_segment(text, cursor..text.len());
    (frozen, Some(mutable))
}

fn push_forced_segments(
    text: &str,
    cursor: &mut usize,
    limit: usize,
    frozen: &mut Vec<RichSegment>,
) {
    while limit.saturating_sub(*cursor) > MAX_SEGMENT_BYTES {
        let mut end = (*cursor + MAX_SEGMENT_BYTES).min(limit);
        while end > *cursor && !text.is_char_boundary(end) {
            end -= 1;
        }
        if let Some(newline) = text[*cursor..end].rfind('\n') {
            let newline_end = *cursor + newline + 1;
            if newline_end > *cursor {
                end = newline_end;
            }
        }
        frozen.push(rich_segment(text, *cursor..end));
        *cursor = end;
    }
}

fn rich_segment(text: &str, source_range: Range<usize>) -> RichSegment {
    let source = &text[source_range.clone()];
    let kind = infer_kind(source);
    let continuation = infer_continuation(source);
    let mut lines = Vec::new();
    let mut relative = 0_usize;
    for line in source.split_inclusive('\n') {
        let visible = line.strip_suffix('\n').unwrap_or(line);
        let start = source_range.start + relative;
        let end = start + visible.len();
        lines.push(RichLine {
            spans: vec![RichSpan {
                text: visible.to_owned(),
                role: ThemeRole::Text,
                source_range: start..end,
            }],
            source_byte_offset: start,
        });
        relative += line.len();
    }
    if lines.is_empty() || source.ends_with('\n') {
        lines.push(RichLine {
            spans: vec![RichSpan {
                text: String::new(),
                role: ThemeRole::Text,
                source_range: source_range.end..source_range.end,
            }],
            source_byte_offset: source_range.end,
        });
    }
    RichSegment {
        kind,
        source_range,
        lines,
        continuation,
    }
}

fn infer_kind(source: &str) -> RichKind {
    let trimmed = source.trim_start();
    if let Some(fence) = trimmed
        .strip_prefix("```")
        .or_else(|| trimmed.strip_prefix("~~~"))
    {
        let language = fence.lines().next().unwrap_or_default().trim();
        return if matches!(language, "diff" | "patch") {
            RichKind::DiffFence
        } else {
            RichKind::CodeFence
        };
    }
    if trimmed.starts_with('#') {
        let level = trimmed
            .chars()
            .take_while(|character| *character == '#')
            .count();
        return RichKind::Heading(level.clamp(1, 6) as u8);
    }
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return RichKind::ListItem;
    }
    if trimmed.starts_with('>') {
        return RichKind::Quote;
    }
    if trimmed.starts_with('|') {
        return RichKind::TableRow;
    }
    if trimmed.is_empty() {
        RichKind::PlainFallback
    } else {
        RichKind::Paragraph
    }
}

fn infer_continuation(source: &str) -> MarkdownContinuation {
    let mut fence_language = None;
    let mut fence_count = 0_usize;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix("```")
            .or_else(|| trimmed.strip_prefix("~~~"))
        {
            fence_count += 1;
            if fence_count % 2 == 1 {
                fence_language = Some(rest.trim().to_owned());
            } else {
                fence_language = None;
            }
        }
    }
    let last = source.lines().last().unwrap_or_default();
    MarkdownContinuation {
        fence_language,
        list_depth: u8::from(last.trim_start().starts_with("- ")),
        quote_depth: last
            .chars()
            .take_while(|character| *character == '>')
            .count() as u8,
        in_table: last.trim_start().starts_with('|'),
    }
}

fn prepend_interrupted_marker(segments: &mut Vec<RichSegment>) {
    if segments.is_empty() {
        segments.push(rich_segment("", 0..0));
    }
    let first = &mut segments[0];
    if first.lines.is_empty() {
        first.lines.push(RichLine {
            spans: Vec::new(),
            source_byte_offset: first.source_range.start,
        });
    }
    first.lines[0].spans.insert(
        0,
        RichSpan {
            text: format!("{INTERRUPTED_VISIBLE_PREFIX} "),
            role: ThemeRole::Muted,
            source_range: first.source_range.start..first.source_range.start,
        },
    );
}

fn estimate_segment_bytes(segment: &RichSegment) -> usize {
    segment
        .lines
        .iter()
        .flat_map(|line| &line.spans)
        .map(|span| span.text.len())
        .sum::<usize>()
        + segment
            .continuation
            .fence_language
            .as_ref()
            .map_or(0, String::len)
}

pub fn layout_markdown_segment(
    segment: &RichSegment,
    ctx: &BlockRenderContext,
    base_role: ThemeRole,
) -> BlockLayout {
    if segment.kind == RichKind::DiffFence {
        return layout_diff_fence_segment(segment, ctx);
    }
    if segment.kind == RichKind::CodeFence {
        return layout_code_fence_segment(segment, ctx);
    }
    let source = rich_segment_source(segment);
    let prefix = if segment.source_range.start == 0 {
        match base_role {
            ThemeRole::Assistant => "assistant",
            ThemeRole::Reasoning => "reason",
            _ => "",
        }
    } else {
        ""
    };

    if source
        .chars()
        .any(|character| character.is_control() && character != '\n')
    {
        return layout_plain_text(
            &source,
            segment.source_range.start,
            ctx.width,
            prefix,
            base_role,
        );
    }

    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let _ = Parser::new_ext(&source, options).count();

    if ctx.width == 0 {
        return BlockLayout {
            metrics: crate::scrollback::SegmentLayout::new(Vec::new()),
            rows: Vec::new(),
        };
    }

    let mut rows = Vec::new();
    let mut source_offset = segment.source_range.start;
    let lines = source.split('\n').collect::<Vec<_>>();
    for (index, line) in lines.iter().enumerate() {
        let visible = semantic_inline_text(line);
        let line_prefix = if index == 0 { prefix } else { "" };
        let mut line_rows =
            layout_plain_text(&visible, source_offset, ctx.width, line_prefix, base_role).rows;
        for row in &mut line_rows {
            row.source_byte_offset = source_offset;
            row.spans = vec![RenderedSpan {
                text: row.text.clone(),
                role: base_role,
            }];
        }
        rows.extend(line_rows);
        if index + 1 < lines.len() {
            source_offset = source_offset.saturating_add(line.len() + 1);
            source_offset = source_offset.min(segment.source_range.end);
        }
    }
    let offsets = rows.iter().map(|row| row.source_byte_offset).collect();
    BlockLayout {
        metrics: crate::scrollback::SegmentLayout::new(offsets),
        rows,
    }
}

pub(crate) fn rich_segment_source(segment: &RichSegment) -> String {
    segment
        .lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn semantic_inline_text(line: &str) -> String {
    let mut output = String::new();
    let mut rest = line;
    while let Some(label_start) = rest.find('[') {
        output.push_str(&escape_visible_text(&rest[..label_start]));
        let after_open = &rest[label_start + 1..];
        let Some(label_end) = after_open.find("](") else {
            output.push_str(&escape_visible_text(&rest[label_start..]));
            return output;
        };
        let label = &after_open[..label_end];
        let destination_start = label_end + 2;
        let destination_tail = &after_open[destination_start..];
        let Some(destination_end) = destination_tail.find(')') else {
            output.push_str(&escape_visible_text(&rest[label_start..]));
            return output;
        };
        let destination = &destination_tail[..destination_end];
        output.push_str(&escape_visible_text(label));
        if let Some(origin) = safe_http_origin(destination) {
            output.push_str(" <");
            output.push_str(&origin);
            output.push('>');
        }
        rest = &destination_tail[destination_end + 1..];
    }
    output.push_str(&escape_visible_text(rest));
    output
}

fn safe_http_origin(destination: &str) -> Option<String> {
    if destination.contains(['?', '#']) {
        return None;
    }
    let (scheme, remainder) = destination
        .strip_prefix("https://")
        .map(|value| ("https", value))
        .or_else(|| {
            destination
                .strip_prefix("http://")
                .map(|value| ("http", value))
        })?;
    let authority = remainder.split('/').next().unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || !authority.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | ':' | '[' | ']')
        })
    {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

fn escape_visible_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '<' => output.push_str("&lt;"),
            character if character.is_control() => output.push('\u{fffd}'),
            character => output.push(character),
        }
    }
    output
}
