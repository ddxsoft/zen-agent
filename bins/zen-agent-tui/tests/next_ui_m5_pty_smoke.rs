use anyhow::Result;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::sleep;
use uuid::Uuid;

const DEADLINE: Duration = Duration::from_secs(18);
const DSR_QUERY: &str = "\u{1b}[6n";
const SECRET: &str = "M5_PTY_SECRET";
const RESTORE_MARKERS: [&str; 3] = ["\u{1b}[?2004l", "\u{1b}[?25h", "\u{1b}[?1049l"];

fn output_contains(output: &str, needle: &str) -> bool {
    if output.contains(needle) {
        return true;
    }
    let compact_output: String = strip_ansi(output)
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let compact_needle: String = needle.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact_output.contains(&compact_needle)
}

fn strip_ansi(value: &str) -> String {
    let mut output = String::new();
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            output.push(ch);
            continue;
        }
        if chars.next() == Some('[') {
            for control in chars.by_ref() {
                if ('@'..='~').contains(&control) {
                    break;
                }
            }
        }
    }
    output
}

fn wait_for(output: &Arc<Mutex<String>>, needle: &str, started: Instant) {
    loop {
        if output_contains(&output.lock().expect("output lock"), needle) {
            return;
        }
        if started.elapsed() > DEADLINE {
            let captured = output.lock().expect("output lock");
            let tail = captured
                .chars()
                .rev()
                .take(1200)
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>();
            panic!("next preview never rendered {needle:?}; terminal tail: {tail:?}");
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn send(writer: &Arc<Mutex<Box<dyn Write + Send>>>, input: &[u8]) {
    let mut handle = writer.lock().expect("writer lock");
    handle.write_all(input).expect("write scripted input");
    handle.flush().expect("flush scripted input");
}

#[test]
fn next_ui_m5_work_views_navigate_cancel_and_restore_terminal() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (endpoint, shutdown_tx, server_task) = runtime.block_on(spawn_test_server())?;
    runtime.block_on(wait_for_serving(&endpoint))?;
    let session = runtime.block_on(start_session(endpoint.clone()))?;
    runtime.block_on(submit_prompt(
        endpoint.clone(),
        session,
        "approval:deploy prod",
    ))?;

    let started = Instant::now();
    let pair = native_pty_system().openpty(PtySize {
        rows: 30,
        cols: 120,
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let writer: Arc<Mutex<Box<dyn Write + Send>>> =
        Arc::new(Mutex::new(pair.master.take_writer()?));
    let output = Arc::new(Mutex::new(String::new()));
    let reader_output = Arc::clone(&output);
    let reader_writer = Arc::clone(&writer);
    let mut reader = pair.master.try_clone_reader()?;
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        let mut pending = String::new();
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            let chunk = String::from_utf8_lossy(&buffer[..count]);
            pending.push_str(&chunk);
            while let Some(index) = pending.find(DSR_QUERY) {
                let mut handle = reader_writer.lock().expect("writer lock");
                let _ = handle.write_all(b"\x1b[30;120R");
                let _ = handle.flush();
                pending.replace_range(index..index + DSR_QUERY.len(), "");
            }
            reader_output.lock().expect("output lock").push_str(&chunk);
        }
    });

    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_zen-agent-tui"));
    command.arg("--ui");
    command.arg("next");
    command.arg("--endpoint");
    command.arg(&endpoint);
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    wait_for(&output, "Zen Agent", started);

    send(&writer, b"\x1b1");
    wait_for(&output, "zen-agent-service", started);
    send(&writer, b"r");
    thread::sleep(Duration::from_millis(80));
    send(&writer, b"\x1b");
    send(&writer, b"\x1b2");
    wait_for(&output, "WAITING_APPROVAL", started);
    send(&writer, b"\r");
    wait_for(&output, "Task Detail", started);
    send(&writer, b"\r");
    wait_for(&output, "Confirm operator action", started);
    send(&writer, b"\x1b");
    send(&writer, b"\x1b");
    thread::sleep(Duration::from_millis(80));

    for shortcut in [
        b"\x1b3".as_slice(),
        b"\x1b4".as_slice(),
        b"\x1b5".as_slice(),
        b"\x1b6".as_slice(),
    ] {
        send(&writer, shortcut);
        thread::sleep(Duration::from_millis(120));
        send(&writer, b"r");
        thread::sleep(Duration::from_millis(80));
        send(&writer, b"\x1b");
        thread::sleep(Duration::from_millis(80));
    }
    send(&writer, b"\x03");
    send(&writer, b"\x11");

    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            panic!("preview did not exit after Ctrl+Q");
        }
        thread::sleep(Duration::from_millis(25));
    };
    drop(writer);
    drop(pair.master);
    let _ = reader_thread.join();
    let captured = output.lock().expect("output lock");
    assert!(status.success(), "next preview should exit successfully");
    assert!(!captured.contains(SECRET), "endpoint secret leaked to PTY");
    assert!(
        !captured.contains("provider-raw-M5"),
        "provider raw sentinel leaked to PTY"
    );
    for marker in RESTORE_MARKERS {
        assert!(
            captured.contains(marker),
            "missing restore marker {marker:?}"
        );
    }

    let _ = shutdown_tx.send(());
    runtime.block_on(async { server_task.await })??;
    Ok(())
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let database_url = temp_sqlite_database_url("next-ui-m5-pty");
    let workspace_root = temp_workspace_root("next-ui-m5-pty-workspace")?;
    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_database_url_workspace_root(
            listener,
            database_url,
            workspace_root,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    Ok((endpoint, shutdown_tx, server_task))
}

async fn wait_for_serving(endpoint: &str) -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };
    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.to_owned()).await {
            if client
                .check(HealthCheckRequest {})
                .await?
                .into_inner()
                .status
                == "SERVING"
            {
                return Ok(());
            }
        }
        sleep(Duration::from_millis(50)).await;
    }
    anyhow::bail!("service never reached SERVING")
}

async fn start_session(endpoint: String) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };
    Ok(SessionControlClient::connect(endpoint)
        .await?
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner()
        .session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };
    SessionControlClient::connect(endpoint)
        .await?
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn temp_workspace_root(name: &str) -> Result<std::path::PathBuf> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}
