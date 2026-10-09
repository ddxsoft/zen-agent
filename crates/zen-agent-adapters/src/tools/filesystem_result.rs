use super::filesystem_contract::FsReadResult;

pub(crate) fn finish_scan_result(mut value: serde_json::Value, limit: usize) -> Result<String> {
    let field = if value.get("entries").is_some() {
        "entries"
    } else {
        "matches"
    };
    let original_bytes = serde_json::to_vec(&value)?.len();
    value["original_bytes"] = serde_json::json!(original_bytes);
    let mut trimmed = false;
    loop {
        value["returned_count"] = serde_json::json!(value[field].as_array().map_or(0, Vec::len));
        let limit_limited = value["partial_reasons"]
            .as_array()
            .is_some_and(|reasons| reasons.iter().any(|reason| reason == "result_limit"));
        let byte_limited = trimmed
            || value["partial_reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason == "result_bytes"));
        value["truncated"] = serde_json::json!(limit_limited || byte_limited);
        value["truncation_reason"] = serde_json::json!(match (limit_limited, byte_limited) {
            (false, false) => "none",
            (true, false) => "limit",
            (false, true) => "max_result_bytes",
            (true, true) => "limit_and_max_result_bytes",
        });
        value["returned_bytes"] = serde_json::json!(0);
        loop {
            let bytes = serde_json::to_vec(&value)?.len();
            if value["returned_bytes"].as_u64() == Some(bytes as u64) {
                break;
            }
            value["returned_bytes"] = serde_json::json!(bytes);
        }
        let output = serde_json::to_string(&value)?;
        if output.len() <= limit {
            return Ok(output);
        }
        if value[field].as_array_mut().and_then(Vec::pop).is_none() {
            return Err(anyhow!("fs.result_metadata_too_large"));
        }
        value["scan_complete"] = serde_json::json!(false);
        value["count_is_exact"] = serde_json::json!(false);
        if value["partial_reason"].is_null() {
            value["partial_reason"] = serde_json::json!("result_bytes");
        }
        if let Some(reasons) = value["partial_reasons"].as_array_mut() {
            if !reasons.iter().any(|reason| reason == "result_bytes") {
                reasons.push(serde_json::json!("result_bytes"));
            }
        }
        trimmed = true;
    }
}
use anyhow::{anyhow, Result};

pub(crate) fn prefix_at_boundary(text: &str, requested: usize) -> &str {
    let mut end = requested.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
fn update_read_cursor(result: &mut FsReadResult) -> Result<()> {
    result.returned_bytes = result.content.len();
    let next = result
        .offset_bytes
        .checked_add(result.returned_bytes as u64)
        .ok_or_else(|| anyhow!("fs.offset_overflow"))?;
    result.next_offset_bytes = (next < result.bytes).then_some(next);
    result.truncated = result.next_offset_bytes.is_some();
    Ok(())
}
pub(crate) fn finish_read_result(mut result: FsReadResult, limit: usize) -> Result<String> {
    update_read_cursor(&mut result)?;
    let full = serde_json::to_string(&result)?;
    if full.len() <= limit {
        return Ok(full);
    }
    let content = std::mem::take(&mut result.content);
    update_read_cursor(&mut result)?;
    if serde_json::to_string(&result)?.len() > limit {
        return Err(anyhow!("fs.result_metadata_too_large"));
    }
    let (mut low, mut high, mut best) = (0, content.len(), 0);
    while low <= high {
        let middle = low + (high - low) / 2;
        result.content = prefix_at_boundary(&content, middle).to_owned();
        update_read_cursor(&mut result)?;
        if serde_json::to_string(&result)?.len() <= limit {
            best = result.content.len();
            low = middle + 1;
        } else {
            if middle == 0 {
                break;
            }
            high = middle - 1;
        }
    }
    if best == 0 && !content.is_empty() {
        return Err(anyhow!("fs.result_metadata_too_large"));
    }
    result.content = content[..best].to_owned();
    update_read_cursor(&mut result)?;
    let output = serde_json::to_string(&result)?;
    if output.len() > limit {
        return Err(anyhow!("fs.result_metadata_too_large"));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filesystem_result_preserves_first_partial_reason_and_measures_final_json() -> Result<()> {
        let input = serde_json::json!({"matches":[{"line":"中".repeat(2000)}],"scan_complete":false,"count_is_exact":false,"partial_reason":"directory_budget","partial_reasons":["directory_budget"],"original_count":1});
        let output = finish_scan_result(input, 512)?;
        let parsed: serde_json::Value = serde_json::from_str(&output)?;
        assert!(output.len() <= 512);
        assert_eq!(parsed["returned_bytes"], output.len());
        assert_eq!(parsed["partial_reason"], "directory_budget");
        assert_eq!(
            parsed["partial_reasons"],
            serde_json::json!(["directory_budget", "result_bytes"])
        );
        assert_eq!(parsed["returned_count"], 0);
        assert_eq!(parsed["count_is_exact"], false);
        Ok(())
    }
    #[test]
    fn filesystem_result_refuses_metadata_that_cannot_fit() {
        assert!(finish_scan_result(
            serde_json::json!({"matches":[],"path":"x".repeat(2048)}),
            512
        )
        .unwrap_err()
        .to_string()
        .contains("fs.result_metadata_too_large"));
        assert_eq!(prefix_at_boundary("中😀", 5), "中");
    }
}
