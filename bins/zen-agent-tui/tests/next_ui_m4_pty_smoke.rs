use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

const DEADLINE: Duration = Duration::from_secs(18);
const DSR_QUERY: &str = "\u{1b}[6n";
const SECRET: &str = "M4_PTY_SECRET";
const RESTORE_MARKERS: [&str; 3] = ["\u{1b}[?2004l", "\u{1b}[?25h", "\u{1b}[?1049l"];

fn output_contains(output: &str, needle: &str) -> bool {
    if output.contains(needle) {
        return true;
    }
    let compact_output: String = output.chars().filter(|ch| !ch.is_whitespace()).collect();
    let compact_needle: String = needle.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact_output.contains(&compact_needle)
}

#[test]
fn next_ui_m4_scripted_input_exits_and_restores_terminal() {
    let started = Instant::now();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open native pty");
    let writer = Arc::new(Mutex::new(
        pair.master.take_writer().expect("take pty writer"),
    ));
    let output = Arc::new(Mutex::new(String::new()));
    let reader_output = Arc::clone(&output);
    let reader_writer = Arc::clone(&writer);
    let mut reader = pair.master.try_clone_reader().expect("clone pty reader");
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
                let reply = b"\x1b[24;100R";
                let mut handle = reader_writer.lock().expect("writer lock");
                let _ = handle.write_all(reply);
                let _ = handle.flush();
                pending.replace_range(index..index + DSR_QUERY.len(), "");
            }
            reader_output.lock().expect("output lock").push_str(&chunk);
        }
    });

    let binary = env!("CARGO_BIN_EXE_zen-agent-tui");
    let mut command = CommandBuilder::new(binary);
    for argument in [
        "--ui",
        "next",
        "--endpoint",
        "http://127.0.0.1:9/?token=M4_PTY_SECRET",
    ] {
        command.arg(argument);
    }
    let mut child = pair
        .slave
        .spawn_command(command)
        .expect("spawn next preview");
    drop(pair.slave);

    loop {
        if output_contains(&output.lock().expect("output lock"), "Zen Agent") {
            break;
        }
        assert!(
            started.elapsed() <= DEADLINE,
            "preview did not render in time"
        );
        thread::sleep(Duration::from_millis(20));
    }

    // One terminal lifecycle: multiline paste, approval navigation/activate keys,
    // local-layer cancel, interrupt-or-clear, then the dedicated quit chord.
    for input in [
        b"\x1b[200~line one\nline two\x1b[201~".as_slice(),
        b"\x1b[B",
        b"\r",
        b"\x1b",
        b"\x03",
        b"\x11",
    ] {
        let mut handle = writer.lock().expect("writer lock");
        handle.write_all(input).expect("write scripted input");
        handle.flush().expect("flush scripted input");
        drop(handle);
        thread::sleep(Duration::from_millis(20));
    }

    let status = loop {
        if let Some(status) = child.try_wait().expect("query child") {
            break status;
        }
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            panic!("preview did not exit after Ctrl+Q");
        }
        thread::sleep(Duration::from_millis(20));
    };
    drop(writer);
    drop(pair.master);
    let _ = reader_thread.join();

    let captured = output.lock().expect("output lock");
    assert!(status.success(), "next preview should exit successfully");
    assert!(!captured.contains(SECRET), "endpoint secret leaked to PTY");
    for marker in RESTORE_MARKERS {
        assert!(
            captured.contains(marker),
            "missing restore marker {marker:?}"
        );
    }
}
