use std::fs;
use std::path::Path;

use zen_agent_client::snapshots::ToolCallSnapshot;
use zen_agent_presentation::{
    bound_tool_result_text, project_tool_result_shadow, BlockId, BlockMeta, CollapsePosture,
    MessageBlock, PresentationBlock, ProjectionSession, Sensitivity, ToolResultBlock,
    TOOL_RESULT_MAX_BYTES,
};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{layout_segment, BlockRenderContext};
use zen_agent_tui_app::scrollback::ScrollbackState;
use zen_agent_tui_app::theme::{ColorDepth, Theme};

const RAW_SECRET_SENTINEL: &str = "RAW_SECRET_SENTINEL_DO_NOT_RENDER";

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

#[test]
fn frame_and_future_export_contract_share_exact_safe_tool_result_text() {
    let snapshot = ToolCallSnapshot {
        tool_call_id: "tool-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "shell".to_owned(),
        lifecycle_state: "COMPLETED".to_owned(),
        output_json: format!("prefix-{RAW_SECRET_SENTINEL}-suffix"),
    };
    let document = project_tool_result_shadow(
        &snapshot,
        &mut ProjectionSession::new("tool-result-boundary"),
    );
    let projected = document
        .blocks
        .into_iter()
        .find_map(|block| match block {
            PresentationBlock::ToolResult(block) => Some(block),
            _ => None,
        })
        .expect("tool result projection");
    let block = ConversationBlock::ToolResult(projected.clone());
    assert_eq!(block.safe_text(), projected.text);
    assert!(!block.safe_text().contains(RAW_SECRET_SENTINEL));

    let mut state = ScrollbackState::default();
    state.resize(40, 10);
    state.upsert(block);
    let stored = state.store.blocks().first().expect("stored block");
    let mut source_projection = String::new();
    for segment in state.store.segments() {
        assert!(segment.rich.is_none(), "ToolResult must stay on plain path");
        source_projection.push_str(&stored.safe_text()[segment.source_range.clone()]);
        let layout = layout_segment(
            stored,
            segment,
            &BlockRenderContext {
                width: 40,
                theme: Theme::default_dark(),
                color_depth: ColorDepth::NoColor,
                folded: false,
            },
        );
        assert!(layout.metrics.row_source_offsets.iter().all(|offset| {
            *offset <= stored.safe_text().len() && stored.safe_text().is_char_boundary(*offset)
        }));
    }
    assert_eq!(source_projection, stored.safe_text());
}

#[test]
fn product_paths_expose_no_raw_tool_result_accessor() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for relative in [
        "src/app/state.rs",
        "src/render/block.rs",
        "src/scrollback/store.rs",
    ] {
        let source = fs::read_to_string(root.join(relative)).expect("product source");
        for forbidden in ["payload_json", "raw_tool_result", "unbounded_tool_output"] {
            assert!(
                !source.contains(forbidden),
                "{relative} contains forbidden {forbidden}"
            );
        }
    }
}

#[test]
fn newline_heavy_tool_result_and_one_mib_markdown_keep_height_and_anchor_safe() {
    let raw_tool = "safe-line\n".repeat(10_000);
    let (bounded, truncated, original_bytes) = bound_tool_result_text(&raw_tool);
    assert!(truncated);
    assert!(bounded.len() <= TOOL_RESULT_MAX_BYTES);
    let tool = ConversationBlock::ToolResult(ToolResultBlock {
        meta: meta("tool-result"),
        text: bounded,
        truncated,
        original_bytes,
    });
    let markdown_text = "markdown ".repeat((1024 * 1024 / "markdown ".len()) + 1);
    let markdown_text = markdown_text[..1024 * 1024].to_owned();
    let markdown = ConversationBlock::Assistant(MessageBlock {
        meta: meta("markdown"),
        text: markdown_text,
    });

    for width in 0..=3 {
        let mut state = ScrollbackState::default();
        state.resize(width, 20);
        state.replace_all(vec![tool.clone(), markdown.clone()]);
        assert!(state.heights.all_heights_below(32_768));
        assert_eq!(state.index.len(), state.store.segments().len());
        let anchor = state.viewport.anchor().cloned();
        state.resize(width.saturating_add(1), 20);
        if let Some(anchor) = anchor {
            assert_eq!(
                state
                    .viewport
                    .anchor()
                    .map(|value| &value.segment_id.block_id),
                Some(&anchor.segment_id.block_id)
            );
        } else {
            assert_eq!(width, 0);
        }
    }
}
