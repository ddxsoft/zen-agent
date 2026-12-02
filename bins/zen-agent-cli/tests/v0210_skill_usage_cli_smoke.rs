use clap::Parser;
use zen_agent_cli::args::Cli;

#[test]
fn daily_skill_cli_parses_simple_use_remove_and_status() {
    for args in [
        vec![
            "zen",
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            "session",
        ],
        vec![
            "zen",
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            "session",
            "--confirm",
            "proposal@0",
        ],
        vec![
            "zen",
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            "session",
            "--confirm",
            "proposal",
            "--expected-revision",
            "0",
        ],
        vec![
            "zen",
            "skill",
            "catalog",
            "list",
            "--workspace-id",
            "ws-custom",
        ],
        vec!["zen", "skill", "status", "--workspace-id", "ws-custom"],
        vec![
            "zen",
            "skill",
            "remove",
            "skill.safe-execution",
            "--session-id",
            "session",
        ],
        vec![
            "zen",
            "skill",
            "status",
            "--session-id",
            "session",
            "--json",
        ],
    ] {
        assert!(Cli::try_parse_from(args.clone()).is_ok(), "{args:?}");
    }
}

mod support;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use zen_agent_cli::commands::skill_usage::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_skill_binary_conflict_returns_rejected_json_and_exit() -> anyhow::Result<()> {
    use zen_agent_client::*;
    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    let review = prepare_skill_use(
        endpoint.clone(),
        PrepareSkillUseRequest {
            session_id: session.clone(),
            skill_name: "skill.safe-execution".into(),
            operator_source: "operator_cli".into(),
        },
    )
    .await?;
    let proposal = review.proposal_id.unwrap();
    let accepted = confirm_skill_use(
        endpoint.clone(),
        ConfirmSkillUseRequest {
            session_id: session.clone(),
            skill_name: "skill.safe-execution".into(),
            proposal_id: proposal.clone(),
            expected_revision: review.expected_revision,
            operator_source: "operator_cli".into(),
        },
    )
    .await?;
    detach_session_skill(
        endpoint.clone(),
        DetachSessionSkillRequest {
            session_id: session.clone(),
            skill_name: "skill.safe-execution".into(),
            expected_revision: accepted.state.revision,
            operator_source: "operator_cli".into(),
        },
    )
    .await?;
    let confirm_token = format!("{proposal}@{}", review.expected_revision);
    let output = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            &session,
            "--confirm",
            &confirm_token,
            "--json",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    let state = get_session_skill_state(endpoint, session).await?;
    support::shutdown_test_server(shutdown, task).await?;
    assert_eq!(
        output.status.code(),
        Some(6),
        "a typed conflict must not return success: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["category"], "operation_rejected");
    assert_eq!(json["error"]["code"], "SKILL_USE_CONFLICT");
    assert_eq!(state.revision, 2);
    assert!(state.active.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_skill_binary_disabled_feature_returns_configuration_error() -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    let output = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            &session,
            "--json",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    let state = zen_agent_client::get_session_skill_state(endpoint, session).await?;
    support::shutdown_test_server(shutdown, task).await?;
    assert_eq!(
        output.status.code(),
        Some(3),
        "a disabled capability must not return success"
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["category"], "config");
    assert_eq!(json["error"]["code"], "SKILL_USE_FEATURE_DISABLED");
    assert_eq!(state.revision, 0);
    assert!(state.pending.is_empty() && state.active.is_empty());
    Ok(())
}

#[test]
fn daily_skill_machine_output_and_explicit_proposal_never_prompt() {
    assert!(should_prompt_skill_use(true, true, false, false));
    assert!(!should_prompt_skill_use(true, true, true, false));
    assert!(!should_prompt_skill_use(true, true, false, true));
    assert!(!should_prompt_skill_use(false, true, false, false));
    assert!(!should_prompt_skill_use(true, false, false, false));
    assert!(Cli::try_parse_from([
        "zen",
        "session",
        "skills",
        "status",
        "--session-id",
        "session"
    ])
    .is_err());
    assert!(parse_confirm_binding("proposal-without-revision", None).is_err());
    assert_eq!(
        parse_confirm_binding("proposal-1@7", None).unwrap(),
        ("proposal-1".to_owned(), 7)
    );
    assert_eq!(
        parse_confirm_binding("proposal-1", Some(7)).unwrap(),
        ("proposal-1".to_owned(), 7)
    );
    assert!(parse_confirm_binding("proposal-1@7", Some(8)).is_err());
}

#[tokio::test]
async fn daily_skill_confirmation_defaults_to_no_for_eof_unknown_or_deadline() {
    for (value, expected) in [
        (Some("y"), true),
        (Some("YES"), true),
        (Some("n"), false),
        (Some(""), false),
        (Some("y extra"), false),
        (None, false),
    ] {
        assert_eq!(
            skill_confirmation_or_default(
                async { value.map(str::to_owned) },
                Duration::from_secs(1)
            )
            .await,
            expected
        );
    }
    assert!(!skill_confirmation_or_default(std::future::pending(), Duration::from_millis(1)).await);
}

#[tokio::test]
async fn daily_skill_noninteractive_never_reads_input_and_explicit_id_does_not_prepare(
) -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    let reads = Arc::new(AtomicUsize::new(0));
    let observed = reads.clone();
    let prepared = request_skill_use_with_confirmation(
        endpoint.clone(),
        session.clone(),
        "skill.safe-execution".into(),
        None,
        should_prompt_skill_use(true, true, true, false),
        move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
            async { Some("y".into()) }
        },
    )
    .await?;
    let SkillUseCommandSnapshot::Review(review) = prepared else {
        panic!("must wait for confirmation")
    };
    assert!(review.confirmation_available());
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let state =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.clone()).await?;
    assert_eq!(state.revision, 0);
    assert_eq!(state.pending.len(), 1);
    let proposal = review.proposal_id.unwrap();
    let confirm_token = format!("{proposal}@{}", review.expected_revision);
    let wrong = request_skill_use_with_confirmation(
        endpoint.clone(),
        session.clone(),
        "skill.cli-second".into(),
        Some(confirm_token.clone()),
        true,
        |_| async { panic!("explicit confirm must not read input") },
    )
    .await;
    assert!(wrong.is_err());
    let unchanged =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.clone()).await?;
    assert_eq!(unchanged.revision, 0);
    assert_eq!(unchanged.pending[0].proposal_id, proposal);
    let accepted = request_skill_use_with_confirmation(
        endpoint.clone(),
        session.clone(),
        "skill.safe-execution".into(),
        Some(confirm_token),
        true,
        |_| async { panic!("explicit confirm must not read input") },
    )
    .await?;
    let SkillUseCommandSnapshot::Mutation(mutation) = accepted else {
        panic!("must confirm existing proposal")
    };
    assert_eq!(mutation.state.revision, 1);
    assert_eq!(
        mutation.outcome,
        zen_agent_client::SkillUseOutcome::Attached
    );
    assert!(mutation.state.pending.is_empty());
    let same = request_skill_use_with_confirmation(
        endpoint.clone(),
        session.clone(),
        "skill.safe-execution".into(),
        None,
        true,
        |_| async { panic!("already attached must not ask again") },
    )
    .await?;
    assert!(
        matches!(same, SkillUseCommandSnapshot::Review(review) if review.outcome == zen_agent_client::SkillUseOutcome::AlreadyAttached)
    );
    let removed = request_skill_remove(endpoint, session, "skill.safe-execution".into()).await?;
    assert_eq!(removed.mutation.state.revision, 2);
    assert_eq!(
        removed
            .usage
            .as_ref()
            .unwrap()
            .items
            .iter()
            .find(|item| item.skill_name == "skill.safe-execution")
            .unwrap()
            .selection,
        zen_agent_client::SkillUsageSelection::None
    );
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[tokio::test]
async fn daily_skill_tty_callback_asks_once_and_local_cancel_never_accepts_or_rejects(
) -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    for answer in [Some("y"), Some("n"), None] {
        let session = support::start_session(endpoint.clone()).await?;
        let reads = Arc::new(AtomicUsize::new(0));
        let observed = reads.clone();
        let result = request_skill_use_with_confirmation(
            endpoint.clone(),
            session.clone(),
            "skill.safe-execution".into(),
            None,
            true,
            move |_| {
                observed.fetch_add(1, Ordering::SeqCst);
                async move { answer.map(str::to_owned) }
            },
        )
        .await?;
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        let state = zen_agent_client::get_session_skill_state(endpoint.clone(), session).await?;
        if answer == Some("y") {
            assert!(matches!(result, SkillUseCommandSnapshot::Mutation(_)));
            assert_eq!(state.revision, 1);
            assert_eq!(state.active.len(), 1);
            assert!(state.pending.is_empty());
        } else {
            assert!(matches!(result, SkillUseCommandSnapshot::Review(_)));
            assert_eq!(state.revision, 0);
            assert!(state.active.is_empty());
            assert_eq!(state.pending.len(), 1);
            assert_eq!(state.pending[0].status.as_str(), "pending");
        }
    }
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_skill_binary_json_and_closed_stdin_only_prepare() -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_unified_skill_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    let skills = zen_agent_client::SkillClient::connect(&endpoint).await?;
    let output = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            &session,
            "--json",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = support::assert_ok_json(&String::from_utf8(output.stdout)?);
    assert_eq!(value["data"]["outcome"], "confirmation_required");
    let proposal = value["data"]["proposal_id"].as_str().unwrap();
    let revision = value["data"]["expected_revision"]
        .as_u64()
        .unwrap()
        .to_string();
    let state = skills.get_session_skill_state(session.clone()).await?;
    assert!(state.active.is_empty());
    assert_eq!(state.pending.len(), 1);
    let rejected = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            &session,
            "--confirm",
            proposal,
            "--json",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    assert!(!rejected.status.success());
    let rejected: serde_json::Value = serde_json::from_slice(&rejected.stdout)?;
    assert_eq!(rejected["ok"], false);
    assert!(
        rejected["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("missing expected revision")),
        "{rejected}"
    );
    let unchanged = skills.get_session_skill_state(session.clone()).await?;
    assert_eq!(unchanged.revision, state.revision);
    assert!(unchanged.active.is_empty());
    assert_eq!(unchanged.pending.len(), 1);
    let accepted = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "use",
            "skill.safe-execution",
            "--session-id",
            &session,
            "--confirm",
            proposal,
            "--expected-revision",
            &revision,
            "--output",
            "jsonl",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    let state = skills.get_session_skill_state(session.clone()).await?;
    assert_eq!(state.revision, 1);
    assert!(state.pending.is_empty());
    let quiet = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "status",
            "--session-id",
            &session,
            "--output",
            "quiet",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    assert!(quiet.status.success());
    assert!(quiet.stdout.is_empty());
    let removed = support::command::zen_command(&endpoint)
        .args([
            "skill",
            "remove",
            "skill.safe-execution",
            "--session-id",
            &session,
            "--json",
        ])
        .output()?;
    assert!(
        removed.status.success(),
        "stdout: {}, stderr: {}",
        String::from_utf8_lossy(&removed.stdout),
        String::from_utf8_lossy(&removed.stderr)
    );
    let reply = support::assert_ok_json(&String::from_utf8(removed.stdout)?);
    assert_eq!(reply["data"]["mutation"]["posture"], "detached");
    assert!(reply["data"]["usage"].is_object());
    let after = skills.get_session_skill_state(session).await?;
    assert_eq!(after.revision, 2);
    assert!(after.active.is_empty());
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_package_commands_run_against_unified_skill_control() -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_unified_skill_test_server().await?;
    let package = "skill.cli-e2e";
    for (args, field, expected) in [
        (vec!["list"], "/name", package),
        (
            vec!["inspect", package],
            "/description",
            "Review rust code with CLI catalog integration fixture.",
        ),
        (
            vec!["view", package, "SKILL.md"],
            "/relative_path",
            "SKILL.md",
        ),
        (
            vec!["disable", package, "--reason", "migration fixture"],
            "/disabled_reason",
            "migration fixture",
        ),
        (vec!["explain", package], "/reason_code", "disabled"),
        (vec!["enable", package], "/runtime_state", "enabled"),
    ] {
        let output = support::command::zen_command(&endpoint)
            .args(["skill", "packages"])
            .args(&args)
            .arg("--json")
            .output()?;
        let stdout = String::from_utf8(output.stdout)?;
        assert!(
            output.status.success(),
            "{args:?}: {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply = support::assert_ok_json(&stdout);
        let matches = |data: &serde_json::Value| {
            data.pointer(field).and_then(|value| value.as_str()) == Some(expected)
        };
        let data = &reply["data"];
        assert!(
            data.as_array()
                .map_or_else(|| matches(data), |rows| rows.iter().any(matches)),
            "{args:?}: {reply}"
        );
        assert!(data.get("text").is_none(), "{args:?}: {reply}");
        if args[0] == "view" {
            assert!(data["content"].as_str().is_some_and(
                |text| text.contains("Use this fixture for CLI integration coverage.")
            ));
        }
    }
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_governance_runs_against_unified_skill_control() -> anyhow::Result<()> {
    use zen_agent_client::*;
    let (endpoint, shutdown, task) = support::spawn_unified_skill_test_server().await?;
    let name = "migration-notes";
    for (args, field, expected) in [
        (
            vec![
                "create",
                name,
                "--description",
                "Organize documentation notes",
            ],
            "/check/counts/errors",
            serde_json::json!(0),
        ),
        (vec!["check", name], "/counts/errors", serde_json::json!(0)),
        (
            vec!["dry-run", name, "--prompt", "Review this guide"],
            "/simulation_posture",
            serde_json::json!("skill.authoring.simulation.attachable"),
        ),
        (
            vec!["feedback", "skill.cli-e2e", "--helpful"],
            "/stable_snapshot/helpful_count",
            serde_json::json!(1),
        ),
        (
            vec!["feedback-summary", "skill.cli-e2e"],
            "/helpful_count",
            serde_json::json!(1),
        ),
    ] {
        let output = support::command::zen_command(&endpoint)
            .args(["skill", "catalog"])
            .args(&args)
            .arg("--json")
            .output()?;
        let stdout = String::from_utf8(output.stdout)?;
        assert!(
            output.status.success(),
            "{args:?}: {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply = support::assert_ok_json(&stdout);
        assert_eq!(
            reply["data"].pointer(field),
            Some(&expected),
            "{args:?}: {reply}"
        );
        assert!(reply["data"].get("text").is_none(), "{args:?}: {reply}");
    }

    assert!(list_skill_candidates(endpoint.clone(), None, 20)
        .await?
        .is_empty());
    let imported = import_skill_package(
        endpoint.clone(),
        "skill.cli-e2e".into(),
        "migration fixture".into(),
    )
    .await?
    .expect("imported registry entry");
    let entry_id = imported.skill_registry_entry_id;
    let entries = list_skill_registry_entries(endpoint.clone(), None, 20).await?;
    assert!(entries
        .iter()
        .any(|entry| entry.skill_registry_entry_id == entry_id));
    let version_id = imported
        .versions
        .first()
        .expect("imported version")
        .skill_version_id
        .clone();
    let activated = activate_skill_version(endpoint.clone(), entry_id.clone(), version_id.clone())
        .await?
        .expect("activated registry entry");
    assert_eq!(
        activated.active_version_id.as_deref(),
        Some(version_id.as_str())
    );
    let disabled = disable_skill_registry_entry(endpoint, entry_id)
        .await?
        .expect("disabled registry entry");
    assert_eq!(disabled.state, "DISABLED");
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_retires_legacy_candidate_and_lifecycle_routes() -> anyhow::Result<()> {
    use tonic::{client::Grpc, codec::ProstCodec, transport::Endpoint, Code, Request};
    use zen_agent_proto::control::{
        skill_control_client::SkillControlClient, ListSkillCandidatesReply,
        ListSkillCandidatesRequest, ListSkillRegistryEntriesReply, ListSkillRegistryEntriesRequest,
    };

    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    let channel = Endpoint::from_shared(endpoint)?.connect().await?;
    let candidates = ListSkillCandidatesRequest::default();
    let entries = ListSkillRegistryEntriesRequest::default();
    let mut skill_control = SkillControlClient::new(channel.clone());
    skill_control
        .list_skill_candidates(candidates.clone())
        .await?;
    skill_control
        .list_skill_registry_entries(entries.clone())
        .await?;

    let mut legacy = Grpc::new(channel);
    legacy.ready().await?;
    let candidate_status = legacy
        .unary(
            Request::new(candidates),
            "/zenagent.control.v1.SkillCandidateControl/ListSkillCandidates".parse()?,
            ProstCodec::<ListSkillCandidatesRequest, ListSkillCandidatesReply>::default(),
        )
        .await
        .expect_err("legacy candidate service should be retired");
    legacy.ready().await?;
    let lifecycle_status = legacy
        .unary(
            Request::new(entries),
            "/zenagent.control.v1.SkillLifecycleControl/ListSkillRegistryEntries".parse()?,
            ProstCodec::<ListSkillRegistryEntriesRequest, ListSkillRegistryEntriesReply>::default(),
        )
        .await
        .expect_err("legacy lifecycle service should be retired");
    assert_eq!(candidate_status.code(), Code::Unimplemented);
    assert_eq!(lifecycle_status.code(), Code::Unimplemented);
    support::shutdown_test_server(shutdown, task).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extension_control_retires_skill_routes_and_still_lists_extensions() -> anyhow::Result<()> {
    use tonic::{client::Grpc, codec::ProstCodec, transport::Endpoint, Code, Request};
    use zen_agent_proto::control::{
        extension_control_client::ExtensionControlClient, HealthCheckReply, HealthCheckRequest,
        ListExtensionsRequest,
    };

    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    let channel = Endpoint::from_shared(endpoint)?.connect().await?;
    ExtensionControlClient::new(channel.clone())
        .list_extensions(ListExtensionsRequest {})
        .await?;

    let mut extension = Grpc::new(channel);
    for method in [
        "PrepareSkillUse",
        "ConfirmSkillUse",
        "GetSessionSkillUsage",
        "ListSkillPackages",
        "InspectSkillPackage",
        "ViewSkillPackageFile",
        "SetSkillPackageState",
        "ExplainSkillPackage",
        "ListSkillCatalog",
        "ExplainSkillCatalog",
        "RecommendSkills",
        "PreviewSkillDailyPlan",
        "PreviewSkillForSession",
        "ResolveSkillAttachmentProposal",
        "AttachSessionSkill",
        "DetachSessionSkill",
        "GetSessionSkillState",
        "RecordExplicitSkillFeedback",
        "GetSkillEffectivenessFeedback",
        "CreateSkillPackage",
        "CheckSkillPackage",
        "DryRunSkillPackage",
    ] {
        extension.ready().await?;
        let path = format!("/zenagent.control.v1.ExtensionControl/{method}").parse()?;
        let status = extension
            .unary(
                Request::new(HealthCheckRequest {}),
                path,
                ProstCodec::<HealthCheckRequest, HealthCheckReply>::default(),
            )
            .await
            .expect_err("retired skill route should reject calls");
        assert_eq!(status.code(), Code::Unimplemented, "{method}");
    }
    support::shutdown_test_server(shutdown, task).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_skill_actual_pty_requires_one_y_or_n() -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    for (answer, revision) in [(b"y\r\n".as_slice(), 1), (b"n\r\n".as_slice(), 0)] {
        let session = support::start_session(endpoint.clone()).await?;
        let args = vec![
            "--endpoint".into(),
            endpoint.clone(),
            "skill".into(),
            "use".into(),
            "skill.safe-execution".into(),
            "--session-id".into(),
            session.clone(),
        ];
        let run = support::pty::run_in_pty(env!("CARGO_BIN_EXE_zen"), &args, "[y/N]", answer);
        assert!(run.status.success());
        assert_eq!(run.output.matches("[y/N]").count(), 1);
        assert_eq!(
            zen_agent_client::get_session_skill_state(endpoint.clone(), session)
                .await?
                .revision,
            revision
        );
    }
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[tokio::test]
async fn daily_skill_removal_preserves_success_when_status_read_fails() -> anyhow::Result<()> {
    let (endpoint, shutdown, task) = support::spawn_daily_skill_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    request_skill_use_with_confirmation(
        endpoint.clone(),
        session.clone(),
        "skill.safe-execution".into(),
        None,
        true,
        |_| async { Some("y".into()) },
    )
    .await?;
    let result = request_skill_remove_with_usage(
        endpoint.clone(),
        session.clone(),
        "skill.safe-execution".into(),
        |_, _| async {
            Err(zen_agent_client::ClientError::RpcFailed {
                code: "Unavailable".into(),
                message: "temporary status failure".into(),
            })
        },
    )
    .await;
    let state = zen_agent_client::get_session_skill_state(endpoint, session).await?;
    assert!(state.active.is_empty());
    assert_eq!(
        state.revision, 2,
        "detach has already succeeded exactly once"
    );
    assert!(
        result.is_ok(),
        "a failed read must not disguise the successful mutation"
    );
    let reply = result.unwrap();
    assert_eq!(reply.mutation.state, state);
    assert!(reply.usage.is_none());
    assert!(format_skill_remove(&reply).contains("Usage status unavailable"));
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}
