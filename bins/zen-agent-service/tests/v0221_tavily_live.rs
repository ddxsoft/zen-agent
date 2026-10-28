use anyhow::Result;
use zen_agent_core::WebRetrievalProfileConfig;
#[path = "support/v0221_retrieval.rs"]
mod fixture;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use zen_agent_ports::RuntimeEventStorePort;

fn owned_database_url(directory: &std::path::Path) -> String {
    use sqlx::ConnectOptions;
    // Let SQLx encode URI-reserved filename characters, including the '?'
    // in Windows canonical paths, while retaining the actual owned path.
    sqlx::sqlite::SqliteConnectOptions::new()
        .filename(
            directory
                .join("runtime.sqlite3")
                .to_string_lossy()
                .replace('\\', "/"),
        )
        .to_url_lossy()
        .to_string()
}

fn failure_report(events: &[zen_agent_domain::RuntimeEventRecord]) -> Value {
    let evidence: Vec<Value> = events
        .iter()
        .filter(|event| {
            matches!(
                event.event_kind,
                zen_agent_domain::RuntimeEventKind::ToolCallFailed
                    | zen_agent_domain::RuntimeEventKind::ToolCallCompleted
            )
        })
        .filter_map(|event| serde_json::from_str::<Value>(&event.payload_json).ok())
        .filter_map(|payload| {
            let audit = payload.get("retrieval_evidence")?.as_object()?;
            let mut metadata = serde_json::Map::new();
            for key in [
                "provider",
                "input_digest",
                "dispatched",
                "budget_charged_credits",
                "provider_reported_credits",
                "provider_request_id",
                "returned_bytes",
                "truncated",
                "reason_code",
            ] {
                if let Some(value) = audit.get(key) {
                    metadata.insert(key.to_owned(), value.clone());
                }
            }
            Some(Value::Object(metadata))
        })
        .collect();
    let dispatches = evidence
        .iter()
        .filter(|value| value["dispatched"] == true)
        .count();
    json!({"status":"FAIL","reason_code":"live_product_validation_failed",
        "provider_dispatches":dispatches,"retrieval_evidence":evidence})
}

#[test]
fn failure_evidence_retains_dispatch_reason_without_secret_or_body() -> Result<()> {
    let secret = "synthetic-diagnostic-secret";
    let event = zen_agent_domain::RuntimeEventRecord {
        event_id: zen_agent_domain::RuntimeEventId(uuid::Uuid::new_v4()),
        session_id: zen_agent_domain::SessionId(uuid::Uuid::new_v4()),
        sequence_no: 1,
        event_kind: zen_agent_domain::RuntimeEventKind::ToolCallFailed,
        payload_json: json!({"output_json":secret,"retrieval_evidence":{
            "provider":"tavily","dispatched":true,"budget_charged_credits":1,
            "provider_reported_credits":null,"reason_code":"web.provider_unavailable",
            "unexpected_body":secret}})
        .to_string(),
        recorded_at: time::OffsetDateTime::now_utc(),
    };
    let report = failure_report(&[event]);
    assert_eq!(report["provider_dispatches"], 1);
    assert_eq!(
        report["retrieval_evidence"][0]["reason_code"],
        "web.provider_unavailable"
    );
    assert!(!report.to_string().contains(secret));
    Ok(())
}

fn validate_gate(
    paid: bool,
    reference: &str,
    max: u32,
    profile: &WebRetrievalProfileConfig,
) -> Result<()> {
    anyhow::ensure!(paid, "BLOCKED:paid_switch_missing");
    anyhow::ensure!((1..=4).contains(&max), "BLOCKED:credit_limit");
    profile.validate()?;
    anyhow::ensure!(
        profile.enabled && !profile.allow_advanced,
        "BLOCKED:basic_profile_required"
    );
    anyhow::ensure!(
        reference == profile.credential_ref && !reference.is_empty(),
        "BLOCKED:credential_reference"
    );
    anyhow::ensure!(
        profile.session_credit_limit <= max && profile.runtime_credit_limit <= max,
        "BLOCKED:profile_credit_limit"
    );
    Ok(())
}

fn small_profile() -> WebRetrievalProfileConfig {
    WebRetrievalProfileConfig {
        enabled: true,
        credential_ref: "tavily-main".into(),
        session_credit_limit: 4,
        runtime_credit_limit: 4,
        ..Default::default()
    }
}

#[test]
fn missing_paid_switch_is_blocked_before_any_product_dispatch() {
    assert!(validate_gate(false, "tavily-main", 4, &small_profile()).is_err());
}

#[test]
fn paid_budget_cannot_exceed_four_or_be_zero() {
    for max in [0, 5, u32::MAX] {
        assert!(validate_gate(true, "tavily-main", max, &small_profile()).is_err());
    }
}

#[test]
fn disabled_advanced_or_larger_profile_cannot_qualify() {
    for profile in [
        WebRetrievalProfileConfig {
            enabled: false,
            ..small_profile()
        },
        WebRetrievalProfileConfig {
            allow_advanced: true,
            ..small_profile()
        },
        WebRetrievalProfileConfig {
            session_credit_limit: 5,
            ..small_profile()
        },
        WebRetrievalProfileConfig {
            runtime_credit_limit: 5,
            ..small_profile()
        },
    ] {
        assert!(validate_gate(true, "tavily-main", 4, &profile).is_err());
    }
}

#[test]
fn credential_reference_must_match_the_enabled_profile() {
    for reference in ["", "different-reference"] {
        assert!(validate_gate(true, reference, 4, &small_profile()).is_err());
    }
}

#[test]
fn actual_profile_validation_remains_required() {
    let profile = WebRetrievalProfileConfig {
        provider: "other".into(),
        ..small_profile()
    };
    assert!(validate_gate(true, "tavily-main", 4, &profile).is_err());
}

#[test]
fn explicitly_enabled_small_basic_profile_can_qualify() {
    validate_gate(true, "tavily-main", 4, &small_profile()).unwrap();
}

#[tokio::test]
async fn owned_product_service_stops_without_leaving_listener_or_database() -> Result<()> {
    // The live gate creates its profile below a canonical workspace root. On
    // Windows that root has the verbatim prefix, including a literal '?'.
    let parent = tempfile::tempdir()?;
    let temp = tempfile::tempdir_in(parent.path().canonicalize()?)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    config.bind_address = address;
    config.workspace_root = temp.path().to_path_buf();
    config.database_url = owned_database_url(temp.path());
    config.web_retrieval = None;
    config.sandbox = None;
    config.approval = None;
    let model = fixture::ScriptModel::new(fixture::Script::Knowledge);
    let service = fixture::product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(model),
    )
    .await?;
    service.stop().await?;
    anyhow::ensure!(
        tokio::net::TcpStream::connect(address).await.is_err(),
        "owned listener must close"
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    temp.close()?;
    parent.close()?;
    Ok(())
}

#[tokio::test]
#[ignore = "paid Tavily qualification; only the explicit guarded runner may enable it"]
async fn v0221_tavily_live_search_then_extract() -> Result<()> {
    let report = run_live().await?;
    let output = PathBuf::from(std::env::var("ZEN_AGENT_V0221_TAVILY_REPORT")?);
    std::fs::write(output, serde_json::to_vec_pretty(&report)?)?;
    anyhow::ensure!(report["status"] == "PASS", "live_product_validation_failed");
    println!("TAVILY_LIVE_PASS: redacted evidence saved; owned service stopped");
    Ok(())
}

async fn run_live() -> Result<Value> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let report = PathBuf::from(std::env::var("ZEN_AGENT_V0221_TAVILY_REPORT")?);
    anyhow::ensure!(
        report
            .file_name()
            .is_some_and(|name| name == "live-result.json")
            && report
                .parent()
                .ok_or_else(|| anyhow::anyhow!("BLOCKED:evidence_path"))?
                .canonicalize()?
                .starts_with(root.join("target/v0221-m5").canonicalize()?),
        "BLOCKED:evidence_path"
    );
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&root)
        .output()?;
    anyhow::ensure!(
        status.status.success() && status.stdout.is_empty(),
        "BLOCKED:dirty_candidate"
    );
    let head = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&root)
        .output()?;
    let source = String::from_utf8(head.stdout)?.trim().to_owned();
    anyhow::ensure!(
        head.status.success() && source == std::env::var("ZEN_AGENT_V0221_TAVILY_HEAD")?,
        "BLOCKED:candidate_identity"
    );
    let profile_dir = PathBuf::from(std::env::var("ZEN_AGENT_V0221_TAVILY_PROFILE")?);
    let layout = zen_agent_core::LocalProfileLayout::from_profile_dir(profile_dir);
    let profile = zen_agent_core::load_service_profile_config(&layout.service_config_path)?
        .and_then(|p| p.web_retrieval)
        .ok_or_else(|| anyhow::anyhow!("BLOCKED:web_profile_missing"))?;
    let reference = std::env::var("ZEN_AGENT_V0221_TAVILY_REFERENCE")?;
    let max = std::env::var("ZEN_AGENT_V0221_TAVILY_MAX_CREDITS")?.parse::<u32>()?;
    validate_gate(
        std::env::var("ZEN_AGENT_V0221_TAVILY_PAID").as_deref() == Ok("1"),
        &reference,
        max,
        &profile,
    )?;
    let secret = std::env::var("TAVILY_API_KEY")
        .map_err(|_| anyhow::anyhow!("BLOCKED:credential_env_missing"))?;
    anyhow::ensure!(!secret.trim().is_empty(), "BLOCKED:credential_env_missing");
    let temp = tempfile::tempdir_in(root.join("target/v0221-m5"))?;
    let owned_layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(owned_layout.profile_dir),
    )?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    config.bind_address = address;
    config.workspace_root = temp.path().to_path_buf();
    config.database_url = owned_database_url(temp.path());
    config.sandbox = None;
    config.approval = None;
    config.max_model_tool_turns = 12;
    config.web_retrieval = Some(profile);
    let model = fixture::ScriptModel::new(fixture::Script::TavilyLive);
    // None preserves the production Web adapter and production credential pool.
    let service = fixture::product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(model.clone()),
    )
    .await?;
    let outcome = workflow(&service, &model, &secret).await;
    let (usage, slots) = zen_agent_app::retrieval_test_support::runtime_web_usage(
        &service.app,
        &service.workspace,
        &service.session,
    );
    let session = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&service.session)?);
    let events = service.store.list_session_events(&session).await?;
    let mut result = outcome.unwrap_or_else(|_| failure_report(&events));
    result["source_candidate"] = json!(source);
    result["budget_upper_bound"] = json!(max);
    result["budget_charged_credits"] = json!(usage.session_used);
    result["slots_released"] = json!(slots == (8, 0));
    let stopped = service.stop().await.is_ok();
    let port_closed = tokio::net::TcpStream::connect(address).await.is_err();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let directory_removed = temp.close().is_ok();
    result["owned_resources_cleaned"] = json!(stopped && port_closed && directory_removed);
    if slots != (8, 0) || usage.session_used > max || !stopped || !port_closed || !directory_removed
    {
        result["status"] = json!("FAIL");
        result["reason_code"] = json!("live_resource_or_budget_failure");
    }
    if result.to_string().contains(&secret) {
        return Ok(json!({"status":"FAIL","reason_code":"live_redaction_failure"}));
    }
    Ok(result)
}

async fn workflow(
    service: &fixture::product_server::OwnedProductService,
    model: &fixture::ScriptModel,
    secret: &str,
) -> Result<Value> {
    let started = zen_agent_client::submit_prompt(
        service.endpoint.clone(),
        service.session.clone(),
        "查找 Tavily 官方文档并读取实际搜索所得来源".into(),
    )
    .await?;
    anyhow::ensure!(
        !started.approval_request_id.is_empty(),
        "live_original_approval_required"
    );
    let (before, _) = zen_agent_app::retrieval_test_support::runtime_web_usage(
        &service.app,
        &service.workspace,
        &service.session,
    );
    anyhow::ensure!(before.session_used == 0, "live_dispatched_before_approval");
    let mut approvals = 0;
    let mut diagnostic = zen_agent_client::get_task_diagnostics(
        service.endpoint.clone(),
        started.task_id.clone(),
        0,
        100,
    )
    .await?;
    for _ in 0..12 {
        if diagnostic.task.lifecycle_state == "COMPLETED" {
            break;
        }
        let pending = diagnostic
            .latest_approval
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("live_approval_missing"))?;
        anyhow::ensure!(
            pending.approval_state == "PENDING" && pending.requested_action.contains("Tavily"),
            "live_reviewable_approval_missing"
        );
        zen_agent_client::respond_approval(
            service.endpoint.clone(),
            pending.approval_request_id.clone(),
            "approve".into(),
            "本次 basic 资格请求，预算不超过四 credits".into(),
            false,
        )
        .await?;
        approvals += 1;
        diagnostic = zen_agent_client::get_task_diagnostics(
            service.endpoint.clone(),
            started.task_id.clone(),
            0,
            100,
        )
        .await?;
    }
    anyhow::ensure!(
        diagnostic.task.lifecycle_state == "COMPLETED"
            && diagnostic
                .tool_calls
                .iter()
                .all(|t| t.lifecycle_state == "SUCCEEDED"),
        "live_terminal_state"
    );
    anyhow::ensure!(
        !format!("{diagnostic:?}").contains(secret),
        "live_secret_in_diagnostics"
    );
    let seen = model.0.lock().unwrap().seen.clone();
    anyhow::ensure!(
        !seen.iter().any(|value| value.to_string().contains(secret)),
        "live_secret_in_model_results"
    );
    let pages: Vec<_> = seen
        .iter()
        .filter(|value| value["snapshot_id"].is_string())
        .collect();
    let bytes = fixture::verify_single_web_snapshot(&seen)?;
    anyhow::ensure!(
        bytes > 0 && pages.iter().all(|p| p.to_string().len() <= 65536),
        "live_body_or_json_limit"
    );
    anyhow::ensure!(
        pages
            .iter()
            .all(|value| value["pages"][0]["citation"].is_object()
                && value["pages"][0]["content_digest"].is_string()),
        "live_source_identity"
    );
    let session_id = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&service.session)?);
    let events = service.store.list_session_events(&session_id).await?;
    let mut evidence = Vec::new();
    for event in events
        .iter()
        .filter(|e| e.event_kind == zen_agent_domain::RuntimeEventKind::ToolCallCompleted)
    {
        anyhow::ensure!(
            !event.payload_json.contains(secret),
            "live_secret_in_events"
        );
        let payload: Value = serde_json::from_str(&event.payload_json)?;
        if let Some(audit) = payload.get("retrieval_evidence") {
            evidence.push(audit.clone());
        }
    }
    anyhow::ensure!(
        evidence.iter().filter(|v| v["dispatched"] == true).count() == 2,
        "live_paid_dispatch_count"
    );
    anyhow::ensure!(
        evidence
            .iter()
            .filter_map(|v| v["budget_charged_credits"].as_u64())
            .sum::<u64>()
            == 2,
        "live_charged_credits"
    );
    let mut isolation = "NOT_APPLICABLE:no_cursor";
    if let Some(cursor) = seen.iter().find_map(|value| value["next_cursor"].as_str()) {
        let foreign = zen_agent_client::start_session(service.endpoint.clone()).await?;
        model.reset(fixture::Script::Once {
            name: "native.web.fetch".into(),
            input: json!({"cursor":cursor,"max_output_bytes":4096}),
            visible: true,
        });
        let prompt = zen_agent_client::submit_prompt(
            service.endpoint.clone(),
            foreign.session_id.clone(),
            "读取另一会话游标应被拒绝".into(),
        )
        .await?;
        let rejected = zen_agent_client::respond_approval(
            service.endpoint.clone(),
            prompt.approval_request_id,
            "approve".into(),
            "零付费隔离反例".into(),
            false,
        )
        .await;
        anyhow::ensure!(rejected.is_err(), "live_foreign_cursor_accepted");
        let d = zen_agent_client::get_task_diagnostics(
            service.endpoint.clone(),
            prompt.task_id,
            0,
            100,
        )
        .await?;
        anyhow::ensure!(
            d.task.lifecycle_state == "FAILED"
                && d.tool_calls.iter().any(|t| t.lifecycle_state == "FAILED"),
            "live_foreign_terminal_state"
        );
        let (foreign_usage, _) = zen_agent_app::retrieval_test_support::runtime_web_usage(
            &service.app,
            &foreign.workspace_id,
            &foreign.session_id,
        );
        anyhow::ensure!(
            foreign_usage.session_used == 0 && !format!("{d:?}").contains(secret),
            "live_foreign_scope_or_redaction"
        );
        isolation = "PASS:foreign_cursor_rejected";
    }
    Ok(
        json!({"status":"PASS","approvals":approvals,"provider_dispatches":2,"page_count":pages.len(),"returned_content_bytes":bytes,"retrieval_evidence":evidence,"identity_isolation":isolation,"secret_absent":true,"release_ready":false}),
    )
}
