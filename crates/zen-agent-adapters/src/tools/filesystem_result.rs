use super::filesystem_contract::FsReadResult;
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
