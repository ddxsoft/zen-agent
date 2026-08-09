use std::time::Instant;

use zen_agent_tui_app::render::{MarkdownStreamState, StreamPosture};
use zen_agent_tui_app::scrollback::MAX_SEGMENT_BYTES;

const ONE_MIB: usize = 1024 * 1024;

fn one_mib_checkpoint_markdown() -> String {
    let mut source = String::with_capacity(ONE_MIB);
    let block = format!("{}\n\n", "p".repeat(MAX_SEGMENT_BYTES - 2));
    let checkpoint_target = ONE_MIB - 4 * 1024;
    while source.len() + block.len() <= checkpoint_target {
        source.push_str(&block);
    }
    let final_checkpoint_bytes = checkpoint_target - source.len();
    source.push_str(&"q".repeat(final_checkpoint_bytes - 2));
    source.push_str("\n\n");
    source.push_str(&"t".repeat(ONE_MIB - source.len()));
    source
}

#[test]
fn one_mib_markdown_and_single_character_deltas_are_bounded() {
    let source = one_mib_checkpoint_markdown();
    assert_eq!(source.len(), ONE_MIB);
    let started = Instant::now();
    let mut state = MarkdownStreamState::from_streaming(&source);
    let frozen = state.frozen_prefix_end();
    let memory_before = state.estimated_heap_bytes();
    let mut accumulated = source;
    let mut max_parsed = 0_usize;
    let mut frozen_segments_reused = 0_usize;
    for _ in 0..1_000 {
        accumulated.push('x');
        let update = state.update_next(&accumulated, StreamPosture::Streaming);
        max_parsed = max_parsed.max(update.stats.parsed_bytes);
        frozen_segments_reused = frozen_segments_reused.max(update.stats.reused_frozen_segments);
    }
    let memory_after = state.estimated_heap_bytes();
    let heap_growth = memory_after.saturating_sub(memory_before);
    assert_eq!(state.frozen_prefix_end(), frozen);
    assert!(max_parsed <= MAX_SEGMENT_BYTES + 4);
    assert!(memory_after <= memory_before + 256 * 1024);
    assert!(frozen_segments_reused > 0);
    println!("markdown_bytes={ONE_MIB}");
    println!("delta_count=1000");
    println!("max_delta_parsed_bytes={max_parsed}");
    println!("frozen_segments_reused={frozen_segments_reused}");
    println!("heap_growth_bytes={heap_growth}");
    println!("elapsed_ms={}", started.elapsed().as_millis());
}
