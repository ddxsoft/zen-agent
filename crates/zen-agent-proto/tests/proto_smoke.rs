#[test]
fn proto_crate_is_placeholder_only() {
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p1-m1-placeholder");
}
