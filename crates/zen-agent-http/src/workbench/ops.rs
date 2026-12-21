use std::collections::HashSet;

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_app::{ShellCancelOutcome, ShellHandleSummary};
use zen_agent_domain::{
    OpsMetricsFilter, ProgramOutputStream, DEFAULT_SHELL_CANCEL_WAIT_SECS,
};
use zen_agent_ports::ProgramRunListFilter;

use super::{
    error::{WorkbenchApiError, WorkbenchOptionalJson},
    sessions::require_session,
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";

fn parse_query(
    params: Vec<(String, String)>,
    allowed: &[&str],
) -> Result<std::collections::HashMap<String, String>, WorkbenchApiError> {
    let mut seen = HashSet::new();
    let mut values = std::collections::HashMap::new();
    for (key, value) in params {
        if !allowed.contains(&key.as_str())
            || !seen.insert(key.clone())
            || value.chars().any(char::is_control)
        {
            return Err(WorkbenchApiError::invalid_input());
        }
        values.insert(key, value);
    }
    Ok(values)
}

fn map_program_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    let code = message.split(':').next().unwrap_or(&message).trim();
    if code == "program.team_edition_denied" {
        WorkbenchApiError::forbidden("workbench feature requires zen-personal")
    } else if matches!(
        code,
        "program.output_not_found" | "session.not_found" | "session not found"
    ) || code.ends_with(".not_found")
    {
        WorkbenchApiError::not_found()
    } else if code.contains("invalid") {
        WorkbenchApiError::invalid_input()
    } else {
        tracing::warn!(reason = %message, "workbench operations request failed");
        WorkbenchApiError::unavailable()
    }
}

fn map_shell_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    let code = message.split(':').next().unwrap_or(&message).trim();
    match code {
        "shell.team_edition_denied" => {
            WorkbenchApiError::forbidden("workbench feature requires zen-personal")
        }
        "shell.handle_not_found" | "shell.async_handle_lost" | "session.not_found" => {
            WorkbenchApiError::not_found()
        }
        "shell.input_invalid" => WorkbenchApiError::invalid_input(),
        _ => {
            tracing::warn!(reason = %message, "workbench shell runs request failed");
            WorkbenchApiError::unavailable()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CancelShellRunBody {
    #[serde(default)]
    wait_secs: Option<u64>,
}

fn shell_run_summary_json(summary: &ShellHandleSummary) -> Value {
    json!({
        "handle_id": summary.handle_id,
        "command_preview": summary.command_preview,
        "cwd_relative": summary.cwd_relative,
        "status": summary.status,
        "exit_code": summary.exit_code,
        "elapsed_ms": summary.elapsed_ms,
        "completed": summary.completed,
        "progress_tail": summary
            .progress_tail
            .iter()
            .map(|line| {
                json!({
                    "stream": line.stream,
                    "elapsed_ms": line.elapsed_ms,
                    "line": line.line,
                })
            })
            .collect::<Vec<_>>(),
        "artifact_id": summary.artifact_id,
        "content_trust": "untrusted_external_tool_output",
    })
}

pub(crate) async fn list_programs(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    parse_query(params, &[])?;
    let snapshot = state
        .app
        .list_registered_programs()
        .await
        .map_err(map_program_error)?;
    let programs = snapshot
        .programs
        .values()
        .map(|program| {
            let subcommands = program
                .subcommands
                .iter()
                .map(|(name, class)| (name.clone(), Value::String(class.as_str().to_owned())))
                .collect::<serde_json::Map<_, _>>();
            json!({
                "program_id": program.id,
                "display_name": program.display_name,
                "executable_sha256": program.executable_sha256.as_str(),
                "allowed_origins": program
                    .allowed_origins
                    .iter()
                    .map(|origin| origin.as_str())
                    .collect::<Vec<_>>(),
                "subcommands": subcommands,
                "async_allowed": program.async_allowed,
                "default_wait_secs": program.default_wait_secs,
                "offload_large_output": program.offload_large_output,
                "output_inline_budget_bytes": program.output_inline_budget_bytes,
                "program_output_offload_max_bytes": program.program_output_offload_max_bytes,
                "trusted_session_eligible": program.trusted_session_eligible,
                "write_lock_scope": program.write_lock_scope.as_str(),
                "write_lock_arg_flags": program.write_lock_arg_flags,
                "max_concurrent_writes": program.max_concurrent_writes,
                "has_secret_env": !program.secret_env.is_empty(),
                "has_config_dir": program.config_dir.is_some(),
            })
        })
        .collect::<Vec<_>>();
    let diagnostics = snapshot
        .diagnostics
        .iter()
        .map(|diagnostic| {
            json!({
                "program_id": diagnostic.program_id,
                "reason_code": diagnostic.reason_code,
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "registry_digest": snapshot.registry_digest.as_str(),
        "programs": programs,
        "diagnostics": diagnostics,
    })))
}

pub(crate) async fn list_program_runs(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query(
        params,
        &["session_id", "program_id", "intent_id", "limit"],
    )?;
    let limit = match query.get("limit") {
        None => 50u32,
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|limit| (1..=100).contains(limit))
            .ok_or_else(WorkbenchApiError::invalid_input)?,
    };
    let filter = ProgramRunListFilter {
        workspace_id: None,
        session_id: query.get("session_id").cloned(),
        program_id: query.get("program_id").cloned(),
        intent_id: query.get("intent_id").cloned(),
        limit,
    };
    let runs = state
        .app
        .list_program_runs(filter)
        .await
        .map_err(map_program_error)?;
    let items = runs
        .into_iter()
        .map(|run| {
            json!({
                "run_id": run.run_id,
                "workspace_id": run.workspace_id,
                "session_id": run.session_id,
                "task_id": run.task_id,
                "program_id": run.program_id,
                "registry_digest": run.registry_digest.as_str(),
                "subcommand": run.subcommand,
                "classification": run.classification.as_str(),
                "argv_digest": run.argv_digest.as_str(),
                "intent_id": run.intent_id,
                "recovery_of": run.recovery_of,
                "state": run.state.as_str(),
                "outcome": run.outcome.map(|outcome| outcome.as_str()),
                "exit_code": run.exit_code,
                "elapsed_ms": run.elapsed_ms,
                "handle_id": run.handle_id,
                "artifact_refs": run
                    .artifact_refs_json
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
                "started_at": run.started_at,
                "finished_at": run.finished_at,
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "items": items,
    })))
}

pub(crate) async fn list_shell_runs(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    parse_query(params, &[])?;
    let summaries = state
        .app
        .list_session_shell_runs(&session_id)
        .await
        .map_err(map_shell_error)?;
    let canonical_session_id = uuid::Uuid::parse_str(&session_id)
        .map(|uuid| uuid.to_string())
        .unwrap_or(session_id);
    let mut active = Vec::new();
    let mut recent_completed = Vec::new();
    for summary in &summaries {
        let item = shell_run_summary_json(summary);
        if summary.completed {
            recent_completed.push(item);
        } else {
            active.push(item);
        }
    }
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": canonical_session_id,
        "active": active,
        "recent_completed": recent_completed,
    })))
}

pub(crate) async fn cancel_shell_run(
    State(state): State<WorkbenchState>,
    path: Result<Path<(String, String)>, PathRejection>,
    WorkbenchOptionalJson(body): WorkbenchOptionalJson<CancelShellRunBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path((session_id, handle_id)) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let wait_secs = body
        .and_then(|body| body.wait_secs)
        .unwrap_or(DEFAULT_SHELL_CANCEL_WAIT_SECS);
    let outcome = state
        .app
        .cancel_session_shell_run(&session_id, &handle_id, wait_secs)
        .await
        .map_err(map_shell_error)?;
    let canonical_session_id = uuid::Uuid::parse_str(&session_id)
        .map(|uuid| uuid.to_string())
        .unwrap_or(session_id);
    let (status, exit_code, elapsed_ms, artifact_id) = match outcome {
        ShellCancelOutcome::Terminal(terminal) => (
            terminal.status,
            terminal.exit_code,
            terminal.elapsed_ms,
            terminal.artifact_id,
        ),
        ShellCancelOutcome::Cancelling { elapsed_ms } => {
            ("cancelling".to_owned(), None, elapsed_ms, None)
        }
    };
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": canonical_session_id,
        "handle_id": handle_id,
        "status": status,
        "exit_code": exit_code,
        "elapsed_ms": elapsed_ms,
        "artifact_id": artifact_id,
        "content_trust": "untrusted_external_tool_output",
    })))
}

pub(crate) async fn read_output_artifact(
    State(state): State<WorkbenchState>,
    path: Result<Path<(String, String)>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path((session_id, artifact_id)) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query(
        params,
        &["stream", "offset_bytes", "limit_bytes", "grep_pattern"],
    )?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let stream = match query.get("stream").map(String::as_str).unwrap_or("stdout") {
        "stdout" => ProgramOutputStream::Stdout,
        "stderr" => ProgramOutputStream::Stderr,
        _ => return Err(WorkbenchApiError::invalid_input()),
    };
    let offset_bytes = match query.get("offset_bytes") {
        None => 0,
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| WorkbenchApiError::invalid_input())?,
    };
    let limit_bytes = match query.get("limit_bytes") {
        None => 16 * 1024,
        Some(raw) => raw
            .parse::<u64>()
            .ok()
            .filter(|limit| (1..=32 * 1024).contains(limit))
            .ok_or_else(WorkbenchApiError::invalid_input)?,
    };
    if let Some(pattern) = query.get("grep_pattern") {
        if pattern.is_empty()
            || pattern.len() > zen_agent_domain::MAX_PROGRAM_OUTPUT_GREP_PATTERN_BYTES
        {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let slice = state
        .app
        .read_session_output_artifact_slice(
            uuid.to_string(),
            artifact_id,
            stream,
            offset_bytes,
            limit_bytes,
            query.get("grep_pattern").cloned(),
        )
        .await
        .map_err(map_program_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "artifact_id": slice.artifact_id,
        "stream": slice.stream.as_str(),
        "offset_bytes": slice.offset_bytes,
        "next_offset_bytes": slice.next_offset_bytes,
        "total_bytes": slice.total_bytes,
        "eof": slice.next_offset_bytes >= slice.total_bytes,
        "truncated": slice.truncated,
        "content": slice.content,
        "content_trust": "untrusted_external_tool_output",
    })))
}

pub(crate) async fn ops_metrics(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query(
        params,
        &["workspace_id", "session_id", "intent_id", "since", "until"],
    )?;
    let report = state
        .app
        .export_ops_metrics(OpsMetricsFilter {
            workspace_id: query.get("workspace_id").cloned(),
            session_id: query.get("session_id").cloned(),
            intent_id: query.get("intent_id").cloned(),
            since: query.get("since").cloned(),
            until: query.get("until").cloned(),
        })
        .await
        .map_err(map_program_error)?;
    serde_json::to_value(report)
        .map(Json)
        .map_err(|_| WorkbenchApiError::unavailable())
}

pub(crate) async fn ops_execpolicy(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    parse_query(params, &[])?;
    let summary = state.app.execpolicy_inspection_summary();
    let mut value = serde_json::to_value(summary).map_err(|_| WorkbenchApiError::unavailable())?;
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "schema_version".to_owned(),
            Value::String(WORKBENCH_SCHEMA_VERSION.to_owned()),
        );
    }
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use zen_agent_adapters::LocalProgramOutputArtifactStore;
    use zen_agent_app::{RuntimeBuilder, ShellProgressLine, ShellRunTerminal};
    use zen_agent_ports::{ProgramOutputArtifactPort, StoreProgramOutputCommand};

    use super::super::test_support::{
        call, fixture, fixture_with_profile_setup, fixture_with_shell_approval, router_for_app,
    };

    async fn create_session(router: &axum::Router, title: &str) -> (String, String) {
        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({"title": title})),
        )
        .await;
        assert_eq!(status, 201, "{body}");
        (
            body["session_id"].as_str().expect("session_id").to_owned(),
            body["workspace_id"]
                .as_str()
                .expect("workspace_id")
                .to_owned(),
        )
    }

    #[tokio::test]
    async fn programs_endpoint_never_leaks_secret_values() {
        let (router, _app, _state, _dir) = fixture_with_profile_setup(|workspace, profile| {
            let executable = workspace.join("demo-cli-executable");
            std::fs::write(&executable, b"demo fixture executable bytes").expect("executable");
            let config_dir = workspace.join("config-dir-marker");
            std::fs::create_dir_all(&config_dir).expect("config dir");
            let digest = format!(
                "sha256:{:x}",
                Sha256::digest(std::fs::read(&executable).expect("read executable"))
            );
            let executable_lit =
                serde_json::to_string(&executable.to_string_lossy()).expect("executable literal");
            let config_dir_lit =
                serde_json::to_string(&config_dir.to_string_lossy()).expect("config dir literal");
            let source = format!(
                "[programs.demo_cli]\ndisplay_name = \"Demo CLI\"\nexecutable = {executable_lit}\nexecutable_sha256 = \"{digest}\"\ncwd_relative = \".\"\nallowed_origins = [\"local_interactive\", \"acp\"]\nconfig_dir = {config_dir_lit}\ntimeout_secs = 30\nmax_output_bytes = 65536\nmax_stdin_bytes = 4096\nmax_file_size_bytes = 33554432\nprepend_args = [\"--json\"]\ndenied_flags = [\"--endpoint\", \"--actor\", \"--context\", \"--config-dir\", \"--token\", \"--allow-insecure\", \"--insecure\", \"--api-key\", \"--password\"]\n\n[programs.demo_cli.contract]\nenvelope_mode = \"json_envelope\"\nschema_version_pointer = \"/schemaVersion\"\nexpected_schema_prefix = \"demo.cli.\"\nstatus_pointer = \"/status\"\ndata_pointer = \"/data\"\nblocker_pointer = \"/firstBlocker\"\nerror_pointer = \"/error\"\nnext_actions_pointer = \"/nextActions\"\n\n[programs.demo_cli.env]\nPUBLIC_MARKER = \"ENV_VALUE_SHOULD_NOT_LEAK\"\n\n[programs.demo_cli.secret_env]\nDEMO_API_TOKEN = \"demo.token.secret_ref\"\n\n[programs.demo_cli.subcommands]\n\"status\" = \"read\"\n\"apply\" = \"write\"\n"
            );
            std::fs::write(profile.join("programs.toml"), source).expect("programs.toml");
        })
        .await;

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/programs",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert!(body["registry_digest"]
            .as_str()
            .is_some_and(|digest| digest.starts_with("sha256:")));
        let programs = body["programs"].as_array().expect("programs array");
        assert_eq!(programs.len(), 1, "{body}");
        let program = &programs[0];
        assert_eq!(program["program_id"], "demo_cli");
        assert_eq!(program["has_secret_env"], true);
        assert_eq!(program["has_config_dir"], true);
        assert_eq!(program["subcommands"]["status"], "read");
        assert_eq!(program["subcommands"]["apply"], "write");

        let rendered = body.to_string();
        for marker in [
            "ENV_VALUE_SHOULD_NOT_LEAK",
            "demo.token.secret_ref",
            "config-dir-marker",
            "demo-cli-executable",
        ] {
            assert!(!rendered.contains(marker), "leaked {marker}: {rendered}");
        }

        let (status, _, runs) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/programs/runs?limit=5",
            None,
        )
        .await;
        assert_eq!(status, 200, "{runs}");
        assert_eq!(runs["schema_version"], "zen.workbench/v1");
        assert!(runs["items"].as_array().is_some());

        let (status, _, invalid) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/programs/runs?limit=0",
            None,
        )
        .await;
        assert_eq!(status, 400, "{invalid}");
    }

    #[tokio::test]
    async fn output_artifact_endpoint_pages_and_blocks_cross_session_with_404() {
        let (router, _app, _state, dir) = fixture_with_shell_approval().await;
        let (session_a, workspace_id) = create_session(&router, "a").await;
        let (session_b, _) = create_session(&router, "b").await;
        let profile = dir.path().join("profile");
        let store = LocalProgramOutputArtifactStore::new(profile.clone()).expect("artifact store");
        store
            .store_run_output(StoreProgramOutputCommand {
                workspace_id: workspace_id.clone(),
                session_id: session_a.clone(),
                run_id: "shell_page1".to_owned(),
                stdout: "alpha\nneedle-line\nomega\n".to_owned(),
                stderr: "error-line\n".to_owned(),
                redacted_secret_count: 0,
                executor_truncated: false,
                max_bytes: 1024 * 1024,
            })
            .await
            .expect("store artifact");
        let base = format!("/api/workbench/v1/sessions/{session_a}/output-artifacts");

        let (status, _, page) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?offset_bytes=0&limit_bytes=5"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["schema_version"], "zen.workbench/v1");
        assert_eq!(page["artifact_id"], "shell_page1");
        assert_eq!(page["stream"], "stdout");
        assert_eq!(page["offset_bytes"], 0);
        assert_eq!(page["content"], "alpha");
        assert_eq!(page["next_offset_bytes"], 5);
        assert_eq!(page["total_bytes"], 24);
        assert_eq!(page["eof"], false);
        assert_eq!(page["truncated"], true);
        assert_eq!(page["content_trust"], "untrusted_external_tool_output");

        let (status, _, tail) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?offset_bytes=5&limit_bytes=32768"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{tail}");
        assert_eq!(tail["content"], "\nneedle-line\nomega\n");
        assert_eq!(tail["next_offset_bytes"], 24);
        assert_eq!(tail["eof"], true);
        assert_eq!(tail["truncated"], false);

        let (status, _, filtered) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?grep_pattern=needle"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{filtered}");
        assert_eq!(filtered["content"], "needle-line\n");
        assert_eq!(filtered["next_offset_bytes"], 24);
        assert_eq!(filtered["eof"], true);
        assert_eq!(
            filtered["content_trust"],
            "untrusted_external_tool_output"
        );

        let (status, _, stderr) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?stream=stderr&limit_bytes=32768"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{stderr}");
        assert_eq!(stderr["stream"], "stderr");
        assert_eq!(stderr["content"], "error-line\n");

        let cross_path =
            format!("/api/workbench/v1/sessions/{session_b}/output-artifacts/shell_page1");
        let (status, _, cross) = call(&router, Method::GET, &cross_path, None).await;
        assert_eq!(status, 404, "{cross}");
        assert_eq!(cross["error"], "workbench.not_found");
        let rendered = cross.to_string();
        assert!(!rendered.contains("alpha"));
        assert!(!rendered.contains("needle-line"));

        let (status, _, invalid) = call(
            &router,
            Method::GET,
            &format!("{base}/not_a_run_prefix"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{invalid}");
        assert_eq!(invalid["error"], "workbench.invalid_input");

        let (status, _, collision_id) = call(
            &router,
            Method::GET,
            &format!("{base}/run_team_edition_denied"),
            None,
        )
        .await;
        assert_eq!(
            status, 404,
            "missing artifact whose id contains team_edition_denied must return 404, not 403: {collision_id}"
        );
        assert_eq!(collision_id["error"], "workbench.not_found");

        let (status, _, over_limit) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?limit_bytes=32769"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{over_limit}");

        let (status, _, invalid_limit) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?limit_bytes=0"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{invalid_limit}");

        let long_pattern = "g".repeat(257);
        let (status, _, invalid_grep) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?grep_pattern={long_pattern}"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{invalid_grep}");

        let (status, _, empty_grep) = call(
            &router,
            Method::GET,
            &format!("{base}/shell_page1?grep_pattern="),
            None,
        )
        .await;
        assert_eq!(status, 400, "{empty_grep}");
        assert_eq!(empty_grep["error"], "workbench.invalid_input");
    }

    #[tokio::test]
    async fn ops_metrics_and_execpolicy_endpoints_match_domain_contracts() {
        let (router, _app, _state, dir) = fixture_with_shell_approval().await;
        let (status, _, metrics) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/ops/metrics",
            None,
        )
        .await;
        assert_eq!(status, 200, "{metrics}");
        assert_eq!(metrics["schema_version"], "zen.ops.metrics/v1");
        assert!(metrics["generated_at"].is_string());
        assert!(metrics["filter"].is_object());
        assert!(metrics["llm_usage"].is_object());
        assert!(metrics["human_interaction"].is_object());
        assert!(metrics["autonomy"].is_object());
        assert!(metrics["managed_programs"].is_object());

        let (status, _, reversed) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/ops/metrics?since=2026-12-20T00:00:00Z&until=2026-12-19T00:00:00Z",
            None,
        )
        .await;
        assert_eq!(status, 400, "{reversed}");
        assert_eq!(reversed["error"], "workbench.invalid_input");

        let (status, _, unknown) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/ops/metrics?token=abc",
            None,
        )
        .await;
        assert_eq!(status, 400, "{unknown}");

        let (status, _, policy) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/ops/execpolicy",
            None,
        )
        .await;
        assert_eq!(status, 200, "{policy}");
        assert_eq!(policy["schema_version"], "zen.workbench/v1");
        assert_eq!(policy["enabled"], true);
        assert_eq!(policy["argument_matching"], "exact");
        assert!(policy["execpolicy_digest"]
            .as_str()
            .is_some_and(|digest| digest.starts_with("sha256:")));
        let families = policy["families"].as_array().expect("families");
        assert!(families
            .iter()
            .any(|family| family["family"] == "git_read"));
        assert_eq!(policy["diagnostic"], serde_json::Value::Null);
        assert_eq!(policy["diagnostics"], json!([]));
        let rendered = policy.to_string();
        let profile_dir = dir.path().join("profile");
        assert!(!rendered.contains(&profile_dir.to_string_lossy().into_owned()));
        assert!(!rendered.contains("execpolicy.toml"));
    }

    #[tokio::test]
    async fn ops_execpolicy_reports_redacted_diagnostics() {
        let marker = "EXECPOLICY_SECRET_MARKER";
        let (router, _app, _state, dir) = fixture_with_profile_setup(|_workspace, profile| {
            std::fs::write(
                profile.join("execpolicy.toml"),
                format!("schema_version = 1\nsecret_marker = \"{marker}\"\n"),
            )
            .expect("invalid execpolicy");
        })
        .await;
        let (status, _, policy) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/ops/execpolicy",
            None,
        )
        .await;
        assert_eq!(status, 200, "{policy}");
        assert_eq!(policy["enabled"], false);
        assert_eq!(policy["families"], json!([]));
        assert_eq!(policy["diagnostic"], "execpolicy.config_invalid");
        assert_eq!(policy["diagnostics"], json!(["execpolicy.config_invalid"]));
        let rendered = policy.to_string();
        assert!(!rendered.contains(marker));
        let profile_dir = dir.path().join("profile");
        assert!(!rendered.contains(&profile_dir.to_string_lossy().into_owned()));
    }

    async fn team_router() -> (axum::Router, zen_agent_app::ZenAgentApp, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let team_db = dir.path().join("team/runtime.sqlite3");
        std::fs::create_dir_all(team_db.parent().expect("team db parent")).expect("db dir");
        let team_policy = dir.path().join("team-risk-policy.toml");
        std::fs::write(
            &team_policy,
            "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
        )
        .expect("team risk policy");
        let team_url = format!(
            "sqlite://{}",
            team_db.to_string_lossy().replace('\\', "/")
        );
        let team_workspace = dir.path().join("team-workspace");
        std::fs::create_dir_all(&team_workspace).expect("team workspace");
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(team_url)
            .with_workspace_root(team_workspace)
            .with_team_enforced(true)
            .with_team_risk_policy_path(team_policy)
            .build()
            .await
            .expect("team app");
        let router = router_for_app(app.clone());
        (router, app, dir)
    }

    #[tokio::test]
    async fn workbench_capabilities_reports_shell_async_flag() {
        let (router, app, _state) = fixture().await;
        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        let expected = app.supports_shell_async().await;
        assert!(
            body["features"]["shell_async"].is_boolean(),
            "features.shell_async must be a boolean: {body}"
        );
        assert_eq!(
            body["features"]["shell_async"], expected,
            "features.shell_async must reflect app.supports_shell_async(): {body}"
        );

        let (team_router, _team_app, _team_dir) = team_router().await;
        let (status, _, team_caps) = call(
            &team_router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, 200, "{team_caps}");
        assert_eq!(
            team_caps["features"]["shell_async"], false,
            "team edition must not advertise shell_async: {team_caps}"
        );
    }

    #[tokio::test]
    async fn workbench_shell_runs_lists_active_and_completed_and_cancels_owned_handle() {
        let (router, app, _state) = fixture().await;
        let (session_id, _workspace_id) = create_session(&router, "shell runs").await;
        app.register_shell_handle_for_test(
            &session_id,
            "sh_done",
            "cargo test",
            "sub",
            vec![ShellProgressLine {
                stream: "stdout".to_owned(),
                elapsed_ms: 12,
                line: "finished line".to_owned(),
            }],
            Some(ShellRunTerminal {
                status: "completed".to_owned(),
                exit_code: Some(0),
                elapsed_ms: 42,
                stdout: "finished line\n".to_owned(),
                stderr: String::new(),
                artifact_id: Some("artifact_sh_done".to_owned()),
                output_artifacts: None,
                output_artifacts_unavailable: false,
                execpolicy_family: None,
                error: None,
            }),
        )
        .await
        .expect("register completed handle");
        app.register_shell_handle_for_test(
            &session_id,
            "sh_live",
            "sleep 30",
            ".",
            vec![ShellProgressLine {
                stream: "stderr".to_owned(),
                elapsed_ms: 7,
                line: "waiting".to_owned(),
            }],
            None,
        )
        .await
        .expect("register live handle");
        app.register_shell_handle_for_test(
            &session_id,
            "sh_live_json",
            "sleep 60",
            "sub",
            vec![ShellProgressLine {
                stream: "stdout".to_owned(),
                elapsed_ms: 3,
                line: "still running".to_owned(),
            }],
            None,
        )
        .await
        .expect("register second live handle");

        let list_url = format!("/api/workbench/v1/sessions/{session_id}/shell-runs");
        let (status, _, list) = call(&router, Method::GET, &list_url, None).await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list["schema_version"], "zen.workbench/v1");
        assert_eq!(list["session_id"], session_id.as_str());
        let active = list["active"].as_array().expect("active array");
        assert_eq!(active.len(), 2, "{list}");
        let live = active
            .iter()
            .find(|item| item["handle_id"] == "sh_live")
            .unwrap_or_else(|| panic!("sh_live must be listed as active: {list}"));
        assert_eq!(live["status"], "running");
        assert_eq!(live["completed"], false);
        assert_eq!(live["command_preview"], "sleep 30");
        assert_eq!(live["cwd_relative"], ".");
        assert!(live["exit_code"].is_null());
        assert_eq!(live["progress_tail"][0]["stream"], "stderr");
        assert_eq!(live["progress_tail"][0]["elapsed_ms"], 7);
        assert_eq!(live["progress_tail"][0]["line"], "waiting");
        assert!(live["artifact_id"].is_null());
        let recent = list["recent_completed"].as_array().expect("recent array");
        assert_eq!(recent.len(), 1, "{list}");
        assert_eq!(recent[0]["handle_id"], "sh_done");
        assert_eq!(recent[0]["status"], "completed");
        assert_eq!(recent[0]["completed"], true);
        assert_eq!(recent[0]["command_preview"], "cargo test");
        assert_eq!(recent[0]["cwd_relative"], "sub");
        assert_eq!(recent[0]["exit_code"], 0);
        assert_eq!(recent[0]["elapsed_ms"], 42);
        assert_eq!(recent[0]["artifact_id"], "artifact_sh_done");
        assert_eq!(recent[0]["progress_tail"][0]["stream"], "stdout");
        assert_eq!(recent[0]["progress_tail"][0]["line"], "finished line");
        assert_eq!(
            recent[0]["content_trust"],
            "untrusted_external_tool_output"
        );

        // Empty body cancel.
        let (status, _, cancelled) = call(
            &router,
            Method::POST,
            &format!("{list_url}/sh_live/cancel"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{cancelled}");
        assert_eq!(cancelled["schema_version"], "zen.workbench/v1");
        assert_eq!(cancelled["session_id"], session_id.as_str());
        assert_eq!(cancelled["handle_id"], "sh_live");
        assert_eq!(cancelled["status"], "interrupted");
        assert_eq!(cancelled["artifact_id"], "artifact_sh_live");
        assert_eq!(cancelled["content_trust"], "untrusted_external_tool_output");

        // Explicit JSON body cancel with wait_secs.
        let (status, _, cancelled_json) = call(
            &router,
            Method::POST,
            &format!("{list_url}/sh_live_json/cancel"),
            Some(&json!({"wait_secs": 5})),
        )
        .await;
        assert_eq!(status, 200, "{cancelled_json}");
        assert_eq!(cancelled_json["handle_id"], "sh_live_json");
        assert_eq!(cancelled_json["status"], "interrupted");

        // Cancelling an already-completed handle is idempotent and reports its terminal state.
        let (status, _, cancelled_done) = call(
            &router,
            Method::POST,
            &format!("{list_url}/sh_done/cancel"),
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 200, "{cancelled_done}");
        assert_eq!(cancelled_done["status"], "completed");
        assert_eq!(cancelled_done["exit_code"], 0);
        assert_eq!(cancelled_done["artifact_id"], "artifact_sh_done");

        // Both cancelled live handles moved to recent_completed.
        let (status, _, after) = call(&router, Method::GET, &list_url, None).await;
        assert_eq!(status, 200, "{after}");
        assert_eq!(after["active"], json!([]));
        let recent_ids = after["recent_completed"]
            .as_array()
            .expect("recent array")
            .iter()
            .map(|item| item["handle_id"].as_str().expect("handle_id"))
            .collect::<Vec<_>>();
        assert!(recent_ids.contains(&"sh_live"), "{after}");
        assert!(recent_ids.contains(&"sh_live_json"), "{after}");
        assert!(recent_ids.contains(&"sh_done"), "{after}");
    }

    #[tokio::test]
    async fn workbench_shell_runs_maps_cross_session_to_404_team_to_403_and_invalid_body_to_400() {
        let (router, app, _state) = fixture().await;
        let (session_a, _) = create_session(&router, "a").await;
        let (session_b, _) = create_session(&router, "b").await;
        app.register_shell_handle_for_test(
            &session_a,
            "sh_owned",
            "sleep 30",
            ".",
            vec![ShellProgressLine {
                stream: "stdout".to_owned(),
                elapsed_ms: 1,
                line: "owned progress".to_owned(),
            }],
            None,
        )
        .await
        .expect("register owned handle");

        // Cross-session cancel cannot probe or touch another session's handle.
        let cancel_b_url =
            format!("/api/workbench/v1/sessions/{session_b}/shell-runs/sh_owned/cancel");
        let (status, _, cross) = call(&router, Method::POST, &cancel_b_url, None).await;
        assert_eq!(status, 404, "{cross}");
        assert_eq!(cross["schema_version"], "zen.workbench.error/v1");
        assert_eq!(cross["error"], "workbench.not_found");
        assert!(
            !cross.to_string().contains("owned progress"),
            "cross-session error must not leak handle data: {cross}"
        );

        let (status, _, other_list) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_b}/shell-runs"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{other_list}");
        assert_eq!(other_list["active"], json!([]));
        assert_eq!(other_list["recent_completed"], json!([]));

        // Invalid handle id -> 400 workbench.invalid_input.
        let (status, _, invalid_handle) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_a}/shell-runs/not_a_handle/cancel"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{invalid_handle}");
        assert_eq!(invalid_handle["error"], "workbench.invalid_input");

        // Missing handle -> 404 workbench.not_found.
        let (status, _, missing) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_a}/shell-runs/sh_missing/cancel"),
            None,
        )
        .await;
        assert_eq!(status, 404, "{missing}");
        assert_eq!(missing["error"], "workbench.not_found");

        // Invalid cancel bodies -> 400.
        for body in [
            json!({"wait_secs": "fast"}),
            json!({"unknown_field": 1}),
            json!({"wait_secs": -1}),
            json!({"wait_secs": 11}),
            json!({"wait_secs": 999999}),
        ] {
            let (status, _, invalid) = call(
                &router,
                Method::POST,
                &format!("/api/workbench/v1/sessions/{session_a}/shell-runs/sh_owned/cancel"),
                Some(&body),
            )
            .await;
            assert_eq!(status, 400, "{body}: {invalid}");
            assert_eq!(invalid["error"], "workbench.invalid_input");
        }

        // Unknown session -> 404 on both endpoints.
        let unknown_session = "00000000-0000-4000-8000-000000000000";
        let (status, _, unknown_list) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{unknown_session}/shell-runs"),
            None,
        )
        .await;
        assert_eq!(status, 404, "{unknown_list}");
        assert_eq!(unknown_list["error"], "workbench.not_found");

        // Unexpected query parameters on list_shell_runs -> 400.
        let (status, _, unexpected_query) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_a}/shell-runs?extra=1"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{unexpected_query}");
        assert_eq!(unexpected_query["error"], "workbench.invalid_input");

        // Team edition denies both endpoints with 403 even for nonexistent sessions
        // (no 403/404 session-existence oracle).
        let (team_router, team_app, _team_dir) = team_router().await;
        let team_session = team_app
            .session()
            .start_session()
            .await
            .expect("team session");
        let team_list_url = format!(
            "/api/workbench/v1/sessions/{}/shell-runs",
            team_session.session_id
        );
        let (status, _, team_list) = call(&team_router, Method::GET, &team_list_url, None).await;
        assert_eq!(status, 403, "{team_list}");
        assert_eq!(team_list["error"], "workbench.forbidden");
        let (status, _, team_cancel) = call(
            &team_router,
            Method::POST,
            &format!("{team_list_url}/sh_owned/cancel"),
            None,
        )
        .await;
        assert_eq!(status, 403, "{team_cancel}");
        assert_eq!(team_cancel["error"], "workbench.forbidden");
        let (status, _, team_unknown_list) = call(
            &team_router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{unknown_session}/shell-runs"),
            None,
        )
        .await;
        assert_eq!(status, 403, "{team_unknown_list}");
        assert_eq!(team_unknown_list["error"], "workbench.forbidden");
        let (status, _, team_unknown_cancel) = call(
            &team_router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{unknown_session}/shell-runs/sh_owned/cancel"),
            None,
        )
        .await;
        assert_eq!(status, 403, "{team_unknown_cancel}");
        assert_eq!(team_unknown_cancel["error"], "workbench.forbidden");
    }
}
