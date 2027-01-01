use anyhow::Result;
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FinalGuardState,
    FrontierCandidateDraft, FrontierSkipReason, FrontierTerminalReason, GlobalBudgetPlanInput,
    ModelMessage, ModelMessageRole,
};

use crate::{
    context_planning::{
        candidate::{
            active_tool_schema_names, candidates_from_tools, refresh_seed_for_messages,
            seed_from_prompt_sections_and_messages,
        },
        estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
        planner::plan_context_with_estimator,
        renderer::{remeasure_context_plan, render_context_plan},
    },
    final_guard::{evaluate_final_hard_limit, FinalGuardInput},
};

use super::request_rendered_bytes;

#[derive(Debug)]
#[doc(hidden)]
pub struct FrontierCandidateValidationInput<'a> {
    pub draft: FrontierCandidateDraft,
    pub before_request: &'a ChatCompletionRequest,
    pub envelope: &'a ContextBudgetEnvelope,
    pub context_policy: &'a ContextBudgetPolicy,
    pub protected_messages: &'a [ModelMessage],
    pub required_system_fragments: &'a [String],
    pub keep_recent_target_units: u32,
}

#[doc(hidden)]
pub enum FrontierCandidateValidationDecision {
    Valid(FrontierCandidateDraft),
    Skipped(FrontierSkipReason, FrontierCandidateDraft),
    Terminal(FrontierTerminalReason, FrontierCandidateDraft),
}

#[doc(hidden)]
pub fn validate_frontier_candidate(
    input: FrontierCandidateValidationInput<'_>,
) -> Result<FrontierCandidateValidationDecision> {
    let estimator = CharFallbackContextUnitEstimator;
    validate_frontier_candidate_with_estimator(input, &estimator)
}

fn validate_frontier_candidate_with_estimator(
    mut input: FrontierCandidateValidationInput<'_>,
    estimator: &dyn ContextUnitEstimator,
) -> Result<FrontierCandidateValidationDecision> {
    if input.envelope.estimator_revision != estimator.revision() {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::CandidateRerenderFailed,
            input.draft,
        ));
    }
    let base_seed =
        seed_from_prompt_sections_and_messages(&[], &[], input.context_policy, estimator);
    let mut seed =
        refresh_seed_for_messages(&base_seed, &input.draft.candidate_messages, estimator);
    let tool_candidates = match candidates_from_tools(
        &input.before_request.tools,
        estimator,
        &active_tool_schema_names(&input.draft.candidate_messages),
    ) {
        Ok(candidates) => candidates,
        Err(_) => {
            return Ok(FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::CandidateRerenderFailed,
                input.draft,
            ));
        }
    };
    seed.candidates.extend(tool_candidates);
    let plan = match plan_context_with_estimator(
        GlobalBudgetPlanInput {
            envelope: input.envelope.clone(),
            candidates: seed.candidates,
        },
        estimator,
    ) {
        Ok(plan) => plan,
        Err(_) => {
            return Ok(FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::CandidateRerenderFailed,
                input.draft,
            ));
        }
    };
    let rendered =
        match render_context_plan(&plan, &seed.tail_messages, &input.before_request.tools) {
            Ok(request) => request,
            Err(_) => {
                return Ok(FrontierCandidateValidationDecision::Terminal(
                    FrontierTerminalReason::CandidateRerenderFailed,
                    input.draft,
                ));
            }
        };
    let remeasurement = remeasure_context_plan(&plan, &rendered, input.envelope, estimator);
    let guard = evaluate_final_hard_limit(FinalGuardInput {
        estimate: &remeasurement.estimate,
        envelope: input.envelope,
        remaining_reducible_stage_count: 0,
        degraded_stage_count: 0,
    });
    if guard.state != FinalGuardState::Safe {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::CandidateRerenderFailed,
            input.draft,
        ));
    }
    if !protected_messages_are_subsequence(input.protected_messages, &rendered.messages) {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::ProtectedMessageLost,
            input.draft,
        ));
    }
    let rendered_system = rendered
        .messages
        .iter()
        .filter(|message| matches!(message.role, ModelMessageRole::System))
        .map(|message| message.content.as_str())
        .collect::<String>();
    if input
        .required_system_fragments
        .iter()
        .any(|fragment| !rendered_system.contains(fragment))
    {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::ProtectedMessageLost,
            input.draft,
        ));
    }
    let expected_system = input
        .draft
        .candidate_messages
        .iter()
        .filter(|message| message.role == ModelMessageRole::System)
        .map(|message| message.content.as_str())
        .collect::<String>();
    let block = format!(
        "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
        input.draft.encoded_projection
    );
    let original = &input.draft.candidate_messages;
    if expected_system != rendered_system
        || !original
            .iter()
            .any(|m| m.role == ModelMessageRole::System && m.content == block)
        || rendered_system
            .matches("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n")
            .count()
            != 1
        || serde_json::to_string(&input.draft.projection_payload)? != input.draft.encoded_projection
        || original
            .iter()
            .filter(|m| m.role != ModelMessageRole::System)
            .ne(rendered
                .messages
                .iter()
                .filter(|m| m.role != ModelMessageRole::System))
        || !complete_exchanges(original)
    {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::ProtectedMessageLost,
            input.draft,
        ));
    }
    let before_units = estimator
        .estimate_request(input.before_request, input.envelope.protocol_overhead_units)
        .total_input_units;
    let after_units = remeasurement.estimate.total_input_units;
    let after_bytes = request_rendered_bytes(&rendered)?;
    let reaches_target =
        input.draft.evidence.remaining_replay_units <= input.keep_recent_target_units;
    if after_units >= before_units && !reaches_target {
        return Ok(FrontierCandidateValidationDecision::Skipped(
            FrontierSkipReason::NoMeasurableBenefit,
            input.draft,
        ));
    }
    // Keep separate system blocks so that the real provider planner can
    // still identify skills. The render above must be lossless.
    input.draft.evidence.before_request_units = before_units;
    input.draft.evidence.after_request_bytes = Some(after_bytes);
    input.draft.evidence.after_request_units = Some(after_units);
    input.draft.validate()?;
    Ok(FrontierCandidateValidationDecision::Valid(input.draft))
}

fn complete_exchanges(messages: &[ModelMessage]) -> bool {
    let mut pending = std::collections::HashMap::new();
    for message in messages {
        if message.role == ModelMessageRole::Tool {
            if !message.tool_calls.is_empty() {
                return false;
            }
            let Some(name) = message
                .tool_call_id
                .as_deref()
                .and_then(|id| pending.remove(id))
            else {
                return false;
            };
            if message
                .tool_name
                .as_deref()
                .is_some_and(|actual| actual != name)
            {
                return false;
            }
        } else {
            if !pending.is_empty() {
                return false;
            }
            for call in &message.tool_calls {
                let id = call.tool_call_id.as_str();
                if message.role != ModelMessageRole::Assistant
                    || id.trim().is_empty()
                    || id.len() > 256
                    || id.chars().any(char::is_control)
                    || pending.insert(id, call.tool_name.as_str()).is_some()
                {
                    return false;
                }
            }
        }
    }
    pending.is_empty()
}

fn protected_messages_are_subsequence(
    protected_messages: &[ModelMessage],
    rendered_messages: &[ModelMessage],
) -> bool {
    let mut rendered = rendered_messages
        .iter()
        .filter(|message| !matches!(message.role, ModelMessageRole::System));
    protected_messages
        .iter()
        .all(|protected| rendered.by_ref().any(|candidate| candidate == protected))
}

#[cfg(test)]
mod private_tests {
    use super::super::planner::{plan_frontier, FrontierPlanInput};
    use super::{
        validate_frontier_candidate, FrontierCandidateValidationDecision,
        FrontierCandidateValidationInput,
    };
    use crate::context_planning::estimator::{
        CharFallbackContextUnitEstimator, ContextUnitEstimator,
    };
    use anyhow::Result;
    use uuid::Uuid;
    use zen_agent_domain::{
        ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FrontierBaseIdentity,
        FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, FrontierPlanDecision,
        FrontierPlanningPolicy, FrontierProjectionInput, FrontierSkipReason,
        FrontierTerminalReason, InvocationMessageSpan, MessageIndexSpan, ModelMessage,
        ModelToolCall, ReplayFrame, ReplayFrameCoverage, ReplayFrameKind, ReplayProtection,
        ReplayProtectionReason, SessionId, SourceSequenceRange, ToolInputSchema, ToolSpec,
    };

    fn envelope() -> ContextBudgetEnvelope {
        ContextBudgetEnvelope {
            provider_window_units: 2_000,
            effective_window_units: 2_000,
            requested_output_units: 500,
            output_reserve_units: 500,
            provider_input_capacity_units: 1_500,
            tool_schema_reserve_units: 0,
            protocol_overhead_units: 128,
            safety_margin_units: 0,
            hard_input_limit_units: 1_000,
            candidate_capacity_units: 872,
            soft_trigger_units: 500,
            estimator_revision: 1,
            degraded_reason: None,
        }
    }

    fn frame(
        start: i64,
        end: i64,
        message_start: usize,
        message_end: usize,
        protection: ReplayProtection,
    ) -> Result<ReplayFrame> {
        Ok(ReplayFrame {
            coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
            kind: ReplayFrameKind::CompletedTurn,
            estimated_units: 100,
            protection,
            message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
        })
    }

    fn run_plan(
        envelope: &ContextBudgetEnvelope,
        messages: &[ModelMessage],
        frames: &[ReplayFrame],
        facts: &[FrontierFactSeed],
        tools: Vec<ToolSpec>,
    ) -> Result<FrontierPlanDecision> {
        let before_request = ChatCompletionRequest {
            messages: messages.to_vec(),
            tools,
        };
        let context_policy = ContextBudgetPolicy::legacy_default();
        plan_frontier(FrontierPlanInput {
            base: FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            projection: FrontierProjectionInput::Absent,
            frames,
            messages,
            fact_seeds: facts,
            before_request: &before_request,
            envelope,
            context_policy: &context_policy,
            frontier_policy: FrontierPlanningPolicy::v0191_default(),
        })
    }

    fn validated_draft_fixture() -> Result<(
        zen_agent_domain::FrontierCandidateDraft,
        ContextBudgetEnvelope,
    )> {
        let messages = vec![
            ModelMessage::user("old-1"),
            ModelMessage::assistant("old-2"),
            ModelMessage::user("old-3"),
            ModelMessage::assistant("old-4"),
            ModelMessage::user("older-5"),
            ModelMessage::assistant("older-6"),
            ModelMessage::user("recent-user"),
            ModelMessage::assistant("recent-answer"),
            ModelMessage::user("current-user"),
        ];
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(8, 9)?),
            },
        ];
        let facts = vec![FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "goal".to_owned(),
            value: "bounded".to_owned(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::UserMessage,
        }];
        let envelope = envelope();
        let FrontierPlanDecision::Candidate(candidate) =
            run_plan(&envelope, &messages, &frames, &facts, Vec::new())?
        else {
            panic!("fixture must produce candidate");
        };
        Ok((candidate, envelope))
    }

    #[test]
    fn unframed_live_batch_must_be_complete_and_ordered() -> Result<()> {
        let (mut draft, envelope) = validated_draft_fixture()?;
        let call = ModelMessage::assistant_tool_calls(vec![ModelToolCall {
            tool_call_id: "live".into(),
            tool_name: "lookup".into(),
            arguments_json: "{}".into(),
        }]);
        let result = ModelMessage::tool("live", Some("lookup".into()), "ok");
        draft
            .candidate_messages
            .extend([call.clone(), result.clone()]);
        let before = ChatCompletionRequest {
            messages: draft.candidate_messages.clone(),
            tools: vec![],
        };
        let validate = |draft| {
            validate_frontier_candidate(FrontierCandidateValidationInput {
                draft,
                before_request: &before,
                envelope: &envelope,
                context_policy: &ContextBudgetPolicy::legacy_default(),
                protected_messages: &[],
                required_system_fragments: &[],
                keep_recent_target_units: 1000,
            })
        };
        assert!(matches!(
            validate(draft.clone())?,
            FrontierCandidateValidationDecision::Valid(_)
        ));
        draft.candidate_messages.pop();
        assert!(matches!(
            validate(draft.clone())?,
            FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::ProtectedMessageLost,
                _
            )
        ));
        draft.candidate_messages.pop();
        draft.candidate_messages.extend([result, call]);
        assert!(matches!(
            validate(draft)?,
            FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::ProtectedMessageLost,
                _
            )
        ));
        Ok(())
    }

    #[test]
    fn candidate_is_rerendered_and_remeasured_with_messages_tools_and_protocol_overhead(
    ) -> Result<()> {
        let messages = vec![
            ModelMessage::user("old user 1"),
            ModelMessage::assistant("old answer 1"),
            ModelMessage::user("old user 2"),
            ModelMessage::assistant("old answer 2"),
            ModelMessage::user("old user 3"),
            ModelMessage::assistant("old answer 3"),
            ModelMessage::user("protected current user"),
            ModelMessage::assistant("protected recent answer"),
            ModelMessage::user("current invocation user"),
        ];
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(8, 9)?),
            },
        ];
        let facts = vec![FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "goal".to_owned(),
            value: "ship deterministic frontier".to_owned(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::AssistantMessage,
        }];
        let before_request = ChatCompletionRequest {
            messages: messages.clone(),
            tools: vec![ToolSpec::native(
                "lookup",
                "lookup bounded records",
                ToolInputSchema::object(vec![]),
            )],
        };
        let envelope = envelope();
        let context_policy = ContextBudgetPolicy::legacy_default();
        let before = CharFallbackContextUnitEstimator.estimate_request(&before_request, 128);
        let decision = plan_frontier(FrontierPlanInput {
            base: FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            projection: FrontierProjectionInput::Absent,
            frames: &frames,
            messages: &messages,
            fact_seeds: &facts,
            before_request: &before_request,
            envelope: &envelope,
            context_policy: &context_policy,
            frontier_policy: FrontierPlanningPolicy::v0191_default(),
        })?;
        let FrontierPlanDecision::Candidate(candidate) = decision else {
            panic!("expected validated candidate");
        };
        let after_request = ChatCompletionRequest {
            messages: candidate.candidate_messages.clone(),
            tools: before_request.tools.clone(),
        };
        let after = CharFallbackContextUnitEstimator.estimate_request(&after_request, 128);
        assert_eq!(
            candidate.evidence.before_request_units,
            before.total_input_units
        );
        assert_eq!(
            candidate.evidence.after_request_units,
            Some(after.total_input_units)
        );
        assert!(candidate.evidence.before_request_bytes > 0);
        assert!(candidate
            .evidence
            .after_request_bytes
            .is_some_and(|bytes| bytes > 0));
        assert!(after.tool_schema_units > 0);
        assert!(after.protocol_overhead_units > 0);
        Ok(())
    }

    #[test]
    fn estimator_mismatch_and_invalid_tool_catalog_fail_as_sanitized_terminal_decisions(
    ) -> Result<()> {
        let messages = vec![
            ModelMessage::user("old-1"),
            ModelMessage::assistant("old-2"),
            ModelMessage::user("old-3"),
            ModelMessage::assistant("old-4"),
            ModelMessage::user("older-5"),
            ModelMessage::assistant("older-6"),
            ModelMessage::user("recent-user"),
            ModelMessage::assistant("recent-answer"),
            ModelMessage::user("current-user"),
        ];
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(8, 9)?),
            },
        ];
        let facts = vec![FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "goal".to_owned(),
            value: "bounded".to_owned(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::UserMessage,
        }];

        let mut wrong_revision = envelope();
        wrong_revision.estimator_revision = 2;
        assert!(matches!(
            run_plan(&wrong_revision, &messages, &frames, &facts, Vec::new())?,
            FrontierPlanDecision::Terminal {
                reason: FrontierTerminalReason::CandidateRerenderFailed,
                ..
            }
        ));

        let duplicate = ToolSpec::native("duplicate", "first", ToolInputSchema::object(vec![]));
        let duplicate_result = run_plan(
            &envelope(),
            &messages,
            &frames,
            &facts,
            vec![duplicate.clone(), duplicate],
        )?;
        assert!(matches!(
            duplicate_result,
            FrontierPlanDecision::Terminal {
                reason: FrontierTerminalReason::CandidateRerenderFailed,
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn protected_tool_metadata_and_system_fragments_survive_full_rerender() -> Result<()> {
        let protected_call = ModelMessage::assistant_tool_calls(vec![ModelToolCall {
            tool_call_id: "call-fixed".to_owned(),
            tool_name: "lookup".to_owned(),
            arguments_json: r#"{"query":"bounded"}"#.to_owned(),
        }]);
        let protected_tool = ModelMessage::tool(
            "call-fixed",
            Some("lookup".to_owned()),
            "bounded material outcome",
        );
        let messages = vec![
            ModelMessage::system("required-system-fragment"),
            ModelMessage::user("old-1"),
            ModelMessage::assistant("old-2"),
            ModelMessage::user("old-3"),
            ModelMessage::assistant("old-4"),
            protected_call.clone(),
            protected_tool.clone(),
            ModelMessage::user("current-user"),
        ];
        let frames = vec![
            frame(1, 2, 1, 3, ReplayProtection::Foldable)?,
            frame(3, 4, 3, 5, ReplayProtection::Foldable)?,
            frame(
                5,
                6,
                5,
                7,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(7, 8)?),
            },
        ];
        let facts = vec![FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "goal".to_owned(),
            value: "bounded".to_owned(),
            source_range: SourceSequenceRange::new(1, 2)?,
            source_kind: FrontierFactSourceKind::UserMessage,
        }];
        let mut validation_envelope = envelope();
        validation_envelope.soft_trigger_units = 100;
        let decision = run_plan(
            &validation_envelope,
            &messages,
            &frames,
            &facts,
            vec![ToolSpec::native(
                "lookup",
                "lookup",
                ToolInputSchema::object(vec![]),
            )],
        )?;
        let FrontierPlanDecision::Candidate(candidate) = decision else {
            let reason = match decision {
                FrontierPlanDecision::Skipped { reason, .. } => reason.as_str(),
                FrontierPlanDecision::Terminal { reason, .. } => reason.as_str(),
                FrontierPlanDecision::Candidate(_) => unreachable!(),
            };
            panic!("expected candidate, got {reason}");
        };
        assert!(candidate.candidate_messages.iter().any(|message| {
            matches!(message.role, zen_agent_domain::ModelMessageRole::System)
                && message.content.contains("required-system-fragment")
        }));
        let protected = candidate
            .candidate_messages
            .iter()
            .filter(|message| **message == protected_call || **message == protected_tool)
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(protected, vec![protected_call, protected_tool]);
        Ok(())
    }

    #[test]
    fn validator_rejects_no_benefit_hard_limit_and_missing_protected_message() -> Result<()> {
        let (draft, envelope) = validated_draft_fixture()?;
        let context_policy = ContextBudgetPolicy::legacy_default();
        let tiny_before = ChatCompletionRequest {
            messages: Vec::new(),
            tools: Vec::new(),
        };

        let mut no_benefit = draft.clone();
        no_benefit.evidence.remaining_replay_units = 201;
        assert!(matches!(
            validate_frontier_candidate(FrontierCandidateValidationInput {
                draft: no_benefit,
                before_request: &tiny_before,
                envelope: &envelope,
                context_policy: &context_policy,
                protected_messages: &[],
                required_system_fragments: &[],
                keep_recent_target_units: 200,
            })?,
            FrontierCandidateValidationDecision::Skipped(
                FrontierSkipReason::NoMeasurableBenefit,
                _
            )
        ));

        let mut hard_limit = envelope.clone();
        hard_limit.hard_input_limit_units = 1;
        assert!(matches!(
            validate_frontier_candidate(FrontierCandidateValidationInput {
                draft: draft.clone(),
                before_request: &tiny_before,
                envelope: &hard_limit,
                context_policy: &context_policy,
                protected_messages: &[],
                required_system_fragments: &[],
                keep_recent_target_units: 200,
            })?,
            FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::CandidateRerenderFailed,
                _
            )
        ));

        let missing = ModelMessage::tool("missing-call", Some("missing".to_owned()), "missing");
        assert!(matches!(
            validate_frontier_candidate(FrontierCandidateValidationInput {
                draft,
                before_request: &tiny_before,
                envelope: &envelope,
                context_policy: &context_policy,
                protected_messages: &[missing],
                required_system_fragments: &[],
                keep_recent_target_units: 200,
            })?,
            FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::ProtectedMessageLost,
                _
            )
        ));
        Ok(())
    }

    #[test]
    fn materially_smaller_full_request_is_accepted() -> Result<()> {
        let large = "x".repeat(1_200);
        let messages = vec![
            ModelMessage::user(format!("old-1-{large}")),
            ModelMessage::assistant(format!("old-2-{large}")),
            ModelMessage::user(format!("old-3-{large}")),
            ModelMessage::assistant(format!("old-4-{large}")),
            ModelMessage::user("older-5"),
            ModelMessage::assistant("older-6"),
            ModelMessage::user("recent-user"),
            ModelMessage::assistant("recent-answer"),
            ModelMessage::user("current-user"),
        ];
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(8, 9)?),
            },
        ];
        let facts = vec![FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "goal".to_owned(),
            value: "bounded".to_owned(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::UserMessage,
        }];
        let FrontierPlanDecision::Candidate(candidate) =
            run_plan(&envelope(), &messages, &frames, &facts, Vec::new())?
        else {
            panic!("expected smaller validated candidate");
        };
        assert!(
            candidate.evidence.after_request_units.expect("remeasured")
                < candidate.evidence.before_request_units
        );
        Ok(())
    }
}
