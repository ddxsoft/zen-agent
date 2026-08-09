use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{
    layout_segment, BlockRenderContext, CodeLanguage, IncrementalCodeHighlighter,
};
use zen_agent_tui_app::scrollback::ScrollbackStore;
use zen_agent_tui_app::theme::{ColorDepth, Theme, ThemeRole};

fn assistant(text: &str) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId("code".to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: Some(1),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        text: text.to_owned(),
    })
}

#[test]
fn incremental_rust_state_matches_one_shot_lines() {
    let lines = [
        "fn main() {\n",
        "    let value = \"safe\"; // note\n",
        "}\n",
    ];
    let mut streamed = IncrementalCodeHighlighter::new(CodeLanguage::from_fence("rust"));
    let mut streamed_spans = Vec::new();
    for line in lines {
        streamed_spans.extend(streamed.push_line(line));
    }

    let mut one_shot = IncrementalCodeHighlighter::new(CodeLanguage::from_fence("rust"));
    let one_shot_spans = lines
        .into_iter()
        .flat_map(|line| one_shot.push_line(line))
        .collect::<Vec<_>>();

    assert_eq!(streamed_spans, one_shot_spans);
    let roles = streamed_spans
        .iter()
        .map(|span| span.role)
        .collect::<Vec<_>>();
    assert!(roles.contains(&ThemeRole::CodeKeyword));
    assert!(roles.contains(&ThemeRole::CodeString));
    assert!(roles.contains(&ThemeRole::CodeComment));
}

#[test]
fn unknown_language_and_parse_error_preserve_plain_code() {
    for language in ["not-a-language", ""] {
        let mut highlighter = IncrementalCodeHighlighter::new(CodeLanguage::from_fence(language));
        let spans = highlighter.push_line("alpha\u{7}beta");
        assert_eq!(
            spans
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>(),
            "alpha�beta"
        );
        assert!(spans.iter().all(|span| span.role == ThemeRole::Code));
    }
}

#[test]
fn replacement_glyph_does_not_expand_safe_source_ranges() {
    let source = "let value = \"a\u{7}b\";";
    let mut highlighter = IncrementalCodeHighlighter::new(CodeLanguage::from_fence("rust"));
    let spans = highlighter.push_line(source);
    assert!(spans.iter().all(|span| {
        span.source_range.start <= span.source_range.end
            && span.source_range.end <= source.len()
            && source.is_char_boundary(span.source_range.start)
            && source.is_char_boundary(span.source_range.end)
    }));
    assert_eq!(spans.first().map(|span| span.source_range.start), Some(0));
    assert_eq!(
        spans.last().map(|span| span.source_range.end),
        Some(source.len())
    );
    assert!(spans
        .windows(2)
        .all(|pair| pair[0].source_range.end == pair[1].source_range.start));
}

#[test]
fn fenced_code_uses_project_roles_but_keeps_text_in_no_color() {
    let source = "```rust\nfn main() {\n    let value = \"safe\";\n}\n```\n";
    let mut store = ScrollbackStore::default();
    store.upsert(assistant(source));
    for depth in [
        ColorDepth::TrueColor,
        ColorDepth::Ansi256,
        ColorDepth::Ansi16,
        ColorDepth::NoColor,
    ] {
        let mut text = String::new();
        let mut roles = Vec::new();
        for segment in store.segments() {
            let block = store.block(segment.block_index).expect("block");
            let layout = layout_segment(
                block,
                segment,
                &BlockRenderContext {
                    width: 80,
                    theme: Theme::default_dark(),
                    color_depth: depth,
                    folded: false,
                },
            );
            for row in layout.rows {
                text.push_str(&row.text);
                text.push('\n');
                roles.extend(row.spans.into_iter().map(|span| span.role));
            }
        }
        assert!(text.contains("```rust"));
        assert!(text.contains("fn main()"));
        assert!(roles.contains(&ThemeRole::CodeKeyword));
        if depth == ColorDepth::NoColor {
            for role in roles {
                let style = Theme::default_dark().style(role, depth);
                assert_eq!(style.fg, None);
                assert_eq!(style.bg, None);
            }
        }
    }
}
