use anyhow::Result;

#[test]
fn task_graph_cli_formatter_renders_service_snapshot_counts() {
    let graph = zen_agent_cli::client::TaskGraphDiagnosticsSnapshot {
        root_task_id: "parent-1".to_owned(),
        inspected_task_id: "parent-1".to_owned(),
        parent_task_id: None,
        graph_depth: 0,
        child_count: 2,
        running_child_count: 1,
        completed_child_count: 0,
        failed_child_count: 1,
        canceled_child_count: 0,
        waiting_approval_child_count: 0,
        progress_state: "child_failed".to_owned(),
        parent_propagation_state: "parent_resumable".to_owned(),
        resume_readiness: "ready".to_owned(),
        latest_child_failure: Some("child-2".to_owned()),
        latest_child_approval: None,
        redaction_marker: "names_only".to_owned(),
        children: vec![zen_agent_cli::client::TaskGraphChildDiagnosticsSnapshot {
            task_id: "child-2".to_owned(),
            lifecycle_state: "FAILED".to_owned(),
            relationship_kind: "delegated_subtask".to_owned(),
            propagation_policy: "continue_parent_with_child_failure_evidence".to_owned(),
            operator_reason: "operator".to_owned(),
            progress_state: "child_failed".to_owned(),
        }],
    };
    let rendered = zen_agent_cli::format_task_graph(&graph);

    assert!(rendered.contains("child_count: 2"));
    assert!(rendered.contains("running_child_count: 1"));
    assert!(rendered.contains("failed_child_count: 1"));
    assert!(rendered.contains("parent_propagation_state: parent_resumable"));
    assert!(rendered.contains("redaction_marker: names_only"));
    assert!(rendered.contains("policy=continue_parent_with_child_failure_evidence"));
}
use clap::Parser;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;

#[test]
fn approval_scope_cli_defaults_once_accepts_explicit_and_preserves_deprecated_remember() {
    use zen_agent_cli::args::{ApprovalCommand, ApprovalScopeArg, Cli, Command, OpsCommand};

    let parse_approve = |extra: &[&str]| {
        let mut argv = vec!["zen", "ops", "approval", "approve", "approval-1"];
        argv.extend_from_slice(extra);
        let cli = Cli::try_parse_from(argv).expect("approval arguments");
        let Some(Command::Ops {
            command:
                OpsCommand::Approval {
                    command:
                        ApprovalCommand::Approve {
                            scope, remember, ..
                        },
                },
        }) = cli.command
        else {
            panic!("expected approval command");
        };
        (scope, remember)
    };

    assert_eq!(parse_approve(&[]), (ApprovalScopeArg::Once, false));
    assert_eq!(
        parse_approve(&["--scope", "session"]),
        (ApprovalScopeArg::Session, false)
    );
    assert_eq!(
        parse_approve(&["--scope", "exact-rule"]),
        (ApprovalScopeArg::ExactRule, false)
    );
    assert_eq!(
        parse_approve(&["--remember"]),
        (ApprovalScopeArg::Once, true)
    );
    assert!(Cli::try_parse_from([
        "zen",
        "ops",
        "approval",
        "approve",
        "approval-1",
        "--scope",
        "session",
        "--remember",
    ])
    .is_err());
}

#[test]
fn cargo_exposes_short_zen_binary_alias() {
    let executable = std::path::Path::new(env!("CARGO_BIN_EXE_zen"));
    let file_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .expect("binary file name");

    assert!(file_name.starts_with("zen"));
}

#[test]
fn cli_formats_readiness_human_output() {
    let snapshot = zen_agent_cli::client::ReadinessSnapshot::for_test_blocked();
    let rendered = zen_agent_cli::format_readiness(&snapshot);

    assert!(rendered.contains("readiness: blocked"));
    assert!(rendered.contains("blocked=1"));
    assert!(rendered.contains("readiness.path.sensitive_path"));
    assert!(rendered.contains("next_actions:"));
}

#[test]
fn cli_formats_readiness_json_output_stably() -> Result<()> {
    let snapshot = zen_agent_cli::client::ReadinessSnapshot::for_test_blocked();
    let rendered = zen_agent_cli::format_readiness_json(&snapshot)?;
    let value: serde_json::Value = serde_json::from_str(&rendered)?;

    assert_eq!(value["overall_state"], "blocked");
    assert_eq!(value["side_effects"], "none");
    assert!(!rendered.contains("should-not-leak"));
    Ok(())
}

#[test]
fn cli_formats_provider_profile_list_without_secret_values() {
    let rendered = zen_agent_cli::format_provider_profiles(
        "local-stub",
        &[zen_agent_cli::client::ProviderProfileSnapshot {
            profile_id: "profile-1".to_owned(),
            profile_name: "local-stub".to_owned(),
            provider: "stub".to_owned(),
            provider_family: "stub".to_owned(),
            api_format: "stub".to_owned(),
            api_version: None,
            endpoint_posture: "custom_host".to_owned(),
            auth_source: "none".to_owned(),
            credential_ref: None,
            base_url_host_summary: None,
            default_model: "stub".to_owned(),
            active_model: "stub".to_owned(),
            allowed_model_count: 2,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            max_context_units: 8000,
            auto_compact_threshold: 6000,
            readiness_state: "ready".to_owned(),
            trust_policy_ref: None,
            latest_check: None,
        }],
    );
    assert!(rendered.contains("active_profile: local-stub"));
    assert!(rendered.contains("profile: local-stub"));
    assert!(!rendered.contains("sk-live-secret"));
}

#[test]
fn cli_formats_provider_check_without_secret_values() {
    let rendered = zen_agent_cli::format_provider_check(
        &zen_agent_cli::client::ProviderCheckEvidenceSnapshot {
            provider: "anthropic".to_owned(),
            provider_family: "anthropic".to_owned(),
            profile_name: "anthropic-runtime".to_owned(),
            profile_id: "profile-1".to_owned(),
            active_model: "claude-sonnet-4-5".to_owned(),
            api_format: "anthropic_compatible".to_owned(),
            api_version: Some("2023-06-01".to_owned()),
            base_url_host_summary: Some("api.anthropic.com".to_owned()),
            transport: "http".to_owned(),
            credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
            trust_state: "trusted".to_owned(),
            endpoint_posture: "default_host".to_owned(),
            redaction_marker: "secret_redacted".to_owned(),
            checked_at: "2026-05-28T00:00:00Z".to_owned(),
            status: "ready".to_owned(),
            reason_code: "provider.anthropic.check.ready".to_owned(),
            message: "Provider check succeeded".to_owned(),
        },
    );

    assert!(rendered.contains("provider_family: anthropic"));
    assert!(rendered.contains("api_format: anthropic_compatible"));
    assert!(rendered.contains("api_version: 2023-06-01"));
    assert!(rendered.contains("reason_code: provider.anthropic.check.ready"));
    assert!(rendered.contains("redaction_marker: secret_redacted"));
    assert!(!rendered.contains("sk-ant"));
}

#[test]
fn cli_formats_channel_delivery_worker_status() {
    let rendered = zen_agent_cli::format_channel_delivery_worker_status(
        &zen_agent_cli::client::ChannelDeliveryWorkerStatusSnapshot {
            enabled: true,
            lease_name: "channel_delivery_worker".to_owned(),
            lease_acquired: true,
            holder_summary: "holder:***1234".to_owned(),
            held_by_current_process: true,
            heartbeat_at: "2026-07-07T00:00:00Z".to_owned(),
            expires_at: "2026-07-07T00:00:10Z".to_owned(),
            last_tick_started_at: "2026-07-07T00:00:01Z".to_owned(),
            last_tick_finished_at: "2026-07-07T00:00:02Z".to_owned(),
            last_tick_result_summary: "processed=1 sent=1 retry_scheduled=0 degraded=0 failed=0"
                .to_owned(),
            contention_state: "held_by_current_process".to_owned(),
            backoff_reason: String::new(),
        },
    );

    assert!(rendered.contains("channel_delivery_worker.enabled: true"));
    assert!(rendered.contains("holder:***1234"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("raw_response"));
}

#[test]
fn cli_parser_accepts_memory_importance_commands() {
    assert_cli_help_ok([
        "ops",
        "memory",
        "importance",
        "list",
        "--workspace-id",
        "workspace-1",
    ]);
    assert_cli_help_ok([
        "ops",
        "memory",
        "importance",
        "commit",
        "--workspace-id",
        "workspace-1",
        "--memory-id",
        "00000000-0000-0000-0000-000000000001",
    ]);
    assert_cli_help_ok([
        "ops",
        "memory",
        "importance",
        "override",
        "--workspace-id",
        "workspace-1",
        "--memory-id",
        "00000000-0000-0000-0000-000000000001",
        "--tag",
        "high",
    ]);
}

#[test]
fn cli_parser_accepts_memory_quality_command() {
    assert_cli_help_ok(["ops", "memory", "quality", "--workspace-id", "workspace-1"]);
}

#[test]
fn cli_parser_accepts_external_source_trust_upsert_command() {
    assert_cli_help_ok([
        "config",
        "external-source-trust",
        "upsert",
        "--source-kind",
        "mcp",
        "--source-id",
        "mcp.docs_http",
        "--transport",
        "http",
        "--allow-network-egress",
        "--credential-scope",
        "mcp",
        "--permission",
        "read",
    ]);
}

#[test]
fn cli_parser_accepts_scheduler_command_family_without_unsafe_shortcuts() {
    assert_cli_help_ok(["scheduler", "status", "--json"]);
    assert_cli_help_ok([
        "scheduler",
        "queue",
        "--kind",
        "BACKGROUND_JOB",
        "--state",
        "SCHEDULER_EXECUTION_STATE_RETRY_SCHEDULED",
        "--limit",
        "10",
        "--json",
    ]);
    assert_cli_help_ok([
        "scheduler",
        "inspect",
        "--kind",
        "BACKGROUND_JOB",
        "--id",
        "job-1",
        "--json",
    ]);
    assert_cli_help_ok([
        "scheduler",
        "retry",
        "--kind",
        "BACKGROUND_JOB",
        "--id",
        "job-1",
        "--expected-state",
        "SCHEDULER_EXECUTION_STATE_RETRY_SCHEDULED",
        "--expected-updated-at",
        "2026-07-16T00:00:00Z",
        "--reason",
        "operator requested retry",
        "--json",
    ]);
    assert_cli_help_ok([
        "scheduler",
        "cancel",
        "--kind",
        "BACKGROUND_JOB",
        "--id",
        "job-1",
        "--expected-state",
        "SCHEDULER_EXECUTION_STATE_READY",
        "--expected-updated-at",
        "2026-07-16T00:00:00Z",
        "--reason",
        "operator requested cancel",
        "--json",
    ]);
    assert_cli_help_ok([
        "scheduler",
        "recover-stale",
        "preview",
        "--kind",
        "BACKGROUND_JOB",
        "--limit",
        "10",
        "--json",
    ]);
    assert_cli_help_ok([
        "scheduler",
        "recover-stale",
        "apply",
        "--preview-token",
        "preview-1",
        "--reason",
        "operator applies recovery",
        "--json",
    ]);

    let retry_help = cli_help_text(["scheduler", "retry"]);
    for forbidden in ["--force", "delete", "assume-succeeded", "tui"] {
        assert!(
            !retry_help.to_ascii_lowercase().contains(forbidden),
            "scheduler retry help exposed forbidden shortcut {forbidden}: {retry_help}"
        );
    }
}

#[test]
fn scheduler_mutation_rejects_missing_required_fields_without_echoing_reason() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args([
            "scheduler",
            "retry",
            "--kind",
            "BACKGROUND_JOB",
            "--id",
            "job-1",
            "--expected-state",
            "SCHEDULER_EXECUTION_STATE_RETRY_SCHEDULED",
            "--reason",
            "RAW_PROTECTED_SENTINEL",
        ])
        .output()
        .expect("run zen scheduler retry");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("expected-updated-at"));
    assert!(!stderr.contains("RAW_PROTECTED_SENTINEL"));
}

#[test]
fn scheduler_renderers_preserve_unknown_codes_and_safe_operational_fields() -> Result<()> {
    use zen_agent_cli::client::{
        SchedulerExecutionState, SchedulerHealth, SchedulerHealthReason, SchedulerLeaseState,
        SchedulerProcessMetrics, SchedulerQueueItem, SchedulerQueueMetrics,
        SchedulerRetryDisposition, SchedulerStatus, SchedulerWorkRef, SchedulerWorkerSnapshot,
        SchedulerWorkerState,
    };

    let status = SchedulerStatus {
        observed_at: "2026-07-16T00:00:00Z".to_owned(),
        health: SchedulerHealth::Healthy,
        health_reasons: vec![
            SchedulerHealthReason {
                code: "scheduler.worker.future_reason".to_owned(),
                worker_kind: Some("BACKGROUND_JOB".to_owned()),
            },
            SchedulerHealthReason {
                code: format!(
                    "states={},{},{},{},{}",
                    zen_agent_cli::format_scheduler_health_label(&SchedulerHealth::Disabled),
                    zen_agent_cli::format_scheduler_health_label(&SchedulerHealth::Healthy),
                    zen_agent_cli::format_scheduler_health_label(&SchedulerHealth::Degraded),
                    zen_agent_cli::format_scheduler_health_label(&SchedulerHealth::Stalled),
                    zen_agent_cli::format_scheduler_health_label(
                        &SchedulerHealth::RecoveryRequired
                    )
                ),
                worker_kind: None,
            },
        ],
        enabled: true,
        started_at: Some("2026-07-16T00:00:01Z".to_owned()),
        workers: vec![SchedulerWorkerSnapshot {
            kind: "BACKGROUND_JOB".to_owned(),
            state: SchedulerWorkerState::Running,
            last_tick_at: Some("2026-07-16T00:00:02Z".to_owned()),
            last_success_at: Some("2026-07-16T00:00:03Z".to_owned()),
            last_heartbeat_at: Some("2026-07-16T00:00:04Z".to_owned()),
            last_error_code: Some("none".to_owned()),
            last_duration_ms: Some(42),
            completed_tick_count: 7,
            failed_tick_count: 1,
            skipped_overlap_count: 2,
            throttle_multiplier: 3,
        }],
        queue: Some(SchedulerQueueMetrics {
            due_count: 5,
            running_count: 2,
            retry_scheduled_count: 3,
            recovery_required_count: 4,
            dead_lettered_count: 1,
            oldest_due_age_ms: Some(9000),
            active_lease_count: 6,
            expired_lease_count: 8,
        }),
        process: Some(SchedulerProcessMetrics {
            continued_count: 0,
            claimed_count: 10,
            executed_count: 9,
            failed_count: 1,
            retry_scheduled_count: 3,
            dead_lettered_count: 1,
            recovery_required_count: 4,
            stale_fence_count: 2,
            claim_conflict_count: 1,
            deduplicated_count: 11,
            skipped_overlap_count: 2,
        }),
    };

    let item = SchedulerQueueItem {
        work: SchedulerWorkRef {
            kind: "BACKGROUND_JOB".to_owned(),
            work_id: "job-1".to_owned(),
        },
        execution_state: SchedulerExecutionState::Unknown("FUTURE_STATE".to_owned()),
        business_state_code: "business.ready".to_owned(),
        action_state_code: Some("action.pending".to_owned()),
        effective_due_at: Some("2026-07-16T00:00:05Z".to_owned()),
        attempt_count: 2,
        max_attempts: 5,
        lease_state: SchedulerLeaseState::Expired,
        lease_expires_at: Some("2026-07-16T00:00:06Z".to_owned()),
        last_heartbeat_at: Some("2026-07-16T00:00:07Z".to_owned()),
        last_error_code: Some("safe.error".to_owned()),
        failure_class_code: Some("transient".to_owned()),
        recovery_note_code: Some("needs_retry".to_owned()),
        updated_at: "2026-07-16T00:00:08Z".to_owned(),
    };

    let rendered_status = zen_agent_cli::format_scheduler_status(&status);
    assert!(rendered_status.contains("health: HEALTHY"));
    assert!(rendered_status.contains("states=DISABLED,HEALTHY,DEGRADED,STALLED,RECOVERY_REQUIRED"));
    assert!(rendered_status.contains("scheduler.worker.future_reason"));
    assert!(rendered_status.contains("due=5 running=2 retry_scheduled=3"));
    assert!(rendered_status.contains("leases active=6 expired=8"));
    assert!(rendered_status.contains("claimed=10 executed=9 failed=1"));
    assert!(rendered_status.contains("worker BACKGROUND_JOB state=RUNNING"));

    let rendered_queue = zen_agent_cli::format_scheduler_queue(std::slice::from_ref(&item));
    assert!(rendered_queue.contains("BACKGROUND_JOB job-1 FUTURE_STATE"));
    assert!(rendered_queue.contains("attempts=2/5"));
    assert!(rendered_queue.contains("lease=EXPIRED"));
    assert!(rendered_queue.contains("failure=transient"));

    let rendered_preview = zen_agent_cli::format_scheduler_recovery_previews(&[
        zen_agent_cli::client::SchedulerRecoveryPreview {
            preview_token: "preview-1".to_owned(),
            work: item.work.clone(),
            expected_state: item.execution_state.clone(),
            expected_updated_at: item.updated_at.clone(),
            recovery_reason_code: "stale_lease".to_owned(),
            proposed_disposition: SchedulerRetryDisposition::RetryScheduled,
            expires_at: "2026-07-16T00:01:00Z".to_owned(),
        },
    ]);
    assert!(rendered_preview.contains("preview-1 BACKGROUND_JOB job-1 FUTURE_STATE"));
    assert!(rendered_preview.contains("disposition=RETRY_SCHEDULED"));

    let json = zen_agent_cli::format_scheduler_status_json(&status)?;
    let decoded: SchedulerStatus = serde_json::from_str(&json)?;
    assert_eq!(decoded.health, SchedulerHealth::Healthy);
    Ok(())
}

#[test]
fn cli_formats_memory_quality_metadata_without_content() {
    let rendered = zen_agent_cli::format_memory_quality_snapshot(
        &zen_agent_cli::client::MemoryQualitySnapshot {
            workspace_id: "workspace-1".to_owned(),
            active_memory_count: 2,
            archived_memory_count: 0,
            deposition_pending_count: 1,
            deposition_accepted_count: 1,
            deposition_skipped_count: 0,
            deposition_rejected_count: 0,
            committed_importance_count: 1,
            skipped_deposition_rate_basis_points: 0,
            recall_zero_match_rate_basis_points: 2500,
            recall_degraded_rate_basis_points: 0,
            recall_keyword_fallback_rate_basis_points: 5000,
            recall_high_confidence_rate_basis_points: 5000,
            vector_candidate_readiness: "insufficient".to_owned(),
            advisory_notes: vec!["metadata only".to_owned()],
            degraded_reason: None,
        },
    );

    assert!(rendered.contains("memory quality: workspace=workspace-1"));
    assert!(rendered.contains("recall_zero_match_rate=25.00%"));
    assert!(rendered.contains("vector_candidate_readiness=insufficient"));
    assert!(!rendered.contains("raw memory"));
    assert!(!rendered.contains("embedding"));
}

#[test]
fn cli_formats_memory_importance_metadata_without_content() {
    let rendered = zen_agent_cli::format_memory_importance_records(&[
        zen_agent_cli::client::MemoryImportanceSnapshot {
            workspace_id: "workspace-1".to_owned(),
            memory_id: "memory-1".to_owned(),
            tag: "high".to_owned(),
            signal: "explicit_user_edict".to_owned(),
            source: "heuristic_extract".to_owned(),
            review_state: "committed".to_owned(),
            operator_note: Some("accepted".to_owned()),
            updated_at: "1970-01-01T00:00:00Z".to_owned(),
        },
    ]);

    assert!(rendered.contains("memory-1 tag=high"));
    assert!(!rendered.contains("raw memory"));
}

fn assert_cli_help_ok<const N: usize>(args: [&str; N]) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args(args)
        .arg("--help")
        .output()
        .expect("run zen --help");
    assert!(
        output.status.success(),
        "expected CLI help to succeed, stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn cli_help_text<const N: usize>(args: [&str; N]) -> String {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args(args)
        .arg("--help")
        .output()
        .expect("run zen --help");
    assert!(
        output.status.success(),
        "expected CLI help to succeed, stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn cli_formats_provider_profiles_with_latest_check() {
    let latest = zen_agent_cli::client::ProviderCheckEvidenceSnapshot {
        provider: "anthropic".to_owned(),
        provider_family: "anthropic".to_owned(),
        profile_name: "anthropic-runtime".to_owned(),
        profile_id: "profile-1".to_owned(),
        active_model: "claude-sonnet-4-5".to_owned(),
        api_format: "anthropic_compatible".to_owned(),
        api_version: Some("2023-06-01".to_owned()),
        base_url_host_summary: Some("api.anthropic.com".to_owned()),
        transport: "http".to_owned(),
        credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
        trust_state: "trusted".to_owned(),
        endpoint_posture: "default_host".to_owned(),
        redaction_marker: "secret_redacted".to_owned(),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
        status: "ready".to_owned(),
        reason_code: "provider.anthropic.check.ready".to_owned(),
        message: "Provider check succeeded".to_owned(),
    };
    let rendered = zen_agent_cli::format_provider_profiles(
        "anthropic-runtime",
        &[zen_agent_cli::client::ProviderProfileSnapshot {
            profile_id: "profile-1".to_owned(),
            profile_name: "anthropic-runtime".to_owned(),
            provider: "anthropic".to_owned(),
            provider_family: "anthropic".to_owned(),
            api_format: "anthropic_compatible".to_owned(),
            api_version: Some("2023-06-01".to_owned()),
            endpoint_posture: "default_host".to_owned(),
            auth_source: "credential_ref".to_owned(),
            credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
            base_url_host_summary: Some("api.anthropic.com".to_owned()),
            default_model: "claude-sonnet-4-5".to_owned(),
            active_model: "claude-sonnet-4-5".to_owned(),
            allowed_model_count: 1,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_runtime.streaming_not_enabled".to_owned()),
            max_context_units: 200_000,
            auto_compact_threshold: 150_000,
            readiness_state: "ready".to_owned(),
            trust_policy_ref: Some("provider.anthropic.default".to_owned()),
            latest_check: Some(latest),
        }],
    );

    assert!(rendered.contains("provider_family: anthropic"));
    assert!(rendered.contains("api_version: 2023-06-01"));
    assert!(rendered.contains("latest_check: provider.anthropic.check.ready"));
    assert!(!rendered.contains("sk-ant"));
}

#[test]
fn cli_formats_trust_policy_list_without_secret_values() {
    let rendered = zen_agent_cli::format_external_source_trust_policies(&[
        zen_agent_cli::client::ExternalSourceTrustPolicySnapshot {
            source_kind: "provider".to_owned(),
            source_id: "provider.default".to_owned(),
            allowed_credential_scopes: vec!["provider".to_owned()],
            allowed_tool_permission_levels: vec!["read".to_owned()],
            allowed_transports: vec!["local".to_owned()],
            allow_network_egress: false,
            allow_local_process: false,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            approval_requirement_override: None,
            redaction_policy_ref: Some("default-redaction".to_owned()),
            readiness_state: "trusted".to_owned(),
        },
    ]);

    assert!(rendered.contains("source_id: provider.default"));
    assert!(rendered.contains("readiness_state: trusted"));
    assert!(rendered.contains("diagnostics_visibility: redacted_summary"));
    assert!(rendered.contains("secret_injection_mode: env_reference_only"));
    assert!(!rendered.contains("sk-live-secret"));
    assert!(!rendered.contains("secret_value"));
}

#[test]
fn cli_formats_mcp_operator_list_and_inspect() {
    let server = zen_agent_cli::client::McpServerOperatorSnapshot {
        server_id: "tavily".to_owned(),
        display_name: "Tavily".to_owned(),
        enabled: true,
        transport: "http".to_owned(),
        endpoint_summary: "https://mcp.example.test".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        tls_policy: "required".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        config_digest: "sha256:tavily".to_owned(),
        startup_policy: "manual".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: "none".to_owned(),
        credential_refs: vec!["TAVILY_API_KEY".to_owned()],
        trust_state: "trusted".to_owned(),
        allowed_tool_name_prefixes: vec!["mcp.tavily.".to_owned()],
        allowed_resource_uri_prefixes: vec!["mcp://tavily/".to_owned()],
        latest_check: Some(zen_agent_cli::client::McpServerCheckEvidenceSnapshot {
            evidence_id: "evidence-1".to_owned(),
            workspace_id: "default".to_owned(),
            server_id: "tavily".to_owned(),
            config_digest: "sha256:tavily".to_owned(),
            runtime_state: "ready".to_owned(),
            reason_code: "mcp.operator.check.succeeded".to_owned(),
            message: "server check succeeded".to_owned(),
            credential_refs: vec!["TAVILY_API_KEY".to_owned()],
            trust_state: "trusted".to_owned(),
            startup_result: "started".to_owned(),
            timeout_ms: 1000,
            tool_count: 1,
            resource_count: 2,
            degraded_resource_count: 0,
            degraded_tool_count: 0,
            transport: "http".to_owned(),
            endpoint_summary: "https://mcp.example.test".to_owned(),
            network_egress_posture: "allowed".to_owned(),
            tls_policy: "required".to_owned(),
            response_byte_bound: 65536,
            transport_error_category: String::new(),
            redaction_marker: "credential_refs_only".to_owned(),
            checked_at: "2026-05-25T00:00:00Z".to_owned(),
            runtime_kind: String::new(),
            runtime_source: String::new(),
            runtime_resolution_state: String::new(),
            runtime_version: String::new(),
            runtime_path_label: String::new(),
            runtime_reason_code: String::new(),
        }),
        next_action: "none".to_owned(),
        runtime_kind: String::new(),
        runtime_source: String::new(),
        runtime_resolution_state: String::new(),
        runtime_version: String::new(),
        runtime_path_label: String::new(),
        runtime_reason_code: String::new(),
        authorization_state: Some("device_pending".to_owned()),
        authorization_reason_code: Some("mcp.authorization.device_pending".to_owned()),
        authorization_expiry: Some("pending".to_owned()),
        authorization_redaction_marker: Some("REDACTED".to_owned()),
    };

    let listed = zen_agent_cli::format_mcp_server_list(std::slice::from_ref(&server));
    let inspected = zen_agent_cli::format_mcp_server_inspect(&server);

    assert!(listed.contains("server  transport  enabled  state  reason  latest_check"));
    assert!(listed.contains("tavily  http  true  ready"));
    assert!(listed.contains("mcp.operator.check.succeeded"));
    assert!(inspected.contains("MCP Server:"));
    assert!(inspected.contains("id: tavily"));
    assert!(inspected.contains("transport: http"));
    assert!(inspected.contains("endpoint: https://mcp.example.test"));
    assert!(inspected.contains("network: allowed"));
    assert!(inspected.contains("tls: required"));
    assert!(inspected.contains("credential refs: TAVILY_API_KEY"));
    assert!(inspected.contains("latest check: tools=1 resources=2 startup=started"));
    assert!(inspected.contains(
        "authorization: state:device_pending reason:mcp.authorization.device_pending expiry:pending"
    ));
    assert!(inspected.contains("runtime: none"));
    assert!(!inspected.contains("sk-live-secret"));
    assert!(!listed.contains("sk-live-secret"));
}

#[test]
fn cli_formats_mcp_authorization_commands_without_final_secret_leakage() {
    let started = zen_agent_cli::client::McpServerAuthorizationStartSnapshot {
        server_id: "docs".to_owned(),
        job_id: "job-7".to_owned(),
        verification_uri: "https://login.example.test/device".to_owned(),
        user_code: "USER_CODE_M3_SENTINEL".to_owned(),
        expires_at: "2026-06-23T09:00:00Z".to_owned(),
        poll_interval_secs: 5,
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.device_pending".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        authorization_url: String::new(),
        redirect_uri: String::new(),
        callback_address: String::new(),
        binding_digest: String::new(),
    };
    let status = zen_agent_cli::client::McpAuthorizationSnapshot {
        server_id: "docs".to_owned(),
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.device_pending".to_owned(),
        job_id: "job-7".to_owned(),
        job_state: "pending".to_owned(),
        next_action: "mcp authorization-status docs".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        binding_digest: String::new(),
    };

    let started_rendered = zen_agent_cli::format_mcp_authorization_start(&started);
    let status_rendered = zen_agent_cli::format_mcp_authorization_status(&status);

    assert!(started_rendered.contains("verification URI: https://login.example.test/device"));
    assert!(started_rendered.contains("user code: USER_CODE_M3_SENTINEL"));
    assert!(started_rendered.contains("expires at: 2026-06-23T09:00:00Z"));
    assert!(started_rendered.contains("poll interval: 5s"));
    assert!(started_rendered.contains("job: job-7"));
    assert!(status_rendered.contains("state: device_pending"));
    assert!(status_rendered.contains("next action: mcp authorization-status docs"));
    assert!(!status_rendered.contains("USER_CODE_M3_SENTINEL"));
    for sentinel in [
        "ACCESS_TOKEN_M3_SENTINEL",
        "REFRESH_TOKEN_M3_SENTINEL",
        "CLIENT_SECRET_M3_SENTINEL",
        "RAW_BODY_M3_SENTINEL",
    ] {
        assert!(!started_rendered.contains(sentinel));
        assert!(!status_rendered.contains(sentinel));
        assert!(!format!("{started:?}").contains(sentinel));
        assert!(!format!("{status:?}").contains(sentinel));
    }
}

#[test]
fn cli_formats_mcp_pkce_authorization_without_secret_material() {
    let started = zen_agent_cli::client::McpServerAuthorizationStartSnapshot {
        server_id: "docs".to_owned(),
        job_id: "pkce-job-7".to_owned(),
        verification_uri: String::new(),
        user_code: String::new(),
        expires_at: "2026-06-25T09:00:00Z".to_owned(),
        poll_interval_secs: 0,
        state: "pending".to_owned(),
        reason_code: "mcp.authorization.pkce_required".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        authorization_url: "https://issuer.example/authorize?response_type=code".to_owned(),
        redirect_uri: "http://127.0.0.1:49152/callback".to_owned(),
        callback_address: "127.0.0.1:49152".to_owned(),
        binding_digest: "sha256:abc".to_owned(),
    };
    let status = zen_agent_cli::client::McpAuthorizationSnapshot {
        server_id: "docs".to_owned(),
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.pkce_required".to_owned(),
        job_id: "pkce-job-7".to_owned(),
        job_state: "pending".to_owned(),
        next_action: "mcp authorization-status docs".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        binding_digest: "sha256:abc".to_owned(),
    };

    let started_rendered = zen_agent_cli::format_mcp_authorization_start(&started);
    let status_rendered = zen_agent_cli::format_mcp_authorization_status(&status);

    assert!(started_rendered.contains("grant: authorization_code_pkce"));
    assert!(started_rendered.contains("authorization URL: https://issuer.example/authorize"));
    assert!(started_rendered.contains("redirect URI: http://127.0.0.1:49152/callback"));
    assert!(status_rendered.contains("grant: authorization_code_pkce"));
    assert!(status_rendered.contains("binding: sha256:abc"));
    for sentinel in [
        "PKCE_VERIFIER_SENTINEL",
        "PKCE_CODE_SENTINEL",
        "PKCE_STATE_SENTINEL",
        "PKCE_NONCE_SENTINEL",
        "ACCESS_TOKEN_SENTINEL",
        "REFRESH_TOKEN_SENTINEL",
    ] {
        assert!(!started_rendered.contains(sentinel));
        assert!(!status_rendered.contains(sentinel));
    }
}

#[test]
fn cli_formats_mcp_pkce_authorization_sse_and_next_actions_without_secret_material() {
    let started = zen_agent_cli::client::McpServerAuthorizationStartSnapshot {
        server_id: "docs_sse".to_owned(),
        job_id: "pkce-sse-job-7".to_owned(),
        verification_uri: String::new(),
        user_code: String::new(),
        expires_at: "2026-06-26T09:00:00Z".to_owned(),
        poll_interval_secs: 0,
        state: "pending".to_owned(),
        reason_code: "mcp.authorization.pkce_required".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        authorization_url: "https://issuer.example/authorize?redaction=REDACTED".to_owned(),
        redirect_uri: "http://127.0.0.1:51236/callback".to_owned(),
        callback_address: "127.0.0.1:51236".to_owned(),
        binding_digest: "sha256:pkce-sse-binding".to_owned(),
    };
    let status = zen_agent_cli::client::McpAuthorizationSnapshot {
        server_id: "docs_sse".to_owned(),
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.pkce_callback_pending".to_owned(),
        job_id: "pkce-sse-job-7".to_owned(),
        job_state: "pending".to_owned(),
        next_action: "mcp authorization-status docs_sse; then mcp check docs_sse; revoke with mcp revoke-authorization docs_sse".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        binding_digest: "sha256:pkce-sse-binding".to_owned(),
    };

    let started_rendered = zen_agent_cli::format_mcp_authorization_start(&started);
    let status_rendered = zen_agent_cli::format_mcp_authorization_status(&status);
    let rendered = format!("{started_rendered}\n{status_rendered}");

    assert!(rendered.contains("server: docs_sse"));
    assert!(rendered.contains("grant: authorization_code_pkce"));
    assert!(
        rendered.contains("authorization URL: https://issuer.example/authorize?redaction=REDACTED")
    );
    assert!(rendered.contains("redirect URI: http://127.0.0.1:51236/callback"));
    assert!(rendered.contains("callback: 127.0.0.1:51236"));
    assert!(rendered.contains("binding: sha256:pkce-sse-binding"));
    assert!(rendered.contains("next action: mcp authorization-status docs_sse"));
    assert!(rendered.contains("mcp check docs_sse"));
    assert!(rendered.contains("mcp revoke-authorization docs_sse"));
    for sentinel in [
        "PKCE_VERIFIER_SENTINEL",
        "PKCE_CODE_SENTINEL",
        "PKCE_STATE_SENTINEL",
        "PKCE_NONCE_SENTINEL",
        "code=PKCE_CODE_SENTINEL",
        "ACCESS_TOKEN_SENTINEL",
        "REFRESH_TOKEN_SENTINEL",
        "RAW_SSE_EVENT_M2_SENTINEL",
        "Bearer ",
    ] {
        assert!(!rendered.contains(sentinel));
        assert!(!format!("{started:?}{status:?}").contains(sentinel));
    }
}

#[test]
fn mcp_registry_apply_renders_digest_and_next_action() {
    let rendered = zen_agent_cli::format_mcp_registry_apply(
        &zen_agent_cli::client::McpRegistryApplySnapshot {
            state: "applied_pending_check".to_owned(),
            reason_code: "mcp.registry.applied_pending_check".to_owned(),
            config_revision: Some("sha256:reviewed-draft".to_owned()),
            next_action: "mcp check".to_owned(),
            redaction_marker: "REDACTED".to_owned(),
        },
    );
    assert!(rendered.contains("sha256:reviewed-draft"));
    assert!(rendered.contains("next_action: mcp check"));
    for forbidden in [
        "canonical_payload",
        "registry-bearer-secret",
        "approval-token-secret",
        "raw-sensitive-input",
    ] {
        assert!(!rendered.contains(forbidden));
    }
}

#[test]
fn mcp_mutation_approval_never_renders_replayable_token() {
    let approval = zen_agent_cli::client::ApprovalRequestSnapshot {
        approval_request_id: "approval-m4".to_owned(),
        task_id: "task-m4".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: serde_json::json!({
            "kind": "policy_tool_approval",
            "tool_name": "mcp.patcher.apply_patch",
            "mcp_mutation": true,
            "mcp_approval_binding_digest": "sha256:binding-summary",
            "mcp_preview_summary_json": "{\"path\":\"src/lib.rs\"}",
            "approval_token": "APPROVAL_TOKEN_M4_SENTINEL",
            "raw_input": "RAW_INPUT_M4_SENTINEL"
        })
        .to_string(),
        reason: "mcp.tool.mutation_grant_verified".to_owned(),
        resolution_note: String::new(),
        command: None,
        path: None,
        workspace_root: None,
        authorization_root: None,
        working_directory: None,
        sandbox_profile_name: "WORKSPACE_WRITE".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "write_workspace".to_owned(),
        pattern_key: String::new(),
        operator_explanation: String::new(),
        remembered_decision_state: String::new(),
        sandbox_approval: None,
    };
    let rendered = zen_agent_cli::format_mcp_mutation_approval(&approval);
    assert!(rendered.contains("approval-m4"));
    assert!(rendered.contains("mcp.patcher.apply_patch"));
    assert!(rendered.contains("sha256:binding-summary"));
    assert!(rendered.contains("src/lib.rs"));
    assert!(!rendered.contains("APPROVAL_TOKEN_M4_SENTINEL"));
    assert!(!rendered.contains("RAW_INPUT_M4_SENTINEL"));
}

#[test]
fn cli_formats_mcp_runtime_evidence_from_service_snapshot_without_path_scan() {
    let evidence = zen_agent_cli::client::McpServerCheckEvidenceSnapshot {
        evidence_id: "evidence-runtime".to_owned(),
        workspace_id: "default".to_owned(),
        server_id: "runtime_docs".to_owned(),
        config_digest: "sha256:runtime-docs".to_owned(),
        runtime_state: "blocked".to_owned(),
        reason_code: "mcp.operator.runtime.setup_needed".to_owned(),
        message: "runtime setup needed".to_owned(),
        credential_refs: vec![],
        trust_state: String::new(),
        startup_result: "runtime_setup_needed".to_owned(),
        timeout_ms: 8000,
        tool_count: 0,
        resource_count: 0,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "stdio".to_owned(),
        endpoint_summary: String::new(),
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: String::new(),
        redaction_marker: "credential_refs_only".to_owned(),
        checked_at: "2026-06-05T00:00:00Z".to_owned(),
        runtime_kind: "node".to_owned(),
        runtime_source: "managed_cache".to_owned(),
        runtime_resolution_state: "setup_needed".to_owned(),
        runtime_version: String::new(),
        runtime_path_label: "managed-cache".to_owned(),
        runtime_reason_code: "runtime.setup_needed".to_owned(),
    };

    let rendered = zen_agent_cli::format_mcp_check_evidence(&evidence);
    let client_source = include_str!("../src/client.rs");

    assert!(rendered.contains("runtime: kind=node source=managed_cache"));
    assert!(rendered.contains("path_label=managed-cache"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
    assert!(!client_source.contains("Command::new(\"node\""));
    assert!(!client_source.contains("Command::new(\"python\""));
    assert!(!client_source.contains("std::env::var("));
    assert!(!client_source.contains("where.exe"));
    assert!(!client_source.contains("which("));
}

#[test]
fn cli_formats_managed_runtime_status_from_service_snapshot_without_path_scan() {
    let snapshots = vec![
        zen_agent_cli::client::ManagedRuntimeStatusSnapshot {
            runtime_kind: "node".to_owned(),
            enabled: true,
            required_version: "22.x".to_owned(),
            resolution_state: "ready".to_owned(),
            resolution_source: "managed_cache".to_owned(),
            reason_code: "runtime.ready".to_owned(),
            resolved_version: Some("v22.11.0".to_owned()),
            path_label: Some("managed-cache".to_owned()),
            cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
            checksum_state: Some("verified".to_owned()),
            download_source_label: Some("fixture://node/v22.11.0".to_owned()),
            operator_hint: None,
            side_effects: "none".to_owned(),
            latest_bootstrap_state: Some("ready".to_owned()),
            latest_bootstrap_reason_code: Some("runtime.ready".to_owned()),
            latest_bootstrap_source: Some("managed_cache".to_owned()),
            latest_bootstrap_cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
            latest_bootstrap_checksum_state: Some("verified".to_owned()),
            latest_bootstrap_download_source_label: Some("fixture://node/v22.11.0".to_owned()),
            latest_bootstrap_path_label: Some("managed-cache".to_owned()),
        },
        zen_agent_cli::client::ManagedRuntimeStatusSnapshot {
            runtime_kind: "python".to_owned(),
            enabled: true,
            required_version: "3.12.x".to_owned(),
            resolution_state: "setup_needed".to_owned(),
            resolution_source: "unresolved".to_owned(),
            reason_code: "runtime.setup_needed".to_owned(),
            resolved_version: None,
            path_label: None,
            cache_key: None,
            checksum_state: Some("not_checked".to_owned()),
            download_source_label: None,
            operator_hint: Some("Configure a valid runtime path.".to_owned()),
            side_effects: "none".to_owned(),
            latest_bootstrap_state: None,
            latest_bootstrap_reason_code: None,
            latest_bootstrap_source: None,
            latest_bootstrap_cache_key: None,
            latest_bootstrap_checksum_state: None,
            latest_bootstrap_download_source_label: None,
            latest_bootstrap_path_label: None,
        },
    ];

    let rendered = zen_agent_cli::format_managed_runtime_statuses(&snapshots);

    assert!(rendered.contains("runtime node"));
    assert!(rendered.contains("required=22.x"));
    assert!(rendered.contains("state=ready"));
    assert!(rendered.contains("source=managed_cache"));
    assert!(rendered.contains("reason=runtime.ready"));
    assert!(rendered.contains("path_label=managed-cache"));
    assert!(rendered.contains("latest_bootstrap=state:ready"));
    assert!(rendered.contains("runtime python"));
    assert!(rendered.contains("required=3.12.x"));
    assert!(rendered.contains("reason=runtime.setup_needed"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));

    let client_source = include_str!("../src/client.rs");
    assert!(!client_source.contains("std::env::var("));
    assert!(!client_source.contains("which("));
    assert!(!client_source.contains("where.exe"));
    assert!(!client_source.contains("Command::new(\"node\""));
    assert!(!client_source.contains("Command::new(\"python\""));
}

#[test]
fn cli_formats_source_policy_from_service_snapshot() {
    let policies = vec![zen_agent_cli::client::RuntimeSourcePolicySnapshot {
        policy_id: "runtime-source-default".to_owned(),
        enabled: true,
        offline_mode: false,
        rules: vec![zen_agent_cli::client::RuntimeSourcePolicyRuleSnapshot {
            source_label: "mirror:fixture".to_owned(),
            url_prefix: "fixture://".to_owned(),
            required_checksum: true,
            supported_platforms: vec!["windows-x64".to_owned()],
        }],
    }];

    let rendered = zen_agent_cli::format_runtime_source_policies(&policies);

    assert!(rendered.contains("policy runtime-source-default"));
    assert!(rendered.contains("offline=false"));
    assert!(rendered.contains("source_label=mirror:fixture"));
    assert!(rendered.contains("checksum_required=true"));
    assert!(rendered.contains("platforms=windows-x64"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
}

#[test]
fn cli_formats_dependency_preparation_status_proposal_and_disabled_run() {
    let status = zen_agent_cli::client::DependencyPreparationSnapshot {
        manager: "npm".to_owned(),
        state: "missing".to_owned(),
        reason_code: "dependency.prepare.missing".to_owned(),
        manifest_path_label: "package.json".to_owned(),
        lockfile_path_label: Some("package-lock.json".to_owned()),
        dependency_root_label: Some("node_modules".to_owned()),
        operator_hint: Some("create a preparation proposal".to_owned()),
    };
    let proposal = zen_agent_cli::client::DependencyPreparationProposalSnapshot {
        proposal_id: "dependency-prepare-npm-package.json".to_owned(),
        manager: "npm".to_owned(),
        state: "proposal_ready".to_owned(),
        reason_code: "dependency.prepare.proposal_ready".to_owned(),
        command: Some(
            zen_agent_cli::client::DependencyPreparationCommandPreviewSnapshot {
                executable: "npm".to_owned(),
                args: vec!["install".to_owned()],
                working_dir_label: ".".to_owned(),
            },
        ),
        workspace_impact_summary: "Would prepare npm dependencies.".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval: true,
        run_policy: "disabled".to_owned(),
        review_decision: None,
    };
    let run = zen_agent_cli::client::DependencyPreparationRunResult {
        proposal_id: proposal.proposal_id.clone(),
        state: "policy_blocked".to_owned(),
        reason_code: "dependency.prepare.run_disabled".to_owned(),
        message: "Dependency preparation run is disabled in v0.7.9-M2.".to_owned(),
    };

    let rendered = format!(
        "{}{}{}",
        zen_agent_cli::format_dependency_preparation_status(&status),
        zen_agent_cli::format_dependency_preparation_proposal(&proposal),
        zen_agent_cli::format_dependency_preparation_run_result(&run),
    );

    assert!(rendered.contains("manager=npm state=missing"));
    assert!(rendered.contains("manifest=package.json"));
    assert!(rendered.contains("lockfile=package-lock.json"));
    assert!(rendered.contains("command=npm install"));
    assert!(rendered.contains("run_policy=disabled"));
    assert!(rendered.contains("reason=dependency.prepare.run_disabled"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));

    let client_source = include_str!("../src/client.rs");
    assert!(!client_source.contains("std::env::var("));
    assert!(!client_source.contains("which("));
    assert!(!client_source.contains("where.exe"));
    assert!(!client_source.contains("Command::new(\"npm\""));
    assert!(!client_source.contains("Command::new(\"pip\""));
}

#[test]
fn cli_formats_runtime_cache_lifecycle_snapshots() {
    let entry = zen_agent_cli::client::RuntimeCacheEntrySnapshot {
        runtime_kind: "node".to_owned(),
        cache_key: "runtime-node/test-platform/22.x".to_owned(),
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        manifest_status: "present".to_owned(),
        verification_state: Some("verified".to_owned()),
        checksum_state: Some("verified".to_owned()),
        source_label: Some("mirror:fixture".to_owned()),
        path_label: "managed-cache".to_owned(),
        reason_code: "runtime.cache.checksum_verified".to_owned(),
        operator_hint: None,
    };
    let proposal = zen_agent_cli::client::RuntimeCachePruneProposalSnapshot {
        proposal_id: "runtime-cache-prune-1".to_owned(),
        dry_run: true,
        entries: vec![entry.clone()],
        reason_code: "runtime.cache.cleanup_proposed".to_owned(),
        requires_operator_intent: true,
    };
    let cleanup = zen_agent_cli::client::RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: proposal.proposal_id.clone(),
        applied: false,
        deleted_cache_keys: Vec::new(),
        skipped_cache_keys: vec![entry.cache_key.clone()],
        reason_code: "runtime.cache.cleanup_noop".to_owned(),
        operator_hint: Some("Cleanup requires explicit operator intent.".to_owned()),
    };

    let rendered = format!(
        "{}{}{}",
        zen_agent_cli::format_runtime_cache_entries(&[entry]),
        zen_agent_cli::format_runtime_cache_prune_proposal(&proposal),
        zen_agent_cli::format_runtime_cache_cleanup_evidence(&cleanup),
    );

    assert!(rendered.contains("cache runtime-node/test-platform/22.x"));
    assert!(rendered.contains("manifest=present"));
    assert!(rendered.contains("verification=verified"));
    assert!(rendered.contains("reason=runtime.cache.checksum_verified"));
    assert!(rendered.contains("dry_run=true"));
    assert!(rendered.contains("requires_operator_intent=true"));
    assert!(rendered.contains("applied=false"));
    assert!(rendered.contains("skipped=runtime-node/test-platform/22.x"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));

    let client_source = include_str!("../src/client.rs");
    assert!(!client_source.contains("std::fs::read_to_string"));
    assert!(!client_source.contains("std::fs::remove_dir_all"));
    assert!(!client_source.contains("Command::new(\"rm\""));
    assert!(!client_source.contains("Remove-Item"));
    assert!(!client_source.contains("which("));
    assert!(!client_source.contains("where.exe"));
}

#[test]
fn cli_formats_mcp_check_evidence() {
    let evidence = zen_agent_cli::client::McpServerCheckEvidenceSnapshot {
        evidence_id: "evidence-1".to_owned(),
        workspace_id: "default".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: "sha256:docs".to_owned(),
        runtime_state: "disabled".to_owned(),
        reason_code: "mcp.operator.check.skipped_disabled".to_owned(),
        message: "server is disabled".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: "trusted".to_owned(),
        startup_result: "skipped".to_owned(),
        timeout_ms: 0,
        tool_count: 0,
        resource_count: 0,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "stdio".to_owned(),
        endpoint_summary: String::new(),
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: String::new(),
        redaction_marker: "credential_refs_only".to_owned(),
        checked_at: "2026-05-25T00:00:00Z".to_owned(),
        runtime_kind: String::new(),
        runtime_source: String::new(),
        runtime_resolution_state: String::new(),
        runtime_version: String::new(),
        runtime_path_label: String::new(),
        runtime_reason_code: String::new(),
    };

    let rendered = zen_agent_cli::format_mcp_check_evidence(&evidence);

    assert!(rendered.contains("MCP Check:"));
    assert!(rendered.contains("server: docs"));
    assert!(rendered.contains("reason: mcp.operator.check.skipped_disabled"));
    assert!(rendered.contains("transport: stdio"));
    assert!(rendered.contains("network: not_required"));
    assert!(rendered.contains("tls: not_applicable"));
    assert!(rendered.contains("response_bound: 65536"));
    assert!(rendered.contains("credential refs: DOCS_TOKEN"));
    assert!(rendered.contains("startup: skipped"));
    assert!(rendered.contains("runtime: none"));
    assert!(!rendered.contains("DOCS_TOKEN_VALUE"));
}

#[test]
fn cli_feishu_check_renders_service_snapshot() {
    let snapshot = zen_agent_cli::client::FeishuCheckSnapshot {
        adapter_id: "feishu.default".to_owned(),
        state: "blocked".to_owned(),
        reason_code: "channel.feishu.delivery.config_missing".to_owned(),
        transport: "http".to_owned(),
        endpoint_host_summary: "not_configured".to_owned(),
        credential_ref_summary: vec!["app secret ref:present".to_owned()],
        trust_posture: "unknown".to_owned(),
        network_egress_posture: "unknown".to_owned(),
        redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
        message: Some("config missing".to_owned()),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
    };

    let rendered = zen_agent_cli::format_feishu_check(&snapshot);

    assert!(rendered.contains("adapter_id: feishu.default"));
    assert!(rendered.contains("reason_code: channel.feishu.delivery.config_missing"));
    assert!(rendered.contains("endpoint_host_summary: not_configured"));
    assert!(rendered.contains("credential_refs: app secret ref:present"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("fixture-app-secret"));
}

#[tokio::test]
async fn cli_feishu_check_command_uses_service_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output =
        zen_agent_cli::run_feishu_check_command(endpoint.clone(), "feishu.default".to_owned())
            .await?;

    assert!(output.contains("adapter_id: feishu.default"));
    assert!(output.contains("redaction_marker: redacted:feishu-transport-check:v1"));
    assert!(!output.contains("tenant_access_token"));
    assert!(!output.contains("fixture-app-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn cli_remote_registry_review_renders_governance_without_secret_values() {
    let output = zen_agent_cli::format_remote_registry_install_review(
        &zen_agent_cli::client::RemoteRegistryInstallReviewSnapshot {
            review_id: "review.registry.docs.1".to_owned(),
            registry_id: "registry.docs".to_owned(),
            entry_id: "skill.docs-search".to_owned(),
            entry_kind: "skill_package".to_owned(),
            entry_name: "Docs Search".to_owned(),
            decision: "pending".to_owned(),
            target_kind: "skill_package.import_candidate".to_owned(),
            required_credentials: vec!["credential.registry.docs".to_owned()],
            sandbox_projection: "workspace_read".to_owned(),
            approval_projection: "operator_review".to_owned(),
            budget_projection: "low".to_owned(),
            redaction_marker: "names_only".to_owned(),
            ..Default::default()
        },
    );

    assert!(output.contains("review.registry.docs.1"));
    assert!(output.contains("decision: pending"));
    assert!(output.contains("target: skill_package.import_candidate"));
    assert!(output.contains("credential.registry.docs"));
    assert!(!output.contains("sk-live-secret"));
}

#[test]
fn cli_formats_executable_lifecycle_snapshot() {
    let snapshot = zen_agent_cli::client::ExecutableSourceLifecycleSnapshot {
        source_kind: "skill_package.local".to_owned(),
        source_id: "local-echo-tool".to_owned(),
        state: "degraded".to_owned(),
        recoverable: true,
        rollback_posture: "evidence_only".to_owned(),
        latest_transition: Some(
            zen_agent_cli::client::ExecutableSourceLifecycleEvidenceSnapshot {
                evidence_id: "transition-1".to_owned(),
                workspace_id: "default".to_owned(),
                source_kind: "skill_package.local".to_owned(),
                source_id: "local-echo-tool".to_owned(),
                tool_names: vec!["skill.echo".to_owned()],
                action: "degrade".to_owned(),
                previous_state: "enabled".to_owned(),
                next_state: "degraded".to_owned(),
                reason_code: "executable_source.lifecycle.runtime_degraded".to_owned(),
                reason: "manifest missing".to_owned(),
                operator_intent_id: "operator:cli".to_owned(),
                trust_state: "trusted".to_owned(),
                credential_refs: vec!["SKILL_TOKEN".to_owned()],
                manifest_digest: "sha256:manifest".to_owned(),
                tool_metadata_digest: "sha256:tools".to_owned(),
                rollback_posture: "evidence_only".to_owned(),
                next_action: "Recover after fixing the manifest or disable the source.".to_owned(),
                recorded_at: "2026-05-25T00:00:00Z".to_owned(),
            },
        ),
        next_action: "Recover after fixing the manifest or disable the source.".to_owned(),
    };

    let rendered = zen_agent_cli::format_executable_source_lifecycle(&snapshot);

    assert!(rendered.contains("Executable Source:"));
    assert!(rendered.contains("source: skill_package.local/local-echo-tool"));
    assert!(rendered.contains("state: degraded"));
    assert!(rendered.contains("recoverable: true"));
    assert!(rendered.contains("rollback: evidence_only"));
    assert!(rendered.contains("executable_source.lifecycle.runtime_degraded"));
    assert!(!rendered.contains("SKILL_TOKEN_VALUE"));
}

#[test]
fn cli_m3_outputs_do_not_print_secret_values() {
    let evidence = zen_agent_cli::client::McpServerCheckEvidenceSnapshot {
        evidence_id: "evidence-1".to_owned(),
        workspace_id: "default".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: "sha256:docs".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "checked".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: "trusted".to_owned(),
        startup_result: "started".to_owned(),
        timeout_ms: 1000,
        tool_count: 1,
        resource_count: 1,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "http".to_owned(),
        endpoint_summary: "https://mcp.example.test".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        tls_policy: "required".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: String::new(),
        redaction_marker: "credential_refs_only".to_owned(),
        checked_at: "2026-05-25T00:00:00Z".to_owned(),
        runtime_kind: String::new(),
        runtime_source: String::new(),
        runtime_resolution_state: String::new(),
        runtime_version: String::new(),
        runtime_path_label: String::new(),
        runtime_reason_code: String::new(),
    };

    let rendered = zen_agent_cli::format_mcp_check_evidence(&evidence);
    assert!(rendered.contains("DOCS_TOKEN"));
    assert!(!rendered.contains("sk-live-secret"));
    assert!(!rendered.contains("DOCS_TOKEN_VALUE"));
}

#[tokio::test]
async fn cli_formats_hook_readiness_surface() -> Result<()> {
    let snapshot = zen_agent_cli::client::ReadinessSnapshot {
        snapshot_id: "snapshot-hook-1".to_owned(),
        generated_at: "2026-05-22T00:00:00Z".to_owned(),
        workspace_id: "default".to_owned(),
        session_id: Some("session-1".to_owned()),
        overall_state: "blocked".to_owned(),
        checks: vec![zen_agent_cli::client::ReadinessCheckSnapshot {
            check_id: "hook.lifecycle".to_owned(),
            category: "hook".to_owned(),
            state: "blocked".to_owned(),
            reason_code: "readiness.hook.external_execution_deferred".to_owned(),
            message: "hook lifecycle readiness reports deferred external execution".to_owned(),
            evidence_json: r#"{"side_effects":"none","dry_run_mode":"inspect_only"}"#.to_owned(),
            next_action: Some(
                "Use audit_only hooks or keep external action kinds deferred.".to_owned(),
            ),
        }],
        summary: zen_agent_cli::client::ReadinessSummarySnapshot {
            ready_count: 0,
            warning_count: 0,
            blocked_count: 1,
        },
        next_actions: vec![
            "Use audit_only hooks or keep external action kinds deferred.".to_owned(),
        ],
        side_effects: "none".to_owned(),
    };

    let rendered = zen_agent_cli::format_readiness(&snapshot);
    let rendered_json = zen_agent_cli::format_readiness_json(&snapshot)?;

    assert!(rendered.contains("hook.lifecycle"));
    assert!(rendered.contains("readiness.hook.external_execution_deferred"));
    assert!(rendered.contains("next_actions:"));
    assert!(rendered_json.contains("\"check_id\": \"hook.lifecycle\""));
    assert!(rendered_json.contains("\"category\": \"hook\""));
    assert!(rendered_json.contains("inspect_only"));
    Ok(())
}

#[test]
fn cli_readiness_shows_bounded_sandbox_facts_without_raw_payload() {
    let mut snapshot = zen_agent_cli::client::ReadinessSnapshot::for_test_blocked();
    snapshot.checks = vec![zen_agent_cli::client::ReadinessCheckSnapshot {
        check_id: "sandbox.execution".to_owned(),
        category: "sandbox".to_owned(),
        state: "blocked".to_owned(),
        reason_code: "readiness.sandbox.image_stale".to_owned(),
        message: "immutable sandbox image identity is stale".to_owned(),
        evidence_json: serde_json::json!({
            "backend": "docker",
            "authority_store_state": "ready",
            "authority_schema": "v0.20.0-m6",
            "runtime_epoch": 9,
            "audit_breaker_state": "closed",
            "unresolved_incidents": 0,
            "image_state": "stale",
            "docker_cli_state": "ready",
            "docker_daemon_state": "ready",
            "output_broker_state": "ready",
            "startup_recovery_state": "complete",
            "secret": "sk-live-hidden",
            "host_path": "C:\\secret\\outside"
        })
        .to_string(),
        next_action: None,
    }];
    let output = zen_agent_cli::format_readiness(&snapshot);
    assert!(output.contains("sandbox: backend=docker"));
    assert!(output.contains("authority=ready"));
    assert!(output.contains("epoch=9"));
    assert!(output.contains("image=stale"));
    assert!(!output.contains("sk-live-hidden"));
    assert!(!output.contains("C:\\secret\\outside"));
}

#[tokio::test]
async fn status_command_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_status_command(endpoint.clone()).await?;

    assert!(output.contains("zen-agent-service"));
    assert!(output.contains("SERVING"));
    assert!(output.contains("zenagent.control.v1"));
    assert!(output.contains(&format!("crate_version: {}", env!("CARGO_PKG_VERSION"))));
    assert!(output.contains("GetSessionShell"));
    assert!(output.contains("StartSession"));
    assert!(output.contains("GetSession"));
    assert!(output.contains("SubmitPrompt"));
    assert!(output.contains("GetSessionTranscript"));
    assert!(output.contains("WatchSessionEvents"));
    assert!(output.contains("InterruptSession"));
    assert!(output.contains("ResumeSession"));
    assert!(output.contains("p5-m5"));
    assert!(output.contains("ListExtensions"));
    assert!(output.contains("SubmitGatewayPrompt"));
    assert!(output.contains("ListCompatibility"));
    assert!(output.contains("GetProviderStatus"));
    assert!(output.contains("ListModels"));
    assert!(output.contains("SwitchModel"));
    assert!(output.contains("ListTasks"));
    assert!(output.contains("GetTask"));
    assert!(output.contains("CancelTask"));
    assert!(output.contains("WatchTaskEvents"));
    assert!(output.contains("GetSessionDiagnostics"));
    assert!(output.contains("GetTaskDiagnostics"));

    let json = zen_agent_cli::run_status_json_command(endpoint.clone()).await?;
    let value: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(value["ok"], true);
    assert_eq!(
        value["data"]["runtime"]["crate_version"],
        env!("CARGO_PKG_VERSION")
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn extensions_command_lists_gateway_plugin_skill_catalog() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_extensions_command(endpoint.clone()).await?;

    assert!(output.contains("gateway.loopback"));
    assert!(output.contains("plugin.control-plane-observer"));
    assert!(output.contains("skill.safe-execution"));
    assert!(output.contains("source: Static"));
    assert!(output.contains("format: StaticCompatibility"));
    assert!(output.contains("scan_verdict: Allow"));
    assert!(output.contains("is_attachable: true"));
    assert!(output.contains("linked_file_count: 0"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn skill_packages_commands_manage_local_package_state() -> Result<()> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-cli-skill-packages-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    write_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("viewable");
    std::fs::create_dir_all(package_dir.join("references"))?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.viewable
description: Viewable skill.
version: 1.0.0
category: research
---
Use workspace evidence before guessing.
"#,
    )?;
    std::fs::write(
        package_dir.join("references").join("guide.md"),
        "reference guide",
    )?;
    let scripted_dir = layout.profile_dir.join("skills").join("scripted");
    std::fs::create_dir_all(scripted_dir.join("scripts"))?;
    std::fs::write(
        scripted_dir.join("SKILL.md"),
        r#"---
name: skill.cli-scripted
description: Scripted skill.
version: 1.0.0
category: research
---
Use scripts carefully.
"#,
    )?;
    std::fs::write(
        scripted_dir.join("scripts").join("setup.ps1"),
        "Write-Host setup",
    )?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let endpoint = profile_endpoint(&layout)?;

    let listed = zen_agent_cli::run_skill_packages_list_command(endpoint.clone()).await?;
    assert!(listed.contains("skill_package: skill.viewable"));
    assert!(listed.contains("state: enabled"));
    assert!(listed.contains("scan_verdict: Allow"));
    assert!(listed.contains("reason_code: skill.package.ready"));
    assert!(listed.contains("attach_decision: attachable"));
    assert!(listed.contains("script_warnings: 0"));
    assert!(listed.contains("authoring: clean issues=0 errors=0 warnings=0"));
    assert!(listed.contains("redaction: names_only"));
    assert!(listed.contains("skill_package: skill.cli-scripted"));
    assert!(listed.contains("authoring: warnings issues=1 errors=0 warnings=1"));

    let inspected = zen_agent_cli::run_skill_packages_inspect_command(
        endpoint.clone(),
        "skill.viewable".to_owned(),
    )
    .await?;
    assert!(inspected.contains("source: Profile"));
    assert!(inspected.contains("linked_files: references/guide.md"));
    assert!(inspected.contains("reason_code: skill.package.ready"));
    assert!(inspected.contains("attach_decision: attachable"));
    assert!(inspected.contains("authoring: clean issues=0"));

    let scripted = zen_agent_cli::run_skill_packages_inspect_command(
        endpoint.clone(),
        "skill.cli-scripted".to_owned(),
    )
    .await?;
    assert!(scripted.contains("authoring: warnings issues=1"));
    assert!(scripted.contains("skill.authoring.linked_file.script_present"));
    assert!(scripted.contains("next_action: Review"));
    assert!(!scripted.contains("sk-live-secret"));

    let viewed = zen_agent_cli::run_skill_packages_view_command(
        endpoint.clone(),
        "skill.viewable".to_owned(),
        "SKILL.md".to_owned(),
    )
    .await?;
    assert!(viewed.contains("Use workspace evidence"));

    let disabled = zen_agent_cli::run_skill_packages_disable_command(
        endpoint.clone(),
        "skill.viewable".to_owned(),
        "operator test".to_owned(),
    )
    .await?;
    assert!(disabled.contains("state: disabled"));
    assert!(disabled.contains("operator test"));

    let explained = zen_agent_cli::run_skill_packages_explain_command(
        endpoint.clone(),
        "skill.viewable".to_owned(),
    )
    .await?;
    assert!(explained.contains("reason_code: disabled"));

    let enabled =
        zen_agent_cli::run_skill_packages_enable_command(endpoint, "skill.viewable".to_owned())
            .await?;
    assert!(enabled.contains("state: enabled"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn compatibility_command_renders_retirement_guidance() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_compatibility_command(endpoint.clone()).await?;

    assert!(output.contains("tool.echo_alias"));
    assert!(output.contains("RETIRED"));
    assert!(output.contains("tool:native.echo"));
    assert!(output.contains("module.tui_gateway"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn gateway_send_command_reports_session_and_task_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_gateway_send_command(
        endpoint.clone(),
        "gateway.loopback".to_owned(),
        "thread-1".to_owned(),
        "hello from gateway".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;

    assert!(output.contains("gateway: gateway.loopback"));
    assert!(output.contains("created_session: true"));
    assert!(output.contains("task_state: COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn start_session_command_reports_created_session() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;

    assert!(output.contains("session_id:"));
    assert!(output.contains("state: IDLE"));
    assert!(output.contains("last_event_type: SessionStarted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn prompt_command_submits_user_prompt_and_prints_assistant_reply() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let output =
        zen_agent_cli::run_prompt_command(endpoint.clone(), session_id, "hello cli".to_owned())
            .await?;

    assert!(output.contains("task_id:"));
    assert!(output.contains("task_state: COMPLETED"));
    assert!(output.contains("assistant: stub-echo: hello cli"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn approve_command_resolves_waiting_approval_task() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"updated\"}".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let approved = zen_agent_cli::run_approve_command(
        endpoint.clone(),
        approval_id,
        "approved by cli smoke".to_owned(),
    )
    .await?;

    assert!(approved.contains("approval_state: APPROVED"));
    assert!(approved.contains("task_state: COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn deny_command_resolves_waiting_approval_task_without_execution() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id,
        "approval:deploy prod".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let denied =
        zen_agent_cli::run_deny_command(endpoint.clone(), approval_id, "not safe".to_owned())
            .await?;

    assert!(denied.contains("approval_state: DENIED"));
    assert!(denied.contains("task_state:"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_chat_workflow_covers_prompt_approval_and_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let prompt = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "hello workflow".to_owned(),
    )
    .await?;
    assert!(prompt.contains("assistant: stub-echo: hello workflow"));

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"workflow.txt\",\"content\":\"ok\"}".to_owned(),
    )
    .await?;
    assert!(waiting.contains("approval_state: PENDING"));

    let approval_id = extract_field(&waiting, "approval_request_id");
    let approved =
        zen_agent_cli::run_approve_command(endpoint.clone(), approval_id, "ok".to_owned()).await?;
    assert!(approved.contains("APPROVED"));

    let transcript = zen_agent_cli::run_transcript_command(endpoint.clone(), session_id).await?;
    assert!(transcript.contains("hello workflow"));
    assert!(transcript.contains("assistant:"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_disconnect_does_not_stop_service() -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_cli::run_status_command(endpoint.clone()).await?;

    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_channel_binding_review_commands_round_trip() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_cli::run_channel_set_enabled_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        true,
    )
    .await?;

    let blocked = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "cli-review-msg-1".to_owned(),
        "cli-review-thread".to_owned(),
        "cli-review-user".to_owned(),
        "needs review".to_owned(),
    )
    .await?;
    assert!(blocked.contains("binding_state: REVIEW_NEEDED"));

    let bindings = zen_agent_cli::run_channel_bindings_command(
        endpoint.clone(),
        Some("feishu.default".to_owned()),
    )
    .await?;
    assert!(bindings.contains("cli-review-user"));
    assert!(bindings.contains("REVIEW_NEEDED"));

    let approved = zen_agent_cli::run_channel_approve_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "cli-review-user".to_owned(),
        "cli-review-thread".to_owned(),
        "default".to_owned(),
        None,
        "approved by cli smoke".to_owned(),
        "operator:test".to_owned(),
    )
    .await?;
    assert!(approved.contains("decision_kind: APPROVED"));

    let decisions = zen_agent_cli::run_channel_decisions_command(
        endpoint.clone(),
        Some("feishu.default".to_owned()),
        10,
    )
    .await?;
    assert!(decisions.contains("approved by cli smoke"));

    let diagnostics = zen_agent_cli::run_channel_ingress_diagnostics_command(
        endpoint.clone(),
        Some("feishu.default".to_owned()),
        10,
    )
    .await?;
    assert!(diagnostics.contains("cli-review-msg-1"));
    assert!(diagnostics.contains("adapter_id: feishu.default"));

    let accepted = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "cli-review-msg-2".to_owned(),
        "cli-review-thread".to_owned(),
        "cli-review-user".to_owned(),
        "accepted now".to_owned(),
    )
    .await?;
    assert!(accepted.contains("binding_state: ACTIVE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_email_transport_pilot_commands_render_service_owned_snapshots() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let enabled = zen_agent_cli::run_channel_set_enabled_command(
        endpoint.clone(),
        "email.default".to_owned(),
        true,
    )
    .await?;
    assert!(enabled.contains("adapter_id: email.default"));

    let test = zen_agent_cli::run_channel_transport_test_command(
        endpoint.clone(),
        "email.default".to_owned(),
    )
    .await?;
    assert!(test.contains("status: PILOT_READY"));

    let poll = zen_agent_cli::run_channel_transport_poll_command(
        endpoint.clone(),
        "email.default".to_owned(),
        None,
        10,
    )
    .await?;
    assert!(poll.contains("polled_messages: 1"));
    assert!(poll.contains("review_needed: 1"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_task_diagnostics_renders_channel_source_evidence() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    zen_agent_cli::run_channel_set_enabled_command(
        endpoint.clone(),
        "email.default".to_owned(),
        true,
    )
    .await?;
    zen_agent_cli::run_channel_approve_command(
        endpoint.clone(),
        "email.default".to_owned(),
        "pilot@example.com".to_owned(),
        "subject:v0.5.2-pilot".to_owned(),
        "default".to_owned(),
        None,
        "approve pilot sender".to_owned(),
        "operator:test".to_owned(),
    )
    .await?;
    let accepted = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "email.default".to_owned(),
        "cli-m2-msg".to_owned(),
        "subject:v0.5.2-pilot".to_owned(),
        "pilot@example.com".to_owned(),
        "cli evidence".to_owned(),
    )
    .await?;
    let task_id = extract_field(&accepted, "task_id");

    let rendered =
        zen_agent_cli::run_inspect_task_command(endpoint.clone(), task_id, 0, 50).await?;
    assert!(rendered.contains("channel_source.adapter_id: email.default"));
    assert!(rendered.contains("channel_source.external_message_id: cli-m2-msg"));
    assert!(rendered.contains("channel_source.external_thread_id: subject:v0.5.2-pilot"));
    assert!(rendered
        .contains("channel_source.delivery_target: email.default:email:subject:v0.5.2-pilot"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_draft_followup_renders_draft_status() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    zen_agent_cli::run_autonomy_level_set_command(
        endpoint.clone(),
        "default".to_owned(),
        "DRAFT_ONLY".to_owned(),
    )
    .await?;
    let session_id = start_session(endpoint.clone()).await?;
    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "cli draft".to_owned(),
        "draft exists".to_owned(),
        "draft".to_owned(),
    )
    .await?;
    let goal_id = extract_field(&goal, "goal_id");
    let follow_up = zen_agent_cli::run_follow_up_create_command(
        endpoint.clone(),
        goal_id,
        session_id,
        "draft from cli".to_owned(),
    )
    .await?;
    let follow_up_id = extract_field(&follow_up, "follow_up_task_id");
    zen_agent_cli::run_trigger_resume_command(
        endpoint.clone(),
        follow_up_id.clone(),
        "ready".to_owned(),
    )
    .await?;

    let rendered = zen_agent_cli::run_follow_up_draft_resume_command(
        endpoint.clone(),
        follow_up_id,
        "operator draft".to_owned(),
    )
    .await?;
    assert!(rendered.contains("draft_status: DRAFT_CREATED"));
    assert!(rendered.contains("draft_task_id: "));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_aggregated_diagnostics_renders_session_goal_channel_summary() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "cli aggregate".to_owned(),
        "aggregate goal evidence exists".to_owned(),
        "diagnostics".to_owned(),
    )
    .await?;
    let goal_id = extract_field(&goal, "goal_id");
    zen_agent_cli::run_follow_up_create_command(
        endpoint.clone(),
        goal_id,
        session_id.clone(),
        "aggregate follow-up".to_owned(),
    )
    .await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "hello aggregated diagnostics",
    )
    .await?;

    let rendered = zen_agent_cli::run_aggregated_diagnostics_command(
        endpoint.clone(),
        Some(session_id),
        None,
        None,
        20,
    )
    .await?;

    assert!(rendered.contains("scope_kind: SESSION"));
    assert!(rendered.contains("active_goal_id: "));
    assert!(rendered.contains("goal_memory_link_count: "));
    assert!(rendered.contains("latest_draft_status: "));
    assert!(rendered.contains("learning_intents:"));
    assert!(rendered.contains("prompt_guard:"));
    assert!(rendered.contains("tool_compaction:"));
    assert!(rendered.contains("scheduled_automation:"));
    assert!(rendered.contains("scheduler_gate:"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn cli_formats_reduction_metrics_rollups_without_raw_payload_fields() {
    let rendered = zen_agent_cli::format_reduction_metrics_rollups(&[
        zen_agent_cli::client::ReductionMetricsRollupSnapshot {
            workspace_id: "default".to_owned(),
            policy_digest: "sha256:policy".to_owned(),
            policy_source: "workspace_override".to_owned(),
            provider: "stub".to_owned(),
            model: "stub-model".to_owned(),
            effective_max_context_units: 1000,
            invocation_kind: "submit_prompt".to_owned(),
            sample_schema_revision: 1,
            window_start_unix_secs: 10,
            window_end_unix_secs: 20,
            eligible_invocation_count: 50,
            apply_success_count: 48,
            noop_count: 1,
            context_exhausted_count: 1,
            compaction_disabled_count: 0,
            replay_baseline_skip_count: 0,
            degraded_reason_nonzero_count: 2,
            llm_attempt_count: 0,
            llm_breaker_open_count: 0,
            llm_validation_failure_count: 0,
            llm_provider_timeout_count: 0,
            effective_units_ratio_p95_x100: Some(9700),
            insufficient_data: false,
            insufficient_data_reason: None,
        },
    ]);

    assert!(rendered.contains("reduction_metrics_rollups: 1"));
    assert!(rendered.contains("workspace_id=default"));
    assert!(rendered.contains("policy_digest=sha256:policy"));
    assert!(rendered.contains("invocation=submit_prompt"));
    assert!(rendered.contains("eligible=50"));
    assert!(rendered.contains("p95_effective_units_ratio_x100=9700"));
    assert!(!rendered.contains("raw_prompt"));
    assert!(!rendered.contains("raw_tool"));
}

#[test]
fn cli_formats_canary_promotion_assessment_without_raw_payload_fields() {
    let rendered = zen_agent_cli::format_canary_promotion_records(&[
        zen_agent_cli::client::CanaryPromotionRecordSnapshot {
            record_id: "canary-1".to_owned(),
            workspace_id: "default".to_owned(),
            baseline_policy_digest: "sha256:baseline".to_owned(),
            canary_policy_digest: "sha256:canary".to_owned(),
            baseline_policy_source: "release_default".to_owned(),
            canary_policy_source: "workspace_override".to_owned(),
            provider: "stub".to_owned(),
            model: "stub-model".to_owned(),
            effective_max_context_units: 1000,
            invocation_kind: "submit_prompt".to_owned(),
            sample_schema_revision: 1,
            baseline_window_start_unix_secs: 10,
            baseline_window_end_unix_secs: 20,
            canary_window_start_unix_secs: 20,
            canary_window_end_unix_secs: 30,
            baseline_eligible_invocation_count: 50,
            canary_eligible_invocation_count: 52,
            baseline_context_exhausted_rate_bps: 10,
            canary_context_exhausted_rate_bps: 0,
            baseline_compaction_disabled_rate_bps: 0,
            canary_compaction_disabled_rate_bps: 0,
            baseline_replay_baseline_skip_rate_bps: 0,
            canary_replay_baseline_skip_rate_bps: 0,
            baseline_llm_attempt_count: 0,
            canary_llm_attempt_count: 0,
            baseline_llm_breaker_open_count: 0,
            canary_llm_breaker_open_count: 0,
            baseline_llm_validation_failure_count: 0,
            canary_llm_validation_failure_count: 0,
            baseline_llm_provider_timeout_count: 0,
            canary_llm_provider_timeout_count: 0,
            baseline_pressure_p95_x100: Some(80),
            canary_pressure_p95_x100: Some(74),
            pressure_improvement_x100: Some(6),
            degraded_reason_nonzero: false,
            slo_verdict: "pass".to_owned(),
            insufficient_data_reason: None,
            rollback_owner: "platform-oncall".to_owned(),
            operator_note: Some("CLI_CANARY_RAW_PROMPT_SENTINEL".to_owned()),
            recorded_at_unix_secs: 40,
        },
    ]);

    assert!(rendered.contains("canary_promotion_records: 1"));
    assert!(rendered.contains("record_id=canary-1"));
    assert!(rendered.contains("workspace_id=default"));
    assert!(rendered.contains("slo_verdict=pass"));
    assert!(rendered.contains("baseline_eligible=50"));
    assert!(rendered.contains("canary_eligible=52"));
    assert!(rendered.contains("baseline_p95_effective_units_ratio_x100=80"));
    assert!(rendered.contains("canary_p95_effective_units_ratio_x100=74"));
    assert!(rendered.contains("pressure_improvement_x100=6"));
    assert!(rendered.contains("rollback_owner=platform-oncall"));
    assert!(!rendered.contains("CLI_CANARY_RAW_PROMPT_SENTINEL"));
    assert!(!rendered.contains("raw_prompt"));
    assert!(!rendered.contains("raw_tool"));
}

#[test]
fn cli_workspace_llm_canary_metrics_are_sanitized() {
    let metrics = zen_agent_cli::format_reduction_metrics_rollups(&[
        zen_agent_cli::client::ReductionMetricsRollupSnapshot {
            workspace_id: "default".to_owned(),
            policy_digest: "sha256:llm-canary".to_owned(),
            policy_source: "workspace_override".to_owned(),
            provider: "stub".to_owned(),
            model: "stub-model".to_owned(),
            effective_max_context_units: 1000,
            invocation_kind: "submit_prompt".to_owned(),
            sample_schema_revision: 1,
            window_start_unix_secs: 10,
            window_end_unix_secs: 20,
            eligible_invocation_count: 50,
            apply_success_count: 44,
            noop_count: 0,
            context_exhausted_count: 0,
            compaction_disabled_count: 0,
            replay_baseline_skip_count: 0,
            degraded_reason_nonzero_count: 6,
            llm_attempt_count: 50,
            llm_breaker_open_count: 2,
            llm_validation_failure_count: 3,
            llm_provider_timeout_count: 1,
            effective_units_ratio_p95_x100: Some(7400),
            insufficient_data: false,
            insufficient_data_reason: None,
        },
    ]);

    assert!(metrics.contains("llm_attempt_count=50"));
    assert!(metrics.contains("llm_breaker_open_count=2"));
    assert!(metrics.contains("llm_validation_failure_count=3"));
    assert!(metrics.contains("llm_provider_timeout_count=1"));
    assert!(!metrics.contains("raw prompt"));
    assert!(!metrics.contains("raw transcript"));
    assert!(!metrics.contains("provider payload"));
    assert!(!metrics.contains("sk-test"));

    let promotion = zen_agent_cli::format_canary_promotion_records(&[
        zen_agent_cli::client::CanaryPromotionRecordSnapshot {
            record_id: "canary-llm".to_owned(),
            workspace_id: "default".to_owned(),
            baseline_policy_digest: "sha256:baseline".to_owned(),
            canary_policy_digest: "sha256:canary".to_owned(),
            baseline_policy_source: "release_default".to_owned(),
            canary_policy_source: "workspace_override".to_owned(),
            provider: "stub".to_owned(),
            model: "stub-model".to_owned(),
            effective_max_context_units: 1000,
            invocation_kind: "submit_prompt".to_owned(),
            sample_schema_revision: 1,
            baseline_window_start_unix_secs: 10,
            baseline_window_end_unix_secs: 20,
            canary_window_start_unix_secs: 20,
            canary_window_end_unix_secs: 30,
            baseline_eligible_invocation_count: 50,
            canary_eligible_invocation_count: 50,
            baseline_context_exhausted_rate_bps: 0,
            canary_context_exhausted_rate_bps: 0,
            baseline_compaction_disabled_rate_bps: 0,
            canary_compaction_disabled_rate_bps: 0,
            baseline_replay_baseline_skip_rate_bps: 0,
            canary_replay_baseline_skip_rate_bps: 0,
            baseline_llm_attempt_count: 0,
            canary_llm_attempt_count: 50,
            baseline_llm_breaker_open_count: 0,
            canary_llm_breaker_open_count: 0,
            baseline_llm_validation_failure_count: 0,
            canary_llm_validation_failure_count: 0,
            baseline_llm_provider_timeout_count: 0,
            canary_llm_provider_timeout_count: 0,
            baseline_pressure_p95_x100: Some(80),
            canary_pressure_p95_x100: Some(74),
            pressure_improvement_x100: Some(6),
            degraded_reason_nonzero: false,
            slo_verdict: "pass".to_owned(),
            insufficient_data_reason: None,
            rollback_owner: "platform-oncall".to_owned(),
            operator_note: Some("raw prompt provider payload sk-test".to_owned()),
            recorded_at_unix_secs: 40,
        },
    ]);

    assert!(promotion.contains("baseline_llm_attempt_count=0"));
    assert!(promotion.contains("canary_llm_attempt_count=50"));
    assert!(promotion.contains("canary_llm_breaker_open_count=0"));
    assert!(promotion.contains("canary_llm_validation_failure_count=0"));
    assert!(promotion.contains("canary_llm_provider_timeout_count=0"));
    assert!(!promotion.contains("raw prompt"));
    assert!(!promotion.contains("provider payload"));
    assert!(!promotion.contains("sk-test"));
}

#[tokio::test]
async fn cli_reduction_metrics_command_renders_sanitized_rollups() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");
    submit_prompt(
        endpoint.clone(),
        session_id,
        "CLI_REDUCTION_METRICS_RAW_PROMPT_SENTINEL",
    )
    .await?;

    let rendered = zen_agent_cli::run_reduction_metrics_command(
        endpoint.clone(),
        "default".to_owned(),
        0,
        i64::MAX,
    )
    .await?;

    assert!(rendered.contains("reduction_metrics_rollups:"));
    assert!(!rendered.contains("CLI_REDUCTION_METRICS_RAW_PROMPT_SENTINEL"));
    assert!(!rendered.contains("raw_prompt"));
    assert!(!rendered.contains("raw_tool"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_canary_promotion_assessment_record_is_explicit_and_non_promoting() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let rendered = zen_agent_cli::run_canary_promotion_record_command(
        endpoint.clone(),
        canary_promotion_assessment_input(),
    )
    .await?;

    assert!(rendered.contains("canary_promotion_records: 1"));
    assert!(rendered.contains("slo_verdict=insufficient_data"));
    assert!(rendered.contains("insufficient_data_reason="));
    assert!(rendered.contains("rollback_owner=platform-oncall"));
    assert!(!rendered.contains("promoted=true"));
    assert!(!rendered.contains("CLI_CANARY_RAW_PROMPT_SENTINEL"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_canary_promotion_assessment_is_read_only_projection() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let recorded = zen_agent_cli::run_canary_promotion_record_command(
        endpoint.clone(),
        canary_promotion_assessment_input(),
    )
    .await?;
    let record_id = extract_inline_field(&recorded, "record_id");

    let fetched =
        zen_agent_cli::run_canary_promotion_get_command(endpoint.clone(), record_id.clone())
            .await?;
    let listed = zen_agent_cli::run_canary_promotion_list_command(
        endpoint.clone(),
        "default".to_owned(),
        20,
    )
    .await?;

    assert!(fetched.contains(&format!("record_id={record_id}")));
    assert!(listed.contains(&format!("record_id={record_id}")));
    assert!(fetched.contains("slo_verdict=insufficient_data"));
    assert!(listed.contains("slo_verdict=insufficient_data"));
    assert!(!fetched.contains("promoted=true"));
    assert!(!listed.contains("promoted=true"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_lists_memory_evidence_for_session_scope() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");
    let workspace_id = extract_field(&started, "workspace_id");

    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "use a tool to echo hello".to_owned(),
    )
    .await?;

    let rendered = zen_agent_cli::run_memory_evidence_list_command(
        endpoint.clone(),
        workspace_id,
        None,
        Some(session_id),
        "SESSION".to_owned(),
        10,
    )
    .await?;

    assert!(rendered.contains("chunk_id: mev:"));
    assert!(rendered.contains("source_kind: TOOL_OUTPUT_PROJECTION"));
    assert!(rendered.contains("lifecycle_state: ADMITTED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_memory_recall_returns_bounded_zero_match_projection() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let rendered = zen_agent_cli::run_memory_recall_command(
        endpoint.clone(),
        "default".to_owned(),
        None,
        "missing memory value".to_owned(),
        vec!["USER".to_owned(), "WORKSPACE".to_owned()],
        5,
        Some(1),
        Some(2048),
    )
    .await?;

    assert!(rendered.contains("state: skipped"));
    assert!(rendered.contains("reason: no_matches"));
    assert!(!rendered.contains("path:"));
    assert!(rendered.contains("citations: none"));
    assert!(!rendered.contains("raw content"));

    let verbose = zen_agent_cli::run_memory_recall_command_with_options(
        endpoint,
        "default".to_owned(),
        None,
        "missing memory value".to_owned(),
        vec!["USER".to_owned(), "WORKSPACE".to_owned()],
        5,
        Some(1),
        Some(2048),
        true,
    )
    .await?;
    assert!(verbose.contains("path: fts"));
    assert!(verbose.contains("zero_match: store_empty"));
    assert!(!verbose.contains("raw content"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn deposition_diagnostics_render_service_owned_counts_and_recall_state() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        memory_deposition: Some(zen_agent_cli::client::MemoryDepositionDiagnosticsSnapshot {
            policy_enabled: true,
            archivist_mode: "deterministic".to_owned(),
            archivist_trigger: "explicit_only".to_owned(),
            archivist_preset: "explicit_only".to_owned(),
            threshold_opt_in_effective: false,
            threshold_turn_count: 0,
            threshold_tool_call_count: 0,
            threshold_context_pressure_basis_points: 0,
            latest_threshold_outcome: None,
            latest_run_trigger: Some("explicit".to_owned()),
            latest_run_source_sequence_start: Some(10),
            latest_run_source_sequence_end: Some(20),
            proposed_count: 3,
            skipped_count: 1,
            accepted_count: 1,
            degraded_count: 1,
            duplicate_count: 1,
            latest_candidate_kind: Some("decision".to_owned()),
            latest_candidate_state: Some("accepted".to_owned()),
            latest_skip_reason: Some("duplicate".to_owned()),
            latest_degraded_reason: None,
            latest_confidence_label: Some("high".to_owned()),
            accepted_write_count: 1,
            accepted_write_sanitization_posture: "sanitized_metadata_only".to_owned(),
            confidence_vs_recall_score_note:
                "deposition confidence and recall score are separate signals".to_owned(),
            diagnostics_degraded_reason: None,
            hygiene: None,
        }),
        memory_recall_tool: Some(zen_agent_cli::client::MemoryRecallToolDiagnosticsSnapshot {
            state: "ok".to_owned(),
            reason: "matched".to_owned(),
            citation_count: 1,
            summary: Some("results=1,score=7".to_owned()),
            rendered_chars: 42,
            diagnostics_degraded_reason: None,
            adapter_path: "fts".to_owned(),
            candidate_count: 3,
            scored_count: 2,
            post_min_score_count: 1,
            selected_count: 1,
            zero_match_bucket: None,
            degraded_reason: None,
            top_result_breakdown: Some(
                "version=1 title_exact=60 content_term=8 path=fts".to_owned(),
            ),
        }),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered
        .contains("memory deposition: enabled=true mode=deterministic trigger=explicit_only"));
    assert!(rendered.contains("source=10..20"));
    assert!(rendered.contains("proposed=3 skipped=1 accepted=1 degraded=1 duplicate=1"));
    assert!(rendered.contains("latest=decision/accepted skip=duplicate confidence=high"));
    assert!(rendered.contains("accepted_writes=1 sanitization=sanitized_metadata_only"));
    assert!(rendered.contains("memory recall tool: state=ok reason=matched citations=1"));
    assert!(rendered.contains("path=fts candidates=3 scored=2 post_min_score=1 selected=1"));
    assert!(rendered.contains("breakdown=version=1 title_exact=60"));
    assert!(rendered.contains("confidence and recall score are separate"));
    assert!(!rendered.contains("raw-diagnostic-secret"));
}

#[test]
fn cli_renders_service_owned_bounded_linkage() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        memory_recall_top_result_breakdown: Some(
            "version=1 title_exact=60 content_term=8 importance_boost=8 path=fts".to_owned(),
        ),
        tool_rule_projection_state: Some("OK".to_owned()),
        tool_rule_projection_count: Some(2),
        tool_rule_projection_rendered_chars: Some(128),
        tool_rule_projection_truncated: Some(true),
        tool_rule_projection_note: Some("used_tool_rules".to_owned()),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };
    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("memory recall breakdown: version=1"));
    assert!(rendered.contains("importance_boost=8"));
    assert!(rendered.contains(
        "tool rule projection: state=OK count=2 rendered_chars=128 truncated=true note=used_tool_rules"
    ));
    assert!(!rendered.contains("tool-rule-secret"));

    let recall = zen_agent_cli::client::MemoryRecallOnDemandSnapshot {
        state: "ok".to_owned(),
        reason: "matched".to_owned(),
        summary: None,
        citations: Vec::new(),
        rendered_chars: 0,
        adapter_path: "fts".to_owned(),
        candidate_count: 1,
        scored_count: 1,
        post_min_score_count: 1,
        selected_count: 1,
        zero_match_bucket: None,
        degraded_reason: None,
        top_result_breakdown: Some(
            "version=1 title_exact=60 content_term=8 importance_boost=8 path=fts".to_owned(),
        ),
    };
    let verbose = zen_agent_cli::format_memory_recall_on_demand_with_options(&recall, true);
    assert!(verbose.contains("importance_boost=8"));
}

#[tokio::test]
async fn transcript_command_prints_backend_owned_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = seed_single_turn(endpoint.clone()).await?;

    let output = zen_agent_cli::run_transcript_command(endpoint.clone(), session_id).await?;

    assert!(output.contains("user: hello world"));
    assert!(output.contains("assistant: stub-echo: hello world"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn watch_events_command_prints_streamed_runtime_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    submit_prompt(endpoint.clone(), session_id.clone(), "hello world").await?;
    let output =
        zen_agent_cli::run_watch_events_command(endpoint.clone(), session_id.clone(), 1, 32, 8)
            .await?;

    assert!(output.contains("REPLAY") || output.contains("LIVE"));
    assert!(
        output.contains("UserPromptSubmitted")
            || output.contains("ModelCallStarted")
            || output.contains("TaskStateChanged")
            || output.contains("AssistantDelta")
            || output.contains("AssistantTurnCompleted")
    );
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_approval_safety_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let inspected =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;
    assert!(
        inspected.contains("operator_explanation: Legacy approval; raw details are storage-only."),
        "{inspected}"
    );
    assert!(!inspected.contains("echo hello"), "{inspected}");

    let approval_result = zen_agent_cli::run_approve_command_with_remember(
        endpoint.clone(),
        approval_id,
        "ok".to_owned(),
        true,
    )
    .await;
    match approval_result {
        Ok(approved) => assert!(approved.contains("approval_state: APPROVED")),
        Err(error) => assert!(
            error
                .to_string()
                .contains("approval.execution_admission_denied"),
            "{error}"
        ),
    }

    let remembered = zen_agent_cli::run_remembered_approvals_command(endpoint.clone()).await?;
    assert!(remembered.contains("native.shell.run"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_model_switch_smoke() -> Result<()> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-cli-model-switch-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let addr = reserve_local_addr().await?;
    write_provider_switch_profile(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let endpoint = profile_endpoint(&layout)?;

    let models = zen_agent_cli::run_models_command(endpoint.clone()).await?;
    assert!(models.contains("model: stub"));
    assert!(models.contains("model: stub-alt"));

    let switched =
        zen_agent_cli::run_switch_model_command(endpoint.clone(), "stub-alt".to_owned()).await?;
    assert!(switched.contains("active_model: stub-alt"));
    assert!(switched.contains("tool_calls_state: unsupported"));
    assert!(switched.contains("tool_calls_unsupported_reason: model_unsupported"));

    let status = zen_agent_cli::run_provider_status_command(endpoint).await?;
    assert!(status.contains("provider: stub"));
    assert!(status.contains("active_model: stub-alt"));
    assert!(status.contains("tool_calls_state: unsupported"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_switch_model_surfaces_unconfigured_model_as_provider_profile_error() -> Result<()> {
    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-cli-invalid-model-switch-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let addr = reserve_local_addr().await?;
    write_provider_switch_profile(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let endpoint = profile_endpoint(&layout)?;

    let error = zen_agent_cli::run_switch_model_command(endpoint, "not-configured".to_owned())
        .await
        .expect_err("unconfigured model switch should fail");
    let rendered = zen_agent_cli::format_operator_error(&error.to_string());

    assert!(rendered.contains("category: provider/profile"));
    assert!(rendered.contains("requested model is not configured"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn cli_formats_streaming_runtime_events_with_cursor_metadata() {
    let event = zen_agent_cli::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "AssistantDelta".to_owned(),
        payload_json:
            r#"{"task_id":"task-1","delta_text":"hello","delta_index":0,"is_final_delta":false}"#
                .to_owned(),
        recorded_at: "2026-05-06T00:00:00Z".to_owned(),
        requested_after_sequence_no: 3,
        latest_sequence_no: 9,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };

    let line = zen_agent_cli::format_runtime_event_line(&event);

    assert!(line.contains("7/9"));
    assert!(line.contains("LIVE"));
    assert!(line.contains("AssistantDelta"));
    assert!(line.contains("hello"));
}

#[test]
fn cli_model_reliability_projection_is_semantic_and_redacted() {
    let retry = zen_agent_cli::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 1,
        event_type: "ModelRetryScheduled".to_owned(),
        payload_json: serde_json::json!({
            "next_attempt_no": 2,
            "delay_ms": 1000,
            "remaining_total_attempts": 2,
            "raw_error": "Bearer secret"
        })
        .to_string(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 2,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };
    let progress = zen_agent_cli::format_runtime_event_line(&retry);
    assert!(progress.contains("retry 2/3 in 1000ms"));
    assert!(!progress.contains("Bearer secret"));

    let mut failed = retry;
    failed.sequence_no = 2;
    failed.event_type = "AssistantTurnFailed".to_owned();
    failed.payload_json = serde_json::json!({
        "category": "timeout",
        "display_message": "https://provider.internal Bearer secret",
        "partial_output_preserved": false,
        "recovery_path": "retry_exhausted"
    })
    .to_string();
    let terminal = zen_agent_cli::model_terminal_output(&failed).expect("terminal output");
    assert_eq!(terminal.category, "timeout");
    assert_eq!(terminal.message, "model request timed out");
    let json = zen_agent_cli::json_output::terminal_value(&terminal);
    assert_eq!(json["category"], "timeout");
    assert!(!json.to_string().contains("provider.internal"));
    assert!(!json.to_string().contains("Bearer secret"));
}

#[test]
fn cli_formats_streaming_provider_evidence_in_diagnostics() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_thinking_delta_count: Some(2),
        latest_thinking_event_summary: Some("thinking_deltas=2 latest_delta_index=1".to_owned()),
        latest_provider_usage_summary: Some(
            "cost-test/stream-model input=11 output=7 total=18".to_owned(),
        ),
        latest_provider_cost_summary: Some(
            "cost-test/stream-model state=cost_unknown currency=unknown total_microunits=unknown reason=provider_cost_catalog_unavailable"
                .to_owned(),
        ),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("streaming_evidence:"));
    assert!(rendered.contains("thinking_count=2"));
    assert!(rendered.contains("thinking_deltas=2 latest_delta_index=1"));
    assert!(rendered.contains("input=11 output=7 total=18"));
    assert!(rendered.contains("state=cost_unknown"));
}

#[test]
fn cli_formats_terminal_watch_cursor_marker() {
    let event = zen_agent_cli::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "WatchCursorOutOfRange".to_owned(),
        payload_json: r#"{"requested_after_sequence_no":9,"latest_sequence_no":4,"reason":"requested cursor is beyond latest session runtime event"}"#.to_owned(),
        recorded_at: "2026-05-08T00:00:00Z".to_owned(),
        requested_after_sequence_no: 9,
        latest_sequence_no: 4,
        replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
        stream_terminal: true,
    };

    let line = zen_agent_cli::format_runtime_event_line(&event);

    assert!(line.contains("4/4"));
    assert!(line.contains("CURSOR_OUT_OF_RANGE"));
    assert!(line.contains("terminal"));
    assert!(line.contains("WatchCursorOutOfRange"));
    assert!(line.contains("requested cursor is beyond latest"));
}

#[test]
fn cli_formats_control_plane_errors_with_operator_category() {
    let provider =
        zen_agent_cli::format_operator_error("missing api key env value for OPENAI_API_KEY");
    assert!(provider.contains("category: provider/profile"));
    assert!(provider.contains("OPENAI_API_KEY"));

    let approval = zen_agent_cli::format_operator_error("approval request already resolved");
    assert!(approval.contains("category: approval"));

    let context = zen_agent_cli::format_operator_error("context pressure exceeded");
    assert!(context.contains("category: context"));

    let tool = zen_agent_cli::format_operator_error(
        "RPC failed (Internal error): unknown_or_invisible_tool: `native` is not a visible tool",
    );
    assert!(tool.contains("category: tool"));
    assert!(!tool.contains("category: unknown"));
}

#[test]
fn format_operator_error_maps_turn_busy() {
    let rendered =
        zen_agent_cli::format_operator_error("RPC failed (Internal error): prompt.turn_busy");
    assert!(rendered.contains("category: turn"), "{rendered}");
    assert!(rendered.contains("prompt.turn_busy"), "{rendered}");
    assert!(rendered.contains("zen interrupt-session"), "{rendered}");
}

#[test]
fn format_approval_output_includes_next_pending_when_waiting() {
    let snapshot = zen_agent_cli::client::ApprovalResponseSnapshot {
        approval_request_id: "a1".into(),
        approval_state: "APPROVED".into(),
        task_id: "t1".into(),
        task_lifecycle_state: "WAITING_APPROVAL".into(),
        session_id: "s1".into(),
        turn_id: "u1".into(),
        tool_call_id: "c1".into(),
        request_id: "r1".into(),
        effective_scope: zen_agent_cli::client::ApprovalScopeSnapshot::Once,
    };
    let out = zen_agent_cli::format_approval_command_output(
        &snapshot,
        Some(("a2", Some("where pandoc"))),
    );
    assert!(out.contains("approval_request_id: a1"), "{out}");
    assert!(out.contains("task_id: t1"), "{out}");
    assert!(out.contains("next_approval_request_id: a2"), "{out}");
    assert!(out.contains("next_command: where pandoc"), "{out}");
    assert!(out.contains("task_id is not an approval id"), "{out}");
}

#[test]
fn cli_status_formats_m3_context_memory_recovery_diagnostics() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_context_pressure_state: Some("WARN".to_owned()),
        latest_context_used_units: Some(7200),
        latest_context_max_units: Some(8000),
        memory_recall_state: Some("OK".to_owned()),
        memory_recall_count: Some(3),
        latest_memory_recall_summary: Some(
            "limit=12,char_budget=4096,rendered_chars=42,results=1,memory=memory-1,scope=USER,score=5,reason=content_term_match,terms=concise"
                .to_owned(),
        ),
        memory_recall_citations: vec![zen_agent_cli::client::MemoryRecallCitationSnapshot {
            memory_id: "memory-1".to_owned(),
            scope: "USER".to_owned(),
            score: 5,
            reason: "content_term_match".to_owned(),
            matched_terms: vec!["concise".to_owned()],
            title: "Output preference".to_owned(),
            updated_at: "2026-06-07T00:00:00Z".to_owned(),
            degraded_reason: None,
        }],
        memory_recall_adapter_path: Some("fts".to_owned()),
        memory_recall_candidate_count: Some(4),
        memory_recall_scored_count: Some(3),
        memory_recall_post_min_score_count: Some(2),
        memory_recall_selected_count: Some(1),
        memory_recall_zero_match_bucket: None,
        memory_recall_degraded_reason: None,
        memory_write_state: Some("DEGRADED".to_owned()),
        recovery_projection_state: Some("PERSISTED".to_owned()),
        latest_compression_summary: Some("threshold_exceeded through=17".to_owned()),
        latest_recovery_path: Some(
            "latest_recovery_path: projection=PERSISTED memory_recall=OK".to_owned(),
        ),
        latest_replay_rebuild_source: Some(
            "latest_replay_rebuild_source: projection=PERSISTED".to_owned(),
        ),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("context: WARN 7200/8000"));
    assert!(rendered.contains("memory recall: OK 3"));
    assert!(rendered.contains("memory recall summary: limit=12"));
    assert!(rendered.contains(
        "memory recall citations: memory-1 scope=USER score=5 reason=content_term_match terms=concise title=Output preference"
    ));
    assert!(rendered.contains(
        "memory recall diagnostics: path=fts candidates=4 scored=3 post_min_score=2 selected=1"
    ));
    assert!(rendered.contains("memory write: DEGRADED"));
    assert!(rendered.contains("recovery: PERSISTED"));
    assert!(rendered.contains("latest_recovery_path: projection=PERSISTED memory_recall=OK"));
    assert!(rendered.contains("latest_replay_rebuild_source: projection=PERSISTED"));
}

#[test]
fn cli_session_diagnostics_renders_v0_10_3_effective_units() {
    let raw_prompt_sentinel = "v0.10.3 m4 raw prompt should not render";
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        context_effective_units_before: Some(7200),
        context_effective_units_after: Some(4100),
        reduction_apply_mode: Some("ProjectionReload".to_owned()),
        reduction_apply_degraded_reason: Some("none".to_owned()),
        latest_tool_message: raw_prompt_sentinel.to_owned(),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("context_effective_units before=7200 after=4100"));
    assert!(rendered.contains("apply=ProjectionReload"));
    assert!(rendered.contains("degraded=none"));
    assert!(!rendered.contains(raw_prompt_sentinel));
}

#[test]
fn cli_diagnostics_formats_compression_retry_surface() {
    let rendered =
        zen_agent_cli::format_diagnostics(&zen_agent_cli::client::SessionDiagnosticsSnapshot {
            latest_checkpoint_layer: Some("microcompact".to_owned()),
            latest_checkpoint_gap: Some(3),
            latest_retry_state: Some("succeeded".to_owned()),
            ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
        });

    assert!(rendered.contains("compression:"));
    assert!(rendered.contains("checkpoint=microcompact"));
    assert!(rendered.contains("gap=3"));
    assert!(rendered.contains("retry=succeeded"));
}

#[test]
fn cli_diagnostics_formats_llm_compaction_operator_surface() {
    let rendered =
        zen_agent_cli::format_diagnostics(&zen_agent_cli::client::SessionDiagnosticsSnapshot {
            latest_checkpoint_id: Some("checkpoint-1".to_owned()),
            latest_checkpoint_layer: Some("microcompact".to_owned()),
            latest_checkpoint_source_sequence_start: Some(10),
            latest_checkpoint_source_sequence_end: Some(42),
            llm_compaction_active_mode: Some("llm_assisted".to_owned()),
            llm_compaction_breaker_state: Some("closed".to_owned()),
            latest_llm_compaction_attempt_layer: Some("microcompact".to_owned()),
            latest_llm_compaction_attempt_state: Some("succeeded".to_owned()),
            latest_llm_compaction_fallback_reason: Some("deterministic".to_owned()),
            ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
        });

    assert!(rendered.contains("compression:"));
    assert!(rendered.contains("source=10..42"));
    assert!(rendered.contains("llm_mode=llm_assisted"));
    assert!(rendered.contains("breaker=closed"));
    assert!(rendered.contains("llm_attempt=succeeded:microcompact"));
    assert!(rendered.contains("fallback=deterministic"));
}

#[test]
fn cli_status_formats_m4_tool_diagnostics() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        tool_diagnostics: Some(zen_agent_cli::client::ToolDiagnosticsSnapshot {
            registered_tool_count: 8,
            visible_tool_count: 8,
            conflict_count: 0,
            toolsets: vec![
                "core".to_owned(),
                "filesystem".to_owned(),
                "legacy".to_owned(),
                "shell".to_owned(),
            ],
            tools: vec![zen_agent_cli::client::ToolDiagnosticsEntrySnapshot {
                name: "native.fs.read".to_owned(),
                description: "Read file".to_owned(),
                source: "static_builtin".to_owned(),
                category: "filesystem".to_owned(),
                scope: "model_visible".to_owned(),
                permission_level: "read".to_owned(),
                toolset: "filesystem".to_owned(),
                required_sandbox_capabilities: vec!["workspace_read".to_owned()],
                requires_approval_hint: false,
                availability: "available".to_owned(),
                is_high_frequency: true,
                max_result_bytes: Some(16_384),
                default_compaction_rule: "builtin_default".to_owned(),
                concurrency_safe: true,
                model_visible: true,
                visibility_reason_code: "VISIBLE".to_owned(),
                visibility_reason: "tool is model-visible".to_owned(),
            }],
            conflicts: vec![],
            executable_sources: vec![zen_agent_cli::client::ExecutableSourceDiagnosticsSnapshot {
                source_kind: "plugin.local".to_owned(),
                source_id: "plugin.local.echo".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Echo Plugin".to_owned(),
                enabled: true,
                state: "catalog_visible".to_owned(),
                reason_code: "executable_source.catalog.visible".to_owned(),
                trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                normalized_tool_names: vec!["plugin.echo.run".to_owned()],
                required_env_names: vec!["ECHO_TOKEN".to_owned()],
                required_config_keys: vec!["echo.endpoint".to_owned()],
                conflict_tool_names: vec![],
                conflict_source_names: vec![],
                next_action: None,
                lifecycle_state: "catalog_visible".to_owned(),
                latest_lifecycle_reason_code: String::new(),
                latest_lifecycle_reason: String::new(),
                recoverable: false,
                rollback_posture: "none".to_owned(),
                latest_runtime_kind: "node".to_owned(),
                latest_runtime_source: "managed_cache".to_owned(),
                latest_runtime_state: "ready".to_owned(),
                latest_runtime_version: "20.11.1".to_owned(),
                latest_runtime_path_label: "runtime://plugin.local.echo/node".to_owned(),
                latest_runtime_reason_code: "runtime.resolution.ready".to_owned(),
            }],
            mcp_runtime: Some(zen_agent_cli::client::McpRuntimeDiagnosticsSnapshot {
                configured_server_count: 1,
                active_connection_count: 1,
                degraded_connection_count: 0,
                conflict_count: 0,
                servers: vec![zen_agent_cli::client::McpServerDiagnosticsSnapshot {
                    server_id: "docs".to_owned(),
                    transport: "http".to_owned(),
                    endpoint_summary: "https://mcp.example.test".to_owned(),
                    network_egress_posture: "allowed".to_owned(),
                    tls_policy: "required".to_owned(),
                    connection_state: "catalog_visible".to_owned(),
                    catalog_state: "catalog_visible".to_owned(),
                    trust_state: "trusted".to_owned(),
                    read_only: true,
                    tool_count: 1,
                    resource_count: 0,
                    conflict_owners: vec![],
                    reason_code: "mcp.catalog.conflict".to_owned(),
                    degraded_reason: String::new(),
                    latest_check_reason_code: String::new(),
                    latest_check_message: String::new(),
                    latest_check_checked_at: String::new(),
                    latest_check_transport: "http".to_owned(),
                    latest_check_network_egress_posture: "allowed".to_owned(),
                    latest_check_tls_policy: "required".to_owned(),
                    latest_runtime_kind: String::new(),
                    latest_runtime_source: String::new(),
                    latest_runtime_state: String::new(),
                    latest_runtime_version: String::new(),
                    latest_runtime_path_label: String::new(),
                    latest_runtime_reason_code: String::new(),
                }],
                latest_resource_read: None,
                latest_tool_invoke: Some(zen_agent_cli::client::McpToolInvokeOutcomeSnapshot {
                    server_id: "docs".to_owned(),
                    transport: "http".to_owned(),
                    normalized_tool_name: "mcp.docs.search_docs".to_owned(),
                    raw_tool_name: "search_docs".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    original_bytes: 128,
                    returned_bytes: 128,
                    truncated: false,
                    reason_code: "mcp.tool.invoke_succeeded".to_owned(),
                    truncation_reason_code: "mcp.output.truncated".to_owned(),
                }),
            }),
        }),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("tools: registered=8 visible=8 conflicts=0"));
    assert!(rendered.contains("toolsets: core, filesystem, legacy, shell"));
    assert!(rendered.contains("native.fs.read"));
    assert!(rendered.contains("permission=read"));
    assert!(rendered.contains("visibility=VISIBLE"));
    assert!(rendered.contains("mcp: servers=1 active=1 degraded=0 conflicts=0"));
    assert!(rendered.contains("mcp.server docs transport=http"));
    assert!(rendered.contains("state=catalog_visible"));
    assert!(rendered.contains("transport=http"));
    assert!(rendered.contains("endpoint=https://mcp.example.test"));
    assert!(rendered.contains("network=allowed"));
    assert!(rendered.contains("tls=required"));
    assert!(rendered.contains("catalog=catalog_visible"));
    assert!(rendered.contains("trust=trusted"));
    assert!(rendered.contains("read_only=true"));
    assert!(rendered.contains("reason=mcp.catalog.conflict"));
    assert!(rendered.contains("mcp.latest_tool_invoke mcp.docs.search_docs"));
    assert!(rendered.contains("transport=http"));
    assert!(rendered.contains("raw=search_docs"));
    assert!(rendered.contains("outcome=SUCCEEDED"));
    assert!(rendered.contains("original=128"));
    assert!(rendered.contains("truncation=mcp.output.truncated"));
    assert!(rendered.contains("executable_sources:"));
    assert!(rendered.contains("plugin.local.echo"));
    assert!(rendered.contains("plugin.echo.run"));
    assert!(rendered.contains("catalog_visible"));
    assert!(rendered.contains("trust.plugin.local.echo"));
    assert!(rendered.contains("local_process"));
    assert!(rendered.contains("ECHO_TOKEN"));
    assert!(rendered.contains("runtime=kind=node source=managed_cache state=ready version=20.11.1"));
    assert!(rendered.contains("path_label=runtime://plugin.local.echo/node"));
    assert!(!rendered.contains("SECRET_VALUE"));
}

#[test]
fn cli_renders_local_ecosystem_diagnostics() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        local_ecosystem: Some(zen_agent_cli::client::LocalEcosystemSnapshot {
            ecosystem_ready: false,
            source_count: 1,
            visible_tool_count: 0,
            hidden_tool_count: 1,
            side_effects: "none".to_owned(),
            next_actions: vec!["review trust policy".to_owned()],
            sources: vec![zen_agent_cli::client::EcosystemSourceSnapshot {
                source_id: "mcp.docs".to_owned(),
                display_name: "Docs MCP".to_owned(),
                source_kind: "mcp.stdio".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "ecosystem.source.trust.blocked".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);
    assert!(rendered.contains("ecosystem: sources=1 visible=0 hidden=1"));
    assert!(rendered.contains("side_effects=none"));
    assert!(rendered.contains("mcp.docs"));
    assert!(rendered.contains("ecosystem.source.trust.blocked"));
}

#[test]
fn cli_formats_channel_list_and_delivery_attempts() {
    let channels = vec![zen_agent_cli::client::ChannelSnapshot {
        adapter_id: "feishu.default".to_owned(),
        kind: "FEISHU".to_owned(),
        state: "ENABLED".to_owned(),
        risk_class: "TEAM_COLLABORATION".to_owned(),
        capabilities: vec!["INBOUND_TEXT".to_owned(), "OUTBOUND_TEXT".to_owned()],
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];
    let output = zen_agent_cli::format_channels(&channels);
    assert!(output.contains("feishu.default"));
    assert!(output.contains("ENABLED"));

    let attempts = vec![zen_agent_cli::client::ChannelDeliveryAttemptSnapshot {
        delivery_attempt_id: "attempt-1".to_owned(),
        egress_event_id: "egress-1".to_owned(),
        state: "QUEUED".to_owned(),
        details: "".to_owned(),
        retry_count: 0,
        max_attempts: 3,
        next_attempt_at: String::new(),
        last_error: String::new(),
        terminal_reason: String::new(),
        adapter_payload_hash: String::new(),
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];
    assert!(zen_agent_cli::format_channel_delivery_attempts(&attempts).contains("QUEUED"));
}

#[test]
fn cli_formats_channel_delivery_retry_diagnostics() {
    let attempts = vec![zen_agent_cli::client::ChannelDeliveryAttemptSnapshot {
        delivery_attempt_id: "attempt-1".to_owned(),
        egress_event_id: "egress-1".to_owned(),
        state: "DEGRADED".to_owned(),
        details: "".to_owned(),
        retry_count: 3,
        max_attempts: 3,
        next_attempt_at: String::new(),
        last_error: "render failed: simulated adapter failure".to_owned(),
        terminal_reason: "retry exhausted after 3 attempts".to_owned(),
        adapter_payload_hash: String::new(),
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];
    let rendered = zen_agent_cli::format_channel_delivery_attempts(&attempts);
    assert!(rendered.contains("DEGRADED"));
    assert!(rendered.contains("retry_count: 3/3"));
    assert!(rendered.contains("terminal_reason"));
}

#[test]
fn cli_formats_channel_bindings_and_ingress_diagnostics() {
    let bindings = zen_agent_cli::client::ChannelBindingsSnapshot {
        identity_bindings: vec![zen_agent_cli::client::ChannelIdentityBindingSnapshot {
            identity_binding_id: "identity-binding-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "user-1".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            state: "REVIEW_NEEDED".to_owned(),
        }],
        thread_bindings: vec![zen_agent_cli::client::ChannelThreadBindingSnapshot {
            thread_binding_id: "thread-binding-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            session_id: String::new(),
            state: "REVIEW_NEEDED".to_owned(),
        }],
    };
    assert!(zen_agent_cli::format_channel_bindings(&bindings).contains("REVIEW_NEEDED"));

    let diagnostics = vec![zen_agent_cli::client::ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: "diag-1".to_owned(),
        adapter_id: "feishu.default".to_owned(),
        external_message_id: "msg-1".to_owned(),
        external_thread_id: "thread-1".to_owned(),
        external_user_id: "user-1".to_owned(),
        binding_state: "REVIEW_NEEDED".to_owned(),
        duplicate_reason: String::new(),
        out_of_order_reason: String::new(),
        attachment_skipped_reason: "unsupported attachment: image/png".to_owned(),
        payload_hash: "hash-1".to_owned(),
        cursor: "cursor-1".to_owned(),
        received_at: "2026-05-14T00:00:00Z".to_owned(),
        normalized_at: "2026-05-14T00:00:01Z".to_owned(),
        binding_decision_id: "decision-1".to_owned(),
    }];
    assert!(zen_agent_cli::format_channel_ingress_diagnostics(&diagnostics).contains("msg-1"));
}

#[test]
fn cli_formats_stewardship_goals_followups_and_triggers() {
    let goals = vec![zen_agent_cli::client::StewardshipGoalSnapshot {
        goal_id: "goal-1".to_owned(),
        title: "Track reply".to_owned(),
        state: "ACTIVE".to_owned(),
        success_criteria: "Draft after reply.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
    }];
    assert!(zen_agent_cli::format_stewardship_goals(&goals).contains("Track reply"));

    let follow_ups = vec![zen_agent_cli::client::FollowUpTaskSnapshot {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        session_id: "session-1".to_owned(),
        action_summary: "Prepare draft".to_owned(),
        state: "READY".to_owned(),
        ready_reason: "TIME trigger fired".to_owned(),
        cancel_reason: String::new(),
    }];
    assert!(zen_agent_cli::format_follow_ups(&follow_ups).contains("READY"));

    let rendered = zen_agent_cli::format_schedule_intent_line(
        &zen_agent_cli::client::ScheduleIntentSnapshot {
            schedule_intent_id: "sched-1".to_owned(),
            workspace_id: "default".to_owned(),
            goal_id: "goal-1".to_owned(),
            action_summary: "daily report".to_owned(),
            recurrence_summary: "DAILY 09:00".to_owned(),
            timezone: "UTC".to_owned(),
            next_due_at: "2026-05-18T09:00:00Z".to_owned(),
            state: "PENDING_REVIEW".to_owned(),
            review_state: "PENDING_REVIEW".to_owned(),
            required_autonomy_level: "DRAFT_ONLY".to_owned(),
            watch_trigger_created: false,
            ..Default::default()
        },
    );
    assert!(rendered.contains("sched-1"));
    assert!(rendered.contains("DAILY 09:00"));
    assert!(rendered.contains("next_due=2026-05-18T09:00:00Z"));
    assert!(rendered.contains("review=PENDING_REVIEW"));
    assert!(rendered.contains("watch_trigger_created=false"));
}

#[test]
fn cli_formats_schedule_preview_surface() {
    let preview = zen_agent_cli::client::ScheduleRunPreviewSnapshot {
        schedule_intent_id: "sched-1".to_owned(),
        watch_trigger_id: "trigger-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        action_summary: "daily report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: "2026-05-18T09:00:00Z".to_owned(),
        upcoming_due_at: vec![
            "2026-05-18T09:00:00Z".to_owned(),
            "2026-05-19T09:00:00Z".to_owned(),
            "2026-05-20T09:00:00Z".to_owned(),
        ],
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: String::new(),
        missed_run_policy: "RUN_LATEST_ONLY".to_owned(),
        missed_run_outcome: "no missed run".to_owned(),
        retry_policy: "DEGRADE_AFTER_LIMIT".to_owned(),
        retry_posture: "no retry scheduled in preview".to_owned(),
        reason_code: "schedule.preview.ready".to_owned(),
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        side_effects: "none".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };

    let rendered = zen_agent_cli::format_schedule_preview(&preview);
    assert!(rendered.contains("schedule_intent_id: sched-1"));
    assert!(rendered.contains("next_due_at: 2026-05-18T09:00:00Z"));
    assert!(rendered.contains("missed_run_policy: RUN_LATEST_ONLY"));
    assert!(rendered.contains("retry_policy: DEGRADE_AFTER_LIMIT"));
    assert!(rendered.contains("reason_code: schedule.preview.ready"));
    assert!(rendered.contains("side_effects: none"));
    assert!(rendered.contains("redaction_marker: names_only"));
}

#[test]
fn cli_formats_memory_evidence_snapshots() {
    let chunks = vec![zen_agent_cli::client::MemoryEvidenceSnapshot {
        chunk_id: "mev:test".to_owned(),
        workspace_id: "default".to_owned(),
        normalized_content: "bounded projection about hello".to_owned(),
        chunk_index: 0,
        score: 80,
        lifecycle_state: "ADMITTED".to_owned(),
        review_state: "ACCEPTED".to_owned(),
        provenance: zen_agent_cli::client::MemoryEvidenceProvenanceSnapshot {
            source_kind: "TOOL_OUTPUT_PROJECTION".to_owned(),
            source_identity: "tool-output:call-1".to_owned(),
            source_session_id: "session-1".to_owned(),
            source_task_id: "task-1".to_owned(),
            source_goal_id: String::new(),
        },
    }];
    let rendered = zen_agent_cli::format_memory_evidence(&chunks);
    assert!(rendered.contains("mev:test"));
    assert!(rendered.contains("TOOL_OUTPUT_PROJECTION"));
    assert!(rendered.contains("bounded projection"));
}

#[test]
fn cli_formats_autonomy_delegations_and_audit_events() {
    let scopes = vec![zen_agent_cli::client::DelegationScopeSnapshot {
        delegation_scope_id: "scope-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
        allowed_tools: vec!["stub.safe_tool".to_owned()],
        allowed_channels: vec!["email".to_owned()],
        state: "ACTIVE".to_owned(),
        grant_reason: "operator grant".to_owned(),
        revoke_reason: String::new(),
    }];
    assert!(zen_agent_cli::format_delegation_scopes(&scopes).contains("DRAFT_RESPONSE"));

    let audits = vec![zen_agent_cli::client::AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        workspace_id: "workspace-a".to_owned(),
        event_kind: "DECISION_RECORDED".to_owned(),
        delegation_scope_id: String::new(),
        decision_kind: "ALLOWED".to_owned(),
        action_kind: "DRAFT_RESPONSE".to_owned(),
        reason: "scope matched".to_owned(),
        evidence: "goal=goal-1".to_owned(),
    }];
    assert!(zen_agent_cli::format_autonomy_audit_events(&audits).contains("DECISION_RECORDED"));
    assert!(zen_agent_cli::format_autonomy_audit_events(&audits).contains("workspace-a"));
}

#[test]
fn cli_formats_autonomy_audit_workspace_and_trigger_fire_reason() {
    let audit = vec![zen_agent_cli::client::AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        workspace_id: "workspace-a".to_owned(),
        event_kind: "ACTION_BLOCKED".to_owned(),
        delegation_scope_id: String::new(),
        decision_kind: "BLOCKED".to_owned(),
        action_kind: "CHANNEL_SEND".to_owned(),
        reason: "no active matching delegation scope".to_owned(),
        evidence: "workspace=workspace-a; channel=email.default".to_owned(),
    }];
    let rendered = zen_agent_cli::format_autonomy_audit_events(&audit);
    assert!(rendered.contains("workspace-a"));
    assert!(rendered.contains("ACTION_BLOCKED"));

    let triggers = vec![zen_agent_cli::client::WatchTriggerSnapshot {
        watch_trigger_id: "trigger-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        follow_up_task_id: "follow-up-1".to_owned(),
        kind: "CHANNEL_MESSAGE".to_owned(),
        state: "FIRED".to_owned(),
        due_at: String::new(),
        channel_adapter_id: "email.default".to_owned(),
        external_thread_id: "subject:renewal".to_owned(),
        task_id: String::new(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        next_due_at: "2026-05-18T09:00:00Z".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        run_count: 1,
        fire_reason: "CHANNEL_MESSAGE trigger fired: message=mail-1".to_owned(),
        cancel_reason: String::new(),
        ..Default::default()
    }];
    let rendered = zen_agent_cli::format_watch_triggers(&triggers);
    assert!(rendered.contains("CHANNEL_MESSAGE"));
    assert!(rendered.contains("FIRED"));
    assert!(rendered.contains("mail-1"));
    assert!(rendered.contains("email.default"));
    assert!(rendered.contains("recurrence: DAILY 09:00"));
    assert!(rendered.contains("gate: NORMAL"));
}

#[test]
fn cli_formats_scheduled_automation_runs_and_tick_result() {
    let run = zen_agent_cli::client::ScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: "run-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        watch_trigger_id: "trigger-1".to_owned(),
        dedupe_key: "WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
        graph_evidence_pointer: "SCHEDULED_GRAPH_HANDOFF:WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
        kind: "OBSERVE_ONLY".to_owned(),
        state: "OBSERVED".to_owned(),
        autonomy_decision_kind: "OBSERVE_ONLY".to_owned(),
        ..Default::default()
    };
    let tick = zen_agent_cli::client::ScheduledAutomationTickResult {
        inspected_count: 1,
        observed_count: 1,
        ..Default::default()
    };

    let runs = zen_agent_cli::format_scheduled_automation_runs(&[run]);
    let result = zen_agent_cli::format_scheduled_automation_tick_result(&tick);

    assert!(runs.contains("scheduled_automation_run_id: run-1"));
    assert!(runs.contains("state: OBSERVED"));
    assert!(runs.contains("autonomy_decision_kind: OBSERVE_ONLY"));
    assert!(runs.contains("graph_evidence_pointer: SCHEDULED_GRAPH_HANDOFF:"));
    assert!(result.contains("inspected_count: 1"));
    assert!(result.contains("observed_count: 1"));
}

#[test]
fn cli_diagnostics_formats_latest_tool_outcome_contract() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_tool_name: "native.fs.write".to_owned(),
        latest_tool_outcome: "FAILED".to_owned(),
        latest_tool_contract_kind: "tool_failed".to_owned(),
        latest_tool_not_executed: false,
        latest_tool_message: "tool execution failed".to_owned(),
        latest_failure_chain: Some(
            "latest_failure_chain: latest tool: native.fs.write outcome=FAILED contract=tool_failed"
                .to_owned(),
        ),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("latest tool: native.fs.write FAILED"));
    assert!(rendered.contains("contract=tool_failed"));
    assert!(rendered.contains("not_executed=false"));
    assert!(rendered.contains(
        "latest_failure_chain: latest tool: native.fs.write outcome=FAILED contract=tool_failed"
    ));
}

#[test]
fn cli_formats_profile_facts_with_confidence_and_source_count() {
    let rendered =
        zen_agent_cli::format_profile_facts(&[zen_agent_cli::client::ProfileFactSnapshot {
            profile_fact_id: "profile-1".to_owned(),
            profile_key: "preference.output.concise_plans".to_owned(),
            workspace_id: None,
            kind: "PREFERENCE".to_owned(),
            scope: "USER".to_owned(),
            state: "ACTIVE".to_owned(),
            value: "Prefer concise implementation plans.".to_owned(),
            explanation: "Derived from repeated concise plan requests.".to_owned(),
            confidence: 75,
            stable_evidence_count: 2,
            source_experience_ids: vec!["experience-1".to_owned(), "experience-2".to_owned()],
            disabled_reason: None,
        }]);

    assert!(rendered.contains("profile_key: preference.output.concise_plans"));
    assert!(rendered.contains("state: ACTIVE"));
    assert!(rendered.contains("confidence: 75"));
    assert!(rendered.contains("source_count: 2"));
}

#[test]
fn cli_formats_profile_explanation_with_source_experience_ids() {
    let rendered = zen_agent_cli::format_profile_explanation(
        "profile-1",
        "Derived from repeated concise plan requests.",
        &["experience-1".to_owned(), "experience-2".to_owned()],
    );

    assert!(rendered.contains("profile_fact_id: profile-1"));
    assert!(rendered.contains("explanation: Derived from repeated concise plan requests."));
    assert!(rendered.contains("source_experience_ids: experience-1,experience-2"));
}

#[test]
fn cli_renders_skill_candidate_review_queue() {
    let rendered = zen_agent_cli::format_skill_candidate_list(&[
        zen_agent_cli::client::SkillCandidateSnapshot {
            skill_candidate_id: "candidate-1".to_owned(),
            dedupe_key: "skill-candidate:task_pattern:concise-plan-validation:LOW".to_owned(),
            title: "Concise implementation planning workflow".to_owned(),
            rationale: "Repeated successful tasks asked for concise plans.".to_owned(),
            proposed_blocks: vec![zen_agent_cli::client::SkillCandidateContentBlockSnapshot {
                title: "Workflow".to_owned(),
                content: "Prefer concise plans with focused validation.".to_owned(),
            }],
            source_links: vec![zen_agent_cli::client::SkillCandidateSourceSnapshot {
                source_kind: "EXPERIENCE_RECORD".to_owned(),
                source_id: "experience-1".to_owned(),
            }],
            risk_label: "LOW".to_owned(),
            state: "NEEDS_REVIEW".to_owned(),
            confidence: 75,
            review_decision: None,
        },
    ]);

    assert!(rendered.contains("candidate-1"));
    assert!(rendered.contains("NEEDS_REVIEW"));
    assert!(rendered.contains("LOW"));
    assert!(rendered.contains("source_count: 1"));
}

#[test]
fn cli_renders_learning_intent_review_queue() {
    let rendered =
        zen_agent_cli::format_learning_intents(&[zen_agent_cli::client::LearningIntentSnapshot {
            learning_intent_id: "intent-1".to_owned(),
            workspace_id: "default".to_owned(),
            kind: "PROFILE_FACT_UPDATE".to_owned(),
            proposed_content: "Prefer concise implementation plans.".to_owned(),
            confidence: 88,
            risk_label: "LOW".to_owned(),
            dedupe_key: "profile:preference.output.concise_plans".to_owned(),
            review_state: "PENDING_REVIEW".to_owned(),
            source_session_id: "session-1".to_owned(),
            source_task_id: "task-1".to_owned(),
            source_goal_id: String::new(),
            source_links: vec![zen_agent_cli::client::LearningIntentSourceSnapshot {
                source_kind: "TASK".to_owned(),
                source_id: "task-1".to_owned(),
            }],
            route_result: None,
        }]);

    assert!(rendered.contains("learning_intent_id: intent-1"));
    assert!(rendered.contains("kind: PROFILE_FACT_UPDATE"));
    assert!(rendered.contains("review_state: PENDING_REVIEW"));
    assert!(rendered.contains("risk_label: LOW"));
    assert!(rendered.contains("confidence: 88"));
    assert!(rendered.contains("dedupe_key: profile:preference.output.concise_plans"));
    assert!(rendered.contains("source_task_id: task-1"));
}

#[tokio::test]
async fn cli_learning_intent_commands_list_review_and_route() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id,
        "\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:preference.output.concise_plans; content=Prefer concise implementation plans.",
    )
    .await?;

    let listed = zen_agent_cli::run_learning_intent_list_command(
        endpoint.clone(),
        Some("PENDING_REVIEW".to_owned()),
        20,
    )
    .await?;
    let intent_id = extract_field(&listed, "learning_intent_id");
    assert!(listed.contains("kind: PROFILE_FACT_UPDATE"));
    assert!(listed.contains("review_state: PENDING_REVIEW"));

    let reviewed = zen_agent_cli::run_learning_intent_review_command(
        endpoint.clone(),
        intent_id.clone(),
        "APPROVED".to_owned(),
        "operator:test".to_owned(),
        "approve profile fact".to_owned(),
    )
    .await?;
    assert!(reviewed.contains("review_state: APPROVED"));

    let routed = zen_agent_cli::run_learning_intent_route_command(
        endpoint.clone(),
        intent_id,
        "operator:test".to_owned(),
        "route approved".to_owned(),
    )
    .await?;
    assert!(routed.contains("review_state: ROUTED"));
    assert!(routed.contains("route_target: PROFILE_FACT"));
    assert!(routed.contains("route_status: ROUTED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn cli_renders_skill_lifecycle_registry_entries() {
    let rendered = zen_agent_cli::format_skill_registry_entries(&[
        zen_agent_cli::client::SkillRegistryEntrySnapshot {
            skill_registry_entry_id: "entry-1".to_owned(),
            stable_name: "skill.lifecycle.concise-planning".to_owned(),
            display_name: "Concise planning workflow".to_owned(),
            description: "Prefer concise plans.".to_owned(),
            state: "ACTIVE".to_owned(),
            active_version_id: Some("version-1".to_owned()),
            source_candidate_id: Some("candidate-1".to_owned()),
            versions: vec![zen_agent_cli::client::SkillVersionSnapshot {
                skill_version_id: "version-1".to_owned(),
                version: 1,
                rollout_state: "ACTIVE".to_owned(),
                content_hash: "hash:v1".to_owned(),
                context_titles: vec!["Workflow".to_owned()],
                usage_count: 3,
                successful_usage_count: 2,
                failed_usage_count: 1,
                operator_correction_count: 0,
                latest_outcome: Some("COMPLETED".to_owned()),
                source_candidate_id: Some("candidate-1".to_owned()),
                filesystem_provenance_kind: Some("IMPORTED_PACKAGE".to_owned()),
                filesystem_package_name: Some("skill.planner".to_owned()),
                filesystem_package_version: Some("1.0.0".to_owned()),
                filesystem_package_path: Some("skills/planner".to_owned()),
                filesystem_operator_note: Some("import package".to_owned()),
            }],
        },
    ]);

    assert!(rendered.contains("entry-1"));
    assert!(rendered.contains("skill.lifecycle.concise-planning"));
    assert!(rendered.contains("ACTIVE"));
    assert!(rendered.contains("version_count: 1"));
    assert!(rendered.contains("usage=3"));
    assert!(rendered.contains("filesystem_provenance_kind: IMPORTED_PACKAGE"));
    assert!(rendered.contains("filesystem_package_name: skill.planner"));
}

#[test]
fn cli_renders_skill_package_export_snapshot() {
    let rendered = zen_agent_cli::format_skill_package_export(
        &zen_agent_cli::client::SkillPackageExportSnapshot {
            skill_registry_entry_id: "entry-1".to_owned(),
            skill_version_id: "version-1".to_owned(),
            stable_name: "skill.package.skill.planner".to_owned(),
            package_dir: "exported/planner".to_owned(),
            skill_md_relative_path: "exported/planner/SKILL.md".to_owned(),
            content_hash: "sha256:planner".to_owned(),
            operator_note: "export package".to_owned(),
            overwritten: true,
        },
    );

    assert!(rendered.contains("skill_registry_entry_id: entry-1"));
    assert!(rendered.contains("skill_version_id: version-1"));
    assert!(rendered.contains("package_dir: exported/planner"));
    assert!(rendered.contains("skill_md_relative_path: exported/planner/SKILL.md"));
    assert!(rendered.contains("content_hash: sha256:planner"));
    assert!(rendered.contains("overwritten: true"));
}

#[test]
fn cli_diagnostics_formats_profile_context_state() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        profile_context_state: Some("OK".to_owned()),
        profile_context_count: Some(1),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("profile context: OK 1"));
}

#[test]
fn cli_diagnostics_formats_normalized_provider_error_contract() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_provider_error_category: Some("timeout".to_owned()),
        latest_provider_error_message: Some("provider request timed out".to_owned()),
        latest_provider_error_provider: Some("openai-compatible".to_owned()),
        latest_provider_error_model: Some("qwen2.5-coder".to_owned()),
        latest_provider_error_note: Some(
            "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
        ),
        latest_failure_chain: Some(
            "latest_failure_chain: provider_error: timeout provider=openai-compatible model=qwen2.5-coder note=Retry or increase timeout_secs if the provider is healthy."
                .to_owned(),
        ),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);
    assert!(rendered.contains("provider_error: timeout"));
    assert!(rendered.contains("openai-compatible/qwen2.5-coder"));
    assert!(rendered.contains("timeout_secs"));
    assert!(rendered.contains("latest_failure_chain: provider_error: timeout"));
}

#[test]
fn cli_formats_provider_status_with_normalized_capability_metadata() {
    let rendered =
        zen_agent_cli::format_provider_status(&zen_agent_cli::client::ProviderStatusSnapshot {
            provider: "stub".to_owned(),
            active_model: "stub-alt".to_owned(),
            base_url: None,
            api_key_env: None,
            timeout_secs: 30,
            streaming: true,
            tool_calls: false,
            max_context_units: Some(4_000),
            unsupported_feature_reason: None,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "unsupported".to_owned(),
            tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
            api_format: "stub".to_owned(),
            configured_tool_name_policy: "auto".to_owned(),
            effective_tool_name_policy: "passthrough".to_owned(),
            provider_family: "stub".to_owned(),
            api_version: None,
            runtime_implementation: "taiyi".to_owned(),
            active_route_summary: "anthropic/claude-3-5-sonnet-latest".to_owned(),
            fallback_routes: vec![zen_agent_cli::client::ProviderRouteSummarySnapshot {
                provider: "openai-compatible".to_owned(),
                model: "gpt-4o-mini".to_owned(),
                route_id: "fallback.openai-mini".to_owned(),
                api_format: "openai_compatible".to_owned(),
                streaming_state: "supported".to_owned(),
            }],
            streaming_mode: "stream".to_owned(),
            catalog_validation_state: "not_enforced".to_owned(),
            rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
            latest_provider_check_status: "ready".to_owned(),
            latest_provider_check_reason: "provider.anthropic.check.ready".to_owned(),
            latest_provider_fallback_summary: "none".to_owned(),
            latest_provider_error_category: String::new(),
            latest_provider_error_message: String::new(),
        });

    assert!(rendered.contains("configured_tool_name_policy: auto"));
    assert!(rendered.contains("effective_tool_name_policy: passthrough"));
    assert!(rendered.contains("runtime_implementation: taiyi"));
    assert!(rendered.contains("active_route: anthropic/claude-3-5-sonnet-latest"));
    assert!(rendered.contains("fallback_routes: openai-compatible/gpt-4o-mini"));
    assert!(rendered.contains("streaming_mode: stream"));
    assert!(rendered.contains("catalog_validation_state: not_enforced"));
    assert!(rendered.contains("rollback_hint: set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy"));
    assert!(rendered.contains("latest_provider_check: ready"));
    assert!(rendered.contains("latest_provider_fallback: none"));
    assert!(rendered.contains("latest_provider_error:"));
    assert!(rendered.contains("streaming_state: supported"));
    assert!(rendered.contains("tool_calls_state: unsupported"));
    assert!(rendered.contains("tool_calls_unsupported_reason: model_unsupported"));
}

#[test]
fn cli_provider_status_formats_provider_family_and_api_version() {
    let rendered =
        zen_agent_cli::format_provider_status(&zen_agent_cli::client::ProviderStatusSnapshot {
            provider: "anthropic".to_owned(),
            active_model: "claude-sonnet-4-5".to_owned(),
            base_url: Some("https://api.anthropic.com".to_owned()),
            api_key_env: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
            timeout_secs: 30,
            streaming: false,
            tool_calls: true,
            max_context_units: Some(200_000),
            unsupported_feature_reason: None,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_runtime.streaming_not_enabled".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            api_format: "anthropic_compatible".to_owned(),
            configured_tool_name_policy: "passthrough".to_owned(),
            effective_tool_name_policy: "passthrough".to_owned(),
            provider_family: "anthropic".to_owned(),
            api_version: Some("2023-06-01".to_owned()),
            runtime_implementation: "taiyi".to_owned(),
            active_route_summary: "anthropic/claude-sonnet-4-5".to_owned(),
            fallback_routes: vec![],
            streaming_mode: "complete_fallback".to_owned(),
            catalog_validation_state: "not_enforced".to_owned(),
            rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
            latest_provider_check_status: String::new(),
            latest_provider_check_reason: String::new(),
            latest_provider_fallback_summary: "none".to_owned(),
            latest_provider_error_category: String::new(),
            latest_provider_error_message: String::new(),
        });

    assert!(rendered.contains("provider_family: anthropic"));
    assert!(rendered.contains("api_format: anthropic_compatible"));
    assert!(rendered.contains("api_version: 2023-06-01"));
    assert!(rendered.contains(
        "tool_name_policy_warning: passthrough tool names may be rejected by this provider"
    ));
    assert!(!rendered.contains("sk-ant"));
}

#[test]
fn cli_formats_models_with_normalized_capability_metadata() {
    let rendered =
        zen_agent_cli::format_models(&[zen_agent_cli::client::ModelDescriptorSnapshot {
            model: "stub-alt".to_owned(),
            display_name: "Stub Alt".to_owned(),
            max_context_units: Some(4_000),
            supports_tools: false,
            supports_streaming: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "unsupported".to_owned(),
            tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        }]);

    assert!(rendered.contains("tool_calls_state: unsupported"));
    assert!(rendered.contains("tool_calls_unsupported_reason: model_unsupported"));
}

#[tokio::test]
async fn interrupt_and_resume_commands_roundtrip_session_lifecycle() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let interrupted =
        zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(interrupted.contains("INTERRUPTED"));
    assert!(interrupted.contains("SessionInterrupted"));

    let resumed =
        zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(resumed.contains("IDLE"));
    assert!(resumed.contains("SessionResumed"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_inspect_session_after_resume_preserves_pending_approval_observation() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "approval:deploy prod").await?;

    zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 32).await?;

    assert!(output.contains("state: IDLE"));
    assert!(output.contains("latest_task_state: WAITING_APPROVAL"));
    assert!(output.contains("latest_approval_state: PENDING"));
    assert!(output.contains("SessionInterrupted"));
    assert!(output.contains("SessionResumed"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_cancel_waiting_approval_while_interrupted_converges_after_resume() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id =
        submit_prompt_and_return_task(endpoint.clone(), session_id.clone(), "approval:deploy prod")
            .await?;

    zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    let canceled = zen_agent_cli::run_cancel_task_command(
        endpoint.clone(),
        task_id.clone(),
        "operator canceled while interrupted".to_owned(),
    )
    .await?;
    zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    let inspected =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 32).await?;

    assert!(canceled.contains("state: CANCELED"));
    assert!(canceled.contains("latest_approval_request_state: DENIED"));
    assert!(inspected.contains("state: IDLE"));
    assert!(inspected.contains("latest_task_state: CANCELED"));
    assert!(inspected.contains("latest_approval_state: DENIED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tasks_command_lists_cross_session_task_states() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let first = start_session(endpoint.clone()).await?;
    let second = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), first, "hello world").await?;
    submit_prompt(endpoint.clone(), second, "approval:deploy prod").await?;

    let output = zen_agent_cli::run_tasks_command(endpoint.clone()).await?;

    assert!(output.contains("WAITING_APPROVAL"));
    assert!(output.contains("COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn watch_task_command_prints_task_transition_deltas() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let submitted =
        submit_prompt_and_return_task(endpoint.clone(), session_id, "hello world").await?;

    let output = zen_agent_cli::run_watch_task_command(endpoint.clone(), submitted, 3).await?;

    assert!(output.contains("TaskTransitioned"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn task_command_recovers_background_completion_after_reconnect() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id =
        submit_prompt_and_return_task(endpoint.clone(), session_id, "background:echo hello world")
            .await?;

    let mut output = String::new();
    for _ in 0..20 {
        output = zen_agent_cli::run_task_command(endpoint.clone(), task_id.clone()).await?;
        if output.contains("state: COMPLETED")
            && output.contains("latest_background_job_state: SUCCEEDED")
        {
            break;
        }
        sleep(Duration::from_millis(150)).await;
    }

    assert!(output.contains("state: COMPLETED"));
    assert!(output.contains("latest_background_job_state: SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn prompt_command_applies_selected_skill_and_prints_applied_skills() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    write_default_skill_descriptors(&layout)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let session_id = start_session(profile_endpoint(&layout)?).await?;

    let output = zen_agent_cli::run_prompt_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        "summarize".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;

    assert!(output.contains("skills: skill.safe-execution"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn streaming_prompt_command_prints_service_owned_deltas() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let output = zen_agent_cli::run_streaming_prompt_command_with_skills(
        endpoint.clone(),
        session_id,
        "hello streaming cli".to_owned(),
        vec![],
        12,
    )
    .await?;

    assert!(output.contains("AssistantDelta"));
    assert!(output.contains("ModelCallStarted"));
    assert!(output.contains("AssistantTurnCompleted"));
    assert!(output.contains("assistant: stub-echo: hello streaming cli"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_operational_workflow_surfaces_resume_and_background_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let interrupted =
        zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(interrupted.contains("state: INTERRUPTED"));

    let resumed =
        zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(resumed.contains("state: IDLE"));

    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id.clone(),
        "background:echo operational",
    )
    .await?;
    let mut task_output = String::new();
    for _ in 0..20 {
        task_output = zen_agent_cli::run_task_command(endpoint.clone(), task_id.clone()).await?;
        if task_output.contains("state: COMPLETED")
            && task_output.contains("latest_background_job_state: SUCCEEDED")
        {
            break;
        }
        sleep(Duration::from_millis(150)).await;
    }
    assert!(task_output.contains("background_job_id:"));
    assert!(task_output.contains("latest_background_job_state: SUCCEEDED"));

    let mut session_output = String::new();
    for _ in 0..20 {
        session_output =
            zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 12)
                .await?;
        if session_output.contains("latest_background_job_state: SUCCEEDED") {
            break;
        }
        sleep(Duration::from_millis(150)).await;
    }
    assert!(session_output.contains("latest_background_job_id:"));
    assert!(session_output.contains("latest_background_job_state: SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn cli_client_remains_thin_control_plane_client() {
    let source = include_str!("../src/client.rs");
    assert!(!source.contains("sqlx"));
    assert!(!source.contains("Sqlite"));
    assert!(!source.contains("OpenAiCompatibleChatModel"));
}

#[tokio::test]
async fn cli_streaming_chat_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let output = zen_agent_cli::run_streaming_prompt_command_with_skills(
        endpoint.clone(),
        session_id,
        "hello alias smoke".to_owned(),
        vec![],
        12,
    )
    .await?;

    assert!(output.contains("AssistantDelta"));
    assert!(output.contains("assistant: stub-echo: hello alias smoke"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_session_command_renders_budget_and_recent_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 1, 8).await?;

    assert!(output.contains("consumed_tool_units"));
    assert!(output.contains("ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_session_command_prints_approval_id_state_and_note() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "approval:deploy prod".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");
    zen_agent_cli::run_deny_command(endpoint.clone(), approval_id.clone(), "not safe".to_owned())
        .await?;

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 12).await?;

    assert!(output.contains(&format!("latest_approval_id: {approval_id}")));
    assert!(output.contains("latest_approval_state: DENIED"));
    assert!(output.contains("latest_approval_note: not safe"));
    assert!(output.contains("latest_task_state: CANCELED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_session_command_renders_latest_tool_outcome_contract() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let _ = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:unknown.tool {\"value\":\"hello\"}".to_owned(),
    )
    .await
    .expect_err("unknown tool should fail");

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;

    assert!(output.contains("latest tool: unknown.tool REJECTED"));
    assert!(output.contains("contract=policy_rejected"));
    assert!(output.contains("not_executed=true"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_session_command_renders_failed_tool_failure_chain_after_reconnect() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let _ = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "please call a failing tool".to_owned(),
    )
    .await
    .expect_err("failing tool should fail");

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;

    assert!(output.contains("latest tool: native.echo FAILED"));
    assert!(output.contains("contract=tool_failed"));
    assert!(output.contains("not_executed=false"));
    assert!(output.contains("latest_failure_chain: latest tool: native.echo"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_task_command_renders_tool_calls_and_task_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id,
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let output = zen_agent_cli::run_inspect_task_command(endpoint.clone(), task_id, 0, 8).await?;

    assert!(output.contains("tool_calls"));
    assert!(output.contains("native.echo"));
    assert!(output.contains("task_events"));
    assert!(output.contains("TaskTransitioned"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn status_command_can_boot_from_profile_config_without_explicit_endpoint() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;

    let output =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;

    assert!(output.contains("zen-agent-service"));
    assert!(output.contains("SERVING"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            turn_id: String::new(),
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
        })
        .await?;
    Ok(())
}

async fn submit_prompt_and_return_task(
    endpoint: String,
    session_id: String,
    prompt_text: &str,
) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            turn_id: String::new(),
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();
    Ok(reply.task_id)
}

async fn seed_single_turn(endpoint: String) -> Result<String> {
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint, session_id.clone(), "hello world").await?;
    Ok(session_id)
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-cli-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    write_profile_endpoints(&layout, addr)?;
    write_default_skill_descriptors(&layout)?;
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    Ok((profile_endpoint(&layout)?, shutdown_tx, server_task))
}

async fn spawn_profile_service(
    profile_dir: &std::path::Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        let listener = TcpListener::bind(config.bind_address).await?;
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    Ok((shutdown_tx, server_task))
}

async fn reserve_local_addr() -> Result<std::net::SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}

fn write_profile_endpoints(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: std::net::SocketAddr,
) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":null,
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}

fn write_provider_switch_profile(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: std::net::SocketAddr,
) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities": {{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":null
    }},
    "models":[
      {{
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }},
      {{
        "model":"stub-alt",
        "display_name":"Stub Alt",
        "max_context_units":4000,
        "supports_tools":false,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":"model_unsupported",
        "streaming_unsupported_reason":null
      }}
    ]
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}

fn write_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
    std::fs::write(
        layout
            .profile_dir
            .join("skills")
            .join("safe-execution.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"Keep work aligned with policy, approval, and sandbox boundaries.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"skill.safe-execution","content":"Prefer approved, budget-safe actions and surface blockers explicitly."}],
  "may_be_runtime_owner":false
}"#,
    )?;
    Ok(())
}

fn profile_endpoint(layout: &zen_agent_core::LocalProfileLayout) -> Result<String> {
    let client = zen_agent_core::load_client_profile_config(&layout.client_config_path)?
        .expect("client config");
    Ok(client.service_endpoint)
}

fn canary_promotion_assessment_input() -> zen_agent_cli::client::RecordCanaryPromotionAssessmentInput
{
    let baseline_key = zen_agent_cli::client::ReductionMetricsRollupKeySnapshot {
        workspace_id: "default".to_owned(),
        policy_digest: "sha256:baseline".to_owned(),
        policy_source: "release_default".to_owned(),
        provider: "stub".to_owned(),
        model: "stub".to_owned(),
        effective_max_context_units: 8000,
        invocation_kind: "submit_prompt".to_owned(),
        sample_schema_revision: 1,
    };
    let canary_key = zen_agent_cli::client::ReductionMetricsRollupKeySnapshot {
        workspace_id: "default".to_owned(),
        policy_digest: "sha256:canary".to_owned(),
        policy_source: "workspace_override".to_owned(),
        provider: "stub".to_owned(),
        model: "stub".to_owned(),
        effective_max_context_units: 8000,
        invocation_kind: "submit_prompt".to_owned(),
        sample_schema_revision: 1,
    };
    zen_agent_cli::client::RecordCanaryPromotionAssessmentInput {
        workspace_id: "default".to_owned(),
        baseline_key,
        canary_key,
        baseline_window_start_unix_secs: 0,
        baseline_window_end_unix_secs: 10,
        canary_window_start_unix_secs: 10,
        canary_window_end_unix_secs: 20,
        rollback_owner: "platform-oncall".to_owned(),
        operator_note: Some("CLI_CANARY_RAW_PROMPT_SENTINEL".to_owned()),
        intent: "ASSESS".to_owned(),
    }
}

fn extract_inline_field(output: &str, field: &str) -> String {
    let prefix = format!("{field}=");
    output
        .split_whitespace()
        .find_map(|part| part.strip_prefix(&prefix))
        .expect(field)
        .trim()
        .to_owned()
}

fn extract_field(output: &str, field: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{field}: ")))
        .expect(field)
        .trim()
        .to_owned()
}

#[test]
fn formats_skill_catalog_list_and_explain_text() {
    let entry = skill_catalog_entry_fixture();
    let projection = zen_agent_cli::client::SkillCatalogProjectionSnapshot {
        scope: zen_agent_cli::client::SkillCatalogScopeMetadataSnapshot {
            workspace_id: "workspace".to_owned(),
            source_roots: vec![],
            readiness_revision: "rev".to_owned(),
        },
        generated_at: "2026-07-10T00:00:00Z".to_owned(),
        entries: vec![entry.clone()],
    };
    let listed = zen_agent_cli::format_skill_catalog_list(&projection);
    assert!(listed.contains("skill: skill.demo"));
    assert!(listed.contains("availability: skill.catalog.ready"));

    let explained = zen_agent_cli::format_skill_catalog_explain(
        &zen_agent_cli::client::SkillCatalogExplainSnapshot {
            scope: projection.scope,
            generated_at: projection.generated_at,
            entry,
        },
    );
    assert!(explained.contains("next_action: skill.catalog.use_active_version"));
    assert!(explained.contains("summary: Demo is ready."));
}

fn skill_catalog_entry_fixture() -> zen_agent_cli::client::SkillCatalogEntrySnapshot {
    zen_agent_cli::client::SkillCatalogEntrySnapshot {
        identity: zen_agent_cli::client::SkillCatalogEntryIdentitySnapshot {
            source_kind: zen_agent_cli::client::SkillCatalogSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some("skills/demo".to_owned()),
            stable_name: "skill.demo".to_owned(),
        },
        display_name: "Demo".to_owned(),
        description: "Demo skill".to_owned(),
        category: "test".to_owned(),
        tags: vec!["daily".to_owned()],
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
            has_active_version: true,
            rollback_available: false,
            readiness_posture: "ready".to_owned(),
        },
        availability: zen_agent_cli::client::SkillCatalogAvailability::Ready,
        reason_codes: vec![zen_agent_cli::client::SkillCatalogReasonCode::ActiveVersionReady],
        next_action: zen_agent_cli::client::SkillCatalogActionCode::UseActiveVersion,
        shadowed_sources: vec![],
        human_summary: "Demo is ready.".to_owned(),
    }
}

#[test]
fn formats_skill_authoring_human_snapshots_without_reordering_or_recomputation() {
    use zen_agent_cli::client::*;

    let created = zen_agent_cli::format_skill_authoring_create(&SkillAuthoringCreateSnapshot {
        workspace_id: "default".into(),
        stable_name: "skill.test".into(),
        relative_package_path: "skill.test".into(),
        posture: SkillAuthoringPosture::Unknown(
            "skill.authoring.created_but_validation_failed".into(),
        ),
        check: SkillAuthoringCheckSnapshot {
            workspace_id: "default".into(),
            stable_name: "skill.test".into(),
            catalog_fingerprint: "sha256:test".into(),
            posture: SkillAuthoringPosture::Unknown("skill.authoring.check_degraded".into()),
            issues: vec![],
            counts: SkillAuthoringIssueCountsSnapshot {
                errors: 0,
                warnings: 1,
                infos: 0,
            },
            next_action: SkillAuthoringActionCode::Unknown("none".into()),
        },
        failure_reason: Some(SkillAuthoringReasonCode::WriteCheckDegraded),
        next_action: SkillAuthoringActionCode::Unknown("none".into()),
    });

    let checked = zen_agent_cli::format_skill_authoring_check(&SkillAuthoringCheckSnapshot {
        workspace_id: "default".into(),
        stable_name: "skill.test".into(),
        catalog_fingerprint: "sha256:test".into(),
        posture: SkillAuthoringPosture::Unknown("skill.authoring.check_degraded".into()),
        issues: vec![
            SkillAuthoringIssueSnapshot {
                severity: SkillAuthoringSeverity::Warning,
                code: SkillAuthoringIssueCode::Unknown("future.issue.first".into()),
                source_kind: SkillAuthoringSourceKind::Unknown("future.source".into()),
                relative_source_path: None,
                line: None,
                column: None,
                message: "first issue".into(),
                next_action: SkillAuthoringActionCode::Unknown("none".into()),
            },
            SkillAuthoringIssueSnapshot {
                severity: SkillAuthoringSeverity::Warning,
                code: SkillAuthoringIssueCode::Unknown("future.issue.second".into()),
                source_kind: SkillAuthoringSourceKind::Unknown("future.source".into()),
                relative_source_path: None,
                line: None,
                column: None,
                message: "second issue".into(),
                next_action: SkillAuthoringActionCode::Unknown("none".into()),
            },
        ],
        counts: SkillAuthoringIssueCountsSnapshot {
            errors: 0,
            warnings: 2,
            infos: 0,
        },
        next_action: SkillAuthoringActionCode::Unknown("none".into()),
    });

    let simulated = zen_agent_cli::format_skill_authoring_dry_run(&SkillAuthoringDryRunSnapshot {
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
        would_require: vec![],
        side_effects: SkillAuthoringReasonCode::SideEffectsNone,
    });

    assert!(created.contains("posture: skill.authoring.created_but_validation_failed"));
    assert!(created.contains("failure_reason: skill.authoring.write_check_degraded"));
    assert!(created.contains("check_counts: errors=0 warnings=1 infos=0"));
    assert!(
        checked.find("issue: future.issue.first").unwrap()
            < checked.find("issue: future.issue.second").unwrap()
    );
    assert!(simulated.contains("simulation_posture: future.simulation"));
    assert!(simulated.contains("rendered_preview: [REDACTED]"));
    assert!(simulated.contains("side_effects: skill.authoring.side_effects.none"));
}

#[test]
fn skill_daily_plan_human_output_preserves_order_and_unknown_codes() {
    let rendered = zen_agent_cli::format_skill_daily_plan(&daily_plan_fixture());

    assert!(
        rendered.find("skill: skill.first").unwrap()
            < rendered.find("skill: skill.second").unwrap()
    );
    assert!(rendered.contains("score: 93"));
    assert!(rendered.contains("availability: skill.catalog.future_availability"));
    assert!(rendered.contains("reason: skill.catalog.future_reason"));
    assert!(rendered.contains("next_action: skill.catalog.future_action"));
    assert!(rendered.contains("command_hint: /skill skill.first"));
    assert!(rendered.contains("requires_confirmation: true"));
}

#[test]
fn skill_daily_plan_json_is_the_typed_snapshot_without_local_reprojection() -> anyhow::Result<()> {
    let value: serde_json::Value = serde_json::from_str(
        &zen_agent_cli::format_skill_daily_plan_json(&daily_plan_fixture())?,
    )?;

    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["items"][0]["stable_name"], "skill.first");
    assert_eq!(
        value["data"]["items"][1]["next_action"],
        "skill.catalog.future_action"
    );
    Ok(())
}

fn daily_plan_fixture() -> zen_agent_cli::client::SkillDailyPlanSnapshot {
    use zen_agent_cli::client::{
        SkillCatalogActionCode, SkillCatalogAvailability, SkillCatalogReasonCode,
        SkillDailyActionItemSnapshot, SkillDailyPlanMode, SkillDailyPlanSnapshot,
        SkillRecommendationPosture,
    };

    SkillDailyPlanSnapshot {
        mode: SkillDailyPlanMode::Recommendation,
        catalog_generated_at: "2026-07-12T00:00:00Z".to_owned(),
        generated_at: "2026-07-12T01:00:00Z".to_owned(),
        active_skill_names: vec!["skill.active".to_owned()],
        items: vec![
            SkillDailyActionItemSnapshot {
                stable_name: "skill.first".to_owned(),
                display_name: "First".to_owned(),
                availability: SkillCatalogAvailability::Ready,
                recommendation_posture: Some(SkillRecommendationPosture::Recommended),
                recommendation_score: Some(93),
                effectiveness: None,
                reason_codes: vec![SkillCatalogReasonCode::RecommendationNameMatched],
                next_action: SkillCatalogActionCode::UseRecommendedSkill,
                command_hint: Some("/skill skill.first".to_owned()),
                requires_confirmation: true,
                is_directly_usable: true,
                human_summary: "First skill is recommended.".to_owned(),
            },
            SkillDailyActionItemSnapshot {
                stable_name: "skill.second".to_owned(),
                display_name: "Second".to_owned(),
                availability: SkillCatalogAvailability::Unknown(
                    "skill.catalog.future_availability".to_owned(),
                ),
                recommendation_posture: Some(SkillRecommendationPosture::Unknown(
                    "skill.recommendation.future_posture".to_owned(),
                )),
                recommendation_score: None,
                effectiveness: None,
                reason_codes: vec![SkillCatalogReasonCode::Unknown(
                    "skill.catalog.future_reason".to_owned(),
                )],
                next_action: SkillCatalogActionCode::Unknown(
                    "skill.catalog.future_action".to_owned(),
                ),
                command_hint: None,
                requires_confirmation: false,
                is_directly_usable: false,
                human_summary: "Second skill uses future wire values.".to_owned(),
            },
        ],
        unknown_active_skill_names: vec!["skill.unknown".to_owned()],
        next_action: Some(SkillCatalogActionCode::UseRecommendedSkill),
        human_summary: "Daily plan ready.".to_owned(),
    }
}

#[test]
fn skill_feedback_output_preserves_service_truth_and_omits_raw_identifiers() {
    let snapshot = skill_effectiveness_feedback_fixture();
    let human = zen_agent_cli::format_skill_effectiveness_feedback(&snapshot);
    let json = zen_agent_cli::format_skill_effectiveness_feedback_json(&snapshot).unwrap();

    for expected in [
        "sample_count: 9",
        "helpful_count: 2",
        "skill.feedback.future_posture",
        "skill.feedback.future_signal",
    ] {
        assert!(human.contains(expected), "missing human field: {expected}");
    }
    assert_eq!(json["sample_count"], 9);
    assert_eq!(json["posture"], "skill.feedback.future_posture");
    for forbidden in ["SESSION_ID_MUST_NOT_RENDER", "TASK_ID_MUST_NOT_RENDER"] {
        assert!(!human.contains(forbidden));
        assert!(!json.to_string().contains(forbidden));
    }
}

#[test]
fn skill_effectiveness_enrichment_uses_service_snapshot_and_display_only_hint() {
    let mut entry = skill_catalog_entry_fixture();
    entry.effectiveness.feedback = Some(skill_effectiveness_feedback_fixture());
    let explain = zen_agent_cli::client::SkillCatalogExplainSnapshot {
        entry,
        scope: zen_agent_cli::client::SkillCatalogScopeMetadataSnapshot {
            workspace_id: "default".to_owned(),
            source_roots: Vec::new(),
            readiness_revision: "revision".to_owned(),
        },
        generated_at: "2026-07-13T12:00:00Z".to_owned(),
    };
    let rendered = zen_agent_cli::format_skill_catalog_explain(&explain);
    assert!(rendered.contains("effectiveness_feedback:"));
    assert!(rendered.contains("sample_count: 9"));
    assert!(!rendered.contains("SESSION_ID_MUST_NOT_RENDER"));

    let mut plan = daily_plan_fixture();
    plan.items[0].effectiveness = Some(skill_effectiveness_feedback_fixture());
    let rendered = zen_agent_cli::format_skill_daily_plan(&plan);
    assert!(rendered.contains("effectiveness_feedback:"));
    assert!(rendered.contains("command_hint: /skill skill.first [display only]"));
    assert!(!rendered.contains("TASK_ID_MUST_NOT_RENDER"));
}

fn skill_effectiveness_feedback_fixture(
) -> zen_agent_cli::client::SkillEffectivenessFeedbackSnapshot {
    zen_agent_cli::client::SkillEffectivenessFeedbackSnapshot {
        stable_skill_name: "skill.demo".to_owned(),
        lifecycle_version_id: Some("version-1".to_owned()),
        generated_at: "2026-07-13T12:00:00Z".to_owned(),
        sample_count: 9,
        recommended_count: 8,
        selected_count: 7,
        attached_count: 6,
        skipped_reason_histogram: vec![zen_agent_cli::client::SkillFeedbackReasonCountSnapshot {
            reason_code: "skill.feedback.future_skip".to_owned(),
            count: 5,
        }],
        succeeded_outcome_count: 4,
        failed_outcome_count: 3,
        helpful_count: 2,
        unhelpful_count: 1,
        needs_review_count: 1,
        posture: "skill.feedback.future_posture".to_owned(),
        reason_codes: vec!["skill.feedback.future_reason".to_owned()],
        next_action: "skill.feedback.future_action".to_owned(),
        latest_positive_evidence: vec![zen_agent_cli::client::SkillFeedbackEvidenceSnapshot {
            occurred_at: "2026-07-13T11:00:00Z".to_owned(),
            signal_kind: "skill.feedback.future_signal".to_owned(),
            reason_code: Some("skill.feedback.future_evidence_reason".to_owned()),
            session_id: Some("SESSION_ID_MUST_NOT_RENDER".to_owned()),
            task_id: Some("TASK_ID_MUST_NOT_RENDER".to_owned()),
        }],
        latest_negative_evidence: Vec::new(),
    }
}
