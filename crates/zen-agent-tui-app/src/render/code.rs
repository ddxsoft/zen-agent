use std::sync::OnceLock;

use syntect::parsing::{ParseState, ScopeStack, SyntaxSet};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::scrollback::SegmentLayout;
use crate::theme::ThemeRole;

use super::markdown::{rich_segment_source, RichSegment, RichSpan};
use super::{BlockLayout, BlockRenderContext, RenderedRow, RenderedSpan};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeLanguage {
    Plain,
    Known(String),
}

impl CodeLanguage {
    pub fn from_fence(fence: &str) -> Self {
        let token = fence
            .split_ascii_whitespace()
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if token.is_empty() || syntax_set().find_syntax_by_token(&token).is_none() {
            Self::Plain
        } else {
            Self::Known(token)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncrementalCodeHighlighter {
    language: CodeLanguage,
    parse_state: Option<ParseState>,
    scope_stack: ScopeStack,
    source_offset: usize,
}

impl IncrementalCodeHighlighter {
    pub fn new(language: CodeLanguage) -> Self {
        let parse_state = match &language {
            CodeLanguage::Known(token) => syntax_set()
                .find_syntax_by_token(token)
                .map(ParseState::new),
            CodeLanguage::Plain => None,
        };
        Self {
            language,
            parse_state,
            scope_stack: ScopeStack::new(),
            source_offset: 0,
        }
    }

    pub fn push_line(&mut self, line: &str) -> Vec<RichSpan> {
        let start = self.source_offset;
        self.source_offset = self.source_offset.saturating_add(line.len());
        let Some(parse_state) = self.parse_state.as_mut() else {
            return vec![plain_span(line, start)];
        };
        let changes = match parse_state.parse_line(line, syntax_set()) {
            Ok(changes) => changes,
            Err(_) => {
                self.parse_state = None;
                self.scope_stack = ScopeStack::new();
                return vec![plain_span(line, start)];
            }
        };

        let mut spans = Vec::new();
        let mut cursor = 0_usize;
        for (offset, operation) in changes {
            if offset > cursor {
                push_scope_span(
                    &mut spans,
                    &line[cursor..offset],
                    role_for_scopes(&self.scope_stack),
                    start + cursor,
                );
            }
            if self.scope_stack.apply(&operation).is_err() {
                self.parse_state = None;
                self.scope_stack = ScopeStack::new();
                return vec![plain_span(line, start)];
            }
            cursor = offset;
        }
        if cursor < line.len() {
            push_scope_span(
                &mut spans,
                &line[cursor..],
                role_for_scopes(&self.scope_stack),
                start + cursor,
            );
        }
        if spans.is_empty() {
            spans.push(plain_span(line, start));
        }
        spans
    }

    pub(crate) fn set_source_offset(&mut self, source_offset: usize) {
        self.source_offset = source_offset;
    }

    pub fn language(&self) -> &CodeLanguage {
        &self.language
    }
}

pub fn layout_code_fence_segment(segment: &RichSegment, ctx: &BlockRenderContext) -> BlockLayout {
    if ctx.width == 0 {
        return BlockLayout {
            metrics: SegmentLayout::new(Vec::new()),
            rows: Vec::new(),
        };
    }
    let source = rich_segment_source(segment);
    let lines = source.split('\n').collect::<Vec<_>>();
    let opening = lines.iter().position(|line| fence_language(line).is_some());
    let language = opening
        .and_then(|index| fence_language(lines[index]))
        .or(segment.continuation.fence_language.as_deref())
        .unwrap_or_default();
    let mut highlighter = IncrementalCodeHighlighter::new(CodeLanguage::from_fence(language));
    let mut rows = Vec::new();
    let mut source_offset = segment.source_range.start;
    let mut closed = false;

    for (index, line) in lines.iter().enumerate() {
        let is_opening = opening == Some(index);
        let is_closing =
            opening.is_some_and(|open| index > open) && line.trim_start().starts_with("```");
        let spans =
            if is_opening || is_closing || opening.is_some_and(|open| index < open) || closed {
                vec![RichSpan {
                    text: sanitize_code_text(line),
                    role: ThemeRole::Code,
                    source_range: source_offset..source_offset + line.len(),
                }]
            } else {
                highlighter.set_source_offset(source_offset);
                highlighter.push_line(line)
            };
        let prefix = if index == 0 && segment.source_range.start == 0 {
            "assistant"
        } else {
            ""
        };
        rows.extend(wrap_code_line(&spans, ctx.width, prefix, source_offset));
        closed |= is_closing;
        if index + 1 < lines.len() {
            source_offset = source_offset
                .saturating_add(line.len() + 1)
                .min(segment.source_range.end);
        }
    }
    let offsets = rows.iter().map(|row| row.source_byte_offset).collect();
    BlockLayout {
        metrics: SegmentLayout::new(offsets),
        rows,
    }
}

fn syntax_set() -> &'static SyntaxSet {
    static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn role_for_scopes(scopes: &ScopeStack) -> ThemeRole {
    let scope_names = scopes
        .as_slice()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if scope_names.contains("comment") {
        ThemeRole::CodeComment
    } else if scope_names.contains("string") {
        ThemeRole::CodeString
    } else if scope_names.contains("keyword") || scope_names.contains("storage") {
        ThemeRole::CodeKeyword
    } else {
        ThemeRole::Code
    }
}

fn plain_span(line: &str, source_offset: usize) -> RichSpan {
    RichSpan {
        text: sanitize_code_text(line),
        role: ThemeRole::Code,
        source_range: source_offset..source_offset + line.len(),
    }
}

fn push_scope_span(spans: &mut Vec<RichSpan>, text: &str, role: ThemeRole, source_offset: usize) {
    let source_len = text.len();
    let text = sanitize_code_text(text);
    if let Some(previous) = spans.last_mut().filter(|span| span.role == role) {
        previous.text.push_str(&text);
        previous.source_range.end = source_offset + source_len;
    } else {
        spans.push(RichSpan {
            text,
            role,
            source_range: source_offset..source_offset + source_len,
        });
    }
}

fn sanitize_code_text(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() && !matches!(character, '\n' | '\t') {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}

fn fence_language(line: &str) -> Option<&str> {
    line.trim_start()
        .strip_prefix("```")
        .map(str::trim)
        .filter(|language| !language.is_empty())
}

fn wrap_code_line(
    spans: &[RichSpan],
    width: u16,
    prefix: &str,
    source_offset: usize,
) -> Vec<RenderedRow> {
    let width = usize::from(width);
    let mut rows = Vec::new();
    let mut row_text = String::new();
    let mut row_spans = Vec::new();
    let mut columns = 0_usize;
    if !prefix.is_empty() && prefix.width().saturating_add(1) < width {
        append_rendered_span(
            &mut row_text,
            &mut row_spans,
            format!("{prefix} "),
            ThemeRole::Code,
        );
        columns = row_text.width();
    }
    for span in spans {
        for character in span.text.chars() {
            if character == '\n' {
                continue;
            }
            let rendered = if character.is_control() {
                '\u{fffd}'
            } else {
                character
            };
            let character_width = rendered.width().unwrap_or(1).min(width.max(1));
            if columns > 0 && columns.saturating_add(character_width) > width {
                push_code_row(&mut rows, &mut row_text, &mut row_spans, source_offset);
                columns = 0;
            }
            append_rendered_span(
                &mut row_text,
                &mut row_spans,
                rendered.to_string(),
                span.role,
            );
            columns = columns.saturating_add(character_width);
        }
    }
    if !row_text.is_empty() || rows.is_empty() {
        push_code_row(&mut rows, &mut row_text, &mut row_spans, source_offset);
    }
    rows
}

fn append_rendered_span(
    row_text: &mut String,
    row_spans: &mut Vec<RenderedSpan>,
    text: String,
    role: ThemeRole,
) {
    row_text.push_str(&text);
    if let Some(previous) = row_spans.last_mut().filter(|span| span.role == role) {
        previous.text.push_str(&text);
    } else {
        row_spans.push(RenderedSpan { text, role });
    }
}

fn push_code_row(
    rows: &mut Vec<RenderedRow>,
    row_text: &mut String,
    row_spans: &mut Vec<RenderedSpan>,
    source_offset: usize,
) {
    rows.push(RenderedRow {
        text: std::mem::take(row_text),
        role: ThemeRole::Code,
        source_byte_offset: source_offset,
        spans: std::mem::take(row_spans),
    });
}
