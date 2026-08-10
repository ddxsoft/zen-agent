#[path = "../../zen-agent-cli/tests/support/pty.rs"]
mod pty;

use pty::{assert_safe_restore, run_in_pty};

#[test]
fn zen_tui_shim_launches_legacy_in_process() {
    let args = vec![
        "--endpoint".to_owned(),
        "http://127.0.0.1:9/?token=M4_DEFAULT_PTY_SECRET".to_owned(),
    ];
    let run = run_in_pty(
        env!("CARGO_BIN_EXE_zen-agent-tui"),
        &args,
        "Zen Agent Dashboard",
        b"\x11",
    );
    // Windows ConPTY can replay the main-screen warning when alternate-screen
    // mode is left. Count the emission region before the first entry instead.
    let before_alternate_screen = run
        .output
        .split("\x1b[?1049h")
        .next()
        .expect("PTY output has a pre-alternate-screen region");
    assert_eq!(
        before_alternate_screen
            .matches("ZEN0183_DEPRECATED_COMMAND")
            .count(),
        1
    );
    assert_safe_restore(run.status, &run.output);
}
