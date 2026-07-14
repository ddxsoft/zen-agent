#[test]
fn governance_workflow_contract_is_centralized_and_utf8_exact() {
    let source = include_str!("../src/channel/workflow/governance.rs");
    for required in [
        "pub(crate) struct ChannelDeliveryGovernanceRequest",
        "pub(crate) struct ChannelDeliveryGovernanceOutcome",
        "pub(crate) async fn evaluate_and_admit_channel_delivery",
        "evaluate_channel_delivery_governance",
        "admit_or_expand_channel_delivery",
        "ChannelDeliveryGovernanceReason::DependencyUnavailable",
        "ChannelDeliveryGovernanceDisposition::Paused",
        "ChannelDeliveryGovernanceDisposition::Retry",
        "ChannelDeliveryGovernanceDisposition::DeadLetter",
    ] {
        assert!(
            source.contains(required),
            "missing governance contract: {required}"
        );
    }
    assert!(source.contains("body_bytes"));
    assert!(!source.contains(".chars().count()"));
    assert_eq!("治理🙂".as_bytes().len(), 10);
}
