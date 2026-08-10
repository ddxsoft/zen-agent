mod support;

use support::pty::{assert_safe_restore, output_contains, run_in_pty};

const ENDPOINT: &str = "http://127.0.0.1:9/?token=M4_DEFAULT_PTY_SECRET";

fn assert_next_entry(args: Vec<String>) {
    let run = run_in_pty(env!("CARGO_BIN_EXE_zen"), &args, "connection:", b"\x11");
    assert!(output_contains(&run.output, "connection:"));
    assert_safe_restore(run.status, &run.output);
}

#[test]
fn root_omitted_ui_launches_next_and_restores_terminal() {
    assert_next_entry(vec!["--endpoint".to_owned(), ENDPOINT.to_owned()]);
}

#[test]
fn chat_omitted_ui_launches_next_and_restores_terminal() {
    assert_next_entry(vec![
        "--endpoint".to_owned(),
        ENDPOINT.to_owned(),
        "chat".to_owned(),
    ]);
}
