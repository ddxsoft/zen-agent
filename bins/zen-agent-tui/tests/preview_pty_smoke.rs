use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use portable_pty::ChildKiller;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

const RESTORE_MARKERS: [&str; 3] = ["\u{1b}[?2004l", "\u{1b}[?25h", "\u{1b}[?1049l"];
const LINUX_MOUSE_RESTORE: &str = "\u{1b}[?1000l";
// Windows ConPTY rewrites discrete mouse private modes into combined forms.
const CONPTY_MOUSE_RESTORE: &str = "\u{1b}[?1003;1006l";
const SECRET_SENTINEL: &str = "PTY_SECRET_SENTINEL";
const DEADLINE: Duration = Duration::from_secs(5);
const DSR_QUERY: &str = "\u{1b}[6n";

#[derive(Debug, Clone)]
struct PtyObservation {
    status_success: bool,
    output: String,
    elapsed_ms: u128,
}

#[derive(Debug, Clone)]
enum PtyInteraction {
    WaitContains(&'static str),
    WriteBytes(&'static [u8]),
    Resize { rows: u16, cols: u16 },
}

fn assert_restore_markers(output: &str) {
    for marker in RESTORE_MARKERS {
        assert!(output.contains(marker), "missing restore marker {marker:?}");
    }
    let mouse_restored = if cfg!(windows) {
        output.contains(LINUX_MOUSE_RESTORE) || output.contains(CONPTY_MOUSE_RESTORE)
    } else {
        output.contains(LINUX_MOUSE_RESTORE)
    };
    assert!(
        mouse_restored,
        "missing mouse restore marker (canonical {LINUX_MOUSE_RESTORE:?} or conpty {CONPTY_MOUSE_RESTORE:?})"
    );
}

fn platform_backend_label() -> (&'static str, &'static str) {
    if cfg!(windows) {
        ("windows", "conpty")
    } else if cfg!(target_os = "linux") {
        ("linux", "pty")
    } else {
        ("unknown", "native")
    }
}

fn run_in_native_pty(
    program: &str,
    args: &[&str],
    interactions: &[PtyInteraction],
) -> PtyObservation {
    let started = Instant::now();
    let pty_system = native_pty_system();
    let pair = pty_system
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
    let size = Arc::new(Mutex::new(PtySize {
        rows: 24,
        cols: 100,
        pixel_width: 0,
        pixel_height: 0,
    }));
    let reader_size = Arc::clone(&size);
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        let mut pending = String::new();
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = String::from_utf8_lossy(&buffer[..n]);
                    pending.push_str(&chunk);
                    reply_to_dsr_queries(&mut pending, &reader_writer, &reader_size);
                    reader_output.lock().expect("output lock").push_str(&chunk);
                }
                Err(_) => break,
            }
        }
    });

    let mut command = CommandBuilder::new(program);
    for arg in args {
        command.arg(arg);
    }

    let mut child = pair
        .slave
        .spawn_command(command)
        .expect("spawn program into native pty");
    drop(pair.slave);

    let mut resize_count = 0_u32;
    for interaction in interactions {
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            panic!(
                "pty interaction exceeded five-second deadline; captured={}",
                sanitize(&output.lock().expect("output lock"))
            );
        }
        match interaction {
            PtyInteraction::WaitContains(needle) => {
                wait_for_output(&output, needle, started);
            }
            PtyInteraction::WriteBytes(bytes) => {
                writer
                    .lock()
                    .expect("writer lock")
                    .write_all(bytes)
                    .expect("write pty input");
                writer.lock().expect("writer lock").flush().expect("flush");
            }
            PtyInteraction::Resize { rows, cols } => {
                let next = PtySize {
                    rows: *rows,
                    cols: *cols,
                    pixel_width: 0,
                    pixel_height: 0,
                };
                pair.master.resize(next).expect("resize pty");
                *size.lock().expect("size lock") = next;
                resize_count = resize_count.saturating_add(1);
            }
        }
    }

    let status = wait_for_child(&mut *child, &output, started);
    drop(writer);
    drop(pair.master);
    let _ = reader_thread.join();

    let captured = output.lock().expect("output lock").clone();
    let _ = resize_count;
    PtyObservation {
        status_success: status.success(),
        output: captured,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

fn reply_to_dsr_queries(
    pending: &mut String,
    writer: &Arc<Mutex<Box<dyn Write + Send>>>,
    size: &Arc<Mutex<PtySize>>,
) {
    while let Some(index) = pending.find(DSR_QUERY) {
        let pty_size = *size.lock().expect("size lock");
        let reply = format!("\u{1b}[{};{}R", pty_size.rows, pty_size.cols);
        if let Ok(mut handle) = writer.lock() {
            let _ = handle.write_all(reply.as_bytes());
            let _ = handle.flush();
        }
        let end = index + DSR_QUERY.len();
        pending.replace_range(index..end, "");
    }
}

fn sanitize(value: &str) -> String {
    value.replace(SECRET_SENTINEL, "<redacted>")
}

fn strip_csi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn output_contains(output: &str, needle: &str) -> bool {
    if output.contains(needle) {
        return true;
    }
    let stripped = strip_csi(output);
    if stripped.contains(needle) {
        return true;
    }
    // Native PTY/ConPTY often place glyphs with CUP/CUF instead of literal spaces.
    let compact_output: String = stripped.chars().filter(|c| !c.is_whitespace()).collect();
    let compact_needle: String = needle.chars().filter(|c| !c.is_whitespace()).collect();
    !compact_needle.is_empty() && compact_output.contains(&compact_needle)
}

fn wait_for_output(output: &Arc<Mutex<String>>, needle: &str, started: Instant) {
    loop {
        {
            let current = output.lock().expect("output lock");
            if output_contains(&current, needle) {
                return;
            }
        }
        if started.elapsed() > DEADLINE {
            let current = output.lock().expect("output lock").clone();
            panic!(
                "timed out waiting for {needle:?}; captured={}",
                sanitize(&current)
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_child(
    child: &mut dyn portable_pty::Child,
    output: &Arc<Mutex<String>>,
    started: Instant,
) -> portable_pty::ExitStatus {
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return status;
        }
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            let current = output.lock().expect("output lock").clone();
            panic!(
                "child did not exit within five-second deadline; captured={}",
                sanitize(&current)
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn terminal_guard_restores_native_terminal_on_normal_error_and_panic() {
    let probe = env!("CARGO_BIN_EXE_zen-agent-tui-terminal-restore-probe");
    let mut restore_path_count = 0_u32;

    let normal = run_in_native_pty(probe, &["normal"], &[]);
    assert!(
        normal.status_success,
        "normal restore must exit successfully"
    );
    assert_restore_markers(&normal.output);
    restore_path_count += 1;

    let error = run_in_native_pty(probe, &["error"], &[]);
    assert!(!error.status_success, "error path must exit non-zero");
    assert_restore_markers(&error.output);
    restore_path_count += 1;

    let panic_case = run_in_native_pty(probe, &["panic"], &[]);
    assert!(!panic_case.status_success, "panic path must exit non-zero");
    assert_restore_markers(&panic_case.output);
    restore_path_count += 1;

    let (platform, backend) = platform_backend_label();
    println!(
        "platform={platform} backend={backend} elapsed_ms={} resize_count=0 restore_path_count={restore_path_count}",
        normal.elapsed_ms + error.elapsed_ms + panic_case.elapsed_ms
    );
}

#[test]
fn next_preview_accepts_input_resize_scroll_and_safe_exit_in_native_pty() {
    let binary = env!("CARGO_BIN_EXE_zen-agent-tui");
    let paste = b"\x1b[200~line one\nline two\x1b[201~";
    let page_up = b"\x1b[5~";
    let quit = b"\x11";

    let observation = run_in_native_pty(
        binary,
        &[
            "--ui",
            "next",
            "--endpoint",
            "http://127.0.0.1:9/?token=PTY_SECRET_SENTINEL",
        ],
        &[
            PtyInteraction::WaitContains("Zen Agent"),
            PtyInteraction::WriteBytes(paste),
            PtyInteraction::WriteBytes(page_up),
            PtyInteraction::Resize { rows: 20, cols: 72 },
            PtyInteraction::Resize { rows: 10, cols: 60 },
            PtyInteraction::WriteBytes(quit),
        ],
    );

    assert!(
        observation.elapsed_ms <= DEADLINE.as_millis(),
        "preview exit exceeded deadline"
    );
    assert_restore_markers(&observation.output);
    assert!(
        output_contains(&observation.output, "Zen Agent"),
        "missing preview shell marker"
    );
    assert!(
        !observation.output.contains(SECRET_SENTINEL),
        "secret sentinel leaked into pty output"
    );

    let (platform, backend) = platform_backend_label();
    println!(
        "platform={platform} backend={backend} elapsed_ms={} resize_count=2 restore_path_count=1",
        observation.elapsed_ms
    );
}
