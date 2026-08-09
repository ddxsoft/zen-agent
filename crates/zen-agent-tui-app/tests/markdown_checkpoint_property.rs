use zen_agent_tui_app::render::{MarkdownStreamState, StreamPosture};
use zen_agent_tui_app::scrollback::MAX_SEGMENT_BYTES;

fn deterministic_utf8_chunks(source: &str, seed: u64) -> Vec<&str> {
    if source.is_empty() {
        return Vec::new();
    }

    let boundaries = source
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(source.len()))
        .collect::<Vec<_>>();
    let mut chunks = Vec::new();
    let mut boundary = 0_usize;
    let mut state = seed.wrapping_add(1);
    while boundary + 1 < boundaries.len() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let remaining = boundaries.len() - boundary - 1;
        let step = 1 + (state as usize % remaining.min(11));
        let next = (boundary + step).min(boundaries.len() - 1);
        chunks.push(&source[boundaries[boundary]..boundaries[next]]);
        boundary = next;
    }
    chunks
}

#[test]
fn random_chunks_match_one_shot_final_document() {
    let source = "# title\n\n- one\n- two\n\n> quote\n\n```rust\nfn main() {}\n```\n";
    let expected = MarkdownStreamState::from_final(source).semantic_document();
    for seed in 0..128_u64 {
        let mut state = MarkdownStreamState::default();
        let mut accumulated = String::new();
        for chunk in deterministic_utf8_chunks(source, seed) {
            accumulated.push_str(chunk);
            state.update_next(&accumulated, StreamPosture::Streaming);
        }
        state.update_next(source, StreamPosture::Completed);
        assert_eq!(state.semantic_document(), expected, "seed={seed}");
    }
}

#[test]
fn open_constructs_remain_mutable_until_checkpoint_or_forced_budget_boundary() {
    for source in [
        "```rust\nfn partial() {",
        "- item\n  continued",
        "> quote without final break",
        "| a | b |\n|---|---|\n| 1 |",
    ] {
        let state = MarkdownStreamState::from_streaming(source);
        assert!(state.mutable_tail_start() <= source.len());
        assert!(state.frozen_prefix_end() <= state.mutable_tail_start());
        assert!(state.mutable_tail_len() <= MAX_SEGMENT_BYTES);
    }
}

#[test]
fn same_or_older_revision_is_an_exact_no_op() {
    let mut state = MarkdownStreamState::from_streaming("first\n\nsecond");
    let before = state.clone();
    let update = state.update(1, "replacement", StreamPosture::Completed);
    assert_eq!(state, before);
    assert_eq!(update.changed_from, "replacement".len());
    assert_eq!(update.stats.parsed_bytes, 0);
    assert!(!update.stats.rebuilt_all);
}

#[test]
fn forced_checkpoint_is_utf8_safe_and_bounds_the_mutable_tail() {
    let source = "你".repeat(MAX_SEGMENT_BYTES);
    let state = MarkdownStreamState::from_streaming(&source);
    assert!(source.is_char_boundary(state.frozen_prefix_end()));
    assert!(source.is_char_boundary(state.mutable_tail_start()));
    assert!(state.mutable_tail_len() <= MAX_SEGMENT_BYTES);
}

fn semantic_safe_text(state: &MarkdownStreamState) -> String {
    let mut text = state
        .semantic_document()
        .segments
        .iter()
        .map(|segment| {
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
        })
        .collect::<String>();
    if let Some(without_marker) = text.strip_prefix("interrupted · partial ") {
        text = without_marker.to_owned();
    }
    text
}

#[test]
fn chunk_final_and_interrupted_property_matrix_is_deterministic() {
    let corpus = [
        "# heading\n\nparagraph with **strong** and *emphasis*",
        "- outer\n  - inner\n\n> quote",
        "| a | b |\n|---|---|\n| 1 | 2 |",
        "`inline` and [safe](https://example.com/path)",
        "```rust\nfn main() { let value = \"safe\"; }\n```\n",
        "```unknown\nalpha beta\n```\n",
        "```diff\n-old\n+new\n```\n",
        "wide 你 e\u{301} control\u{7} tail",
    ];
    for source in corpus {
        let expected = MarkdownStreamState::from_final(source).semantic_document();
        for seed in 0..=255_u64 {
            let mut streamed = MarkdownStreamState::default();
            let mut accumulated = String::new();
            for chunk in deterministic_utf8_chunks(source, seed) {
                accumulated.push_str(chunk);
                streamed.update_next(&accumulated, StreamPosture::Streaming);
            }
            streamed.update_next(source, StreamPosture::Completed);
            assert_eq!(streamed.semantic_document(), expected, "seed={seed}");

            let completed_once = streamed.clone();
            let repeated = streamed.update_next(source, StreamPosture::Completed);
            assert_eq!(streamed, completed_once, "final normalize seed={seed}");
            assert_eq!(repeated.stats.parsed_bytes, 0);

            let mut interrupted = MarkdownStreamState::default();
            let mut partial = String::new();
            for chunk in deterministic_utf8_chunks(source, seed) {
                partial.push_str(chunk);
                interrupted.update_next(&partial, StreamPosture::Streaming);
            }
            interrupted.update_next(source, StreamPosture::Interrupted);
            assert_eq!(semantic_safe_text(&interrupted), source, "seed={seed}");
        }
    }
}
