use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

fn spawn_bridge() -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_zen-agent-acp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn zen-agent-acp")
}

#[test]
fn eof_exits_cleanly_without_stdout_noise() {
    let mut child = spawn_bridge();
    drop(child.stdin.take());
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll after EOF") {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            child.kill().expect("kill hung bridge");
            panic!("bridge did not exit within shutdown grace");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let output = child.wait_with_output().expect("wait after EOF");
    assert!(status.success(), "idle EOF must be a clean exit: {status}");
    assert!(
        output.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn unknown_request_is_one_sdk_method_not_found_line() {
    let mut child = spawn_bridge();
    let mut stdin = child.stdin.take().expect("piped stdin");
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"x.zen/m1-unsupported","params":{{}}}}"#
    )
    .expect("write request");
    let stdout = child.stdout.take().expect("piped stdout");
    let (line_tx, line_rx) = mpsc::sync_channel(1);
    let reader = thread::spawn(move || {
        let mut line = String::new();
        let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
        let _ = line_tx.send(result);
    });
    let line = match line_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(result) => result.expect("read SDK response"),
        Err(error) => {
            child.kill().expect("kill unresponsive bridge");
            child.wait().expect("reap unresponsive bridge");
            panic!("SDK response timeout: {error}");
        }
    };
    drop(stdin);
    child.kill().expect("stop bridge after response");
    child.wait().expect("reap bridge after response");
    reader.join().expect("join stdout reader");
    assert_eq!(line.lines().count(), 1, "one complete JSON line");
    let response: Value = serde_json::from_str(line.trim_end()).expect("JSON response");
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 1);
    assert_eq!(response["error"]["code"], -32601);
    assert!(response.get("result").is_none());
}
