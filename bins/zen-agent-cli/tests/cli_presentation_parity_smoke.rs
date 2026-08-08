struct ParityCase {
    name: &'static str,
    legacy: fn() -> Vec<u8>,
    projected: fn() -> Vec<u8>,
}

fn legacy_sentinel() -> Vec<u8> {
    b"legacy".to_vec()
}

fn projected_sentinel() -> Vec<u8> {
    b"legacy".to_vec()
}

#[test]
fn cli_parity_harness_compares_complete_bytes() {
    let case = ParityCase {
        name: "sentinel",
        legacy: legacy_sentinel,
        projected: projected_sentinel,
    };
    assert_eq!((case.legacy)(), (case.projected)(), "{}", case.name);
}
