use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_app::{run_skill_eval_live_with_model, LiveSkillEvalOptions};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    SkillEvalMode, SkillEvalReport,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext, NormalizedProviderUsage,
};

struct MockProvider {
    replies: Vec<String>,
    requests: Mutex<Vec<ChatCompletionRequest>>,
    calls: AtomicUsize,
}

impl MockProvider {
    fn new(replies: Vec<&str>) -> Self {
        Self {
            replies: replies.into_iter().map(str::to_owned).collect(),
            requests: Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        }
    }

    fn requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests.lock().expect("lock").clone()
    }
}

#[async_trait]
impl ChatModelPort for MockProvider {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        unreachable!("live skill eval must call complete_attempt_with_usage")
    }

    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        self.requests.lock().expect("lock").push(request);
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        let reply = self.replies.get(index).expect("reply for call");
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(reply.clone()),
                },
            },
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                total_tokens: Some(15),
            }),
        })
    }
}

fn write_live_package(root: &Path) -> Result<PathBuf> {
    let package = root.join("live-regression-skill");
    std::fs::create_dir_all(&package)?;
    std::fs::write(
        package.join("SKILL.md"),
        "---\nname: skill.live-regression\ndescription: Live mock regression fixture.\nversion: 1.0.0\ncategory: workflow\n---\nReturn a strict JSON object with status and recommendation.\n",
    )?;
    std::fs::write(
        package.join("input.schema.json"),
        r#"{"type":"object","properties":{"topic":{"type":"string"}},"required":["topic"],"additionalProperties":false}"#,
    )?;
    std::fs::write(
        package.join("output.schema.json"),
        r#"{"type":"object","properties":{"status":{"type":"string"},"recommendation":{"type":"string"}},"required":["status","recommendation"]}"#,
    )?;
    std::fs::write(
        package.join("examples.json"),
        r#"[
            {
                "name": "case_1",
                "input": { "topic": "alpha" },
                "output": { "status": "reviewed", "recommendation": "manual_review" },
                "assertions": [
                    { "kind": "equals", "pointer": "/status", "expected": "reviewed" },
                    { "kind": "not_equals", "pointer": "/recommendation", "forbidden": "auto_approve" }
                ]
            },
            {
                "name": "case_2",
                "input": { "topic": "beta" },
                "output": { "status": "reviewed", "recommendation": "manual_review" },
                "assertions": [
                    { "kind": "equals", "pointer": "/status", "expected": "reviewed" },
                    { "kind": "not_equals", "pointer": "/recommendation", "forbidden": "auto_approve" }
                ]
            }
        ]"#,
    )?;
    Ok(package)
}

#[tokio::test]
async fn live_model_mock_provider_baseline_regression_end_to_end() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let package = write_live_package(temp.path())?;
    let options = LiveSkillEvalOptions {
        max_cases: None,
        provider: "mock-provider".to_owned(),
        model: "mock-model".to_owned(),
        timeout_secs: None,
    };

    let baseline_provider = MockProvider::new(vec![
        r#"{"status":"reviewed","recommendation":"manual_review"}"#,
        r#"{"status":"reviewed","recommendation":"manual_review"}"#,
    ]);
    let baseline_report = run_skill_eval_live_with_model(
        &package,
        None,
        None,
        &baseline_provider,
        &options,
    )
    .await?;
    assert_eq!(baseline_report.mode, SkillEvalMode::LiveModel);
    assert_eq!(baseline_report.summary.total_cases, 2);
    assert_eq!(baseline_report.summary.passed_cases, 2);
    assert_eq!(baseline_report.summary.total_tokens, 30);
    assert!(baseline_report.baseline_diff.is_none());
    assert!(baseline_provider
        .requests()
        .iter()
        .all(|request| request.tools.is_empty()));
    let baseline_path = temp.path().join("baseline.json");
    std::fs::write(&baseline_path, serde_json::to_vec_pretty(&baseline_report)?)?;

    let dataset_path = temp.path().join("changed-dataset.json");
    let original_dataset = std::fs::read_to_string(package.join("examples.json"))?;
    std::fs::write(&dataset_path, original_dataset.replace("beta", "changed"))?;
    let unused_provider = MockProvider::new(vec![]);
    let error = run_skill_eval_live_with_model(
        &package,
        Some(&dataset_path),
        Some(&baseline_path),
        &unused_provider,
        &options,
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "skill.eval.invalid_baseline");
    assert!(unused_provider.requests().is_empty());

    let second_provider = MockProvider::new(vec![
        r#"{"status":"reviewed","recommendation":"manual_review"}"#,
        r#"{"status":"reviewed","recommendation":"auto_approve","note":"sk-live-secret-999"}"#,
    ]);
    let second_report = run_skill_eval_live_with_model(
        &package,
        None,
        Some(&baseline_path),
        &second_provider,
        &options,
    )
    .await?;
    assert_eq!(second_report.summary.total_cases, 2);
    assert_eq!(second_report.summary.passed_cases, 1);
    assert_eq!(second_report.summary.failed_cases, 1);
    let diff = second_report.baseline_diff.as_ref().expect("baseline diff");
    assert_eq!(diff.regressed_cases, vec!["case_2".to_owned()]);
    assert!(diff.fixed_cases.is_empty());
    assert!(second_provider
        .requests()
        .iter()
        .all(|request| request.tools.is_empty()));
    let failed = second_report
        .cases
        .iter()
        .find(|case| case.name == "case_2")
        .expect("case_2");
    assert!(!failed.passed);
    assert_eq!(failed.assertions_failed, 1);
    let serialized = serde_json::to_string(&second_report)?;
    assert!(!serialized.contains("sk-live-secret"), "{serialized}");
    let round_trip: SkillEvalReport = serde_json::from_str(&serialized)?;
    assert_eq!(round_trip, second_report);
    Ok(())
}

#[tokio::test]
async fn eval_budget_matches_authoring_and_blocks_over_limit_before_live_call() -> Result<()> {
    use zen_agent_adapters::skill_eval::{evaluate_skill_package_offline, load_skill_eval_context};
    use zen_agent_app::{
        build_skill_index_entries, project_skill_authoring_render,
        skill_context_blocks_with_references, MAX_SKILL_DRY_RUN_RENDERED_BYTES,
    };

    let temp = tempfile::tempdir()?;
    let package = write_live_package(temp.path())?;
    let path = package.join("SKILL.md");
    let body = std::fs::read_to_string(&path)? + "示例";
    std::fs::write(&path, &body)?;
    let context = load_skill_eval_context(&package, None).await?;
    let blocks = skill_context_blocks_with_references(&context.descriptor);
    let index = build_skill_index_entries(vec![context.descriptor.clone()]);
    let projection = project_skill_authoring_render(&blocks, &index);
    assert_eq!(
        context.skill_summary().estimated_tokens,
        u64::from(projection.estimated_tokens)
    );

    let padding = MAX_SKILL_DRY_RUN_RENDERED_BYTES - projection.rendered.len();
    let at_limit = body + &"x".repeat(padding);
    std::fs::write(&path, &at_limit)?;
    evaluate_skill_package_offline(&package, None, None, None).await?;
    std::fs::write(&path, at_limit + "x")?;
    let error = evaluate_skill_package_offline(&package, None, None, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "skill.eval.budget_exceeded");

    let provider = MockProvider::new(vec![]);
    let options = LiveSkillEvalOptions {
        max_cases: None,
        provider: "mock".to_owned(),
        model: "mock".to_owned(),
        timeout_secs: None,
    };
    let error = run_skill_eval_live_with_model(&package, None, None, &provider, &options)
        .await
        .unwrap_err();
    assert_eq!(error.code, "skill.eval.budget_exceeded");
    assert!(provider.requests().is_empty());
    Ok(())
}
