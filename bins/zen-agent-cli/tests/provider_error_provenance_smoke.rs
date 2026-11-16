use zen_agent_cli::format_diagnostics;
use zen_agent_client::SessionDiagnosticsSnapshot;

const SENTINEL: &str = "ZEN_PROVENANCE_SENTINEL_v0_18_0_nonsecret";
const CONTROL: &str = "line1\u{0007}line2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provenance {
    RawForwarded,
    SafeNormalized,
    OmittedOrTransformed,
}

fn classify(
    rendered: &str,
    raw_message: &str,
    explicitly_approved_normalized_message: Option<&str>,
) -> Provenance {
    if rendered.contains(raw_message) {
        Provenance::RawForwarded
    } else if explicitly_approved_normalized_message
        .is_some_and(|normalized| rendered.contains(normalized))
    {
        Provenance::SafeNormalized
    } else {
        Provenance::OmittedOrTransformed
    }
}

fn expected_from_env() -> Option<Provenance> {
    match std::env::var("ZEN_EXPECT_PROVIDER_ERROR_PROVENANCE")
        .ok()
        .as_deref()
    {
        Some("RAW_FORWARDED") => Some(Provenance::RawForwarded),
        Some("SAFE_NORMALIZED") => Some(Provenance::SafeNormalized),
        Some("OMITTED_OR_TRANSFORMED") => Some(Provenance::OmittedOrTransformed),
        Some(other) => panic!("unknown provenance expectation: {other}"),
        None => None,
    }
}

#[test]
fn service_and_client_provider_error_mapping_locations_are_audited() {
    let service =
        include_str!("../../zen-agent-service/src/grpc/task_knowledge_diagnostics_control.rs");
    let client = include_str!("../../../crates/zen-agent-client/src/session.rs");
    assert!(service.contains("latest_provider_error_message: snapshot"));
    assert!(service.contains(".latest_provider_error_message"));
    assert!(client
        .contains("latest_provider_error_message: non_empty(reply.latest_provider_error_message)"));
    // This source evidence proves the current transport mapping has no explicit
    // normalizer. If either location changes, stop and replace this audit with a
    // transport-level fixture before assigning SAFE_NORMALIZED.
}

#[test]
fn cli_provider_error_message_provenance_is_classified() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.latest_provider_error_category = Some("timeout".to_owned());
    snapshot.latest_provider_error_message = Some(SENTINEL.to_owned());
    snapshot.latest_provider_error_provider = Some("fixture-provider".to_owned());
    snapshot.latest_provider_error_model = Some("fixture-model".to_owned());
    snapshot.latest_provider_error_note = Some("operator note".to_owned());

    let rendered = format_diagnostics(&snapshot);
    assert!(!rendered.contains("sk-"), "fixture must not invent secrets");
    let observed = classify(&rendered, SENTINEL, None);
    eprintln!("CLI_PROVIDER_ERROR_PROVENANCE={observed:?}");
    if let Some(expected) = expected_from_env() {
        assert_eq!(observed, expected);
    }
}

#[test]
fn cli_provider_error_control_character_provenance_is_classified() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.latest_provider_error_category = Some("unavailable".to_owned());
    snapshot.latest_provider_error_message = Some(CONTROL.to_owned());
    let rendered = format_diagnostics(&snapshot);
    let observed = classify(&rendered, CONTROL, None);
    eprintln!("CLI_PROVIDER_ERROR_CONTROL_PROVENANCE={observed:?}");
    // Current baseline is expected RAW_FORWARDED; do not hard-fail M1 without env.
    if let Some(expected) = expected_from_env() {
        assert_eq!(observed, expected);
    }
}
