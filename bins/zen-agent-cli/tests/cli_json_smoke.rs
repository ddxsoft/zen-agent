mod support;

use anyhow::Result;

#[test]
fn skill_feedback_json_omits_evidence_identifiers() {
    let mut value = serde_json::json!({
        "feedback": {
            "latest_positive_evidence": [{
                "session_id": "SESSION_ID_MUST_NOT_RENDER",
                "task_id": "TASK_ID_MUST_NOT_RENDER",
                "signal_kind": "skill.feedback.operator_helpful"
            }]
        }
    });
    zen_agent_cli::strip_skill_feedback_evidence_identifiers(&mut value);
    let rendered = value.to_string();
    assert!(!rendered.contains("SESSION_ID_MUST_NOT_RENDER"));
    assert!(!rendered.contains("TASK_ID_MUST_NOT_RENDER"));
    assert!(rendered.contains("skill.feedback.operator_helpful"));
}

#[tokio::test]
async fn status_tasks_transcript_inspect_emit_valid_json() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let session_id = support::start_session(endpoint.clone()).await?;
    support::submit_prompt(endpoint.clone(), session_id.clone(), "hello world").await?;
    let task_id = support::submit_prompt_and_return_task(
        endpoint.clone(),
        session_id.clone(),
        "background:echo hello world",
    )
    .await?;

    let status =
        support::assert_ok_json(&zen_agent_cli::run_status_json_command(endpoint.clone()).await?);
    assert_eq!(status["data"]["service"]["name"], "zen-agent-service");

    let tasks =
        support::assert_ok_json(&zen_agent_cli::run_tasks_json_command(endpoint.clone()).await?);
    assert!(tasks["data"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|task| task["task_id"] == task_id));

    let transcript = support::assert_ok_json(
        &zen_agent_cli::run_transcript_json_command(endpoint.clone(), session_id.clone()).await?,
    );
    assert_eq!(transcript["data"]["session_id"], session_id);
    assert!(transcript["data"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["role"] == "assistant" || message["role"] == "user"));

    let inspected_session = support::assert_ok_json(
        &zen_agent_cli::run_inspect_session_json_command(
            endpoint.clone(),
            session_id.clone(),
            0,
            32,
        )
        .await?,
    );
    assert_eq!(inspected_session["data"]["session_id"], session_id);
    assert!(inspected_session["data"]["events"].is_array());
    let inspected_session_rendered = serde_json::to_string(&inspected_session)?;
    assert!(
        !inspected_session_rendered.contains("payload_json"),
        "inspect session JSON should not expose raw event payloads: {inspected_session_rendered}"
    );

    let inspected_task = support::assert_ok_json(
        &zen_agent_cli::run_inspect_task_json_command(endpoint.clone(), task_id.clone(), 0, 32)
            .await?,
    );
    assert_eq!(inspected_task["data"]["task_id"], task_id);
    assert!(inspected_task["data"]["events"].is_array());
    let inspected_task_rendered = serde_json::to_string(&inspected_task)?;
    assert!(
        !inspected_task_rendered.contains("payload_json"),
        "inspect task JSON should not expose raw event payloads: {inspected_task_rendered}"
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn status_binary_json_goes_to_stdout() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("ops")
            .arg("status")
            .arg("--json")
            .output()
            .expect("run zen ops status --json")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["service"]["name"], "zen-agent-service");

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn status_binary_json_failure_goes_to_stdout_error_envelope() -> Result<()> {
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg("http://127.0.0.1:1")
            .arg("ops")
            .arg("status")
            .arg("--json")
            .output()
            .expect("run zen ops status --json against unreachable service")
    })
    .await?;

    assert!(
        !output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "UNREACHABLE");
    assert!(
        value["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("zen-agent-service not reachable")),
        "unexpected error message: {value}"
    );

    Ok(())
}

#[tokio::test]
async fn start_session_binary_uses_runtime_wrapper() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("session")
            .arg("create")
            .output()
            .expect("run zen session create")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("session_id:"),
        "unexpected session create stdout: {stdout}"
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn text_output_remains_default_without_json_flag() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("ops")
            .arg("status")
            .output()
            .expect("run zen ops status")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("zen-agent-service"),
        "unexpected text stdout: {stdout}"
    );
    assert!(serde_json::from_str::<serde_json::Value>(&stdout).is_err());

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skills_binary_list_and_explain_reach_service_catalog() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;

    let text_endpoint = endpoint.clone();
    let text = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(text_endpoint)
            .args(["skill", "catalog", "list", "--refresh"])
            .output()
            .expect("run zen skill catalog list")
    })
    .await?;
    assert!(
        text.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&text.stderr)
    );
    assert!(String::from_utf8_lossy(&text.stdout).contains("skill: skill.cli-e2e"));

    let list_endpoint = endpoint.clone();
    let list = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(list_endpoint)
            .args(["skill", "catalog", "list", "--refresh", "--json"])
            .output()
            .expect("run zen skill catalog list json")
    })
    .await?;
    assert!(
        list.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&list.stderr)
    );
    let listed: serde_json::Value = serde_json::from_slice(&list.stdout)?;
    assert_eq!(listed["ok"], true);
    assert_eq!(
        listed["data"]["entries"][0]["identity"]["stable_name"],
        "skill.cli-e2e"
    );

    let explain_endpoint = endpoint.clone();
    let explained = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(explain_endpoint)
            .args([
                "skill",
                "catalog",
                "explain",
                "skill.cli-e2e",
                "--refresh",
                "--json",
            ])
            .output()
            .expect("run zen skill catalog explain json")
    })
    .await?;
    assert!(
        explained.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&explained.stderr)
    );
    let explained: serde_json::Value = serde_json::from_slice(&explained.stdout)?;
    assert_eq!(explained["ok"], true);
    assert_eq!(explained["data"]["scope"]["workspace_id"], "default");
    assert!(explained["data"]["generated_at"].is_string());
    assert_eq!(
        explained["data"]["entry"]["identity"]["stable_name"],
        "skill.cli-e2e"
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skill_daily_recommend_binary_human_and_json_preserve_service_plan() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    // Compare against service-owned admission instead of freezing obsolete legacy policy defaults.
    let expected = zen_agent_client::preview_skill_daily_plan(
        endpoint.clone(),
        zen_agent_client::PreviewSkillDailyPlanRequest {
            workspace_id: "default".into(),
            focus_skill_name: None,
            prompt_preview: Some("review rust code".into()),
            active_skill_names: vec!["skill.active".into()],
            limit: 2,
        },
    )
    .await?;
    let item = &expected.items[0];

    let text_endpoint = endpoint.clone();
    let text = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(text_endpoint)
            .args([
                "skill",
                "catalog",
                "recommend",
                "--prompt",
                "review rust code",
                "--active-skill",
                "skill.active",
                "--limit",
                "2",
            ])
            .output()
            .expect("run zen skill catalog recommend")
    })
    .await?;
    assert!(
        text.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&text.stderr)
    );
    let stdout = String::from_utf8_lossy(&text.stdout);
    assert!(stdout.contains("mode: skill.daily_plan.recommendation"));
    assert!(
        stdout.find("skill: skill.cli-e2e").unwrap()
            < stdout.find("skill: skill.cli-second").unwrap()
    );
    assert!(stdout.contains("unknown_active_skill: skill.active"));
    assert!(stdout.contains("score:"));
    assert!(stdout.contains("reason: skill.recommendation.description_matched"));
    assert!(
        stdout.contains(&format!("availability: {}", item.availability.as_str())),
        "{stdout}"
    );
    assert!(stdout.contains(&format!(
        "recommendation_posture: {}",
        item.recommendation_posture.as_ref().unwrap().as_str()
    )));
    assert!(
        stdout.contains(&format!("next_action: {}", item.next_action.as_str())),
        "unexpected recommend stdout:\n{stdout}"
    );
    assert!(stdout.contains(&format!(
        "command_hint: {}",
        item.command_hint.as_deref().unwrap()
    )));
    assert!(stdout.contains(&format!(
        "requires_confirmation: {}",
        item.requires_confirmation
    )));

    let json_endpoint = endpoint.clone();
    let json = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(json_endpoint)
            .args([
                "skill",
                "catalog",
                "recommend",
                "--prompt",
                "review rust code",
                "--active-skill",
                "skill.active",
                "--limit",
                "2",
                "--json",
            ])
            .output()
            .expect("run zen skill catalog recommend json")
    })
    .await?;
    assert!(
        json.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&json.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["mode"], "skill.daily_plan.recommendation");
    assert_eq!(value["data"]["active_skill_names"][0], "skill.active");
    assert_eq!(
        value["data"]["unknown_active_skill_names"][0],
        "skill.active"
    );
    assert_eq!(value["data"]["items"][0]["stable_name"], "skill.cli-e2e");
    assert_eq!(value["data"]["items"][1]["stable_name"], "skill.cli-second");
    assert_eq!(
        value["data"]["items"][0]["next_action"],
        item.next_action.as_str()
    );
    assert_eq!(
        value["data"]["items"][0]["command_hint"],
        item.command_hint.as_deref().unwrap()
    );
    assert_eq!(
        value["data"]["items"][0]["recommendation_posture"],
        item.recommendation_posture.as_ref().unwrap().as_str()
    );
    assert_eq!(
        value["data"]["items"][0]["requires_confirmation"],
        item.requires_confirmation
    );
    assert_eq!(
        value["data"]["items"][0]["availability"],
        item.availability.as_str()
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skill_daily_explain_binary_includes_focus_plan_without_dropping_entry() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let expected = zen_agent_client::preview_skill_daily_plan(
        endpoint.clone(),
        zen_agent_client::PreviewSkillDailyPlanRequest {
            workspace_id: "default".into(),
            focus_skill_name: Some("skill.cli-e2e".into()),
            prompt_preview: None,
            active_skill_names: vec![],
            limit: 1,
        },
    )
    .await?;
    let item = &expected.items[0];

    let text_endpoint = endpoint.clone();
    let text = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(text_endpoint)
            .args(["skill", "catalog", "explain", "skill.cli-e2e", "--refresh"])
            .output()
            .expect("run zen skill catalog explain")
    })
    .await?;
    assert!(
        text.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&text.stderr)
    );
    let stdout = String::from_utf8_lossy(&text.stdout);
    assert!(stdout.contains("skill: skill.cli-e2e"));
    assert!(stdout.contains("description: Review rust code with CLI catalog integration fixture."));
    assert!(
        stdout.contains(&format!("availability: {}", item.availability.as_str())),
        "{stdout}"
    );
    assert!(stdout.contains("daily_plan:"));
    assert!(stdout.contains("mode: skill.daily_plan.focus"));
    assert!(stdout.contains(&format!(
        "command_hint: {}",
        item.command_hint.as_deref().unwrap()
    )));

    let json_endpoint = endpoint.clone();
    let explained = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(json_endpoint)
            .args([
                "skill",
                "catalog",
                "explain",
                "skill.cli-e2e",
                "--refresh",
                "--json",
            ])
            .output()
            .expect("run zen skill catalog explain json")
    })
    .await?;
    assert!(
        explained.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&explained.stderr)
    );
    let explained: serde_json::Value = serde_json::from_slice(&explained.stdout)?;
    assert_eq!(explained["ok"], true);
    assert_eq!(
        explained["data"]["entry"]["identity"]["stable_name"],
        "skill.cli-e2e"
    );
    assert_eq!(
        explained["data"]["daily_plan"]["mode"],
        "skill.daily_plan.focus"
    );
    assert_eq!(
        explained["data"]["daily_plan"]["items"][0]["stable_name"],
        "skill.cli-e2e"
    );
    assert_eq!(
        explained["data"]["daily_plan"]["items"][0]["availability"],
        item.availability.as_str()
    );
    assert_eq!(
        explained["data"]["daily_plan"]["items"][0]["requires_confirmation"],
        item.requires_confirmation
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
#[test]
fn formats_skill_catalog_json_from_client_snapshot() -> Result<()> {
    let snapshot = zen_agent_cli::client::SkillCatalogProjectionSnapshot {
        scope: zen_agent_cli::client::SkillCatalogScopeMetadataSnapshot {
            workspace_id: "workspace".to_owned(),
            source_roots: vec![],
            readiness_revision: "rev".to_owned(),
        },
        generated_at: "2026-07-10T00:00:00Z".to_owned(),
        entries: vec![zen_agent_cli::client::SkillCatalogEntrySnapshot {
            identity: zen_agent_cli::client::SkillCatalogEntryIdentitySnapshot {
                source_kind: zen_agent_cli::client::SkillCatalogSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                relative_package_path: None,
                stable_name: "skill.demo".to_owned(),
            },
            display_name: "Demo".to_owned(),
            description: "Demo skill".to_owned(),
            category: "test".to_owned(),
            tags: vec![],
            format: zen_agent_cli::client::SkillCatalogPackageFormat::DirectorySkillPackage,
            runtime_state: "enabled".to_owned(),
            scan_verdict: zen_agent_cli::client::SkillCatalogScanVerdict::Allow,
            is_attachable: true,
            diagnostics: zen_agent_cli::client::SkillCatalogDiagnosticsSummarySnapshot {
                posture: "clean".to_owned(),
                highest_severity: None,
                reason_codes: vec![],
                issue_count: 0,
                source_categories: vec![],
            },
            readiness: zen_agent_cli::client::SkillCatalogReadinessSummarySnapshot {
                posture: "ready".to_owned(),
                missing_requirement_kinds: vec![],
                missing_requirement_names: vec![],
                reason_codes: vec![],
            },
            effectiveness: zen_agent_cli::client::SkillCatalogEffectivenessSummarySnapshot {
                feedback: None,
                posture: "insufficient_data".to_owned(),
                usage_count: 0,
                success_count: 0,
                failure_count: 0,
                reason_codes: vec![],
            },
            lifecycle: zen_agent_cli::client::SkillCatalogLifecycleSummarySnapshot {
                has_registry_entry: true,
                has_active_version: false,
                rollback_available: false,
                readiness_posture: "no_active_version".to_owned(),
            },
            availability: zen_agent_cli::client::SkillCatalogAvailability::ReviewNeeded,
            reason_codes: vec![zen_agent_cli::client::SkillCatalogReasonCode::Unknown(
                "skill.catalog.future_reason".to_owned(),
            )],
            next_action: zen_agent_cli::client::SkillCatalogActionCode::ReviewLifecycle,
            shadowed_sources: vec![],
            human_summary: "Demo needs review.".to_owned(),
            package_version: None,
            manifest_sha256: None,
            stages: vec![],
            exclusive_group: None,
        }],
    };
    let value = serde_json::to_value(snapshot)?;
    assert_eq!(
        value["entries"][0]["reason_codes"][0],
        "skill.catalog.future_reason"
    );
    Ok(())
}

#[test]
fn formats_skill_authoring_json_from_typed_snapshot() -> Result<()> {
    use zen_agent_cli::client::*;

    let snapshot = SkillAuthoringDryRunSnapshot {
        check: SkillAuthoringCheckSnapshot {
            workspace_id: "default".into(),
            stable_name: "skill.test".into(),
            catalog_fingerprint: "sha256:test".into(),
            posture: SkillAuthoringPosture::Unknown("skill.authoring.dry_run_success".into()),
            issues: vec![],
            counts: SkillAuthoringIssueCountsSnapshot {
                errors: 0,
                warnings: 0,
                infos: 0,
            },
            next_action: SkillAuthoringActionCode::Unknown("none".into()),
        },
        simulation_posture: SkillAuthoringSimulationPosture::Unknown("future.simulation".into()),
        attachment_reasons: vec![],
        blocks: vec![],
        rendered_preview: "[REDACTED]".into(),
        rendered_digest: "sha256:test".into(),
        estimated_bytes: 0,
        estimated_tokens: 0,
        limit_bytes: 0,
        budget_posture: SkillAuthoringBudgetPosture::Unknown("future.budget".into()),
        requirements: vec![],
        would_require: vec![
            SkillAuthoringWouldRequireSnapshot {
                kind: SkillAuthoringWouldRequireKind::Unknown("future.requirement.first".into()),
                reason: SkillAuthoringReasonCode::Unknown("first reason".into()),
            },
            SkillAuthoringWouldRequireSnapshot {
                kind: SkillAuthoringWouldRequireKind::Unknown("future.requirement.second".into()),
                reason: SkillAuthoringReasonCode::Unknown("second reason".into()),
            },
        ],
        side_effects: SkillAuthoringReasonCode::SideEffectsNone,
    };

    let rendered = zen_agent_cli::format_skill_authoring_dry_run_json(&snapshot)?;
    let value: serde_json::Value = serde_json::from_str(&rendered)?;

    assert_eq!(value["ok"], true);
    let data = &value["data"];
    assert_eq!(data["simulation_posture"], "future.simulation");
    assert_eq!(data["would_require"][0]["kind"], "future.requirement.first");
    assert_eq!(
        data["would_require"][1]["kind"],
        "future.requirement.second"
    );

    Ok(())
}
