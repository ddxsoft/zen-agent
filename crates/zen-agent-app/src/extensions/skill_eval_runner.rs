use std::path::Path;
use std::time::{Duration, Instant};

use zen_agent_adapters::skill_eval::{
    load_eval_baseline, load_skill_eval_context, validate_eval_baseline, SkillEvalContext,
    SkillEvalError,
};
use zen_agent_domain::{
    compare_eval_baseline, extract_strict_json_object, sanitize_failure_reason,
    ChatCompletionOutcome, ChatCompletionRequest, ModelMessage, SkillEvalCaseInput,
    SkillEvalCaseResult, SkillEvalMode, SkillEvalModelIdentity, SkillEvalReport,
};
use zen_agent_ports::{ChatModelPort, ModelAttemptContext, ModelRouteDescriptor, NormalizedProviderUsage};

pub const DEFAULT_LIVE_EVAL_MAX_CASES: usize = 10;
pub const MAX_LIVE_EVAL_CASES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSkillEvalOptions {
    pub max_cases: Option<usize>,
    pub provider: String,
    pub model: String,
    pub timeout_secs: Option<u64>,
}

pub async fn run_skill_eval_live_with_model(
    package_dir: &Path,
    dataset_path: Option<&Path>,
    baseline_path: Option<&Path>,
    model: &dyn ChatModelPort,
    options: &LiveSkillEvalOptions,
) -> Result<SkillEvalReport, SkillEvalError> {
    let max_cases = options.max_cases.unwrap_or(DEFAULT_LIVE_EVAL_MAX_CASES);
    if max_cases == 0 || max_cases > MAX_LIVE_EVAL_CASES {
        return Err(SkillEvalError::new(
            "skill.eval.invalid_max_cases",
            format!("--max-cases must be between 1 and {MAX_LIVE_EVAL_CASES}"),
        ));
    }
    let context = load_skill_eval_context(package_dir, dataset_path).await?;
    let baseline = match baseline_path {
        Some(path) => {
            let report = load_eval_baseline(path)?;
            validate_eval_baseline(
                &report,
                &context.descriptor.metadata.name,
                SkillEvalMode::LiveModel,
                &context.case_digests(max_cases),
            )?;
            Some(report)
        }
        None => None,
    };
    let system_prompt = build_live_eval_system_prompt(&context);
    let selected = context
        .cases()
        .iter()
        .take(max_cases)
        .collect::<Vec<_>>();
    let mut results = Vec::with_capacity(selected.len());
    for (case_index, case) in selected.into_iter().enumerate() {
        results.push(
            run_live_case(&context, case, case_index, &system_prompt, model, options).await,
        );
    }
    let mut report = context.build_report(
        SkillEvalMode::LiveModel,
        Some(SkillEvalModelIdentity {
            provider: options.provider.clone(),
            model: options.model.clone(),
        }),
        results,
    );
    if let Some(baseline) = baseline.as_ref() {
        report.baseline_diff = Some(compare_eval_baseline(baseline, &report));
    }
    Ok(report)
}

fn build_live_eval_system_prompt(context: &SkillEvalContext) -> String {
    let mut prompt = String::new();
    prompt.push_str(
        "You are replaying a skill package evaluation in a single-turn, tool-free session.\n",
    );
    prompt.push_str(
        "Do not call tools. Respond with exactly one strict JSON object that conforms to the output schema, with no prose or Markdown fences.\n\n",
    );
    prompt.push_str("# Skill instructions\n");
    prompt.push_str(&context.skill_body());
    prompt.push('\n');
    if let Some(schema) = context.input_schema_source.as_deref() {
        prompt.push_str("\n# Input JSON Schema\n");
        prompt.push_str(schema);
        prompt.push('\n');
    }
    if let Some(schema) = context.output_schema_source.as_deref() {
        prompt.push_str("\n# Output JSON Schema\n");
        prompt.push_str(schema);
        prompt.push('\n');
    }
    prompt
}

async fn run_live_case(
    context: &SkillEvalContext,
    case: &SkillEvalCaseInput,
    case_index: usize,
    system_prompt: &str,
    model: &dyn ChatModelPort,
    options: &LiveSkillEvalOptions,
) -> SkillEvalCaseResult {
    let user_content = serde_json::to_string(&case.input).unwrap_or_else(|_| "null".to_owned());
    let request = ChatCompletionRequest {
        messages: vec![
            ModelMessage::system(system_prompt.to_owned()),
            ModelMessage::user(user_content),
        ],
        tools: Vec::new(),
    };
    let attempt = live_eval_attempt_context(options, case_index);
    let started = Instant::now();
    let result = model.complete_attempt_with_usage(request, &attempt).await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match result {
        Ok(response) => {
            let total_tokens = provider_total_tokens(response.usage.as_ref());
            match response.completion.outcome {
                ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                    match extract_strict_json_object(&assistant_message.content) {
                        Ok(output) => context.evaluate_case_output(
                            SkillEvalMode::LiveModel,
                            case,
                            Some(&output),
                            latency_ms,
                            total_tokens,
                        ),
                        Err(reason) => failed_live_case(
                            context,
                            case,
                            &format!("model output rejected: {reason}"),
                            latency_ms,
                            total_tokens,
                        ),
                    }
                }
                ChatCompletionOutcome::ToolCalls { .. } => failed_live_case(
                    context,
                    case,
                    "model returned tool calls which are disallowed in live eval",
                    latency_ms,
                    total_tokens,
                ),
            }
        }
        Err(error) => failed_live_case(
            context,
            case,
            &format!("model call failed: {error}"),
            latency_ms,
            0,
        ),
    }
}

fn failed_live_case(
    context: &SkillEvalContext,
    case: &SkillEvalCaseInput,
    reason: &str,
    latency_ms: u64,
    total_tokens: u64,
) -> SkillEvalCaseResult {
    let mut result = context.evaluate_case_output(
        SkillEvalMode::LiveModel,
        case,
        None,
        latency_ms,
        total_tokens,
    );
    result
        .failure_reasons
        .insert(0, sanitize_failure_reason(reason));
    result
}

fn provider_total_tokens(usage: Option<&NormalizedProviderUsage>) -> u64 {
    let Some(usage) = usage else {
        return 0;
    };
    let total = usage.total_tokens.or_else(|| {
        Some(usage.input_tokens?.saturating_add(usage.output_tokens?))
    });
    total.map(u64::from).unwrap_or(0)
}

fn live_eval_attempt_context(
    options: &LiveSkillEvalOptions,
    case_index: usize,
) -> ModelAttemptContext {
    let timeout = Duration::from_secs(options.timeout_secs.unwrap_or(30).max(1));
    let route = ModelRouteDescriptor::from_provider_status(
        "skill-eval",
        options.provider.as_str(),
        options.model.as_str(),
        false,
        false,
        None,
        timeout,
        timeout,
    );
    ModelAttemptContext::for_route(
        format!("skill-eval-turn-{case_index}"),
        format!("skill-eval-call-{case_index}"),
        1,
        0,
        None,
        &route,
    )
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use async_trait::async_trait;
    use serde_json::json;
    use zen_agent_domain::{
        ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
        ModelMessageRole, SkillEvalMode, MAX_SKILL_EVAL_FAILURE_REASON_BYTES,
    };
    use zen_agent_ports::{
        ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext, NormalizedProviderUsage,
    };

    use super::*;

    struct MockReply {
        text: String,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    }

    impl MockReply {
        fn json(text: &str, input_tokens: u32, output_tokens: u32, total_tokens: Option<u32>) -> Self {
            Self {
                text: text.to_owned(),
                input_tokens: Some(input_tokens),
                output_tokens: Some(output_tokens),
                total_tokens,
            }
        }
    }

    struct MockLiveModel {
        replies: Vec<MockReply>,
        requests: Mutex<Vec<ChatCompletionRequest>>,
        calls: AtomicUsize,
        delay: Duration,
    }

    impl MockLiveModel {
        fn new(replies: Vec<MockReply>, delay: Duration) -> Self {
            Self {
                replies,
                requests: Mutex::new(Vec::new()),
                calls: AtomicUsize::new(0),
                delay,
            }
        }

        fn requests(&self) -> Vec<ChatCompletionRequest> {
            self.requests.lock().expect("lock").clone()
        }
    }

    #[async_trait]
    impl ChatModelPort for MockLiveModel {
        async fn complete(
            &self,
            _request: ChatCompletionRequest,
        ) -> anyhow::Result<ChatCompletionResult> {
            unreachable!("live skill eval must use complete_attempt_with_usage")
        }

        async fn complete_attempt_with_usage(
            &self,
            request: ChatCompletionRequest,
            _attempt: &ModelAttemptContext,
        ) -> anyhow::Result<ChatCompletionWithUsage> {
            self.requests.lock().expect("lock").push(request);
            let index = self.calls.fetch_add(1, Ordering::SeqCst);
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            let reply = self.replies.get(index).expect("reply for call");
            Ok(ChatCompletionWithUsage {
                completion: ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(reply.text.clone()),
                    },
                },
                usage: Some(NormalizedProviderUsage {
                    input_tokens: reply.input_tokens,
                    output_tokens: reply.output_tokens,
                    total_tokens: reply.total_tokens,
                }),
            })
        }
    }

    fn write_live_package(root: &Path, name: &str, examples: &str) -> PathBuf {
        let package = root.join(name);
        std::fs::create_dir_all(&package).expect("create package");
        std::fs::write(
            package.join("SKILL.md"),
            format!(
                "---\nname: skill.{name}\ndescription: Live eval fixture.\nversion: 1.0.0\ncategory: workflow\n---\nReturn a strict JSON object.\n"
            ),
        )
        .expect("write skill");
        std::fs::write(
            package.join("input.schema.json"),
            r#"{"type":"object","properties":{"topic":{"type":"string"}},"required":["topic"],"additionalProperties":false}"#,
        )
        .expect("input schema");
        std::fs::write(
            package.join("output.schema.json"),
            r#"{"type":"object","properties":{"status":{"type":"string"}},"required":["status"],"additionalProperties":false}"#,
        )
        .expect("output schema");
        std::fs::write(package.join("examples.json"), examples).expect("examples");
        package
    }

    fn six_case_examples() -> String {
        let cases = (1..=6)
            .map(|index| {
                json!({
                    "name": format!("case_{index}"),
                    "input": { "topic": format!("topic_{index}") },
                    "output": { "status": "reviewed" },
                    "assertions": [
                        { "kind": "equals", "pointer": "/status", "expected": "reviewed" }
                    ]
                })
            })
            .collect::<Vec<_>>();
        serde_json::to_string(&cases).expect("examples json")
    }

    #[tokio::test]
    async fn live_eval_runner_sends_zero_tools_and_enforces_max_cases_ceiling() {
        assert_eq!(DEFAULT_LIVE_EVAL_MAX_CASES, 10);
        assert_eq!(MAX_LIVE_EVAL_CASES, 50);
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_live_package(temp.path(), "live-six", &six_case_examples());
        let mock = MockLiveModel::new(
            vec![
                MockReply::json(r#"{"status":"reviewed"}"#, 5, 7, Some(12)),
                MockReply::json(
                    "```json\n{\"status\":\"reviewed\"}\n```",
                    3,
                    4,
                    None,
                ),
            ],
            Duration::from_millis(10),
        );
        let options = LiveSkillEvalOptions {
            max_cases: Some(2),
            provider: "demo".to_owned(),
            model: "demo-model".to_owned(),
            timeout_secs: None,
        };
        let report = run_skill_eval_live_with_model(&package, None, None, &mock, &options)
            .await
            .expect("live eval report");

        let requests = mock.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| request.tools.is_empty()));
        assert_eq!(report.mode, SkillEvalMode::LiveModel);
        assert_eq!(
            report
                .model
                .as_ref()
                .map(|model| (model.provider.as_str(), model.model.as_str())),
            Some(("demo", "demo-model"))
        );
        assert_eq!(report.summary.total_cases, 2);
        assert_eq!(report.summary.passed_cases, 2);
        assert_eq!(report.summary.total_tokens, 19);
        assert!(
            report.summary.total_latency_ms >= 10,
            "latency={}",
            report.summary.total_latency_ms
        );
        assert!(requests[0]
            .messages
            .iter()
            .any(|message| message.role == ModelMessageRole::System
                && message.content.contains("Return a strict JSON object")));
        assert!(requests[0]
            .messages
            .iter()
            .any(|message| message.role == ModelMessageRole::User
                && message.content.contains("topic_1")));
    }

    #[tokio::test]
    async fn live_eval_runner_clamps_or_rejects_max_cases_above_50_and_handles_non_json_output() {
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_live_package(
            temp.path(),
            "live-two",
            r#"[
                {"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]},
                {"name":"case_2","input":{"topic":"beta"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]}
            ]"#,
        );
        let mock = MockLiveModel::new(
            vec![
                MockReply::json("not json sk-live-secret-12345", 2, 3, Some(5)),
                MockReply::json(r#"{"status":"reviewed"}"#, 2, 3, Some(5)),
            ],
            Duration::ZERO,
        );

        for max_cases in [Some(51), Some(0)] {
            let options = LiveSkillEvalOptions {
                max_cases,
                provider: "demo".to_owned(),
                model: "m".to_owned(),
                timeout_secs: None,
            };
            let error = run_skill_eval_live_with_model(&package, None, None, &mock, &options)
                .await
                .expect_err("invalid max cases must be rejected");
            assert_eq!(error.code, "skill.eval.invalid_max_cases");
            assert!(mock.requests().is_empty());
        }

        let options = LiveSkillEvalOptions {
            max_cases: Some(2),
            provider: "demo".to_owned(),
            model: "m".to_owned(),
            timeout_secs: None,
        };
        let report = run_skill_eval_live_with_model(&package, None, None, &mock, &options)
            .await
            .expect("live eval report");
        assert_eq!(mock.requests().len(), 2);
        assert!(mock.requests().iter().all(|request| request.tools.is_empty()));
        assert_eq!(report.summary.total_cases, 2);
        assert_eq!(report.summary.passed_cases, 1);
        let failed = report
            .cases
            .iter()
            .find(|case| case.name == "case_1")
            .expect("case_1");
        assert!(!failed.passed);
        assert!(!failed.output_schema_valid);
        assert!(!failed.failure_reasons.is_empty());
        assert!(failed
            .failure_reasons
            .iter()
            .all(|reason| reason.len() <= MAX_SKILL_EVAL_FAILURE_REASON_BYTES));
        let serialized = serde_json::to_string(&report).expect("json");
        assert!(!serialized.contains("sk-live-secret"));
        let passed = report
            .cases
            .iter()
            .find(|case| case.name == "case_2")
            .expect("case_2");
        assert!(passed.passed);
    }

    struct ToolCallAndErrorMockModel {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl ChatModelPort for ToolCallAndErrorMockModel {
        async fn complete(
            &self,
            _request: ChatCompletionRequest,
        ) -> anyhow::Result<ChatCompletionResult> {
            unreachable!("live skill eval must use complete_attempt_with_usage")
        }

        async fn complete_attempt_with_usage(
            &self,
            _request: ChatCompletionRequest,
            _attempt: &ModelAttemptContext,
        ) -> anyhow::Result<ChatCompletionWithUsage> {
            let index = self.calls.fetch_add(1, Ordering::SeqCst);
            if index == 0 {
                Ok(ChatCompletionWithUsage {
                    completion: ChatCompletionResult {
                        outcome: ChatCompletionOutcome::ToolCalls {
                            tool_calls: vec![zen_agent_domain::ModelToolCall {
                                tool_call_id: "call-1".to_owned(),
                                tool_name: "native.echo".to_owned(),
                                arguments_json: "{}".to_owned(),
                            }],
                        },
                    },
                    usage: None,
                })
            } else {
                Err(anyhow::anyhow!(
                    "provider failure token=secret-token-abc Bearer sk-live-secret-xyz"
                ))
            }
        }
    }

    #[tokio::test]
    async fn live_eval_runner_rejects_tool_calls_and_redacts_provider_errors() {
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_live_package(
            temp.path(),
            "live-failures",
            r#"[
                {"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]},
                {"name":"case_2","input":{"topic":"beta"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]}
            ]"#,
        );
        let mock = ToolCallAndErrorMockModel {
            calls: AtomicUsize::new(0),
        };
        let options = LiveSkillEvalOptions {
            max_cases: Some(2),
            provider: "demo".to_owned(),
            model: "m".to_owned(),
            timeout_secs: Some(15),
        };
        let report = run_skill_eval_live_with_model(&package, None, None, &mock, &options)
            .await
            .expect("live eval report");
        assert_eq!(mock.calls.load(Ordering::SeqCst), 2);
        assert_eq!(report.summary.total_cases, 2);
        assert_eq!(report.summary.passed_cases, 0);
        let first = report
            .cases
            .iter()
            .find(|case| case.name == "case_1")
            .expect("case_1");
        assert!(!first.passed);
        assert!(first
            .failure_reasons
            .iter()
            .any(|reason| reason.contains("tool calls which are disallowed")));
        let second = report
            .cases
            .iter()
            .find(|case| case.name == "case_2")
            .expect("case_2");
        assert!(!second.passed);
        assert!(!second.failure_reasons.is_empty());
        let serialized = serde_json::to_string(&report).expect("json");
        assert!(!serialized.contains("secret-token-abc"), "{serialized}");
        assert!(!serialized.contains("sk-live-secret-xyz"), "{serialized}");
        assert!(serialized.contains("[REDACTED]"), "{serialized}");
    }

    #[tokio::test]
    async fn live_eval_runner_validates_baseline_before_model_calls() {
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_live_package(
            temp.path(),
            "live-baseline",
            r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]}]"#,
        );
        let baseline_path = temp.path().join("bad-baseline.json");
        std::fs::write(&baseline_path, "{not json").expect("write baseline");
        let mock = MockLiveModel::new(vec![], Duration::ZERO);
        let options = LiveSkillEvalOptions {
            max_cases: Some(1),
            provider: "demo".to_owned(),
            model: "m".to_owned(),
            timeout_secs: None,
        };
        let error = run_skill_eval_live_with_model(
            &package,
            None,
            Some(&baseline_path),
            &mock,
            &options,
        )
        .await
        .expect_err("invalid baseline must fail before model calls");
        assert_eq!(error.code, "skill.eval.invalid_baseline");
        assert!(mock.requests().is_empty());
    }
}
