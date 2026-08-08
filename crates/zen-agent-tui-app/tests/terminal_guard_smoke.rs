use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use zen_agent_tui_app::terminal::{TerminalEnterError, TerminalGuard, TerminalOps};

static TEST_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone)]
struct FakeTerminalOps {
    log: Arc<Mutex<Vec<&'static str>>>,
    fail_on: Option<&'static str>,
}

impl FakeTerminalOps {
    fn new(log: Arc<Mutex<Vec<&'static str>>>) -> Self {
        Self { log, fail_on: None }
    }

    fn failing(log: Arc<Mutex<Vec<&'static str>>>, step: &'static str) -> Self {
        Self {
            log,
            fail_on: Some(step),
        }
    }

    fn record(&mut self, step: &'static str) -> io::Result<()> {
        self.log.lock().expect("log lock").push(step);
        if self.fail_on == Some(step) {
            Err(io::Error::other(step))
        } else {
            Ok(())
        }
    }
}

impl TerminalOps for FakeTerminalOps {
    fn enable_raw_mode(&mut self) -> io::Result<()> {
        self.record("enable_raw")
    }
    fn disable_raw_mode(&mut self) -> io::Result<()> {
        self.record("disable_raw")
    }
    fn enter_alternate_screen(&mut self) -> io::Result<()> {
        self.record("enter_alternate")
    }
    fn leave_alternate_screen(&mut self) -> io::Result<()> {
        self.record("leave_alternate")
    }
    fn hide_cursor(&mut self) -> io::Result<()> {
        self.record("hide_cursor")
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        self.record("show_cursor")
    }
    fn enable_mouse_capture(&mut self) -> io::Result<()> {
        self.record("enable_mouse")
    }
    fn disable_mouse_capture(&mut self) -> io::Result<()> {
        self.record("disable_mouse")
    }
    fn enable_bracketed_paste(&mut self) -> io::Result<()> {
        self.record("enable_paste")
    }
    fn disable_bracketed_paste(&mut self) -> io::Result<()> {
        self.record("disable_paste")
    }
}

fn observed(log: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
    log.lock().expect("log lock").clone()
}

#[test]
fn normal_restore_runs_every_inverse_in_reverse_order() {
    let _lock = TEST_LOCK.lock().expect("test lock");
    let log = Arc::new(Mutex::new(Vec::new()));
    let guard = TerminalGuard::enter_with(FakeTerminalOps::new(Arc::clone(&log)))
        .expect("terminal should enter");
    guard.restore().expect("terminal should restore");

    assert_eq!(
        observed(&log),
        vec![
            "enable_raw",
            "enter_alternate",
            "hide_cursor",
            "enable_mouse",
            "enable_paste",
            "disable_paste",
            "disable_mouse",
            "show_cursor",
            "leave_alternate",
            "disable_raw",
        ]
    );
}

#[test]
fn partial_entry_failure_restores_completed_steps_and_releases_owner() {
    let _lock = TEST_LOCK.lock().expect("test lock");
    let log = Arc::new(Mutex::new(Vec::new()));
    let error = TerminalGuard::enter_with(FakeTerminalOps::failing(
        Arc::clone(&log),
        "enter_alternate",
    ))
    .expect_err("alternate-screen failure must be returned");
    assert!(matches!(error, TerminalEnterError::Step { .. }));
    assert_eq!(
        observed(&log),
        vec!["enable_raw", "enter_alternate", "disable_raw"]
    );

    let second_log = Arc::new(Mutex::new(Vec::new()));
    TerminalGuard::enter_with(FakeTerminalOps::new(Arc::clone(&second_log)))
        .expect("ownership must be released after partial failure")
        .restore()
        .expect("second guard should restore");
}

#[test]
fn panic_unwind_runs_drop_restore() {
    let _lock = TEST_LOCK.lock().expect("test lock");
    let log = Arc::new(Mutex::new(Vec::new()));
    let result = catch_unwind(AssertUnwindSafe({
        let log = Arc::clone(&log);
        move || {
            let _guard = TerminalGuard::enter_with(FakeTerminalOps::new(log))
                .expect("terminal should enter");
            panic!("terminal panic fixture");
        }
    }));

    assert!(result.is_err());
    assert_eq!(
        &observed(&log)[5..],
        [
            "disable_paste",
            "disable_mouse",
            "show_cursor",
            "leave_alternate",
            "disable_raw",
        ]
    );
}

#[test]
fn nested_terminal_owner_is_rejected() {
    let _lock = TEST_LOCK.lock().expect("test lock");
    let first_log = Arc::new(Mutex::new(Vec::new()));
    let first = TerminalGuard::enter_with(FakeTerminalOps::new(first_log))
        .expect("first terminal should enter");

    let second_log = Arc::new(Mutex::new(Vec::new()));
    let error = TerminalGuard::enter_with(FakeTerminalOps::new(second_log))
        .expect_err("nested terminal must be rejected");
    assert!(matches!(error, TerminalEnterError::AlreadyActive));

    first.restore().expect("first terminal should restore");
}
