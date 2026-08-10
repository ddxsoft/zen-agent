mod support;

use support::pty::{assert_safe_restore, output_contains, run_in_pty};

#[test]
fn omitted_ui_with_next_policy_launches_next_and_restores() {
    let args = vec![
        "--endpoint".to_owned(),
        "http://127.0.0.1:9/?token=M3_PTY_SECRET".to_owned(),
    ];
    let run = run_in_pty(
        env!("CARGO_BIN_EXE_zen-m3-next-rehearsal"),
        &args,
        "connection:",
        b"\x11",
    );
    assert!(output_contains(&run.output, "connection:"));
    assert_safe_restore(run.status, &run.output);
}
