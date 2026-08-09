use zen_agent_client::SessionDiagnosticsSnapshot;
use zen_agent_tui::ui::render_session_diagnostics_to_string;

const SENTINEL: &str = "ZEN_PROVENANCE_SENTINEL_v0_18_0_nonsecret";
const CONTROL: &str = "line1\u{0007}line2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provenance {
    RawForwarded,
    SafeNormalized,
    OmittedOrTransformed,
}

fn classify(rendered: &str, raw_message: &str, approved_safe: Option<&str>) -> Provenance {
    if rendered.contains(raw_message) {
        Provenance::RawForwarded
    } else if approved_safe.is_some_and(|safe| rendered.contains(safe)) {
        Provenance::SafeNormalized
    } else {
        Provenance::OmittedOrTransformed
    }
}

#[test]
fn tui_provider_error_message_provenance_is_classified() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.latest_provider_error_category = Some("timeout".to_owned());
    snapshot.latest_provider_error_message = Some(SENTINEL.to_owned());
    snapshot.latest_provider_error_provider = Some("fixture-provider".to_owned());
    snapshot.latest_provider_error_model = Some("fixture-model".to_owned());
    snapshot.latest_provider_error_note = Some("operator note".to_owned());
    let rendered = render_session_diagnostics_to_string(&snapshot, 160, 40);
    let observed = classify(&rendered, SENTINEL, None);
    assert_eq!(observed, Provenance::RawForwarded);
    let mut projection = zen_agent_presentation::ProjectionSession::new("e1:legacy-shadow");
    let safe = format!(
        "{:?}",
        zen_agent_presentation::project_safe_session_diagnostics(&snapshot, &mut projection)
    );
    assert_eq!(
        classify(&safe, SENTINEL, None),
        Provenance::OmittedOrTransformed
    );
    assert!(safe.contains("provider.timeout"));
    eprintln!("TUI_PROVIDER_ERROR_PROVENANCE={observed:?}");
    if let Ok(expected) = std::env::var("ZEN_EXPECT_PROVIDER_ERROR_PROVENANCE") {
        match expected.as_str() {
            "SAFE_NORMALIZED" => assert_eq!(observed, Provenance::SafeNormalized),
            "RAW_FORWARDED" => assert_eq!(observed, Provenance::RawForwarded),
            "OMITTED_OR_TRANSFORMED" => {
                assert_eq!(observed, Provenance::OmittedOrTransformed)
            }
            other => panic!("unknown expectation {other}"),
        }
    }
}

#[test]
fn tui_provider_error_control_character_provenance_is_classified() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.latest_provider_error_category = Some("unavailable".to_owned());
    snapshot.latest_provider_error_message = Some(CONTROL.to_owned());
    let rendered = render_session_diagnostics_to_string(&snapshot, 160, 40);
    let observed = classify(&rendered, CONTROL, None);
    assert_eq!(observed, Provenance::RawForwarded);
    let mut projection = zen_agent_presentation::ProjectionSession::new("e1:control-shadow");
    let safe = format!(
        "{:?}",
        zen_agent_presentation::project_safe_session_diagnostics(&snapshot, &mut projection)
    );
    assert_eq!(
        classify(&safe, CONTROL, None),
        Provenance::OmittedOrTransformed
    );
    assert!(!safe.chars().any(char::is_control));
    eprintln!("TUI_PROVIDER_ERROR_CONTROL_PROVENANCE={observed:?}");
    if let Ok(expected) = std::env::var("ZEN_EXPECT_PROVIDER_ERROR_PROVENANCE") {
        match expected.as_str() {
            "SAFE_NORMALIZED" => assert_eq!(observed, Provenance::SafeNormalized),
            "RAW_FORWARDED" => assert_eq!(observed, Provenance::RawForwarded),
            "OMITTED_OR_TRANSFORMED" => {
                assert_eq!(observed, Provenance::OmittedOrTransformed)
            }
            other => panic!("unknown expectation {other}"),
        }
    }
}
