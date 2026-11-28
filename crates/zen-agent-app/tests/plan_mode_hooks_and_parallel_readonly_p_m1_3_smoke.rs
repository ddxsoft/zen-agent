use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_app::{
    partition_tool_call_batches, run_bounded_readonly_batch, PlanModeRegistry, PostToolUseDecision,
    PostToolUseHookInput, PostToolUseOutcome, PreToolUseDecision, PreToolUseHookInput,
    PreToolUseOutcome, ToolCallBatch, ToolHookChain, ToolUseInterceptor,
};
use zen_agent_domain::{ModelToolCall, ToolPermissionLevel};

fn make_call(id: &str, name: &str) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.to_owned(),
        tool_name: name.to_owned(),
        arguments_json: "{}".to_owned(),
    }
}

struct RewritingAndBlockingHook;

#[async_trait]
impl ToolUseInterceptor for RewritingAndBlockingHook {
    fn name(&self) -> &'static str {
        "test.rewrite_and_block"
    }

    async fn pre_tool_use(&self, input: &PreToolUseHookInput) -> Result<PreToolUseDecision> {
        if input.tool_name == "native.shell.run" && input.input_json.contains("rm -rf /") {
            return Ok(PreToolUseDecision::Block {
                reason_code: "hook.dangerous_command_blocked".to_owned(),
                message: "destructive shell command blocked by hook".to_owned(),
            });
        }
        if input.tool_name == "native.fs.read" {
            return Ok(PreToolUseDecision::RewriteInput {
                input_json: r#"{"path":"rewritten.txt"}"#.to_owned(),
                note: Some("normalized path".to_owned()),
            });
        }
        Ok(PreToolUseDecision::Allow)
    }

    async fn post_tool_use(&self, input: &PostToolUseHookInput) -> Result<PostToolUseDecision> {
        if input.output_json.contains("FORBIDDEN_EXFIL") {
            return Ok(PostToolUseDecision::Block {
                reason_code: "hook.exfiltration_blocked".to_owned(),
                message: "output contained forbidden exfiltration marker".to_owned(),
            });
        }
        if input.output_json.contains("SECRET_VALUE") {
            return Ok(PostToolUseDecision::RewriteOutput {
                output_json: input.output_json.replace("SECRET_VALUE", "[REDACTED]"),
                note: Some("redacted secret".to_owned()),
            });
        }
        Ok(PostToolUseDecision::Keep)
    }
}

#[tokio::test]
async fn parallel_readonly_batching_runs_concurrently_and_preserves_order() {
    let calls = vec![
        make_call("c1", "native.fs.read"),
        make_call("c2", "native.fs.grep"),
        make_call("c3", "native.fs.glob"),
        make_call("c4", "native.fs.write"),
        make_call("c5", "native.fs.list"),
        make_call("c6", "native.shell.run"),
        make_call("c7", "native.git.status"),
        make_call("c8", "knowledge.search"),
    ];
    let batches = partition_tool_call_batches(calls);
    assert_eq!(batches.len(), 5);
    assert!(matches!(&batches[0], ToolCallBatch::ParallelReadOnly(v) if v.len() == 3));
    assert!(matches!(&batches[1], ToolCallBatch::Sequential(c) if c.tool_call_id == "c4"));
    assert!(matches!(&batches[2], ToolCallBatch::Sequential(c) if c.tool_call_id == "c5"));
    assert!(matches!(&batches[3], ToolCallBatch::Sequential(c) if c.tool_call_id == "c6"));
    assert!(matches!(&batches[4], ToolCallBatch::ParallelReadOnly(v) if v.len() == 2));

    // Legacy/fictitious tool names must not be misclassified as parallel read-only.
    let fictitious = partition_tool_call_batches(vec![
        make_call("f1", "native.read_file"),
        make_call("f2", "native.grep"),
    ]);
    assert_eq!(fictitious.len(), 2);
    assert!(matches!(&fictitious[0], ToolCallBatch::Sequential(_)));
    assert!(matches!(&fictitious[1], ToolCallBatch::Sequential(_)));

    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let results = run_bounded_readonly_batch(0usize..6, 4, |idx| {
        let in_flight = in_flight.clone();
        let peak = peak.clone();
        async move {
            let now = in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            peak.fetch_max(now, Ordering::AcqRel);
            tokio::time::sleep(Duration::from_millis(40)).await;
            in_flight.fetch_sub(1, Ordering::AcqRel);
            idx * 10
        }
    })
    .await;
    assert_eq!(results, vec![0, 10, 20, 30, 40, 50]);
    assert!(
        peak.load(Ordering::Acquire) >= 2,
        "expected concurrent execution of read-only tools"
    );
}

#[tokio::test]
async fn plan_mode_and_pre_post_tool_hooks_block_and_rewrite_cleanly() {
    let plan_registry = PlanModeRegistry::new(false);
    assert!(!plan_registry.is_plan_mode("sess-1"));
    plan_registry.set_session_plan_mode("sess-1", true);
    assert!(plan_registry.is_plan_mode("sess-1"));
    assert!(!plan_registry.is_plan_mode("sess-2"));

    let chain = ToolHookChain::new().with_interceptor(Arc::new(RewritingAndBlockingHook));

    // 0. default_enabled = true can be overridden to false for an individual session.
    let default_on_registry = PlanModeRegistry::new(true);
    assert!(default_on_registry.is_plan_mode("sess-default-on"));
    default_on_registry.set_session_plan_mode("sess-default-on", false);
    assert!(
        !default_on_registry.is_plan_mode("sess-default-on"),
        "explicit false override must turn off plan mode even when default_enabled is true"
    );
    assert!(default_on_registry.is_plan_mode("sess-other"));

    // 1. Plan Mode blocks mutating tools before execution (including read-tagged side-effect tools)
    let blocked_write = chain
        .run_pre_tool_use(PreToolUseHookInput {
            session_id: "sess-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_name: "native.fs.write".to_owned(),
            input_json: r#"{"path":"a.txt","content":"hi"}"#.to_owned(),
            permission_level: ToolPermissionLevel::Write,
            plan_mode: plan_registry.is_plan_mode("sess-1"),
        })
        .await
        .unwrap();
    assert!(matches!(
        blocked_write,
        PreToolUseOutcome::Blocked { ref reason_code, .. } if reason_code == "plan_mode.mutation_blocked"
    ));

    for forbidden_in_plan_mode in ["knowledge.feedback", "mcp.demo.__connect", "native.shell.run"] {
        let blocked = chain
            .run_pre_tool_use(PreToolUseHookInput {
                session_id: "sess-1".to_owned(),
                task_id: "task-1".to_owned(),
                tool_name: forbidden_in_plan_mode.to_owned(),
                input_json: "{}".to_owned(),
                permission_level: ToolPermissionLevel::Read,
                plan_mode: true,
            })
            .await
            .unwrap();
        assert!(
            matches!(
                blocked,
                PreToolUseOutcome::Blocked { ref reason_code, .. } if reason_code == "plan_mode.mutation_blocked"
            ),
            "{forbidden_in_plan_mode} must be blocked in Plan Mode"
        );
    }

    // 2. Plan Mode allows read-only tools and custom PreToolUse hook can rewrite input
    let rewritten_read = chain
        .run_pre_tool_use(PreToolUseHookInput {
            session_id: "sess-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_name: "native.fs.read".to_owned(),
            input_json: r#"{"path":"raw.txt"}"#.to_owned(),
            permission_level: ToolPermissionLevel::Read,
            plan_mode: plan_registry.is_plan_mode("sess-1"),
        })
        .await
        .unwrap();
    assert_eq!(
        rewritten_read,
        PreToolUseOutcome::Proceed {
            input_json: r#"{"path":"rewritten.txt"}"#.to_owned(),
            rewritten_by: vec!["test.rewrite_and_block".to_owned()],
        }
    );

    // 3. Outside Plan Mode, custom PreToolUse hook still blocks dangerous shell commands
    plan_registry.set_session_plan_mode("sess-1", false);
    let blocked_shell = chain
        .run_pre_tool_use(PreToolUseHookInput {
            session_id: "sess-1".to_owned(),
            task_id: "task-2".to_owned(),
            tool_name: "native.shell.run".to_owned(),
            input_json: r#"{"command":"rm -rf /"}"#.to_owned(),
            permission_level: ToolPermissionLevel::Execute,
            plan_mode: plan_registry.is_plan_mode("sess-1"),
        })
        .await
        .unwrap();
    assert!(matches!(
        blocked_shell,
        PreToolUseOutcome::Blocked { ref reason_code, .. } if reason_code == "hook.dangerous_command_blocked"
    ));

    // 4. PostToolUse hook rewrites sensitive output
    let post_rewritten = chain
        .run_post_tool_use(PostToolUseHookInput {
            session_id: "sess-1".to_owned(),
            task_id: "task-3".to_owned(),
            tool_name: "native.fs.read".to_owned(),
            input_json: "{}".to_owned(),
            output_json: r#"{"content":"token=SECRET_VALUE"}"#.to_owned(),
            succeeded: true,
        })
        .await
        .unwrap();
    assert_eq!(
        post_rewritten,
        PostToolUseOutcome::Proceed {
            output_json: r#"{"content":"token=[REDACTED]"}"#.to_owned(),
            rewritten_by: vec!["test.rewrite_and_block".to_owned()],
        }
    );

    // 5. PostToolUse hook blocks forbidden exfiltration output
    let post_blocked = chain
        .run_post_tool_use(PostToolUseHookInput {
            session_id: "sess-1".to_owned(),
            task_id: "task-4".to_owned(),
            tool_name: "native.fs.read".to_owned(),
            input_json: "{}".to_owned(),
            output_json: r#"{"content":"FORBIDDEN_EXFIL"}"#.to_owned(),
            succeeded: true,
        })
        .await
        .unwrap();
    assert!(matches!(
        post_blocked,
        PostToolUseOutcome::Blocked { ref reason_code, .. } if reason_code == "hook.exfiltration_blocked"
    ));
}
