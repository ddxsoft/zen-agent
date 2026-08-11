use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zen_agent_presentation::ChatEventInput;
use zen_agent_presentation::ChatEventPayload;
use zen_agent_presentation::{
    bound_tool_result_text, BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity,
    ToolResultBlock,
};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::app::{
    reduce, Action, AppState, DirtyRegions, SessionAction, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectExecutor, EffectId, EffectResult, EffectScope,
};
use zen_agent_tui_app::render::{
    layout_segment, paint_row, BlockRenderContext, MarkdownStreamState, StreamPosture,
};
use zen_agent_tui_app::runtime::{
    CycleControl, EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeRenderer,
    ScopedServiceBatch, TimerEvent, SERVICE_EVENTS_PER_CYCLE, SERVICE_QUEUE_CAPACITY,
};
use zen_agent_tui_app::scrollback::{ScrollbackState, MAX_SEGMENT_BYTES};
use zen_agent_tui_app::theme::{ColorDepth, Theme};

const ONE_MIB: usize = 1024 * 1024;
const P95_INTERACTION_US: u128 = 16_000;
const P95_INPUT_US: u128 = 50_000;
const HEAP_GROWTH_BUDGET_BYTES: usize = 256 * 1024;

fn emit(scenario: &str, samples: usize, p95_us: u128, threshold_us: u128) {
    println!(
        "M6_PERF scenario={scenario} samples={samples} p95_us={p95_us} threshold_us={threshold_us} result=PASS"
    );
    let baseline = match scenario {
        "stable_scroll_visible_query" => Some(2_u128),
        "one_mib_markdown_thousand_deltas" => Some(166),
        "large_tool_result_diff_render" => Some(16_573),
        "token_flood_input_visibility" => Some(5_257),
        "no_change_zero_draw_projection" => Some(0),
        _ => None,
    };
    let baseline_text = baseline
        .map(|value| value.to_string())
        .unwrap_or_else(|| "na".to_owned());
    let regression_text = baseline
        .filter(|value| *value > 0)
        .map(|value| p95_us.saturating_sub(value).saturating_mul(10_000) / value)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "na".to_owned());
    println!(
        "M3_PERF scenario={scenario} samples={samples} p95_us={p95_us} absolute_limit_us={threshold_us} baseline_us={baseline_text} regression_basis_points={regression_text} result=PASS"
    );
}

fn percentile_us(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() * 95 / 100).saturating_sub(1)]
}

fn assistant(id: usize, revision: u64, text: String) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(format!("message-{id}")),
            revision,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        text,
    })
}

fn ten_thousand_blocks() -> ScrollbackState {
    let mut state = ScrollbackState::default();
    state.resize(80, 20);
    state.replace_all(
        (0..10_000)
            .map(|id| assistant(id, 1, format!("message-{id}")))
            .collect(),
    );
    state.follow_latest();
    state
}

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

type DrawInstants = Arc<Mutex<Vec<Instant>>>;

#[derive(Clone, Default)]
struct NoIoDispatcher {
    effects: Arc<Mutex<Vec<Effect>>>,
}

impl EffectDispatcher for NoIoDispatcher {
    fn dispatch(&mut self, effect: Effect) {
        self.effects.lock().expect("effects lock").push(effect);
    }
}

#[derive(Clone, Default)]
struct CountingRenderer {
    draws: DrawInstants,
}

impl RuntimeRenderer for CountingRenderer {
    type Error = Infallible;

    fn draw(&mut self, _state: &AppState) -> Result<(), Self::Error> {
        self.draws.lock().expect("draws lock").push(Instant::now());
        Ok(())
    }
}

struct PerfHarness {
    driver: RuntimeDriver<NoIoDispatcher, CountingRenderer>,
    ingress: RuntimeIngress,
    draws: DrawInstants,
    scope: EffectScope,
    watch_id: EffectId,
    session_id: String,
}

impl PerfHarness {
    async fn new() -> Self {
        let mut state = AppState::default();
        let selection = reduce(
            &mut state,
            Action::Session(SessionAction::Select("session-1".to_owned())),
        );
        let load = selection.effects[1].clone();
        let scope = state.effect_scope();

        let (_executor, completion_rx) = EffectExecutor::new();
        let (ingress, queues) = RuntimeIngress::new(completion_rx);
        let dispatcher = NoIoDispatcher::default();
        let renderer = CountingRenderer::default();
        let effects = dispatcher.effects.clone();
        let draws = renderer.draws.clone();
        let mut driver = RuntimeDriver::new(state, queues, dispatcher, renderer);

        assert_eq!(
            driver.dispatch_action(Action::EffectCompleted(EffectCompletion {
                id: load.id,
                scope: load.scope,
                result: EffectResult::SessionLoaded {
                    session_id: "session-1".to_owned(),
                    blocks: Vec::new(),
                    applied_sequence: 0,
                    pending_approval: None,
                },
            })),
            CycleControl::Continue
        );
        let watch_id = effects.lock().expect("effects lock").last().unwrap().id;
        driver.run_cycle().await.expect("bootstrap cycle");
        assert_eq!(driver.state().dirty, DirtyRegions::NONE);

        Self {
            driver,
            ingress,
            draws,
            scope,
            watch_id,
            session_id: "session-1".to_owned(),
        }
    }

    fn batch(&self, events: Vec<ChatEventInput>) -> ScopedServiceBatch {
        ScopedServiceBatch {
            effect_id: self.watch_id,
            scope: self.scope.clone(),
            session_id: self.session_id.clone(),
            effective_mode: WatchMode::Stream,
            notice_code: None,
            events,
        }
    }

    fn draw_count(&self) -> usize {
        self.draws.lock().expect("draws lock").len()
    }
}

fn delta(session_id: &str, sequence_no: u64) -> ChatEventInput {
    ChatEventInput {
        session_id: session_id.to_owned(),
        sequence_no,
        event_type: "AssistantDelta".to_owned(),
        recorded_at: format!("2026-08-08T00:00:{:02}Z", sequence_no % 60),
        payload: ChatEventPayload::AssistantDelta {
            stream_id: "turn-1".to_owned(),
            accumulated_text: format!("text-{sequence_no}"),
        },
    }
}

#[test]
fn stable_scroll_and_visible_query_p95_are_below_16_ms() {
    let mut state = ten_thousand_blocks();
    let mut samples = Vec::with_capacity(200);
    for index in 0..200 {
        let started = Instant::now();
        if index % 2 == 0 {
            state.scroll_by_rows(3);
        } else {
            state.scroll_by_rows(-3);
        }
        std::hint::black_box(state.viewport.visible_range(&state.index));
        samples.push(started.elapsed().as_micros());
    }
    let p95_us = percentile_us(&mut samples);
    assert!(
        p95_us <= P95_INTERACTION_US,
        "stable scroll/visible query p95 {p95_us}us exceeds {P95_INTERACTION_US}us"
    );
    emit(
        "stable_scroll_visible_query",
        samples.len(),
        p95_us,
        P95_INTERACTION_US,
    );
}

#[test]
fn one_mib_markdown_and_one_thousand_deltas_reuse_frozen_prefix() {
    let source = one_mib_checkpoint_markdown();
    assert_eq!(source.len(), ONE_MIB);
    let mut state = MarkdownStreamState::from_streaming(&source);
    let frozen = state.frozen_prefix_end();
    let memory_before = state.estimated_heap_bytes();
    let mut accumulated = source;
    let mut max_parsed = 0_usize;
    let mut frozen_segments_reused = 0_usize;
    let mut samples = Vec::with_capacity(1_000);
    for _ in 0..1_000 {
        accumulated.push('x');
        let started = Instant::now();
        let update = state.update_next(&accumulated, StreamPosture::Streaming);
        samples.push(started.elapsed().as_micros());
        max_parsed = max_parsed.max(update.stats.parsed_bytes);
        frozen_segments_reused = frozen_segments_reused.max(update.stats.reused_frozen_segments);
    }
    let heap_growth = state.estimated_heap_bytes().saturating_sub(memory_before);
    assert_eq!(state.frozen_prefix_end(), frozen);
    assert!(
        max_parsed <= MAX_SEGMENT_BYTES + 4,
        "parsed_bytes {max_parsed} exceeds 16KiB+4"
    );
    assert!(heap_growth <= HEAP_GROWTH_BUDGET_BYTES);
    assert!(frozen_segments_reused > 0);
    let p95_us = percentile_us(&mut samples);
    assert!(p95_us <= P95_INTERACTION_US);
    emit(
        "one_mib_markdown_thousand_deltas",
        samples.len(),
        p95_us,
        P95_INTERACTION_US,
    );
}

#[test]
fn large_tool_result_and_diff_render_without_unbounded_growth() {
    let raw_tool = "safe-line\n".repeat(20_000);
    let (bounded, truncated, original_bytes) = bound_tool_result_text(&raw_tool);
    assert!(truncated);
    let tool = ConversationBlock::ToolResult(ToolResultBlock {
        meta: BlockMeta {
            id: BlockId("tool-result".to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: Some(1),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        text: bounded,
        truncated,
        original_bytes,
    });
    let diff_text = format!(
        "```diff\n{}\n```\n",
        (0..2_000)
            .map(|index| {
                if index % 2 == 0 {
                    format!("+added-line-{index}")
                } else {
                    format!("-removed-line-{index}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    );
    let diff = ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId("diff-block".to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: Some(2),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        text: diff_text,
    });

    let mut state = ScrollbackState::default();
    state.resize(100, 30);
    state.replace_all(vec![tool, diff]);
    let before = state.render_work_counters();
    let heap_proxy_before = state.store.segments().len() + state.index.len();
    let mut samples = Vec::with_capacity(50);
    let ctx = BlockRenderContext {
        width: 100,
        theme: Theme::default_dark(),
        color_depth: ColorDepth::TrueColor,
        folded: false,
    };
    for _ in 0..50 {
        let started = Instant::now();
        let mut painted = 0_u64;
        for segment in state.store.segments() {
            let block = state
                .store
                .block(segment.block_index)
                .expect("segment block");
            let layout = layout_segment(block, segment, &ctx);
            for row in &layout.rows {
                std::hint::black_box(paint_row(row, ctx.theme, ctx.color_depth));
                painted = painted.saturating_add(1);
            }
        }
        samples.push(started.elapsed().as_micros());
        std::hint::black_box(painted);
        // Force width changes so scrollback reflow observes layout work.
        assert!(state.resize(101, 30));
        assert!(state.resize(100, 30));
    }
    let after = state.render_work_counters();
    let heap_proxy_after = state.store.segments().len() + state.index.len();
    assert_eq!(
        heap_proxy_after, heap_proxy_before,
        "repeated render must not grow segment/index cardinality"
    );
    assert!(
        after.laid_out_segments > before.laid_out_segments,
        "layout work counters must increase for large tool/diff renders"
    );
    assert!(after.painted_rows > before.painted_rows);
    let p95_us = percentile_us(&mut samples);
    assert!(p95_us <= P95_INTERACTION_US * 20);
    emit(
        "large_tool_result_diff_render",
        samples.len(),
        p95_us,
        P95_INTERACTION_US * 20,
    );
}

#[tokio::test(flavor = "current_thread")]
async fn token_flood_input_visibility_p95_is_below_50_ms() {
    let mut harness = PerfHarness::new().await;
    let mut samples = Vec::with_capacity(32);
    for round in 0..32_u64 {
        for sequence in 1..=SERVICE_QUEUE_CAPACITY as u64 {
            harness
                .ingress
                .try_send_service(harness.batch(vec![delta(
                    "session-1",
                    round * SERVICE_QUEUE_CAPACITY as u64 + sequence,
                )]))
                .expect("service flood must enqueue");
        }
        harness
            .ingress
            .send_terminal(TerminalAction::Resized {
                width: 100 + (round as u16 % 4),
                height: 24,
            })
            .await
            .expect("terminal under flood");
        let started = Instant::now();
        let report = tokio::time::timeout(Duration::from_secs(5), harness.driver.run_cycle())
            .await
            .expect("cycle deadline")
            .expect("cycle ok");
        samples.push(started.elapsed().as_micros());
        assert!(report.terminal_checks >= 1);
        assert!(report.service_events <= SERVICE_EVENTS_PER_CYCLE);
        assert_eq!(
            harness.driver.terminal_size(),
            Some((100 + (round as u16 % 4), 24))
        );
        loop {
            let drained = harness.driver.run_cycle().await.expect("drain");
            if drained.service_events == 0 {
                break;
            }
        }
    }
    let p95_us = percentile_us(&mut samples);
    assert!(
        p95_us <= P95_INPUT_US,
        "token-flood input visibility p95 {p95_us}us exceeds {P95_INPUT_US}us"
    );
    emit(
        "token_flood_input_visibility",
        samples.len(),
        p95_us,
        P95_INPUT_US,
    );
}

#[tokio::test(flavor = "current_thread")]
async fn no_change_cycles_emit_zero_draws_and_zero_projection_work() {
    let mut harness = PerfHarness::new().await;
    let draws_before = harness.draw_count();
    let counters_before = harness
        .driver
        .state()
        .conversation
        .scrollback
        .render_work_counters();
    let started = Instant::now();

    for _ in 0..1_000 {
        assert!(started.elapsed() <= Duration::from_secs(5));
        harness
            .ingress
            .publish_timer(TimerEvent::Tick(Instant::now()));
        let tick = harness.driver.run_cycle().await.expect("tick cycle");
        assert_eq!(tick.draws, 0);

        harness
            .ingress
            .send_service(harness.batch(vec![delta("session-1", 0)]))
            .await
            .expect("duplicate delta");
        let duplicate = harness.driver.run_cycle().await.expect("duplicate cycle");
        assert_eq!(duplicate.draws, 0);
    }

    let draw_delta = harness.draw_count() - draws_before;
    assert_eq!(draw_delta, 0);
    let counters_after = harness
        .driver
        .state()
        .conversation
        .scrollback
        .render_work_counters();
    assert_eq!(
        counters_after, counters_before,
        "no-change cycles must not perform projection/layout/paint work"
    );
    emit("no_change_zero_draw_projection", 1_000, 0, 0);
}
