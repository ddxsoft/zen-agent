use std::{env, fs, path::Path, process::ExitCode};

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new(); let mut buf = 0u32; let mut bits = 0u8;
    for byte in input.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if byte == b'=' { break; }
        let value = match byte { b'A'..=b'Z' => byte-b'A', b'a'..=b'z' => byte-b'a'+26, b'0'..=b'9' => byte-b'0'+52, b'+' => 62, b'/' => 63, _ => return Err("invalid base64".into()) } as u32;
        buf = (buf << 6) | value; bits += 6;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); buf &= (1 << bits) - 1; }
    }
    Ok(out)
}
fn require_text(text: &str, needle: &str) -> Result<(), String> {
    text.contains(needle).then_some(()).ok_or_else(|| format!("missing legacy value: {needle}"))
}
fn verify_json(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    for needle in [
        "\"event_kind\": \"ContextSignalEmitted\"", "\"event_kind\": \"ModelCallStarted\"", "\"event_kind\": \"ContextFinalGuardEvaluated\"",
        "\"pressure_state\": \"OK\"", "\"current_estimated_input_units\": 640", "\"context_policy_source\": \"release_default\"", "\"memory_recall_selected_count\": 2", "\"reduction_apply_mode\": \"no_apply\"",
        "\"provider\": \"provider-a\"", "\"model\": \"model-a\"", "\"global_planner_candidate_count\": 5", "\"global_planner_selected_candidate_count\": 3", "\"calibration_reason\": \"release_default\"", "\"calibration_effective_estimated_input_units\": 810",
        "\"state\": \"safe\"", "\"reason\": \"within_hard_limit\"", "\"estimated_input_units\": 810", "\"hard_input_limit_units\": 6278", "\"provider_call_allowed\": true",
    ] { require_text(&text, needle)?; }
    println!("OLD_CONSUMER_JSON_PASS"); Ok(())
}
fn read_varint(bytes: &[u8], index: &mut usize) -> Result<u64, String> {
    let mut value=0u64; let mut shift=0;
    loop { let b=*bytes.get(*index).ok_or("truncated varint")?; *index+=1; value |= u64::from(b & 0x7f) << shift; if b&0x80==0 { return Ok(value); } shift+=7; if shift>63 { return Err("varint overflow".into()); } }
}
fn verify_proto_base64(path: &Path) -> Result<(), String> {
    let bytes = decode_base64(fs::read_to_string(path).map_err(|e| e.to_string())?.trim())?;
    let mut i=0; let mut seen=[false;7];
    while i < bytes.len() {
        let key=read_varint(&bytes,&mut i)?; let field=key>>3; let wire=key&7;
        match (field,wire) {
            (9,2)|(136,2)|(137,2) => { let n=read_varint(&bytes,&mut i)? as usize; let end=i+n; if end>bytes.len(){return Err("truncated bytes".into())}; let s=String::from_utf8_lossy(&bytes[i..end]); if field==9 { if s!="ok"{return Err("pressure mismatch".into())}; seen[0]=true } else if field==136 { if s!="no_apply"{return Err("mode mismatch".into())}; seen[5]=true } else { if !s.is_empty(){return Err("degraded mismatch".into())}; seen[6]=true } i=end; }
            (10,0)|(11,0)|(134,0)|(135,0) => { let v=read_varint(&bytes,&mut i)?; let expected=match field{10=>810,11=>6278,134=>810,135=>810,_=>0}; if v!=expected{return Err(format!("field {field} mismatch"))}; seen[match field{10=>1,11=>2,134=>3,135=>4,_=>0}]=true; }
            (_,0) => { let _=read_varint(&bytes,&mut i)?; }
            (_,1) => i+=8,
            (_,2) => { let n=read_varint(&bytes,&mut i)? as usize; i+=n; }
            (_,5) => i+=4,
            _ => return Err("unsupported wire type".into()),
        }
    }
    if seen.iter().any(|v| !v) { return Err("missing legacy proto field".into()); }
    println!("OLD_CONSUMER_PROTO_PASS"); Ok(())
}
fn main() -> ExitCode {
    let mut args=env::args().skip(1); let mode=args.next(); let path=args.next();
    let result=match (mode.as_deref(),path.as_deref()) { (Some("json"),Some(p))=>verify_json(Path::new(p)), (Some("proto"),Some(p))=>verify_proto_base64(Path::new(p)), _=>Err("usage: <json|proto> <fixture>".into()) };
    match result { Ok(())=>ExitCode::SUCCESS, Err(e)=>{eprintln!("{e}"); ExitCode::FAILURE} }
}
