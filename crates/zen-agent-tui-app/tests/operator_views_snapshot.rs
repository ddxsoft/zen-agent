use ratatui::backend::TestBackend;
use ratatui::Terminal;
use zen_agent_client::snapshots::*;
use zen_agent_presentation::{
    project_operator_skills, project_skill_catalog_status, BlockId, BlockMeta, CollapsePosture,
    PresentationBlock, PresentationField, ProjectionSession, Sensitivity, StatusBlock,
};
use zen_agent_tui_app::app::{
    AppState, ChannelsViewData, DiagnosticsViewData, LoadState, McpViewData, OperatorRow, Route,
    SkillsViewData, WorkViewKind,
};
use zen_agent_tui_app::preview::render_runtime_preview;
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::ColorDepth;

const SECRET: &str = "Bearer M5_STATUS_SECRET";

fn meta(id: &str) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision: 1,
        stream_key: None,
        sequence_no: None,
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn status_block(category: &'static str, summary: &str) -> StatusBlock {
    StatusBlock {
        meta: meta(category),
        category,
        state: "SERVING".to_owned(),
        summary: summary.to_owned(),
        fields: vec![PresentationField {
            key: "phase",
            value: "operator-work-view".to_owned(),
        }],
        reason_codes: vec![],
    }
}

fn capabilities(color_depth: ColorDepth) -> TerminalCapabilities {
    TerminalCapabilities {
        stdout_is_terminal: true,
        unicode: color_depth != ColorDepth::NoColor,
        border_set: if color_depth == ColorDepth::NoColor {
            BorderSet::Ascii
        } else {
            BorderSet::Unicode
        },
        color_depth,
    }
}

fn render(width: u16, height: u16, color_depth: ColorDepth) -> String {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Status);
    state.status_view.control_plane =
        LoadState::Ready(vec![status_block("status", "zen-agent-service")]);
    state.status_view.skill_catalog =
        LoadState::Ready(vec![status_block("skill_catalog", "skill.demo")]);
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(
                frame,
                &state,
                capabilities(color_depth),
                "api.example.com:443",
            )
        })
        .expect("render status work view");
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>()
}

#[test]
fn status_view_renders_all_frozen_layout_profiles() {
    for (width, height, color_depth) in [
        (120, 32, ColorDepth::TrueColor),
        (80, 24, ColorDepth::Ansi256),
        (60, 16, ColorDepth::Ansi16),
        (60, 8, ColorDepth::Ansi16),
        (80, 24, ColorDepth::NoColor),
    ] {
        let rendered = render(width, height, color_depth);
        assert!(rendered.contains("Status"), "{width}x{height}: {rendered}");
        assert!(
            rendered.contains("zen-agent-service") || height == 8,
            "{width}x{height}: {rendered}"
        );
        assert!(
            rendered.contains("Esc Chat"),
            "{width}x{height}: {rendered}"
        );
        assert!(!rendered.contains(SECRET));
    }
}

#[test]
fn skill_catalog_projection_keeps_only_stable_operator_fields() {
    let catalog = SkillCatalogProjectionSnapshot {
        scope: SkillCatalogScopeMetadataSnapshot {
            workspace_id: "workspace-test".to_owned(),
            source_roots: vec![SkillCatalogSourceRootMetadataSnapshot {
                source_kind: SkillCatalogSourceKind::Workspace,
                root_label: "workspace".to_owned(),
            }],
            readiness_revision: "readiness:test".to_owned(),
        },
        generated_at: "2026-08-09T00:00:00Z".to_owned(),
        entries: vec![catalog_entry()],
    };
    let mut session = ProjectionSession::new("operator:status:skill-catalog");
    let document = project_skill_catalog_status(&catalog, &mut session);
    let debug = format!("{document:?}");

    assert!(!debug.contains(SECRET));
    assert!(!debug.contains("skills/demo/SKILL.md"));
    assert!(debug.contains("skill.demo"));
    assert!(debug.contains("review_needed"));
    assert!(debug.contains("skill.catalog.no_active_version"));
    assert!(document
        .blocks
        .iter()
        .all(|block| matches!(block, PresentationBlock::Status(_))));

    let operator = project_operator_skills(&catalog, None, None, None, &mut session);
    let operator_debug = format!("{operator:?}");
    assert!(operator_debug.contains("skill.demo"));
    assert!(!operator_debug.contains(SECRET));
    assert!(!operator_debug.contains("skills/demo/SKILL.md"));
}

#[test]
fn tasks_view_renders_redacted_detail_and_terminal_tasks_have_no_cancel_action() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Tasks);
    state.tasks_view.data = LoadState::Ready(vec![zen_agent_presentation::TaskStatusBlock {
        meta: meta("task-complete"),
        task_id: "task-complete".to_owned(),
        state: "COMPLETED".to_owned(),
        fields: vec![PresentationField {
            key: "input_text",
            value: "REDACTED".to_owned(),
        }],
    }]);
    state.tasks_view.detail_open = true;
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(
                frame,
                &state,
                capabilities(ColorDepth::Ansi16),
                "api.example.com:443",
            )
        })
        .expect("render tasks");
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("task-complete"));
    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("Cancel task"));
}

#[test]
fn tasks_window_follows_an_offscreen_selection() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Tasks);
    state.tasks_view.data = LoadState::Ready(
        (0..50)
            .map(|index| zen_agent_presentation::TaskStatusBlock {
                meta: meta(&format!("task-{index}")),
                task_id: format!("task-{index}"),
                state: "RUNNING".to_owned(),
                fields: Vec::new(),
            })
            .collect(),
    );
    state.tasks_view.selected = 40;
    let backend = TestBackend::new(60, 12);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(
                frame,
                &state,
                capabilities(ColorDepth::Ansi16),
                "api.example.com:443",
            )
        })
        .expect("render tasks");
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();

    assert!(rendered.contains("> RUNNING | task-40"), "{rendered}");
    assert!(!rendered.contains("task-0"), "{rendered}");
}

fn catalog_entry() -> SkillCatalogEntrySnapshot {
    SkillCatalogEntrySnapshot {
        identity: SkillCatalogEntryIdentitySnapshot {
            source_kind: SkillCatalogSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some("skills/demo/SKILL.md".to_owned()),
            stable_name: "skill.demo".to_owned(),
        },
        display_name: "Demo".to_owned(),
        description: "Demo skill".to_owned(),
        category: "daily".to_owned(),
        tags: vec![],
        format: SkillCatalogPackageFormat::DirectorySkillPackage,
        runtime_state: "enabled".to_owned(),
        scan_verdict: SkillCatalogScanVerdict::Allow,
        is_attachable: true,
        diagnostics: SkillCatalogDiagnosticsSummarySnapshot {
            posture: "clean".to_owned(),
            highest_severity: None,
            reason_codes: vec![],
            issue_count: 0,
            source_categories: vec![],
        },
        readiness: SkillCatalogReadinessSummarySnapshot {
            posture: "ready".to_owned(),
            missing_requirement_kinds: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
        },
        effectiveness: SkillCatalogEffectivenessSummarySnapshot {
            feedback: None,
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![],
        },
        lifecycle: SkillCatalogLifecycleSummarySnapshot {
            has_registry_entry: false,
            has_active_version: false,
            rollback_available: false,
            readiness_posture: "review_needed".to_owned(),
        },
        availability: SkillCatalogAvailability::ReviewNeeded,
        reason_codes: vec![SkillCatalogReasonCode::NoActiveVersion],
        next_action: SkillCatalogActionCode::ReviewLifecycle,
        shadowed_sources: vec![],
        human_summary: SECRET.to_owned(),
        package_version: None,
        manifest_sha256: None,
        stages: vec![],
        exclusive_group: None,
    }
}

#[test]
fn skills_view_renders_only_allowlisted_projected_fields() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Skills);
    state.skills_view.data = LoadState::Ready(SkillsViewData {
        usage: None,
        summary: vec![status_block("skills_summary", "Unified Skills")],
        rows: vec![OperatorRow {
            block: StatusBlock {
                meta: meta("skill.demo"),
                category: "skill",
                state: "ready".to_owned(),
                summary: "skill.demo".to_owned(),
                fields: vec![PresentationField {
                    key: "next_action",
                    value: "attach".to_owned(),
                }],
                reason_codes: vec!["skill.ready".to_owned()],
            },
            intents: vec![],
        }],
    });
    state.skills_view.detail_open = true;
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(frame, &state, capabilities(ColorDepth::Ansi16), "safe")
        })
        .expect("render skills");
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("skill.demo"));
    assert!(rendered.contains("next_action"));
    assert!(!rendered.contains(SECRET));
    assert!(!rendered.contains("SKILL.md"));
}

#[test]
fn mcp_view_renders_authorization_posture_without_credentials() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Mcp);
    state.mcp_view.data = LoadState::Ready(McpViewData {
        rows: vec![OperatorRow {
            block: StatusBlock {
                meta: meta("mcp.safe"),
                category: "mcp_server",
                state: "enabled".to_owned(),
                summary: "mcp.safe".to_owned(),
                fields: vec![PresentationField {
                    key: "authorization_state",
                    value: "authorized".to_owned(),
                }],
                reason_codes: vec![],
            },
            intents: vec![],
        }],
    });
    state.mcp_view.detail_open = true;
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(frame, &state, capabilities(ColorDepth::Ansi16), "safe")
        })
        .expect("render mcp");
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("mcp.safe"));
    assert!(rendered.contains("authorization_state"));
    assert!(!rendered.contains(SECRET));
}

#[test]
fn channels_view_renders_allowlisted_binding_detail_without_secrets_or_controls() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Channels);
    state.channels_view.data = LoadState::Ready(ChannelsViewData {
        rows: vec![OperatorRow {
            block: StatusBlock {
                meta: meta("channel-safe"),
                category: "channel_binding",
                state: "pending".to_owned(),
                summary: "feishu user-safe thread-safe".to_owned(),
                fields: vec![PresentationField {
                    key: "workspace_id",
                    value: "workspace-safe".to_owned(),
                }],
                reason_codes: vec![],
            },
            intents: vec![],
        }],
    });
    state.channels_view.detail_open = true;
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(frame, &state, capabilities(ColorDepth::Ansi16), "safe")
        })
        .expect("render channels");
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("Channels"));
    assert!(rendered.contains("user-safe"));
    assert!(rendered.contains("workspace_id"));
    assert!(!rendered.contains(SECRET));
    assert!(!rendered
        .chars()
        .any(|ch| matches!(ch, '\r' | '\n' | '\t' | '\u{1b}')));
}

#[test]
fn diagnostics_view_renders_only_e1_safe_blocks() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Diagnostics);
    state.diagnostics_view.data = LoadState::Ready(DiagnosticsViewData {
        blocks: vec![zen_agent_presentation::DiagnosticsBlock {
            meta: meta("diagnostics-safe"),
            codes: vec!["provider.timeout".to_owned()],
            fields: vec![PresentationField {
                key: "provider_error_summary",
                value: "Provider request timed out".to_owned(),
            }],
        }],
    });
    state.diagnostics_view.detail_open = true;
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| {
            render_runtime_preview(frame, &state, capabilities(ColorDepth::Ansi16), "safe")
        })
        .expect("render diagnostics");
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("Diagnostics"));
    assert!(rendered.contains("provider.timeout"));
    assert!(rendered.contains("Provider request timed out"));
    assert!(!rendered.contains("Bearer E1_SECRET"));
}

#[test]
fn daily_skill_review_omits_absolute_paths_and_credentials() {
    use zen_agent_client::{
        SkillActionCapabilities, SkillUsageAction, SkillUseOutcome, SkillUseReviewSnapshot,
    };
    use zen_agent_tui_app::app::SkillReviewState;
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Skills);
    state.skill_review = Some(SkillReviewState {
        scope: state.effect_scope(),
        skill_name: "skill.demo".into(),
        snapshot: Some(SkillUseReviewSnapshot {
            session_id: "session-1".into(),
            skill_name: "skill.demo".into(),
            expected_revision: 0,
            outcome: SkillUseOutcome::ConfirmationRequired,
            proposal_id: Some("proposal-1".into()),
            expires_at_unix_secs: Some(100),
            purpose: "Review metadata".into(),
            source: "C:/private/SKILL.md".into(),
            version: Some("1.0.0".into()),
            content_identity_digest: Some("sha256:fixture".into()),
            warnings: vec!["Bearer SECRET_TOKEN".into()],
            missing_requirement_names: vec![],
            reason_codes: vec![],
            primary_action: SkillUsageAction::Confirm,
            capabilities: SkillActionCapabilities {
                can_confirm: true,
                primary_action: SkillUsageAction::Confirm,
                ..SkillActionCapabilities::default()
            },
            reasons: vec![],
            truncated: false,
            omitted_count: 0,
        }),
        in_flight: None,
        submitting: false,
        scroll: 0,
    });
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| {
            render_runtime_preview(frame, &state, capabilities(ColorDepth::Ansi16), "safe")
        })
        .unwrap();
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("skill.demo"));
    assert!(!rendered.contains("C:/private"));
    assert!(!rendered.contains("SKILL.md"));
    assert!(!rendered.contains("SECRET_TOKEN"));
    assert!(
        rendered.contains("1.0.0"),
        "review must show version before confirmation"
    );
}

#[test]
fn daily_skill_disabled_ui_hides_new_default_action_hint() {
    let mut state = AppState::default();
    state.route = Route::WorkView(WorkViewKind::Skills);
    state.skills_view.data = LoadState::Ready(zen_agent_tui_app::app::SkillsViewData {
        usage: Some(zen_agent_client::SessionSkillUsageSnapshot {
            session_id: "session".into(),
            revision: Some(0),
            daily_use_ui_enabled: false,
            catalog_available: false,
            selection_available: false,
            sources_available: false,
            evidence_available: false,
            last_turn_id: None,
            items: vec![],
            next_page_token: None,
            generated_at_unix_secs: 0,
            truncated: false,
            omitted_count: 0,
        }),
        summary: vec![],
        rows: vec![],
    });
    let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
    terminal
        .draw(|frame| {
            render_runtime_preview(frame, &state, capabilities(ColorDepth::Ansi16), "safe")
        })
        .unwrap();
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(
        !rendered.contains("Enter: use/remove"),
        "disabled and legacy fallback pages must not advertise new write actions"
    );
    assert!(rendered.contains("read-only details"));
    assert!(rendered.contains("Read-only compatibility:"));
    assert!(rendered.contains("update or enable the service skills UI"));
}
