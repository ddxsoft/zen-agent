use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use zen_agent_tui::dashboard::{
    keys, DashboardAction, DashboardPanels, DashboardState, DashboardTab,
};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent {
        code,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

#[test]
fn f7_selects_additive_skills_tab() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        Some("session-1".to_owned()),
    );

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::F(7))),
        DashboardAction::SwitchTab(DashboardTab::Skills)
    );
    assert_eq!(state.active_tab, DashboardTab::Skills);
    assert_eq!(DashboardTab::ALL.len(), 7);
    assert_eq!(DashboardTab::Skills.label(), "F7 Skills");
}

#[test]
fn operator_panels_mount_skills_without_replacing_existing_tabs() {
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), vec![]);
    for tab in DashboardTab::ALL {
        assert!(panels.has_panel_for_test(tab), "missing panel for {tab:?}");
    }
}

use zen_agent_tui::client::{
    SkillCatalogActionCode, SkillCatalogAvailability, SkillCatalogDiagnosticsSummarySnapshot,
    SkillCatalogEffectivenessSummarySnapshot, SkillCatalogEntryIdentitySnapshot,
    SkillCatalogEntrySnapshot, SkillCatalogLifecycleSummarySnapshot, SkillCatalogPackageFormat,
    SkillCatalogProjectionSnapshot, SkillCatalogReadinessSummarySnapshot, SkillCatalogScanVerdict,
    SkillCatalogScopeMetadataSnapshot, SkillCatalogSourceKind, SkillDailyActionItemSnapshot,
    SkillDailyPlanMode, SkillDailyPlanSnapshot, SkillRecommendationPosture,
};
use zen_agent_tui::dashboard::skills_tab::{SkillsIntent, SkillsTab};
use zen_agent_tui::dashboard::DashboardTabPanel;

fn catalog_entry(name: &str, availability: SkillCatalogAvailability) -> SkillCatalogEntrySnapshot {
    SkillCatalogEntrySnapshot {
        identity: SkillCatalogEntryIdentitySnapshot {
            source_kind: SkillCatalogSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some(name.to_owned()),
            stable_name: name.to_owned(),
        },
        display_name: name.to_uppercase(),
        description: format!("{name} description"),
        category: "testing".to_owned(),
        tags: vec!["rust".to_owned()],
        format: SkillCatalogPackageFormat::DirectorySkillPackage,
        runtime_state: "ACTIVE".to_owned(),
        scan_verdict: SkillCatalogScanVerdict::Allow,
        is_attachable: matches!(availability, SkillCatalogAvailability::Ready),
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
            posture: "effective".to_owned(),
            usage_count: 4,
            success_count: 3,
            failure_count: 1,
            reason_codes: vec![],
        },
        lifecycle: SkillCatalogLifecycleSummarySnapshot {
            has_registry_entry: true,
            has_active_version: true,
            rollback_available: false,
            readiness_posture: "ready".to_owned(),
        },
        availability,
        reason_codes: vec![],
        next_action: SkillCatalogActionCode::UseActiveVersion,
        shadowed_sources: vec![],
        human_summary: format!("{name} summary"),
    }
}

fn catalog(entries: Vec<SkillCatalogEntrySnapshot>) -> SkillCatalogProjectionSnapshot {
    SkillCatalogProjectionSnapshot {
        scope: SkillCatalogScopeMetadataSnapshot {
            workspace_id: "workspace-1".to_owned(),
            source_roots: vec![],
            readiness_revision: "rev-1".to_owned(),
        },
        generated_at: "2026-07-12T00:00:00Z".to_owned(),
        entries,
    }
}

fn plan_item(name: &str, usable: bool, command_hint: Option<&str>) -> SkillDailyActionItemSnapshot {
    SkillDailyActionItemSnapshot {
        stable_name: name.to_owned(),
        display_name: name.to_uppercase(),
        availability: if usable {
            SkillCatalogAvailability::Ready
        } else {
            SkillCatalogAvailability::SetupNeeded
        },
        recommendation_posture: Some(if usable {
            SkillRecommendationPosture::Recommended
        } else {
            SkillRecommendationPosture::SetupNeeded
        }),
        recommendation_score: Some(88),
        effectiveness: None,
        reason_codes: vec![],
        next_action: if usable {
            SkillCatalogActionCode::UseRecommendedSkill
        } else {
            SkillCatalogActionCode::CompleteSetup
        },
        command_hint: command_hint.map(str::to_owned),
        requires_confirmation: usable,
        is_directly_usable: usable,
        human_summary: format!("{name} plan summary"),
    }
}

fn plan(item: SkillDailyActionItemSnapshot) -> SkillDailyPlanSnapshot {
    SkillDailyPlanSnapshot {
        mode: SkillDailyPlanMode::Focus,
        catalog_generated_at: "catalog-at".to_owned(),
        generated_at: "plan-at".to_owned(),
        active_skill_names: vec![],
        items: vec![item],
        unknown_active_skill_names: vec![],
        next_action: None,
        human_summary: "daily plan".to_owned(),
    }
}

#[test]
fn catalog_selection_is_stable_and_detail_uses_typed_plan() {
    let mut tab = SkillsTab::new();
    tab.sync_chat_context(
        Some("session-1".to_owned()),
        vec![],
        Some("review Rust".to_owned()),
    );
    tab.set_catalog(catalog(vec![
        catalog_entry("alpha", SkillCatalogAvailability::Ready),
        catalog_entry("beta", SkillCatalogAvailability::SetupNeeded),
    ]));
    tab.select_skill_for_test("beta");
    tab.set_catalog(catalog(vec![
        catalog_entry("beta", SkillCatalogAvailability::SetupNeeded),
        catalog_entry("alpha", SkillCatalogAvailability::Ready),
    ]));
    tab.set_focus_plan(
        "beta".to_owned(),
        plan(plan_item("beta", false, Some("zen-agent skill setup beta"))),
    );

    assert_eq!(tab.selected_skill_name(), Some("beta"));
    let rendered = tab
        .draw_lines(&DashboardState::new(
            "endpoint".to_owned(),
            DashboardTab::Skills,
            Some("session-1".to_owned()),
        ))
        .join("\n");
    assert!(rendered.contains("setup_needed"));
    assert!(rendered.contains("diagnostics: clean"));
    assert!(rendered.contains("readiness: ready"));
    assert!(rendered.contains("effectiveness: effective"));
    assert!(rendered.contains("zen-agent skill setup beta [display only]"));
}

#[test]
fn skills_rows_show_active_and_server_recommendation_without_local_scoring() {
    let mut tab = SkillsTab::new();
    tab.sync_chat_context(Some("session-1".to_owned()), vec!["alpha".to_owned()], None);
    tab.set_catalog(catalog(vec![catalog_entry(
        "alpha",
        SkillCatalogAvailability::Ready,
    )]));
    tab.set_recommendation_plan(plan(plan_item("alpha", true, None)));
    let rendered = tab
        .draw_lines(&DashboardState::new(
            "endpoint".to_owned(),
            DashboardTab::Skills,
            Some("session-1".to_owned()),
        ))
        .join("\n");
    assert!(rendered.contains("alpha (active)"));
    assert!(rendered.contains("recommended score=88"));
}

#[test]
fn skills_empty_error_and_refresh_intent_are_explicit() {
    let mut tab = SkillsTab::new();
    tab.set_catalog(catalog(vec![]));
    tab.set_catalog_error("tenant_access_token=secret".to_owned());
    let rendered = tab
        .draw_lines(&DashboardState::new(
            "endpoint".to_owned(),
            DashboardTab::Skills,
            None,
        ))
        .join("\n");
    assert!(rendered.contains("no skills reported by service"));
    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("secret"));
    tab.handle_key(key(KeyCode::Char('r')));
    assert_eq!(
        tab.take_pending_intent(),
        Some(SkillsIntent::RefreshCatalog { refresh: true })
    );
}

#[test]
fn skills_panel_routes_governed_preview_and_detach_intents() {
    let mut tab = SkillsTab::new();
    tab.sync_chat_context(Some("session-1".to_owned()), vec![], None);
    tab.set_catalog(catalog(vec![catalog_entry(
        "alpha",
        SkillCatalogAvailability::Ready,
    )]));

    tab.handle_key(key(KeyCode::Char('p')));
    assert_eq!(
        tab.take_pending_intent(),
        Some(SkillsIntent::Preview {
            session_id: "session-1".to_owned(),
            skill_name: "alpha".to_owned(),
        })
    );

    tab.handle_key(key(KeyCode::Char('d')));
    assert_eq!(
        tab.take_pending_intent(),
        Some(SkillsIntent::Detach {
            session_id: "session-1".to_owned(),
            skill_name: "alpha".to_owned(),
        })
    );
}

#[test]
fn dashboard_panels_move_typed_skills_snapshots_and_intents() {
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), vec![]);
    assert!(panels.set_skills_catalog(catalog(vec![catalog_entry(
        "alpha",
        SkillCatalogAvailability::Ready
    )])));
    panels.skills_refresh_key_for_test();
    assert_eq!(
        panels.take_skills_intent(),
        Some(SkillsIntent::RefreshCatalog { refresh: true })
    );
}

#[test]
fn directly_usable_skill_requires_confirmation_and_waits_for_service_state() {
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), vec![]);
    panels.set_skills_catalog(catalog(vec![catalog_entry(
        "alpha",
        SkillCatalogAvailability::Ready,
    )]));
    panels.set_skills_focus_plan("alpha".to_owned(), plan(plan_item("alpha", true, None)));
    panels.sync_skills_chat_context(Some("session-1".to_owned()));

    panels.skills_use_key_for_test();
    assert_eq!(
        panels.chat_active_skill_names_for_test(),
        Vec::<String>::new()
    );
    assert!(panels.skills_confirmation_for_test().contains("alpha"));

    panels.skills_use_key_for_test();
    assert_eq!(
        panels.take_skills_intent(),
        Some(SkillsIntent::AttachDirect {
            session_id: "session-1".to_owned(),
            skill_name: "alpha".to_owned()
        })
    );
    assert_eq!(
        panels.chat_active_skill_names_for_test(),
        Vec::<String>::new(),
        "confirmed truth changes only after the service snapshot returns"
    );
}

#[test]
fn feedback_detail_and_three_choices_require_enter_confirmation() {
    use zen_agent_tui::client::ExplicitSkillFeedbackChoice;

    let mut entry = catalog_entry("alpha", SkillCatalogAvailability::Ready);
    entry.effectiveness.feedback = Some(feedback_fixture());
    let mut tab = SkillsTab::new();
    tab.set_catalog(catalog(vec![entry]));
    tab.handle_key(key(KeyCode::Enter));
    let _ = tab.take_pending_intent();
    let rendered = tab
        .draw_lines(&DashboardState::new(
            "endpoint".to_owned(),
            DashboardTab::Skills,
            Some("session-1".to_owned()),
        ))
        .join("\n");
    assert!(rendered.contains("sample_count: 9"));
    assert!(!rendered.contains("SESSION_ID_MUST_NOT_RENDER"));

    for (key_code, choice) in [
        (KeyCode::Char('h'), ExplicitSkillFeedbackChoice::Helpful),
        (KeyCode::Char('x'), ExplicitSkillFeedbackChoice::Unhelpful),
        (KeyCode::Char('n'), ExplicitSkillFeedbackChoice::NeedsReview),
    ] {
        tab.handle_key(key(key_code));
        assert!(tab.take_pending_intent().is_none());
        tab.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            tab.take_pending_intent(),
            Some(SkillsIntent::RecordFeedback(ref pending)) if pending.choice == choice
                && pending.stable_skill_name == "alpha"
        ));
    }
}

fn feedback_fixture() -> zen_agent_tui::client::SkillEffectivenessFeedbackSnapshot {
    zen_agent_tui::client::SkillEffectivenessFeedbackSnapshot {
        stable_skill_name: "alpha".to_owned(),
        lifecycle_version_id: Some("version-1".to_owned()),
        generated_at: "2026-07-13T12:00:00Z".to_owned(),
        sample_count: 9,
        recommended_count: 8,
        selected_count: 7,
        attached_count: 6,
        skipped_reason_histogram: Vec::new(),
        succeeded_outcome_count: 4,
        failed_outcome_count: 3,
        helpful_count: 2,
        unhelpful_count: 1,
        needs_review_count: 1,
        posture: "skill.effectiveness.needs_review".to_owned(),
        reason_codes: vec!["skill.feedback.future_reason".to_owned()],
        next_action: "skill.feedback.future_action".to_owned(),
        latest_positive_evidence: vec![zen_agent_tui::client::SkillFeedbackEvidenceSnapshot {
            occurred_at: "2026-07-13T11:00:00Z".to_owned(),
            signal_kind: "skill.feedback.operator_helpful".to_owned(),
            reason_code: None,
            session_id: Some("SESSION_ID_MUST_NOT_RENDER".to_owned()),
            task_id: Some("TASK_ID_MUST_NOT_RENDER".to_owned()),
        }],
        latest_negative_evidence: Vec::new(),
    }
}

#[test]
fn missing_session_or_setup_needed_skill_never_arms_use() {
    let mut panels = DashboardPanels::operator_m5(None, vec![]);
    panels.set_skills_catalog(catalog(vec![catalog_entry(
        "beta",
        SkillCatalogAvailability::SetupNeeded,
    )]));
    panels.set_skills_focus_plan(
        "beta".to_owned(),
        plan(plan_item("beta", false, Some("setup beta"))),
    );
    panels.sync_skills_chat_context(None);
    let _ = panels.take_skills_intent();
    panels.skills_use_key_for_test();
    assert!(panels.skills_confirmation_for_test().is_empty());
    assert!(panels.take_skills_intent().is_none());
}

#[test]
fn dashboard_owns_typed_skills_data_pump_and_panel_stays_client_free() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dashboard =
        std::fs::read_to_string(root.join("src/dashboard/mod.rs")).expect("dashboard source");
    let skills =
        std::fs::read_to_string(root.join("src/dashboard/skills_tab.rs")).expect("skills source");
    for required in [
        "SkillsCatalog",
        "SkillsRecommendationPlan",
        "SkillsFocusPlan",
        "preview_skill_daily_plan",
        "PreviewSkillDailyPlanRequest",
        "SkillsFeedback",
        "record_explicit_skill_feedback",
        "RecordExplicitSkillFeedbackRequest",
        "skills_feedback_in_flight",
    ] {
        assert!(
            dashboard.contains(required),
            "missing typed pump token {required}"
        );
    }
    assert!(!skills.contains("preview_skill_daily_plan"));
    assert!(!skills.contains("list_skill_catalog("));
}
