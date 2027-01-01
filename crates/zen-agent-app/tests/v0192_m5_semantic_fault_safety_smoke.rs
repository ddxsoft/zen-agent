#[path = "support/v0192_m5_semantic.rs"]
mod support;

use std::sync::atomic::Ordering;

use anyhow::Result;
use zen_agent_app::{
    assemble_semantic_candidate_for_test, execute_semantic_fold_for_test,
    extract_semantic_render_input_for_test, SemanticAttemptRegistry,
    SemanticCandidateAssemblyForTest,
};
use zen_agent_domain::{
    FrontierBaseIdentity, SemanticFoldAttemptState, SemanticFoldFallbackReason,
    SemanticFoldRuntimeConfig, SemanticRenderOutput,
};

use support::{config, fixture, SemanticTestStore, StoreMode, TestOutcome, TestRenderer};

#[tokio::test]
async fn preflight_kill_switch_route_policy_guard_and_unsafe_inputs_never_dispatch() -> Result<()> {
    let mut cases: Vec<(
        SemanticFoldRuntimeConfig,
        TestRenderer,
        &str,
        SemanticFoldFallbackReason,
    )> = Vec::new();
    cases.push((
        SemanticFoldRuntimeConfig::default(),
        TestRenderer::new(TestOutcome::Safe),
        "workspace-m5",
        SemanticFoldFallbackReason::Disabled,
    ));
    cases.push((
        config(true),
        TestRenderer::new(TestOutcome::Safe),
        "workspace-m5",
        SemanticFoldFallbackReason::Disabled,
    ));
    // Keep the sealed workspace intact to exercise the policy gate itself.
    let mut not_allowlisted = config(false);
    not_allowlisted.workspace_allowlist = vec!["workspace-other".to_owned()];
    cases.push((
        not_allowlisted,
        TestRenderer::new(TestOutcome::Safe),
        "workspace-m5",
        SemanticFoldFallbackReason::WorkspaceNotAllowlisted,
    ));
    let mut wrong_route = TestRenderer::new(TestOutcome::Safe);
    wrong_route.route.route_id = "secondary".to_owned();
    cases.push((
        config(false),
        wrong_route,
        "workspace-m5",
        SemanticFoldFallbackReason::RouteNotAllowlisted,
    ));
    let mut missing_policy = config(false);
    missing_policy.route_allowlist[0]
        .data_processing_policy_id
        .clear();
    cases.push((
        missing_policy,
        TestRenderer::new(TestOutcome::Safe),
        "workspace-m5",
        SemanticFoldFallbackReason::PolicyMissing,
    ));
    let mut wrong_policy = config(false);
    wrong_policy.route_allowlist[0].data_processing_policy_revision = 2;
    cases.push((
        wrong_policy,
        TestRenderer::new(TestOutcome::Safe),
        "workspace-m5",
        SemanticFoldFallbackReason::PolicyMismatch,
    ));
    let mut guard_denied = TestRenderer::new(TestOutcome::Safe);
    guard_denied.route.max_context_units = Some(640);
    cases.push((
        config(false),
        guard_denied,
        "workspace-m5",
        SemanticFoldFallbackReason::FinalGuardBlocked,
    ));

    for (configuration, renderer, workspace, expected_reason) in cases {
        let (deterministic, rebuild, facts) = fixture()?;
        let expected = serde_json::to_vec(&deterministic)?;
        let result = execute_semantic_fold_for_test(
            &configuration,
            Some(&renderer),
            &SemanticTestStore::new(StoreMode::Normal),
            None,
            workspace,
            "preflight",
            &rebuild,
            deterministic,
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(renderer.calls.load(Ordering::SeqCst), 0);
        assert_eq!(result.semantic_provider_call_count, 0);
        assert_eq!(result.fallback_reason, Some(expected_reason));
        assert_eq!(serde_json::to_vec(&result.selected_draft)?, expected);
    }

    // A caller with a different workspace cannot even select the fallback.
    let (draft, rebuild, facts) = fixture()?;
    let renderer = TestRenderer::new(TestOutcome::Safe);
    let mismatch = execute_semantic_fold_for_test(
        &config(false),
        Some(&renderer),
        &SemanticTestStore::new(StoreMode::Normal),
        None,
        "workspace-other",
        "mismatched-authority",
        &rebuild,
        draft,
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await;
    assert!(matches!(mismatch, Err(e) if e.to_string().contains("frontier authority mismatch")));
    assert_eq!(renderer.calls.load(Ordering::SeqCst), 0);

    for unsafe_value in [
        "contact alice@example.invalid",
        "CONFIDENTIAL internal roadmap",
        "authorization: Bearer synthetic-token",
        r#"{"command":"synthetic"}"#,
    ] {
        let (deterministic, rebuild, mut facts) = fixture()?;
        facts[0].value = unsafe_value.to_owned();
        if unsafe_value.starts_with('{') {
            facts[0].source_kind = zen_agent_domain::FrontierFactSourceKind::AssistantMessage;
        }
        assert!(matches!(
            extract_semantic_render_input_for_test(
                rebuild.selected_range,
                &facts,
                &zen_agent_domain::SemanticFoldPolicy::v0192_canary(),
            ),
            Err(SemanticFoldFallbackReason::ClassificationDenied)
        ));
        // Sealed facts cannot be exchanged after planning. Personal or
        // confidential facts can be retained locally but never dispatched.
        // A credential is already refused by the deterministic planner.
        let credential = unsafe_value.starts_with("authorization:");
        let (deterministic, rebuild, facts) = if credential {
            assert!(support::fixture_with_facts(facts.clone()).is_err());
            (deterministic, rebuild, facts)
        } else {
            support::fixture_with_facts(facts)?
        };
        let renderer = TestRenderer::new(TestOutcome::Safe);
        let result = execute_semantic_fold_for_test(
            &config(false),
            Some(&renderer),
            &SemanticTestStore::new(StoreMode::Normal),
            None,
            "workspace-m5",
            "unsafe-input",
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(renderer.calls.load(Ordering::SeqCst), 0);
        assert_eq!(result.semantic_provider_call_count, 0);
        let (state, reason) = if credential {
            (
                SemanticFoldAttemptState::NotEvaluated,
                SemanticFoldFallbackReason::CandidateInvalid,
            )
        } else {
            (
                SemanticFoldAttemptState::PreflightDenied,
                SemanticFoldFallbackReason::ClassificationDenied,
            )
        };
        assert_eq!(result.attempt_state, state);
        assert_eq!(result.fallback_reason, Some(reason));
        assert!(result.selected_draft == deterministic, "draft changed");
    }
    Ok(())
}

#[tokio::test]
async fn provider_output_and_semantic_store_faults_always_return_exact_fallback() -> Result<()> {
    for (outcome, expected_reason) in [
        (
            TestOutcome::InvalidSchema,
            SemanticFoldFallbackReason::InvalidSchema,
        ),
        (
            TestOutcome::ToolCall,
            SemanticFoldFallbackReason::UnexpectedToolCall,
        ),
        (
            TestOutcome::ProviderFailure,
            SemanticFoldFallbackReason::ProviderFailure,
        ),
        (
            TestOutcome::Output(" \n ".to_owned()),
            SemanticFoldFallbackReason::EmptySummary,
        ),
        (
            TestOutcome::Output("authorization: bearer synthetic".to_owned()),
            SemanticFoldFallbackReason::SecretLikeOutput,
        ),
        (
            TestOutcome::Output(r#"{"raw":"payload"}"#.to_owned()),
            SemanticFoldFallbackReason::PayloadShapedOutput,
        ),
        (
            TestOutcome::Output("x".repeat(2_049)),
            SemanticFoldFallbackReason::OutputOversize,
        ),
    ] {
        let (deterministic, rebuild, facts) = fixture()?;
        let renderer = TestRenderer::new(outcome);
        let result = execute_semantic_fold_for_test(
            &config(false),
            Some(&renderer),
            &SemanticTestStore::new(StoreMode::Normal),
            None,
            "workspace-m5",
            "provider-fault",
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(result.attempt_state, SemanticFoldAttemptState::FellBack);
        assert_eq!(result.fallback_reason, Some(expected_reason));
        assert_eq!(result.selected_draft, deterministic);
        assert_eq!(result.semantic_provider_call_count, 1);
    }

    for (mode, expected_reason, expected_calls) in [
        (
            StoreMode::ReadFail,
            SemanticFoldFallbackReason::BreakerStoreReadFailed,
            0,
        ),
        (
            StoreMode::WriteFail,
            SemanticFoldFallbackReason::BreakerStoreWriteFailed,
            1,
        ),
    ] {
        let (deterministic, rebuild, facts) = fixture()?;
        let renderer = TestRenderer::new(TestOutcome::Safe);
        let store = SemanticTestStore::new(mode);
        let result = execute_semantic_fold_for_test(
            &config(false),
            Some(&renderer),
            &store,
            None,
            "workspace-m5",
            "store-fault",
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(renderer.calls.load(Ordering::SeqCst), expected_calls);
        assert_eq!(result.fallback_reason, Some(expected_reason));
        assert_eq!(result.selected_draft, deterministic);
        assert_eq!(store.non_semantic_writes.load(Ordering::SeqCst), 0);
    }
    Ok(())
}

#[test]
fn range_prefix_protected_and_checkpoint_tampering_stays_on_deterministic_truth() -> Result<()> {
    for mutation in 0..5 {
        let (deterministic, mut rebuild, facts) = fixture()?;
        let input = extract_semantic_render_input_for_test(
            rebuild.selected_range,
            &facts,
            &zen_agent_domain::SemanticFoldPolicy::v0192_canary(),
        )
        .expect("fixture facts must produce semantic input");
        match mutation {
            0 => rebuild.selected_range = zen_agent_domain::SourceSequenceRange::new(1, 6)?,
            1 => rebuild.selected_event_count += 1,
            2 => rebuild.deterministic_draft_digest_sha256 = "0".repeat(64),
            3 => rebuild
                .protected_messages
                .push(zen_agent_domain::ModelMessage::user("tampered")),
            4 => {
                rebuild.base = FrontierBaseIdentity::Absent {
                    session_id: zen_agent_domain::SessionId(uuid::Uuid::from_u128(2)),
                    workspace_id: "workspace-m5".to_owned(),
                    bootstrap_start_sequence_no: 1,
                }
            }
            _ => unreachable!(),
        }
        let assembled = assemble_semantic_candidate_for_test(
            &rebuild,
            deterministic.clone(),
            &input,
            SemanticRenderOutput {
                schema_revision: 1,
                summary: "safe compact result".to_owned(),
            },
        )?;
        let SemanticCandidateAssemblyForTest::Fallback {
            deterministic: returned,
            ..
        } = assembled
        else {
            panic!("tampering must fail closed")
        };
        assert_eq!(returned, deterministic);
    }
    Ok(())
}

#[tokio::test]
async fn duplicate_and_open_breaker_do_not_amplify_or_mutate_other_breakers() -> Result<()> {
    let (deterministic, rebuild, facts) = fixture()?;
    let renderer = TestRenderer::new(TestOutcome::ProviderFailure);
    let store = SemanticTestStore::new(StoreMode::Normal);
    for ordinal in 0..3 {
        let result = execute_semantic_fold_for_test(
            &config(false),
            Some(&renderer),
            &store,
            None,
            "workspace-m5",
            &format!("failure-{ordinal}"),
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(result.selected_draft, deterministic);
    }
    assert_eq!(
        store.breaker().expect("breaker").state,
        zen_agent_domain::SemanticFoldBreakerState::Open
    );
    let blocked = execute_semantic_fold_for_test(
        &config(false),
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "open-breaker",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(
        blocked.fallback_reason,
        Some(SemanticFoldFallbackReason::BreakerOpen)
    );
    assert_eq!(blocked.semantic_provider_call_count, 0);

    let safe_renderer = TestRenderer::new(TestOutcome::Safe);
    let fresh_store = SemanticTestStore::new(StoreMode::Normal);
    let mut registry = SemanticAttemptRegistry::default();
    let first = execute_semantic_fold_for_test(
        &config(false),
        Some(&safe_renderer),
        &fresh_store,
        None,
        "workspace-m5",
        "duplicate",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut registry,
    )
    .await?;
    assert_eq!(first.attempt_state, SemanticFoldAttemptState::Succeeded);
    let duplicate = execute_semantic_fold_for_test(
        &config(false),
        Some(&safe_renderer),
        &fresh_store,
        None,
        "workspace-m5",
        "duplicate",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut registry,
    )
    .await?;
    assert_eq!(
        duplicate.fallback_reason,
        Some(SemanticFoldFallbackReason::DuplicateCandidate)
    );
    assert_eq!(safe_renderer.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fresh_store.non_semantic_writes.load(Ordering::SeqCst), 0);
    Ok(())
}
