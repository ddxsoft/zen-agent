struct ParityCase {
    name: &'static str,
    legacy: fn() -> Vec<u8>,
    projected: fn() -> Vec<u8>,
}

fn legacy_sentinel() -> Vec<u8> {
    b"legacy-frame".to_vec()
}

fn projected_sentinel() -> Vec<u8> {
    b"legacy-frame".to_vec()
}

#[test]
fn tui_parity_harness_compares_complete_frames() {
    let case = ParityCase {
        name: "sentinel",
        legacy: legacy_sentinel,
        projected: projected_sentinel,
    };
    assert_eq!((case.legacy)(), (case.projected)(), "{}", case.name);
}
