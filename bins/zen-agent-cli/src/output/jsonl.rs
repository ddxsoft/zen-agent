use anyhow::Result;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::dispatch::{BatchOutcome, CommandResult};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Sequence(u64);

impl Sequence {
    pub const fn new() -> Self {
        Self(0)
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        let current = self.0;
        self.0 = self.0.saturating_add(1);
        current
    }
}

#[derive(Serialize)]
struct Envelope<'a> {
    schema_version: u8,
    #[serde(rename = "type")]
    event_type: &'a str,
    sequence: u64,
    session_id: Option<String>,
    data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a crate::output::CliError>,
}

pub fn encode_result(result: &CommandResult) -> Result<Vec<u8>> {
    let mut sequence = Sequence::new();
    encode_result_with_sequence(result, &mut sequence)
}

pub fn encode_event(
    event: &crate::dispatch::CommandEvent,
    sequence: &mut Sequence,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    write_line(
        &mut output,
        Envelope {
            schema_version: 1,
            event_type: event.event_type,
            sequence: sequence.next(),
            session_id: event
                .session_id
                .as_deref()
                .map(crate::output::error::sanitize_output_text),
            data: crate::output::error::sanitize_json_value(&event.data),
            error: None,
        },
    )?;
    Ok(output)
}

pub fn encode_result_with_sequence(
    result: &CommandResult,
    sequence: &mut Sequence,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    match result {
        Ok(outcome) => {
            for event in &outcome.events {
                write_line(
                    &mut output,
                    Envelope {
                        schema_version: 1,
                        event_type: event.event_type,
                        sequence: sequence.next(),
                        session_id: event
                            .session_id
                            .as_deref()
                            .map(crate::output::error::sanitize_output_text),
                        data: crate::output::error::sanitize_json_value(&event.data),
                        error: None,
                    },
                )?;
            }
            let session_id = outcome
                .events
                .iter()
                .rev()
                .find_map(|event| event.session_id.as_deref())
                .or_else(|| outcome.payload.data["session_id"].as_str());
            write_line(
                &mut output,
                Envelope {
                    schema_version: 1,
                    event_type: "command.completed",
                    sequence: sequence.next(),
                    session_id: session_id.map(crate::output::error::sanitize_output_text),
                    data: crate::output::error::sanitize_json_value(&outcome.payload.data),
                    error: None,
                },
            )?;
        }
        Err(error) => {
            write_line(
                &mut output,
                Envelope {
                    schema_version: 1,
                    event_type: "command.failed",
                    sequence: sequence.next(),
                    session_id: None,
                    data: Value::Object(Map::new()),
                    error: Some(error),
                },
            )?;
        }
    }
    Ok(output)
}

pub fn encode_batch(batch: &BatchOutcome) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut sequence = Sequence::new();
    for item in &batch.items {
        match &item.result {
            Ok(outcome) => {
                let data = serde_json::json!({
                    "input_index": item.input_index,
                    "result": outcome.payload.data,
                });
                write_line(
                    &mut output,
                    Envelope {
                        schema_version: 1,
                        event_type: "batch.item.completed",
                        sequence: sequence.next(),
                        session_id: None,
                        data: crate::output::error::sanitize_json_value(&data),
                        error: None,
                    },
                )?;
            }
            Err(error) => {
                let data = serde_json::json!({"input_index": item.input_index});
                write_line(
                    &mut output,
                    Envelope {
                        schema_version: 1,
                        event_type: "batch.item.failed",
                        sequence: sequence.next(),
                        session_id: None,
                        data: crate::output::error::sanitize_json_value(&data),
                        error: Some(error),
                    },
                )?;
            }
        }
    }
    let summary = serde_json::to_value(&batch.summary)?;
    write_line(
        &mut output,
        Envelope {
            schema_version: 1,
            event_type: "batch.completed",
            sequence: sequence.next(),
            session_id: None,
            data: crate::output::error::sanitize_json_value(&summary),
            error: batch.final_error.as_ref(),
        },
    )?;
    Ok(output)
}

fn write_line(output: &mut Vec<u8>, envelope: Envelope<'_>) -> Result<()> {
    serde_json::to_writer(&mut *output, &envelope)?;
    output.push(b'\n');
    Ok(())
}
