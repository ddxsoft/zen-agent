use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use zen_agent_client::SessionDiagnosticsSnapshot;
use zen_agent_tui::dashboard::{
    render_dashboard_to_string, render_dashboard_with_panels_to_string, DashboardPanels,
    DashboardState, DashboardTab,
};
use zen_agent_tui::ui::{
    render_interactive_chat_to_string, render_session_diagnostics_to_string, InteractiveChatState,
};

fn chat_with_rows(rows: usize) -> InteractiveChatState {
    let mut state = InteractiveChatState::for_session("bench-session".to_owned());
    state.transcript_lines = (0..rows)
        .map(|i| format!("user: row-{i:05} fixed-benchmark-line"))
        .collect();
    state
}

fn deterministic_tasks_dashboard_fixture() -> (DashboardState, DashboardPanels) {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Tasks,
        None,
    );
    let mut panels = DashboardPanels::operator_m2();
    assert!(panels.set_tasks(vec![zen_agent_client::TaskSnapshot {
        task_id: "task-bench-1".to_owned(),
        session_id: "session-bench-1".to_owned(),
        lifecycle_state: "RUNNING".to_owned(),
        workspace_id: "workspace-bench".to_owned(),
        input_text: "deterministic benchmark task".to_owned(),
        task_event_count: 3,
        last_event_type: "AssistantDelta".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: String::new(),
        latest_background_job_id: String::new(),
        latest_background_job_state: String::new(),
    }]));
    (state, panels)
}

fn deterministic_diagnostics_fixture() -> SessionDiagnosticsSnapshot {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-bench-1".to_owned();
    snapshot.latest_provider_error_category = Some("timeout".to_owned());
    snapshot.latest_provider_error_message = Some("bench-nonsecret-message".to_owned());
    snapshot
}

fn bench_renders(c: &mut Criterion) {
    let mut group = c.benchmark_group("tui_render");
    for rows in [100usize, 1_000, 10_000] {
        let state = chat_with_rows(rows);
        for width in [60u16, 80, 120, 160] {
            group.bench_with_input(
                BenchmarkId::new(format!("interactive_chat_{rows}_rows"), width),
                &width,
                |b, &width| {
                    b.iter(|| render_interactive_chat_to_string(black_box(&state), width, 32))
                },
            );
        }
    }

    let dashboard = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    group.bench_function("dashboard_status_120x32_repeated", |b| {
        b.iter(|| render_dashboard_to_string(black_box(&dashboard), 120, 32))
    });

    let (tasks_dashboard, tasks_panels) = deterministic_tasks_dashboard_fixture();
    group.bench_function("dashboard_tasks_120x32", |b| {
        b.iter(|| {
            render_dashboard_with_panels_to_string(
                black_box(&tasks_dashboard),
                black_box(&tasks_panels),
                120,
                32,
            )
        })
    });
    group.bench_function("dashboard_tasks_120x32_repeated_unchanged", |b| {
        b.iter(|| {
            render_dashboard_with_panels_to_string(
                black_box(&tasks_dashboard),
                black_box(&tasks_panels),
                120,
                32,
            )
        })
    });

    let diagnostics = deterministic_diagnostics_fixture();
    group.bench_function("session_diagnostics_120x32", |b| {
        b.iter(|| render_session_diagnostics_to_string(black_box(&diagnostics), 120, 32))
    });
    group.bench_function("session_diagnostics_120x32_repeated_unchanged", |b| {
        b.iter(|| render_session_diagnostics_to_string(black_box(&diagnostics), 120, 32))
    });
    group.finish();
}

criterion_group!(benches, bench_renders);
criterion_main!(benches);
