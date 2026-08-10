use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

const DEADLINE: Duration = Duration::from_secs(18);
const DSR_QUERY: &str = "\u{1b}[6n";
const SECRETS: [&str; 2] = ["M3_PTY_SECRET", "M4_DEFAULT_PTY_SECRET"];
const RESTORE_MARKERS: [&str; 3] = ["\u{1b}[?2004l", "\u{1b}[?25h", "\u{1b}[?1049l"];

pub struct PtyRun {
    pub status: portable_pty::ExitStatus,
    pub output: String,
}

pub fn run_in_pty(program: &str, args: &[String], surface: &str, quit: &[u8]) -> PtyRun {
    let started = Instant::now();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open native pty");
    let writer = Arc::new(Mutex::new(pair.master.take_writer().expect("take writer")));
    let output = Arc::new(Mutex::new(String::new()));
    let reader_output = Arc::clone(&output);
    let reader_writer = Arc::clone(&writer);
    let mut reader = pair.master.try_clone_reader().expect("clone reader");
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        let mut pending = String::new();
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            let chunk = String::from_utf8_lossy(&buffer[..count]).into_owned();
            pending.push_str(&chunk);
            while let Some(index) = pending.find(DSR_QUERY) {
                let mut handle = reader_writer.lock().expect("writer lock");
                handle.write_all(b"\x1b[24;100R").expect("write DSR reply");
                handle.flush().expect("flush DSR reply");
                pending.replace_range(index..index + DSR_QUERY.len(), "");
            }
            reader_output.lock().expect("output lock").push_str(&chunk);
        }
    });
    let mut command = CommandBuilder::new(program);
    for arg in args {
        command.arg(arg);
    }
    let mut child = pair.slave.spawn_command(command).expect("spawn PTY child");
    drop(pair.slave);
    while !output_contains(&output.lock().expect("output lock"), surface) {
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            let captured = SECRETS.iter().fold(
                output.lock().expect("output lock").clone(),
                |text, secret| text.replace(secret, "<redacted>"),
            );
            panic!("surface not observed: {surface}; captured={captured:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    {
        let mut handle = writer.lock().expect("writer lock");
        handle.write_all(quit).expect("write quit");
        handle.flush().expect("flush quit");
    }
    let status = loop {
        if let Some(status) = child.try_wait().expect("query child") {
            break status;
        }
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            panic!("PTY child did not exit");
        }
        thread::sleep(Duration::from_millis(20));
    };
    drop(writer);
    drop(pair.master);
    let _ = reader_thread.join();
    let captured = output.lock().expect("output lock").clone();
    PtyRun {
        status,
        output: captured,
    }
}

pub fn output_contains(captured: &str, needle: &str) -> bool {
    if captured.contains(needle) {
        return true;
    }
    let visible = strip_terminal_sequences(captured);
    let compact_output: String = visible.chars().filter(|ch| !ch.is_whitespace()).collect();
    let compact_needle: String = needle.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact_output.contains(&compact_needle)
}

fn strip_terminal_sequences(captured: &str) -> String {
    #[derive(Clone, Copy)]
    enum State {
        Text,
        Escape,
        Csi,
        Osc,
        OscEscape,
    }

    let mut visible = String::with_capacity(captured.len());
    let mut state = State::Text;
    for ch in captured.chars() {
        state = match state {
            State::Text if ch == '\u{1b}' => State::Escape,
            State::Text => {
                if !ch.is_control() {
                    visible.push(ch);
                }
                State::Text
            }
            State::Escape if ch == '[' => State::Csi,
            State::Escape if ch == ']' => State::Osc,
            State::Escape => State::Text,
            State::Csi if ('@'..='~').contains(&ch) => State::Text,
            State::Csi => State::Csi,
            State::Osc if ch == '\u{7}' => State::Text,
            State::Osc if ch == '\u{1b}' => State::OscEscape,
            State::Osc => State::Osc,
            State::OscEscape if ch == '\\' => State::Text,
            State::OscEscape => State::Osc,
        };
    }
    visible
}

pub fn assert_safe_restore(status: portable_pty::ExitStatus, captured: &str) {
    assert!(status.success());
    for secret in SECRETS {
        assert!(!captured.contains(secret), "secret sentinel leaked");
    }
    for marker in RESTORE_MARKERS {
        assert!(
            captured.contains(marker),
            "missing restore marker {marker:?}"
        );
    }
}
