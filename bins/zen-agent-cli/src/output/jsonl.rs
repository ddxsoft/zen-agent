use anyhow::Result;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::dispatch::CommandResult;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Sequence(u64);

impl Sequence {
    pub const fn new() -> Self {
        Self(0)
    }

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
    session_id: Option<&'a str>,
    data: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a crate::output::CliError>,
}

pub fn encode_result(result: &CommandResult) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut sequence = Sequence::new();
    match result {
        Ok(outcome) => {
            for event in &outcome.events {
                write_line(
                    &mut output,
                    Envelope {
                        schema_version: 1,
                        event_type: event.event_type,
                        sequence: sequence.next(),
                        session_id: event.session_id.as_deref(),
                        data: &event.data,
                        error: None,
                    },
                )?;
            }
            let session_id = outcome
                .events
                .iter()
                .rev()
                .find_map(|event| event.session_id.as_deref());
            write_line(
                &mut output,
                Envelope {
                    schema_version: 1,
                    event_type: "command.completed",
                    sequence: sequence.next(),
                    session_id,
                    data: &outcome.payload.data,
                    error: None,
                },
            )?;
        }
        Err(error) => {
            let empty = Value::Object(Map::new());
            write_line(
                &mut output,
                Envelope {
                    schema_version: 1,
                    event_type: "command.failed",
                    sequence: sequence.next(),
                    session_id: None,
                    data: &empty,
                    error: Some(error),
                },
            )?;
        }
    }
    Ok(output)
}

fn write_line(output: &mut Vec<u8>, envelope: Envelope<'_>) -> Result<()> {
    serde_json::to_writer(&mut *output, &envelope)?;
    output.push(b'\n');
    Ok(())
}
