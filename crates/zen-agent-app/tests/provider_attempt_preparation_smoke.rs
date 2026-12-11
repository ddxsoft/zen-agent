use std::time::Duration;

use zen_agent_domain::{
    ContextPlanningRolloutOverride, ContextPlanningRuntimeMode, ContextReductionPolicyOverride,
    EffectiveToolNamePolicy, ModelMessage, ToolInputSchema, ToolSpec,
};
use zen_agent_ports::ModelRouteDescriptor;

fn route(max_context_units: u32) -> ModelRouteDescriptor {
    ModelRouteDescriptor::from_provider_status(
        "primary",
        "test-provider",
        "test-model",
        true,
        false,
        Some(max_context_units),
        Duration::from_secs(1),
        Duration::from_secs(1),
    )
}

fn tool() -> ToolSpec {
    ToolSpec::native("native.echo", "echo", ToolInputSchema::object(Vec::new()))
}

fn input(mode: ContextPlanningRuntimeMode) -> zen_agent_app::ProviderAttemptPreparationTestInput {
    zen_agent_app::ProviderAttemptPreparationTestInput {
        messages: vec![ModelMessage::system("system"), ModelMessage::user("hello")],
        tools: vec![tool()],
        route: route(8_000),
        tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
        mode,
        pipeline_enabled: mode == ContextPlanningRuntimeMode::Planned,
        policy_max_context_units: None,
    }
}

#[tokio::test]
async fn legacy_mode_sends_projected_legacy_request_and_mandatory_guard() {
    let fixture = input(ContextPlanningRuntimeMode::Legacy);
    let projected = zen_agent_app::project_legacy_provider_request_for_test(
        &fixture.messages,
        &fixture.tools,
        fixture.tool_name_policy,
    )
    .expect("projection");
    let prepared = zen_agent_app::prepare_provider_attempt_for_test(fixture)
        .await
        .expect("legacy preparation");

    assert_eq!(prepared.request, projected.request);
    assert_eq!(prepared.request_source, ContextPlanningRuntimeMode::Legacy);
    assert_eq!(prepared.guard_state, "safe");
}

#[tokio::test]
async fn shadow_mode_sends_exact_legacy_request_and_records_bounded_plan_diff() {
    let legacy =
        zen_agent_app::prepare_provider_attempt_for_test(input(ContextPlanningRuntimeMode::Legacy))
            .await
            .expect("legacy");
    let shadow =
        zen_agent_app::prepare_provider_attempt_for_test(input(ContextPlanningRuntimeMode::Shadow))
            .await
            .expect("shadow");

    assert_eq!(shadow.request, legacy.request);
    assert_ne!(shadow.shadow_state, "disabled");
    let debug = format!("{shadow:?}");
    assert!(!debug.contains("hello"));
    assert!(!debug.contains("native.echo"));
}

#[tokio::test]
async fn planned_mode_sends_only_rendered_prompt_assembly_plan() {
    let mut fixture = input(ContextPlanningRuntimeMode::Planned);
    fixture
        .messages
        .insert(1, ModelMessage::user("optional replay ".repeat(800)));
    let legacy =
        zen_agent_app::prepare_provider_attempt_for_test(input(ContextPlanningRuntimeMode::Legacy))
            .await
            .expect("legacy");
    let planned = zen_agent_app::prepare_provider_attempt_for_test(fixture)
        .await
        .expect("planned");

    assert_eq!(planned.request_source, ContextPlanningRuntimeMode::Planned);
    assert_ne!(planned.request, legacy.request);
    assert_eq!(planned.guard_state, "safe");
}

#[tokio::test]
async fn every_mode_blocks_oversized_provider_visible_request() {
    for mode in [
        ContextPlanningRuntimeMode::Legacy,
        ContextPlanningRuntimeMode::Shadow,
        ContextPlanningRuntimeMode::Planned,
    ] {
        let mut fixture = input(mode);
        fixture.route = route(2_048);
        fixture.messages = vec![ModelMessage::user("required ".repeat(2_000))];
        let error = zen_agent_app::prepare_provider_attempt_for_test(fixture)
            .await
            .expect_err("oversized request must be blocked");
        assert!(matches!(
            error.kind.as_str(),
            "final_guard_blocked" | "critical_input_exceeds_budget"
        ));
    }
}

#[tokio::test]
async fn planned_mode_failure_is_typed_and_never_returns_legacy_request() {
    let mut fixture = input(ContextPlanningRuntimeMode::Planned);
    fixture.route = route(2_048);
    fixture.messages = vec![ModelMessage::user("critical ".repeat(2_000))];
    let error = zen_agent_app::prepare_provider_attempt_for_test(fixture)
        .await
        .expect_err("planned preparation must fail closed");

    assert_eq!(error.kind, "critical_input_exceeds_budget");
    assert!(
        error.message.contains("required_units=")
            && error.message.contains("candidate_capacity_units="),
        "{}",
        error.message
    );
    let debug = format!("{error:?}");
    assert!(!debug.contains("critical critical"));
    assert!(!debug.contains("messages"));
}

#[tokio::test]
async fn planned_mode_drops_unused_tool_schemas_instead_of_failing_budget() {
    let mut fixture = input(ContextPlanningRuntimeMode::Planned);
    fixture.route = route(2_048);
    fixture.messages = vec![ModelMessage::user("search jinan weather")];
    fixture.tools = (0..20)
        .map(|index| {
            ToolSpec::native(
                format!("bulk.tool.{index:02}"),
                "schema ".repeat(80),
                ToolInputSchema::object(vec![("q".to_owned(), "string".to_owned())]),
            )
        })
        .collect();
    let prepared = zen_agent_app::prepare_provider_attempt_for_test(fixture)
        .await
        .expect("unused tool schemas must drop rather than fail closed");
    assert_eq!(prepared.request_source, ContextPlanningRuntimeMode::Planned);
    assert!(prepared.request.tools.len() < 20);
}

#[tokio::test]
async fn web_tools_fit_a_small_planned_context() {
    let names = ["native.web.search", "native.web.fetch"];
    let tools: Vec<_> = names
        .iter()
        .map(|name| {
            ToolSpec::native(
                *name,
                "Retrieve public web sources",
                zen_agent_domain::retrieval_input_schema(name).unwrap(),
            )
        })
        .collect();
    let mut legacy_tools = tools.clone();
    let mut legacy_search = legacy_tools[0].input_schema.raw_json_schema.take().unwrap();
    let fields = legacy_search["properties"].as_object_mut().unwrap();
    fields.remove("country");
    fields.remove("chunks_per_source");
    legacy_tools[0].input_schema = ToolInputSchema::from_json_schema(legacy_search).unwrap();

    for window in [2_048, 4_096] {
        let prepare = |tools| {
            let mut fixture = input(ContextPlanningRuntimeMode::Planned);
            fixture.route = route(window);
            fixture.messages = vec![ModelMessage::user(
                "Search the web for current Rust documentation",
            )];
            fixture.tools = tools;
            zen_agent_app::prepare_provider_attempt_for_test(fixture)
        };
        let legacy = prepare(legacy_tools.clone()).await.unwrap();
        let current = prepare(tools.clone()).await.unwrap();
        let names_for =
            |tools: Vec<ToolSpec>| tools.into_iter().map(|spec| spec.name).collect::<Vec<_>>();
        let selected = names_for(current.request.tools);
        assert_eq!(selected, names_for(legacy.request.tools), "window {window}");
        if window == 4_096 {
            assert_eq!(selected.len(), names.len());
        }
    }
}

#[tokio::test]
async fn workspace_rollback_overrides_planned_release_default() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware_with_max_context_units(Some(2_048))
        .await?;
    let started = service.session().start_session().await?;
    let release = service
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "release default")
        .await?;
    assert_eq!(
        release.context_planning_rollout_for_test().0,
        ContextPlanningRuntimeMode::Planned.canonical_name()
    );

    service
        .upsert_workspace_reduction_policy_override_for_test(
            started.workspace_id,
            ContextReductionPolicyOverride {
                planning: Some(ContextPlanningRolloutOverride {
                    planner_enabled: Some(false),
                    shadow_enabled: Some(false),
                    pipeline_enabled: Some(false),
                }),
                ..Default::default()
            },
        )
        .await?;
    let rollback = service
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "workspace rollback")
        .await?;
    assert_eq!(
        rollback.context_planning_rollout_for_test().0,
        ContextPlanningRuntimeMode::Legacy.canonical_name()
    );
    assert_eq!(
        rollback.prompt_trace.context_policy_source,
        "workspace_override"
    );

    assert!(service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!("workspace rollback oversized {}", "required ".repeat(2_000)),
        )
        .await
        .is_err());
    assert!(service.captured_requests_for_test().is_empty());
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "ContextFinalGuardEvaluated"
            && event
                .payload_json
                .contains(r#""provider_call_allowed":false"#)
    }));
    Ok(())
}
