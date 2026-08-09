use unicode_width::UnicodeWidthStr;
use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{
    classify_diff_line, layout_segment, BlockRenderContext, DiffLineKind,
};
use zen_agent_tui_app::scrollback::ScrollbackStore;
use zen_agent_tui_app::theme::{ColorDepth, Theme, ThemeRole};

fn assistant(id: &str, text: &str) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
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

fn render_markdown(source: &str, width: u16, depth: ColorDepth) -> (String, Vec<ThemeRole>) {
    let mut store = ScrollbackStore::default();
    store.upsert(assistant("diff", source));
    let mut text = String::new();
    let mut roles = Vec::new();
    for segment in store.segments() {
        let block = store.block(segment.block_index).expect("block");
        let layout = layout_segment(
            block,
            segment,
            &BlockRenderContext {
                width,
                theme: Theme::default_dark(),
                color_depth: depth,
                folded: false,
            },
        );
        assert!(layout
            .rows
            .iter()
            .all(|row| row.text.width() <= usize::from(width)));
        for row in layout.rows {
            text.push_str(&row.text);
            text.push('\n');
            roles.extend(row.spans.into_iter().map(|span| span.role));
        }
    }
    (text, roles)
}

#[test]
fn diff_fence_uses_line_semantics_in_color_and_no_color() {
    let diff = "```diff\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new\n context\n```";
    for depth in [
        ColorDepth::TrueColor,
        ColorDepth::Ansi256,
        ColorDepth::Ansi16,
        ColorDepth::NoColor,
    ] {
        let (text, roles) = render_markdown(diff, 18, depth);
        assert!(text.contains("--- a/file"));
        assert!(text.contains("+++ b/file"));
        assert!(text.contains("@@ -1 +1 @@"));
        assert!(text.contains("-old"));
        assert!(text.contains("+new"));
        assert!(roles.contains(&ThemeRole::DiffAdded));
        assert!(roles.contains(&ThemeRole::DiffDeleted));
    }
}

#[test]
fn ordinary_plus_minus_text_is_not_inferred_as_diff() {
    let (_, roles) = render_markdown("+ ordinary\n- ordinary", 40, ColorDepth::Ansi16);
    assert!(!roles.contains(&ThemeRole::DiffAdded));
    assert!(!roles.contains(&ThemeRole::DiffDeleted));
}

#[test]
fn header_precedence_and_unknown_context_are_stable() {
    assert_eq!(classify_diff_line("+++ b/file"), DiffLineKind::Header);
    assert_eq!(classify_diff_line("--- a/file"), DiffLineKind::Header);
    assert_eq!(classify_diff_line("+added"), DiffLineKind::Added);
    assert_eq!(classify_diff_line("-deleted"), DiffLineKind::Deleted);
    assert_eq!(classify_diff_line("@@ -1 +1 @@"), DiffLineKind::Hunk);
    for line in [
        "\\ No newline at end of file",
        "Binary files a and b differ",
        "rename from old",
    ] {
        assert_eq!(classify_diff_line(line), DiffLineKind::Context);
    }
}

#[test]
fn narrow_diff_wrap_never_exceeds_width() {
    let diff = "```patch\n+你你你你\n-long-long-long\n```";
    for width in 0..=3 {
        let _ = render_markdown(diff, width, ColorDepth::NoColor);
    }
}
