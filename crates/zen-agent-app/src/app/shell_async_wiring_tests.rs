//! Wiring tests for the shared `ShellAsyncRunManager` (v0.31.2 Task 5).
//!
//! Locks the invariants that one runtime instance owns exactly one manager
//! shared by the runtime accessor, `SessionService`, and `ToolService`, that
//! `interrupt_session` drains the interrupted session's live shell handles,
//! and that the team edition keeps background shell handles disabled.

use std::{sync::Arc, time::Instant};

use anyhow::Result;

use crate::app::shell_async_manager::{
    ShellAsyncRunManager, ShellHandleRuntime, ShellRunSpec, ShellRunTerminal,
};

fn register_live_handle(
    manager: &Arc<ShellAsyncRunManager>,
    workspace_id: &str,
    session_id: &str,
    handle_id: &str,
) -> Result<ShellHandleRuntime> {
    let reservation = manager.try_reserve_slot(workspace_id, session_id)?;
    let runtime = manager.register_handle(
        reservation,
        ShellRunSpec {
            workspace_id: workspace_id.to_owned(),
            session_id: session_id.to_owned(),
            handle_id: handle_id.to_owned(),
            command_preview: "cargo test".to_owned(),
            cwd_relative: ".".to_owned(),
            started_at: Instant::now(),
            timeout: None,
        },
    )?;
    let task_runtime = runtime.clone();
    tokio::spawn(async move {
        task_runtime.cancel_token().cancelled().await;
        task_runtime.complete(ShellRunTerminal {
            status: "interrupted".to_owned(),
            exit_code: None,
            elapsed_ms: 1,
            stdout: String::new(),
            stderr: String::new(),
            artifact_id: None,
            output_artifacts: None,
            output_artifacts_unavailable: false,
            execpolicy_family: None,
            error: None,
        });
    });
    Ok(runtime)
}

#[tokio::test]
async fn runtime_shares_single_shell_async_manager_across_session_and_tool_services() -> Result<()>
{
    let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
    let architecture = app.architecture();
    let from_architecture = architecture.shell_async_manager();
    let from_options = architecture.options().shell_async_manager.clone();
    let from_session = architecture.session_service().shell_async_manager_for_test();
    let from_tool = architecture.tool_service().shell_async_manager_for_test();

    assert!(
        Arc::ptr_eq(&from_architecture, &from_options),
        "runtime accessor must expose the single manager held by RuntimeOptions"
    );
    assert!(
        Arc::ptr_eq(&from_architecture, &from_session),
        "SessionService must share the runtime's shell async manager"
    );
    assert!(
        Arc::ptr_eq(&from_architecture, &from_tool),
        "ToolService must share the runtime's shell async manager"
    );
    Ok(())
}

#[tokio::test]
async fn interrupt_session_drains_live_shell_handles_for_target_session() -> Result<()> {
    let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
    let target = app.session().start_session().await?;
    let other = app.session().start_session().await?;
    let manager = app.architecture().shell_async_manager();
    let target_handle = register_live_handle(
        &manager,
        &target.workspace_id,
        &target.session_id,
        "sh_target",
    )?;
    let other_handle = register_live_handle(
        &manager,
        &other.workspace_id,
        &other.session_id,
        "sh_other",
    )?;
    assert_eq!(
        manager.active_handle_count(&target.workspace_id, &target.session_id),
        1
    );

    app.session().interrupt_session(target.session_id.clone()).await?;

    assert!(
        target_handle.cancel_token().is_cancelled(),
        "interrupt_session must cancel the target session's live shell handle"
    );
    assert!(
        manager
            .list_session_handles(&target.workspace_id, &target.session_id)
            .is_empty(),
        "interrupt_session must drop drained shell handles"
    );
    assert!(
        !other_handle.cancel_token().is_cancelled(),
        "interrupt_session must not touch another session's shell handle"
    );
    assert_eq!(
        manager.active_handle_count(&other.workspace_id, &other.session_id),
        1
    );

    manager.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn team_runtime_disables_shell_async_support() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let team_db = dir.path().join("team/runtime.sqlite3");
    std::fs::create_dir_all(team_db.parent().expect("team db parent"))?;
    let team_policy = dir.path().join("team-risk-policy.toml");
    std::fs::write(
        &team_policy,
        "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
    )?;
    let team_url = format!(
        "sqlite://{}",
        team_db.to_string_lossy().replace('\\', "/")
    );
    let team_workspace = dir.path().join("team-workspace");
    std::fs::create_dir_all(&team_workspace)?;
    let app = crate::RuntimeBuilder::sqlite_defaults()
        .with_database_url(team_url)
        .with_workspace_root(team_workspace)
        .with_team_enforced(true)
        .with_team_risk_policy_path(team_policy)
        .build()
        .await?;

    assert!(
        !app.supports_shell_async().await,
        "team edition must not advertise shell async support"
    );

    let session = app.session().start_session().await?;
    let list_error = app
        .list_session_shell_runs(&session.session_id)
        .await
        .expect_err("team edition must deny listing shell runs");
    assert!(
        list_error.to_string().contains("shell.team_edition_denied"),
        "unexpected list error: {list_error}"
    );
    let cancel_error = app
        .cancel_session_shell_run(&session.session_id, "sh_missing", 0)
        .await
        .expect_err("team edition must deny cancelling shell runs");
    assert!(
        cancel_error
            .to_string()
            .contains("shell.team_edition_denied"),
        "unexpected cancel error: {cancel_error}"
    );
    Ok(())
}

#[test]
fn runtime_builder_attaches_program_observer_hub_without_programs_toml() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(manifest_dir.join("src/app/runtime_builder.rs"))
        .expect("read runtime_builder.rs")
        .replace("\r\n", "\n");
    let prod = source.split("#[cfg(test)]").next().unwrap_or(&source);

    let toml_load = prod
        .find("let toml_path = profile_dir.join(\"programs.toml\");")
        .expect("runtime_builder must attempt to load programs.toml");
    let hub_binding = prod
        .find("let program_observer_hub = runtime_options.program_observer_hub.clone();")
        .expect("runtime_builder must bind the shared program observer hub");
    let hub_attach = prod
        .find(".with_program_observer_hub(program_observer_hub)")
        .expect("native local sandbox runtime must be built with the shared observer hub");

    assert!(
        toml_load < hub_binding && hub_binding < hub_attach,
        "observer hub binding/attachment must follow programs.toml resolution"
    );
    let between = &prod[toml_load..hub_binding];
    assert!(
        between.contains("unwrap_or_else"),
        "missing programs.toml must fall back to an empty registry"
    );
    assert!(
        !between.contains("return Ok(runtime_options)"),
        "missing programs.toml must never skip program_observer_hub assembly"
    );
}

#[tokio::test]
async fn interrupt_session_retry_still_drains_remaining_shell_handles() -> Result<()> {
    let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
    let target = app.session().start_session().await?;
    let manager = app.architecture().shell_async_manager();

    // First interrupt transitions session to `Interrupted`.
    app.session().interrupt_session(target.session_id.clone()).await?;
    // Simulate a live handle that survived an earlier partial drain timeout.
    let late_handle = register_live_handle(
        &manager,
        &target.workspace_id,
        &target.session_id,
        "sh_retry_drain",
    )?;
    assert_eq!(
        manager.active_handle_count(&target.workspace_id, &target.session_id),
        1
    );

    // Retrying interrupt_session must still cancel and drain the live handle.
    app.session().interrupt_session(target.session_id.clone()).await?;
    assert!(
        late_handle.cancel_token().is_cancelled(),
        "retrying interrupt_session must still cancel remaining shell handles"
    );
    assert!(
        manager
            .list_session_handles(&target.workspace_id, &target.session_id)
            .is_empty(),
        "retrying interrupt_session must still drain remaining shell handles"
    );
    Ok(())
}
