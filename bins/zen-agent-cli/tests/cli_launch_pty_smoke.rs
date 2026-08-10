mod support;

use support::pty::{assert_safe_restore, output_contains, run_in_pty};

#[test]
fn zen_explicit_legacy_launches_quits_and_restores() {
    let cases = [
        vec![
            "--endpoint".to_owned(),
            "http://127.0.0.1:9/?token=M4_DEFAULT_PTY_SECRET".to_owned(),
            "--ui".to_owned(),
            "legacy".to_owned(),
        ],
        vec![
            "--endpoint".to_owned(),
            "http://127.0.0.1:9/?token=M4_DEFAULT_PTY_SECRET".to_owned(),
            "chat".to_owned(),
            "--ui".to_owned(),
            "legacy".to_owned(),
        ],
    ];
    for args in cases {
        let run = run_in_pty(
            env!("CARGO_BIN_EXE_zen"),
            &args,
            "Zen Agent Dashboard",
            b"\x11",
        );
        assert!(output_contains(&run.output, "Zen Agent Dashboard"));
        assert_safe_restore(run.status, &run.output);
    }
}

#[test]
#[ignore = "invoked explicitly by the M3 rollback rehearsal with staged absolute paths"]
fn staged_binary_pty_probe() {
    let program = std::env::var("ZEN_M3_PTY_PROGRAM").expect("staged program path");
    let args: Vec<String> =
        serde_json::from_str(&std::env::var("ZEN_M3_PTY_ARGS_JSON").expect("staged args JSON"))
            .expect("valid staged args JSON");
    let surface = std::env::var("ZEN_M3_PTY_SURFACE").expect("expected surface");
    let quit = match std::env::var("ZEN_M3_PTY_QUIT").as_deref() {
        Ok("ctrl-q") => b"\x11".as_slice(),
        Ok("escape") => b"\x1b".as_slice(),
        _ => panic!("unsupported staged quit selector"),
    };
    let run = run_in_pty(&program, &args, &surface, quit);
    assert_safe_restore(run.status, &run.output);
}
