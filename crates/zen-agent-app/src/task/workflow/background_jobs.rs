use anyhow::{anyhow, Result};
use serde_json::json;
use zen_agent_domain::BackgroundJobRecord;
use zen_agent_ports::BackgroundJobStorePort;

use crate::{shared::time::format_rfc3339, task::snapshot::BackgroundJobSnapshot};

pub(crate) async fn persist_background_job_administrative_change(
    store: &dyn BackgroundJobStorePort,
    job: BackgroundJobRecord,
) -> Result<BackgroundJobRecord> {
    store.update_background_job(job).await
}

pub(crate) fn build_background_job_snapshot(
    job: &BackgroundJobRecord,
) -> Result<BackgroundJobSnapshot> {
    Ok(BackgroundJobSnapshot {
        background_job_id: job.background_job_id.0.to_string(),
        task_id: job.task_id.0.to_string(),
        lifecycle_state: job.lifecycle_state.as_str().to_owned(),
        job_type: job.job_type.clone(),
        payload_json: job.payload_json.clone(),
        due_at: format_rfc3339(job.due_at)?,
        output_json: job.output_json.clone(),
    })
}

pub(crate) fn execute_deterministic_background_job(
    job: &BackgroundJobRecord,
) -> Result<(String, String)> {
    match job.job_type.as_str() {
        "background:echo" => {
            let text = parse_background_echo_payload(&job.payload_json)?;
            Ok((
                format!("stub-background: echoed {text}"),
                json!({ "text": text }).to_string(),
            ))
        }
        "memory_evidence.rescore" | "memory_evidence.summary" => Ok((
            String::new(),
            json!({
                "status": "queued_reference_processed",
                "job_type": job.job_type,
            })
            .to_string(),
        )),
        other => Err(anyhow!("unsupported background job type: {other}")),
    }
}

pub(crate) fn parse_background_echo_payload(payload_json: &str) -> Result<String> {
    let payload: serde_json::Value = serde_json::from_str(payload_json)?;
    let text = payload
        .get("text")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("background echo payload missing text"))?;
    Ok(text.to_owned())
}

pub(crate) fn parse_background_echo_prompt(prompt_text: &str) -> Option<String> {
    prompt_text
        .strip_prefix("background:echo ")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) fn parse_background_unsupported_prompt(prompt_text: &str) -> Option<String> {
    prompt_text
        .strip_prefix("background:unsupported ")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}
