use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::{fs, path::PathBuf};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_ports::{
    ExecutionCancellationSafety, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
};

#[derive(Clone, Default)]
struct CountingLegacyExecutor {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ToolExecutorPort for CountingLegacyExecutor {
    async fn execute_tool(&self, _: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolExecutionResult::succeeded(
            serde_json::json!({ "unexpected": "legacy process executor called" }).to_string(),
        ))
    }

    fn cancellation_safety(&self, _: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }
}

#[tokio::test]
async fn production_tool_runtime_without_typed_authority_denies_before_legacy_executor(
) -> Result<()> {
    let executor = CountingLegacyExecutor::default();
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_tooling_for_test(
            zen_agent_adapters::StaticToolRegistry::for_p4_m3(),
            executor.clone(),
            zen_agent_adapters::StubChatModel,
        )
        .await?;
    let session = app.session().start_session().await?;

    let pending = app
        .session()
        .submit_prompt(
            session.session_id,
            "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
        )
        .await?;
    let approval_id = pending
        .approval_request_id
        .expect("legacy presentation approval must be requested first");

    let error = app
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "approved".to_owned())
        .await
        .expect_err("legacy approval must not synthesize v0.20 execution authority");

    assert!(error
        .to_string()
        .contains("approval.execution_admission_denied"));
    assert_eq!(executor.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn bridge_is_carried_once_via_runtime_options() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let composition = format!(
        "{}\n{}",
        fs::read_to_string(manifest_dir.join("src/app/composition.rs"))
            .expect("composition source"),
        fs::read_to_string(manifest_dir.join("src/app/composition/services_build.rs"))
            .expect("composition services_build source"),
    );
    let options_start = composition
        .find("pub(crate) struct RuntimeOptions")
        .expect("RuntimeOptions");
    let options_end = composition[options_start..]
        .find("impl std::fmt::Debug for RuntimeOptions")
        .map(|offset| options_start + offset)
        .expect("RuntimeOptions end");
    assert!(composition[options_start..options_end]
        .contains("sandbox_process_bridge: Option<Arc<SandboxProcessBridge>>"));

    assert_eq!(
        composition
            .matches("sandbox_process_bridge: options.sandbox_process_bridge.clone()")
            .count(),
        3,
        "the same RuntimeOptions bridge must be passed to task, extension and tool services",
    );

    let handles_start = composition
        .find("pub(crate) struct RuntimeDependencyHandles")
        .expect("RuntimeDependencyHandles");
    let handles_end = composition[handles_start..]
        .find("pub(crate) struct RuntimeServices")
        .map(|offset| handles_start + offset)
        .expect("RuntimeDependencyHandles end");
    assert!(!composition[handles_start..handles_end].contains("sandbox_process_bridge"));
}

#[test]
fn runtime_builder_recovers_before_installing_process_bridge() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/runtime_builder.rs"),
    )
    .expect("runtime builder source");
    let recovery = source
        .find("install_recovered_bridge")
        .expect("bootstrap must run M4 startup recovery");
    let installation = source
        .find("runtime_options.sandbox_process_bridge = Some(bridge)")
        .expect("recovered bridge must be installed into RuntimeOptions");
    assert!(recovery < installation);
}
