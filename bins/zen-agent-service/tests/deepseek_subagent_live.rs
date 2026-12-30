use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, session_control_server::SessionControlServer,
    task_control_client::TaskControlClient, task_control_server::TaskControlServer,
    ReviewDelegatedTaskPlanRequest, StartSessionRequest, SubmitPromptRequest,
    WatchSessionEventsRequest,
};
use zen_agent_service::{config::resolve_service_config, grpc::ControlPlaneGrpc};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires configured DeepSeek credentials and incurs API charges"]
async fn deepseek_review() -> Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let profile_json = std::fs::read_to_string(root.join(".zen-agent/service.json"))?;
    let settings: Value = serde_json::from_str(profile_json.trim_start_matches('\u{feff}'))?;
    let chat = &settings["chat_model"];
    ensure!(
        std::env::var("ZEN_DEEPSEEK_LIVE").as_deref() == Ok("1"),
        "run scripts/verify-deepseek.ps1 to enable metered validation"
    );
    let model = chat["model"].as_str().context("no configured model")?;
    ensure!(
        chat["provider"] == "openai-compatible"
            && chat["base_url"]
                .as_str()
                .unwrap_or("")
                .trim_end_matches('/')
                == "https://api.deepseek.com"
            && chat["api_key_env"] == "DEEPSEEK_API_KEY"
            && model == "deepseek-flash",
        "cloud profile changed; please review test endpoint"
    );
    ensure!(
        std::env::var("DEEPSEEK_API_KEY").is_ok_and(|v| !v.trim().is_empty()),
        "missing configured API key"
    );
    println!("configured cloud: {model}, api.deepseek.com, no fallback");
    let tmp = tempfile::tempdir()?;
    let profile = zen_agent_core::initialize_workspace_local_profile(tmp.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let db = format!(
        "sqlite://{}/runtime.sqlite",
        tmp.path().to_string_lossy().replace('\\', "/")
    );
    std::fs::write(
        &profile.service_config_path,
        serde_json::to_vec(&json!({
          "auth":{"mode":"local_dev_single_user"},"bind_address":addr.to_string(),"database_url":null,"workspace_root":null,"background_scheduler":null,
          "chat_model":chat
        }))?,
    )?;
    let mut config =
        resolve_service_config(Some(addr), Some(db.clone()), Some(profile.profile_dir))?;
    config.workspace_root = tmp.path().to_path_buf();
    config.sandbox = None;
    config.approval = None;
    config.subagents.enabled = true;
    config.subagents.max_children = 2;
    config.subagents.max_running = 2;
    let grpc = ControlPlaneGrpc::new(&config).await?;
    let stop = CancellationToken::new();
    let _guard = stop.clone().drop_guard();
    let _worker = grpc
        .start_subagent_supervisor(stop.clone())
        .await?
        .context("worker")?;
    let _server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(SessionControlServer::new(grpc.clone()))
            .add_service(TaskControlServer::new(grpc))
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                stop.clone().cancelled_owned(),
            ),
    );
    let endpoint = format!("http://{addr}");
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let mut operator = TaskControlClient::connect(endpoint).await?;
    let sid = sessions
        .start_session(StartSessionRequest::default())
        .await?
        .into_inner()
        .session_id;
    let mut events = sessions
        .watch_session_events(WatchSessionEventsRequest {
            session_id: sid.clone(),
            after_sequence_no: 0,
            replay_limit: 64,
        })
        .await?
        .into_inner();
    let mut submit = sessions.clone();
    let prompt = r#"Please make exactly TWO agent spawn tool calls in a SINGLE assistant message now. Make both calls before waiting for any results. Both arguments are provided below. Preserve the exact required keys in each tool call, including preset. Do not use any other tools until both are spawned.
{"preset":"readonly","title":"Alpha","task":"Return only the sum 173+248. No tools."}
{"preset":"readonly","title":"Beta","task":"Return only the product 17*29. No tools."}
Then wait for completion and retrieve BOTH child results using agent result. Return Alpha and Beta with the two results. Never answer from your own calculation."#.to_owned();
    let req = SubmitPromptRequest {
        session_id: sid.clone(),
        prompt_text: prompt,
        subagent_preset: Some("readonly".to_owned()),
        ..Default::default()
    };
    let mut submit = tokio::spawn(async move { submit.submit_prompt(req).await });
    // Collect both independent drafts before approving either one.
    let mut plans = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_secs(255));
    tokio::pin!(deadline);
    let answer = loop {
        tokio::select! {
            _ = &mut deadline => anyhow::bail!("DeepSeek delegation timed out"),
            result = &mut submit => {
                let response = result?.map_err(|status| {
                    anyhow::anyhow!("submit failed ({:?})", status.code())
                })?;
                break response.into_inner().assistant_text;
            }
            event = events.message() => {
                let event = event?.context("event stream closed")?;
                if event.event_type != "subagent.spawn.requested" {
                    continue;
                }
                ensure!(plans.len() < 2, "unexpected additional delegation");
                let payload: Value = serde_json::from_str(&event.payload_json)?;
                let preview = &payload["operator_preview"];
                ensure!(preview["preset"] == "readonly" && preview["model"] == model,
                    "unexpected delegated model or preset");
                for tool in preview["tools"].as_array().context("missing tool scope")? {
                    ensure!(matches!(tool.as_str(), Some("native.fs.read" | "native.fs.grep"
                        | "native.fs.list" | "native.fs.glob")), "unexpected tool scope");
                }
                let id = payload["plan_id"].as_str().context("missing plan ID")?.to_owned();
                ensure!(!plans.contains(&id), "duplicate plan");
                plans.push(id);
                if plans.len() == 2 {
                    for id in plans.iter().rev() {
                        let plan = operator.review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
                            plan_id: id.clone(),
                            decision: "approve".into(),
                            operator_reason: "isolated synthetic arithmetic validation".into(),
                        }).await?.into_inner().plan.context("missing review result")?;
                        ensure!(!plan.child_task_id.is_empty(), "delegation was not approved");
                    }
                    println!("Approved two pending read-only plans in reverse order");
                }
            }
        }
    };
    ensure!(
        plans.len() == 2,
        "model did not produce two pending delegations"
    );
    use sqlx::{Connection, SqliteConnection};
    let mut conn = SqliteConnection::connect(&format!("{db}/runtime-v0200.sqlite3")).await?;
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT r.state,b.body_json FROM subagent_runs r LEFT JOIN subagent_results b USING(child_task_id)"
    ).fetch_all(&mut conn).await?;
    stop.cancel();
    ensure!(
        rows.len() == 2 && rows.iter().all(|r| r.0 == "COMPLETED"),
        "expected two completed child runs"
    );
    let results = rows
        .iter()
        .map(|r| r.1.as_deref().unwrap_or_default())
        .collect::<Vec<_>>();
    ensure!(
        answer.contains("421")
            && answer.contains("493")
            && ((results[0].contains("421") && results[1].contains("493"))
                || (results[1].contains("421") && results[0].contains("493"))),
        "expected distinct child answers and a matching parent report"
    );
    println!("Verified child results and parent report: 421, 493");
    Ok(())
}
