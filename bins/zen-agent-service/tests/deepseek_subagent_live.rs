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

fn matches_wait(args: &Value, done: bool, approved: &[String]) -> bool {
    done && args["mode"] == "all_terminal"
        && args.get("after_cursor").is_none()
        && approved.len() == 2
        && approved[0] != approved[1]
        && args["child_ids"].as_array().is_some_and(|ids| {
            ids.len() == 2
                && approved
                    .iter()
                    .all(|id| ids.iter().any(|v| v == id.as_str()))
        })
}

fn matches_answer(title: &str, body: &str, report: &str) -> bool {
    let expected = match title {
        "Alpha" => "421",
        "Beta" => "493",
        _ => return false,
    };
    let mut lines = report.lines().filter(|line| line.contains(title));
    body.trim() == expected
        && lines.next().is_some_and(|line| {
            line.split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|word| !word.is_empty())
                .next_back()
                == Some(expected)
        })
        && lines.next().is_none()
}

#[test]
fn report_binds_each_answer_to_its_own_child() {
    let answer = "Both child tasks completed; results retrieved from each child.\n\
        - **Alpha** (child `a`): `421`\n- **Beta** (child `b`): `493`";
    assert!(matches_answer("Alpha", "421", answer));
    assert!(matches_answer("Beta", "493", answer));
    assert!(!matches_answer("Alpha", "493", answer));
    assert!(!matches_answer("Beta", "421 493", answer));
    assert!(!matches_answer("Alpha", "421", "Alpha: 493\nBeta: 421"));
}

#[test]
fn acceptance_requires_both_approved_children_in_one_successful_wait() {
    let ids = ["a".to_owned(), "b".to_owned()];
    let args = json!({"mode":"all_terminal","child_ids":["b","a"]});
    assert!(matches_wait(&args, true, &ids));
    assert!(!matches_wait(&args, false, &ids));
    for invalid in [
        json!({"mode":"changes","child_ids":ids}),
        json!({"mode":"all_terminal","child_ids":["a","a"]}),
        json!({"mode":"all_terminal","child_ids":["a","other"]}),
        json!({"mode":"all_terminal","child_ids":ids,"after_cursor":0}),
    ] {
        assert!(!matches_wait(&invalid, true, &ids));
    }
}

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
    let trace_path = tmp.path().join("parent.jsonl");
    tracing_subscriber::fmt()
        .json()
        .with_env_filter("zen_agent::subagents=info")
        .with_writer(std::fs::File::create(&trace_path)?)
        .try_init()
        .map_err(|e| anyhow::anyhow!("test trace: {e}"))?;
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
    let prompt = r#"Make exactly TWO agent spawn calls, preferably in one message. If only one can be submitted at a time, issue the other immediately upon receipt. Make both calls before waiting for any results. Both arguments are provided below. Preserve the exact required keys in each tool call, including preset. Do not use any other tools until both are spawned.
{"preset":"readonly","title":"Alpha","task":"Return only the sum 173+248. No tools."}
{"preset":"readonly","title":"Beta","task":"Return only the product 17*29. No tools."}
After both approvals, call the agent wait tool with mode="all_terminal", child_ids containing BOTH distinct approved child IDs, timeout_ms=120000 and NO after_cursor. If timed out, wait again for the same pair. Then retrieve BOTH available child results using agent result, one per child. Return two lines, Alpha: <sum> and Beta: <product>. Never answer from your own calculation."#.to_owned();
    let req = SubmitPromptRequest {
        session_id: sid.clone(),
        prompt_text: prompt,
        subagent_preset: Some("readonly".to_owned()),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let mut submit = tokio::spawn(async move { submit.submit_prompt(req).await });
    // Prefer reverse review for a batch. A single-call model may need the
    // first receipt before it can issue the second spawn.
    let mut pending = Vec::new();
    let mut titles = std::collections::HashMap::new();
    let grace = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(grace);
    let mut approved = Vec::new();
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
                println!("Received draft {}", plans.len() + 1);
                plans.push(id.clone());
                let title = preview["title"].as_str().context("missing title")?;
                ensure!(matches!(title, "Alpha" | "Beta"), "unexpected child title");
                pending.push((id, title.to_owned()));
                if plans.len() == 1 {
                    grace.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(2));
                    continue;
                }
            }
            _ = &mut grace, if !pending.is_empty() => {}
        }
        while let Some((id, title)) = pending.pop() {
            let plan = operator
                .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
                    plan_id: id,
                    decision: "approve".into(),
                    operator_reason: "isolated synthetic arithmetic validation".into(),
                })
                .await?
                .into_inner()
                .plan
                .context("missing review result")?;
            ensure!(
                !plan.child_task_id.is_empty(),
                "delegation was not approved"
            );
            println!("Approved child {}", plan.child_task_id);
            ensure!(!titles.values().any(|old| old == &title), "duplicate title");
            titles.insert(plan.child_task_id.clone(), title);
            approved.push(plan.child_task_id);
        }
    };
    ensure!(
        plans.len() == 2 && approved.len() == 2,
        "model did not produce two pending delegations"
    );
    let elapsed = started.elapsed();
    println!("Parent report after {elapsed:?}: {answer}");
    use sqlx::{Connection, SqliteConnection};
    let mut conn = SqliteConnection::connect(&format!("{db}/runtime-v0200.sqlite3")).await?;
    let rows: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT r.state,b.body_json,r.child_task_id FROM subagent_runs r LEFT JOIN subagent_results b USING(child_task_id)"
    ).fetch_all(&mut conn).await?;
    let parent: String =
        sqlx::query_scalar("SELECT parent_task_id FROM subagent_runs WHERE child_task_id = ?")
            .bind(&approved[0])
            .fetch_one(&mut conn)
            .await?;
    stop.cancel();
    ensure!(
        rows.len() == 2 && rows.iter().all(|r| r.0 == "COMPLETED"),
        "expected two completed child runs"
    );
    let mut results = Vec::new();
    for (_, body, id) in rows {
        let title = titles.get(&id).context("unapproved result")?;
        let text: String = serde_json::from_str(&body.context("missing result")?)?;
        ensure!(
            matches_answer(title, &text, &answer),
            "incorrect child or report for {title}"
        );
        results.push((title, text));
    }
    let mut rounds = 0;
    let mut observed = false;
    let mut read = std::collections::HashSet::new();
    for line in std::fs::read_to_string(trace_path)?.lines() {
        let record: Value = serde_json::from_str(line)?;
        let fields = &record["fields"];
        if fields["parent_id"] != parent {
            continue;
        }
        match fields["event"].as_str() {
            Some("subagent.parent_turn.test") => rounds += 1,
            Some("subagent.wait.test") => {
                let args: Value =
                    serde_json::from_str(fields["arguments"].as_str().context("wait args")?)?;
                let done = fields["done"] == true;
                println!("wait={args} all_terminal={done}");
                observed |= matches_wait(&args, done, &approved);
            }
            Some("subagent.result.projected") if observed => {
                read.insert(fields["child_id"].as_str().context("result ID")?.to_owned());
            }
            _ => {}
        }
    }
    println!("parent rounds={rounds} elapsed={elapsed:?} children={results:?} report={answer}");
    ensure!(rounds > 0, "missing parent model turns");
    ensure!(
        observed,
        "legacy flow passed, all_terminal for the approved pair not verified"
    );
    ensure!(
        approved.iter().all(|id| read.contains(id)),
        "missing result reads after wait"
    );
    println!("Verified all_terminal and both child result reads");
    Ok(())
}
