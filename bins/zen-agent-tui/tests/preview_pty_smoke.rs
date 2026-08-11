use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

const RESTORE_MARKERS: [&str; 3] = ["\u{1b}[?2004l", "\u{1b}[?25h", "\u{1b}[?1049l"];
const LINUX_MOUSE_RESTORE: &str = "\u{1b}[?1000l";
const CONPTY_MOUSE_RESTORE: &str = "\u{1b}[?1003;1006l";
const DSR_QUERY: &str = "\u{1b}[6n";
const DEADLINE: Duration = Duration::from_secs(5);

fn run_probe(mode: &str) -> (bool, String, u128) {
    let started = Instant::now();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open native pty");
    let output = Arc::new(Mutex::new(String::new()));
    let writer = Arc::new(Mutex::new(
        pair.master.take_writer().expect("take pty writer"),
    ));
    let reader_output = Arc::clone(&output);
    let reader_writer = Arc::clone(&writer);
    let mut reader = pair.master.try_clone_reader().expect("clone pty reader");
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        let mut pending = String::new();
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let chunk = String::from_utf8_lossy(&buffer[..count]);
                    pending.push_str(&chunk);
                    while let Some(index) = pending.find(DSR_QUERY) {
                        let mut handle = reader_writer.lock().expect("writer lock");
                        let _ = handle.write_all(b"\x1b[24;100R");
                        let _ = handle.flush();
                        pending.replace_range(index..index + DSR_QUERY.len(), "");
                    }
                    reader_output.lock().expect("output lock").push_str(&chunk);
                }
            }
        }
    });

    let mut command =
        CommandBuilder::new(env!("CARGO_BIN_EXE_zen-agent-tui-terminal-restore-probe"));
    command.arg(mode);
    let mut child = pair
        .slave
        .spawn_command(command)
        .expect("spawn restore probe");
    drop(pair.slave);

    let status = loop {
        if let Some(status) = child.try_wait().expect("poll restore probe") {
            break status;
        }
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            panic!("restore probe exceeded five-second deadline: {mode}");
        }
        thread::sleep(Duration::from_millis(20));
    };
    drop(writer);
    drop(pair.master);
    let _ = reader_thread.join();
    let captured = output.lock().expect("output lock").clone();
    (status.success(), captured, started.elapsed().as_millis())
}

fn assert_restore_markers(output: &str) {
    for marker in RESTORE_MARKERS {
        assert!(output.contains(marker), "missing restore marker {marker:?}");
    }
    assert!(
        output.contains(LINUX_MOUSE_RESTORE) || output.contains(CONPTY_MOUSE_RESTORE),
        "missing mouse restore marker"
    );
}

#[test]
fn terminal_guard_restores_native_terminal_on_normal_error_and_panic() {
    let normal = run_probe("normal");
    assert!(normal.0, "normal restore must exit successfully");
    assert_restore_markers(&normal.1);

    let error = run_probe("error");
    assert!(!error.0, "error path must exit non-zero");
    assert_restore_markers(&error.1);

    let panic_case = run_probe("panic");
    assert!(!panic_case.0, "panic path must exit non-zero");
    assert_restore_markers(&panic_case.1);

    println!(
        "elapsed_ms={} resize_count=0 restore_path_count=3",
        normal.2 + error.2 + panic_case.2
    );
}
