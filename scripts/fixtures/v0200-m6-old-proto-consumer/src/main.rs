//! Frozen v0.19.2 wire consumer. The payload includes the additive M6 field 9;
//! the legacy decoder must retain fields 1-4 and skip the unknown field.

#[derive(Debug, Default, PartialEq, Eq)]
struct LegacyRespondApprovalRequest {
    approval_request_id: String,
    decision: String,
    note: String,
    remember_for_profile: bool,
}

fn read_varint(input: &[u8], cursor: &mut usize) -> Result<u64, &'static str> {
    let mut value = 0_u64;
    for shift in (0..64).step_by(7) {
        let byte = *input.get(*cursor).ok_or("truncated varint")?;
        *cursor += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("oversized varint")
}

fn read_bytes<'a>(input: &'a [u8], cursor: &mut usize) -> Result<&'a [u8], &'static str> {
    let len = usize::try_from(read_varint(input, cursor)?).map_err(|_| "invalid length")?;
    let end = cursor.checked_add(len).ok_or("invalid length")?;
    let bytes = input.get(*cursor..end).ok_or("truncated bytes")?;
    *cursor = end;
    Ok(bytes)
}

fn decode_legacy(input: &[u8]) -> Result<LegacyRespondApprovalRequest, &'static str> {
    let mut cursor = 0;
    let mut decoded = LegacyRespondApprovalRequest::default();
    while cursor < input.len() {
        let key = read_varint(input, &mut cursor)?;
        let field = key >> 3;
        let wire = key & 7;
        match (field, wire) {
            (1, 2) => decoded.approval_request_id = String::from_utf8_lossy(read_bytes(input, &mut cursor)?).into_owned(),
            (2, 2) => decoded.decision = String::from_utf8_lossy(read_bytes(input, &mut cursor)?).into_owned(),
            (3, 2) => decoded.note = String::from_utf8_lossy(read_bytes(input, &mut cursor)?).into_owned(),
            (4, 0) => decoded.remember_for_profile = read_varint(input, &mut cursor)? != 0,
            (_, 0) => { let _ = read_varint(input, &mut cursor)?; }
            (_, 2) => { let _ = read_bytes(input, &mut cursor)?; }
            _ => return Err("unsupported wire type"),
        }
    }
    Ok(decoded)
}

fn main() {
    let additive_m6_payload = [
        0x0a, 0x0a, b'a', b'p', b'p', b'r', b'o', b'v', b'a', b'l', b'-', b'1',
        0x12, 0x07, b'a', b'p', b'p', b'r', b'o', b'v', b'e',
        0x1a, 0x02, b'o', b'k',
        0x20, 0x01,
        0x48, 0x03,
    ];
    let decoded = decode_legacy(&additive_m6_payload).expect("decode additive M6 payload");
    assert_eq!(decoded.approval_request_id, "approval-1");
    assert_eq!(decoded.decision, "approve");
    assert_eq!(decoded.note, "ok");
    assert!(decoded.remember_for_profile);
}
