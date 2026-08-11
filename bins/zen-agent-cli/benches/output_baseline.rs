use criterion::{black_box, criterion_group, criterion_main, Criterion};
use zen_agent_cli::{
    format_diagnostics, format_readiness, format_runtime_event_line, run_status_command,
};
use zen_agent_client::{ReadinessSnapshot, RuntimeEventSnapshot, SessionDiagnosticsSnapshot};

#[path = "../tests/support/mod.rs"]
mod support;

fn diagnostics_fixture() -> SessionDiagnosticsSnapshot {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "bench-session".to_owned();
    snapshot.latest_provider_error_category = Some("timeout".to_owned());
    snapshot.latest_provider_error_message = Some("bench-safe-message".to_owned());
    snapshot
}

fn event_fixture(payload_bytes: usize) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "bench-session".to_owned(),
        sequence_no: 1,
        event_type: "AssistantDelta".to_owned(),
        payload_json: format!(
            r#"{{"task_id":"t1","turn_id":"","delta_text":"{}","delta_index":0,"is_final_delta":false}}"#,
            "x".repeat(payload_bytes)
        ),
        recorded_at: "2026-08-07T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

fn bench_formatters(c: &mut Criterion) {
    let diagnostics = diagnostics_fixture();
    c.bench_function("cli_format_diagnostics", |b| {
        b.iter(|| format_diagnostics(black_box(&diagnostics)))
    });

    let readiness = ReadinessSnapshot::for_test_blocked();
    c.bench_function("cli_format_readiness", |b| {
        b.iter(|| format_readiness(black_box(&readiness)))
    });

    for (label, bytes) in [
        ("1kib", 1024usize),
        ("64kib", 64 * 1024),
        ("1mib", 1024 * 1024),
    ] {
        let event = event_fixture(bytes);
        c.bench_function(
            &format!("cli_format_runtime_event_assistant_delta_{label}"),
            |b| b.iter(|| format_runtime_event_line(black_box(&event))),
        );
    }

    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (endpoint, shutdown_tx, server_task) = runtime
        .block_on(support::spawn_test_server())
        .expect("local deterministic service");
    c.bench_function(
        "cli_status_human_captured_command_output_local_fixture",
        |b| {
            b.to_async(&runtime).iter(|| {
                let endpoint = endpoint.clone();
                async move {
                    let rendered = run_status_command(endpoint)
                        .await
                        .expect("captured status output");
                    black_box(rendered)
                }
            })
        },
    );
    runtime
        .block_on(support::shutdown_test_server(shutdown_tx, server_task))
        .expect("shutdown local deterministic service");
}

criterion_group!(benches, bench_formatters);
criterion_main!(benches);
