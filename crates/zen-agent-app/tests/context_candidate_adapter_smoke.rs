use std::collections::BTreeSet;

use zen_agent_domain::{
    ContextBudgetPolicy, ContextSectionBudget, ContextSectionPriority, ContextSourceKind,
    ContextTrimStrategy, ModelMessage, ModelToolCall, ToolInputSchema, ToolSpec,
};

use zen_agent_app::{
    compose_prompt_sections_contract_for_test, compose_prompt_sections_for_test,
    context_candidates_from_messages_for_test, context_candidates_from_sections_for_test,
    context_candidates_from_tools_for_test,
    context_candidates_from_tools_with_active_names_for_test, context_source_render_rank_for_test,
    estimate_messages_units_for_test, estimate_request_units_for_test,
    ContextCandidateSectionTestInput,
};

fn section(kind: &str, content: &str) -> ContextCandidateSectionTestInput {
    ContextCandidateSectionTestInput {
        kind: kind.to_owned(),
        content: content.to_owned(),
        source_item_id: Some(format!("source:{kind}")),
        source_sequence_start: None,
        source_sequence_end: None,
    }
}

#[test]
fn prompt_sections_map_to_stable_sources_requirements_and_trim_strategies() {
    let cases = [
        (
            "workspace",
            ContextSourceKind::System,
            true,
            ContextTrimStrategy::RejectIfOversized,
        ),
        (
            "self_improvement_policy",
            ContextSourceKind::System,
            true,
            ContextTrimStrategy::RejectIfOversized,
        ),
        (
            "tool_rules",
            ContextSourceKind::System,
            true,
            ContextTrimStrategy::RejectIfOversized,
        ),
        (
            "compression",
            ContextSourceKind::SessionProjection,
            false,
            ContextTrimStrategy::StructuredTrim,
        ),
        (
            "checkpoint",
            ContextSourceKind::SessionProjection,
            false,
            ContextTrimStrategy::StructuredTrim,
        ),
        (
            "recovery",
            ContextSourceKind::SessionProjection,
            false,
            ContextTrimStrategy::StructuredTrim,
        ),
        (
            "profile",
            ContextSourceKind::Profile,
            false,
            ContextTrimStrategy::TailOrItemTrim,
        ),
        (
            "skill",
            ContextSourceKind::Skill,
            false,
            ContextTrimStrategy::TailOrItemTrim,
        ),
        (
            "skill_index",
            ContextSourceKind::Skill,
            false,
            ContextTrimStrategy::TailOrItemTrim,
        ),
        (
            "memory",
            ContextSourceKind::Memory,
            false,
            ContextTrimStrategy::LowestValueFirst,
        ),
        (
            "memory_evidence",
            ContextSourceKind::Memory,
            false,
            ContextTrimStrategy::LowestValueFirst,
        ),
        (
            "knowledge",
            ContextSourceKind::Knowledge,
            false,
            ContextTrimStrategy::LowestValueFirst,
        ),
        (
            "channel_evidence",
            ContextSourceKind::Knowledge,
            false,
            ContextTrimStrategy::LowestValueFirst,
        ),
    ];
    let inputs = cases
        .iter()
        .map(|(kind, _, _, _)| section(kind, &format!("content:{kind}")))
        .collect();
    let candidates =
        context_candidates_from_sections_for_test(inputs, ContextBudgetPolicy::legacy_default());

    assert_eq!(candidates.len(), cases.len());
    for (kind, source, required, trim) in cases {
        let candidate = candidates
            .iter()
            .find(|candidate| {
                candidate
                    .id
                    .as_str()
                    .starts_with(&format!("section:{kind}"))
            })
            .unwrap_or_else(|| panic!("candidate for {kind}"));
        assert_eq!(candidate.source, source, "source for {kind}");
        assert_eq!(candidate.required, required, "required for {kind}");
        assert_eq!(candidate.trim_strategy, trim, "trim for {kind}");
    }
}

#[test]
fn explicit_section_policy_overrides_priority_and_preserves_both_caps_and_origin() {
    let mut policy = ContextBudgetPolicy::legacy_default();
    policy.section_budgets = vec![ContextSectionBudget {
        kind: "checkpoint".to_owned(),
        priority: ContextSectionPriority::Critical,
        max_rendered_bytes: Some(17),
        max_context_units: Some(5),
    }];
    let mut input = section("checkpoint", "checkpoint content");
    input.source_item_id = Some("projection:checkpoint:7".to_owned());
    input.source_sequence_start = Some(10);
    input.source_sequence_end = Some(20);

    let candidate = context_candidates_from_sections_for_test(vec![input], policy)
        .pop()
        .expect("checkpoint candidate");
    assert_eq!(candidate.priority, ContextSectionPriority::Critical);
    assert_eq!(candidate.max_rendered_bytes, Some(17));
    assert_eq!(candidate.max_units, Some(5));
    assert!(
        !candidate.required,
        "critical priority must not imply required"
    );
    assert_eq!(
        candidate.origin.source_item_id.as_deref(),
        Some("projection:checkpoint:7")
    );
    assert_eq!(candidate.origin.source_sequence_start, Some(10));
    assert_eq!(candidate.origin.source_sequence_end, Some(20));

    for (max_rendered_bytes, max_context_units) in [(Some(9), None), (None, Some(3))] {
        let mut policy = ContextBudgetPolicy::legacy_default();
        policy.section_budgets = vec![ContextSectionBudget {
            kind: "knowledge".to_owned(),
            priority: ContextSectionPriority::High,
            max_rendered_bytes,
            max_context_units,
        }];
        let candidate = context_candidates_from_sections_for_test(
            vec![section("knowledge", "knowledge")],
            policy,
        )
        .pop()
        .expect("knowledge candidate");
        assert_eq!(candidate.max_rendered_bytes, max_rendered_bytes);
        assert_eq!(candidate.max_units, max_context_units);
    }
}

#[test]
fn shared_section_normalization_preserves_legacy_render_and_metadata_contracts() {
    let fixture = vec![
        ("recovery", "recovery"),
        ("memory", "memory"),
        ("workspace", "workspace"),
        ("profile", "profile"),
        ("knowledge", ""),
    ];
    let legacy_system = compose_prompt_sections_for_test(fixture.clone());
    let (system_message, snapshots, dropped_sections) =
        compose_prompt_sections_contract_for_test(fixture);

    assert_eq!(system_message.as_bytes(), legacy_system.as_bytes());
    assert_eq!(
        snapshots
            .iter()
            .map(|snapshot| snapshot.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["workspace", "memory", "profile", "recovery"]
    );
    assert!(snapshots
        .iter()
        .all(|snapshot| snapshot.state == "selected"));
    assert!(dropped_sections.is_empty());
}

#[test]
fn optional_empty_sections_are_omitted_and_section_permutations_are_stable() {
    let policy = ContextBudgetPolicy::legacy_default();
    let first = vec![
        section("memory", "memory"),
        section("knowledge", "knowledge"),
        section("profile", ""),
        section("skill", "skill"),
    ];
    let mut second = first.clone();
    second.reverse();

    let left = context_candidates_from_sections_for_test(first, policy.clone());
    let right = context_candidates_from_sections_for_test(second, policy);
    assert_eq!(left, right);
    assert_eq!(left.len(), 3);
}

#[test]
fn messages_classify_replay_current_user_and_active_tool_chain_with_stable_ids() {
    let messages = vec![
        ModelMessage::system("legacy system"),
        ModelMessage::user("older user"),
        ModelMessage::assistant("completed assistant"),
        ModelMessage::user("current user"),
        ModelMessage::assistant_tool_calls(vec![ModelToolCall {
            tool_call_id: "call-1".to_owned(),
            tool_name: "lookup".to_owned(),
            arguments_json: "{\"q\":\"x\"}".to_owned(),
        }]),
        ModelMessage::tool("call-1", Some("lookup".to_owned()), "tool result"),
    ];

    let candidates = context_candidates_from_messages_for_test(&messages);
    assert_eq!(
        candidates.len(),
        5,
        "system message is supplied by sections"
    );
    assert_eq!(candidates[0].source, ContextSourceKind::Replay);
    assert!(candidates[0].id.as_str().starts_with("message:replay:"));
    assert_eq!(candidates[1].source, ContextSourceKind::Replay);
    assert_eq!(candidates[2].source, ContextSourceKind::CurrentUser);
    assert!(candidates[2].required);
    assert!(candidates[2]
        .id
        .as_str()
        .starts_with("message:current-user:"));
    for candidate in &candidates[3..] {
        assert_eq!(candidate.source, ContextSourceKind::ActiveToolChain);
        assert!(candidate.required);
        assert!(candidate
            .id
            .as_str()
            .starts_with("message:active-tool-chain:"));
        assert!(candidate.estimated_units >= 1);
    }
    assert_eq!(
        candidates[3].estimated_units,
        estimate_messages_units_for_test(&[messages[4].clone()]),
        "assistant tool-call metadata is included in the singleton estimate"
    );
    assert_eq!(
        candidates[4].estimated_units,
        estimate_messages_units_for_test(&[messages[5].clone()]),
        "tool result identifiers are included in the singleton estimate"
    );
    assert_eq!(
        candidates[4].origin.source_item_id.as_deref(),
        Some("message-index:000005")
    );
}

#[test]
fn unused_visible_tools_are_droppable_schema_candidates_and_render_ranks_are_frozen() {
    let tools = vec![
        ToolSpec::native("zeta", "z tool", ToolInputSchema::object(vec![])),
        ToolSpec::native("alpha", "a tool", ToolInputSchema::object(vec![])),
    ];
    let candidates = context_candidates_from_tools_for_test(&tools).expect("tool candidates");
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.id.as_str())
            .collect::<Vec<_>>(),
        vec!["tool-schema:alpha", "tool-schema:zeta"]
    );
    for candidate in &candidates {
        assert_eq!(candidate.source, ContextSourceKind::ToolSchema);
        assert!(!candidate.required);
        assert_eq!(candidate.min_units, 0);
        assert_eq!(
            candidate.trim_strategy,
            ContextTrimStrategy::DropUnusedToolsThenReject
        );
        assert_eq!(candidate.rendered_bytes, candidate.content.len());
        let tool_name = candidate.id.as_str().trim_start_matches("tool-schema:");
        let tool = tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .expect("matching tool fixture");
        let estimate = estimate_request_units_for_test(
            &zen_agent_domain::ChatCompletionRequest {
                messages: Vec::new(),
                tools: vec![tool.clone()],
            },
            0,
        );
        assert_eq!(candidate.estimated_units, estimate.tool_schema_units);
    }

    let active = context_candidates_from_tools_with_active_names_for_test(
        &tools,
        &BTreeSet::from(["zeta".to_owned()]),
    )
    .expect("active tool candidates");
    let zeta = active
        .iter()
        .find(|candidate| candidate.id.as_str() == "tool-schema:zeta")
        .expect("zeta");
    let alpha = active
        .iter()
        .find(|candidate| candidate.id.as_str() == "tool-schema:alpha")
        .expect("alpha");
    assert!(zeta.required);
    assert_eq!(zeta.min_units, zeta.estimated_units);
    assert!(!alpha.required);
    assert_eq!(alpha.min_units, 0);

    let ranks = [
        (ContextSourceKind::System, 10),
        (ContextSourceKind::Profile, 20),
        (ContextSourceKind::Skill, 30),
        (ContextSourceKind::Memory, 40),
        (ContextSourceKind::Knowledge, 50),
        (ContextSourceKind::SessionProjection, 60),
        (ContextSourceKind::Replay, 70),
        (ContextSourceKind::CurrentUser, 80),
        (ContextSourceKind::ActiveToolChain, 90),
        (ContextSourceKind::ToolSchema, 100),
    ];
    for (source, expected) in ranks {
        assert_eq!(context_source_render_rank_for_test(source), expected);
    }
}
