use anyhow::{ensure, Result};
use zen_agent_domain::{CoderMutationReasonCode, ReadonlyGitOutputState, ReadonlyGitQueryOutput};

/// Charge the complete serialized envelope, including escaping and metadata.
pub fn encode_reply(result: &ReadonlyGitQueryOutput, limit: usize) -> Result<Vec<u8>> {
    ensure!((1..=65_536).contains(&limit), "git.output_budget_invalid");
    let mut result = result.clone();
    result.summary.output_bytes = result.output_text.len() as u64;
    let full = serde_json::to_vec(&result)?;
    if full.len() <= limit {
        return Ok(full);
    }
    result.summary.truncated = true;
    if matches!(
        result.summary.state,
        ReadonlyGitOutputState::Ready | ReadonlyGitOutputState::Truncated
    ) {
        result.summary.state = ReadonlyGitOutputState::Truncated;
        result.summary.reason_code = Some(CoderMutationReasonCode::GitOutputTruncated);
    }
    let text = std::mem::take(&mut result.output_text);
    result.summary.output_bytes = 0;
    ensure!(
        serde_json::to_vec(&result)?.len() <= limit,
        "git.output_budget_too_small"
    );
    let boundaries: Vec<_> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    let (mut low, mut high) = (0, boundaries.len());
    while low + 1 < high {
        let mid = (low + high) / 2;
        result.output_text = text[..boundaries[mid]].to_owned();
        result.summary.output_bytes = boundaries[mid] as u64;
        if serde_json::to_vec(&result)?.len() <= limit {
            low = mid;
        } else {
            high = mid;
        }
    }
    let mut end = boundaries[low];
    // Structured records remain whole. A single text blob may be cut at a char.
    if let Some(newline) = text[..end].rfind('\n') {
        end = newline + 1;
    }
    result.output_text = text[..end].to_owned();
    result.summary.output_bytes = end as u64;
    let bytes = serde_json::to_vec(&result)?;
    ensure!(bytes.len() <= limit, "git.output_budget_exceeded");
    Ok(bytes)
}
