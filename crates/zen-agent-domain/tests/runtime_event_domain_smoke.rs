use zen_agent_domain::{RuntimeEventKind, SessionInterruptedPayload, SessionResumedPayload};

#[test]
fn runtime_event_domain_smoke() {
    assert_eq!(
        RuntimeEventKind::SessionInterrupted.as_str(),
        "SessionInterrupted"
    );
    assert_eq!(RuntimeEventKind::SessionResumed.as_str(), "SessionResumed");

    let interrupted = SessionInterruptedPayload {
        reason: "operator request".to_owned(),
    };
    let resumed = SessionResumedPayload {
        resumed_from: "INTERRUPTED".to_owned(),
    };

    assert_eq!(interrupted.reason, "operator request");
    assert_eq!(resumed.resumed_from, "INTERRUPTED");
}
