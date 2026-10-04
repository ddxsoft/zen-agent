use zen_agent_domain::*;

#[test]
fn refined_threshold_never_fires_below_minimum_tools_or_zero_metrics() {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        preset: MemoryArchivistPreset::Threshold,
        thresholds: MemoryArchivistThresholds {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };
    for tools in [0, 1, 7, 8] {
        let evaluation = evaluate_memory_archivist_threshold(
            &policy,
            MemoryArchivistThresholdInput {
                turn_count: 100,
                tool_call_count: tools,
                context_pressure_basis_points: Some(10_000),
                token_growth: 4000,
                turns_since_last_archivist: 4,
                extraction_in_progress: false,
            },
        );
        assert_eq!(
            evaluation.fired,
            tools == 8,
            "tools={tools}: {evaluation:?}"
        );
        if tools < 8 {
            assert_eq!(evaluation.outcome.as_str(), "minimum_tool_calls_not_met");
        }
    }
    let zero = evaluate_memory_archivist_threshold(
        &policy,
        MemoryArchivistThresholdInput {
            turn_count: 100,
            tool_call_count: 100,
            context_pressure_basis_points: Some(10_000),
            token_growth: 0,
            turns_since_last_archivist: 0,
            extraction_in_progress: false,
        },
    );
    assert!(!zero.fired);
    let mut legacy = policy;
    legacy.thresholds.min_token_growth = 0;
    legacy.thresholds.min_tool_calls = 0;
    legacy.thresholds.min_turns_between = 0;
    let input = MemoryArchivistThresholdInput {
        turn_count: 100,
        tool_call_count: 0,
        context_pressure_basis_points: None,
        token_growth: 0,
        turns_since_last_archivist: 0,
        extraction_in_progress: false,
    };
    assert!(evaluate_memory_archivist_threshold(&legacy, input).fired);
    assert!(
        !evaluate_memory_archivist_threshold(
            &legacy,
            MemoryArchivistThresholdInput {
                extraction_in_progress: true,
                ..input
            }
        )
        .fired
    );
}
