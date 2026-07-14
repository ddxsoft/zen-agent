#[test]
fn connector_authoring_guide_has_all_admission_gates_and_owners() {
    let guide = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/operations/2026-07-15-zen-agent-v0.11.4-connector-authoring-guide.md"
    ));
    for heading in [
        "Gate 1: Capability And Configuration",
        "Gate 2: Credential And Readiness",
        "Gate 3: Inbound Normalize And Dedupe",
        "Gate 4: Binding And Ingress Governance",
        "Gate 5: Outbound And Reliability",
        "Gate 6: Thin Daemon And Operations",
        "Gate 7: Release Evidence",
    ] {
        assert!(guide.contains(heading), "missing {heading}");
    }
    for contract in [
        "Decision: REJECTED | PILOT_READY",
        "Runtime evidence:",
        "Risk owner:",
        "Rollback owner:",
        "SubmitIngress(ingress_kind=channel)",
        "ForwardFeishuCallback",
        "PILOT_READY is not general availability",
    ] {
        assert!(guide.contains(contract), "missing {contract}");
    }
}

#[test]
fn connector_guide_keeps_service_truth_and_thin_channeld_boundary() {
    let guide = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/operations/2026-07-15-zen-agent-v0.11.4-connector-authoring-guide.md"
    ));
    for required in [
        "service-owned binding",
        "service-owned outbox",
        "governance before adapter call",
        "raw provider payload must not enter trace, prompt, or operator snapshots",
        "failed gate keeps the decision REJECTED",
    ] {
        assert!(guide.contains(required), "missing boundary: {required}");
    }
    for false_claim in [
        "old RPCs are deprecated",
        "production-ready Telegram",
        "production-ready DingTalk",
        "production-ready WeCom",
        "production-ready Slack",
    ] {
        assert!(!guide.contains(false_claim), "false claim: {false_claim}");
    }
}
