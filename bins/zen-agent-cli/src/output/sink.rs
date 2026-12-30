use std::io::Write;

use crate::dispatch::{BatchOutcome, CommandResult};

use super::{CliError, ColorMode, OutputMode};

pub struct OutputSink<'a, WOut: Write, WErr: Write> {
    stdout: &'a mut WOut,
    stderr: &'a mut WErr,
    mode: OutputMode,
    #[allow(dead_code)]
    color: ColorMode,
    #[allow(dead_code)]
    stdout_is_terminal: bool,
    sequence: super::jsonl::Sequence,
    live_visible: Option<String>,
}

impl<'a, WOut: Write, WErr: Write> OutputSink<'a, WOut, WErr> {
    pub fn new(
        stdout: &'a mut WOut,
        stderr: &'a mut WErr,
        mode: OutputMode,
        color: ColorMode,
        stdout_is_terminal: bool,
    ) -> Self {
        Self {
            stdout,
            stderr,
            mode,
            color,
            stdout_is_terminal,
            sequence: super::jsonl::Sequence::new(),
            live_visible: None,
        }
    }

    pub fn set_mode(&mut self, mode: OutputMode) {
        self.mode = mode;
    }

    pub fn write_event(&mut self, event: &crate::dispatch::CommandEvent) -> Result<(), CliError> {
        match self.mode {
            OutputMode::Jsonl => {
                let encoded = super::jsonl::encode_event(event, &mut self.sequence)
                    .map_err(|_| CliError::output_write_failed())?;
                self.write_stdout(&encoded)
            }
            OutputMode::Human | OutputMode::Plain if event.event_type == "assistant.delta" => {
                self.live_visible = event.data["accumulated_text"].as_str().map(str::to_owned);
                let text = super::error::sanitize_output_text(
                    event.data["text"].as_str().unwrap_or_default(),
                );
                self.write_stdout(text.as_bytes())
            }
            // JSON stdout remains a single final document. The operator must
            // still receive the plan ID on stderr while submit is waiting.
            OutputMode::Human | OutputMode::Plain | OutputMode::Json
                if event.data["event_type"] == "subagent.spawn.requested" =>
            {
                let line = super::error::sanitize_output_text(
                    event.data["rendered"].as_str().unwrap_or_default(),
                );
                self.stderr
                    .write_all(format!("{line}\n").as_bytes())
                    .and_then(|()| self.stderr.flush())
                    .map_err(|_| CliError::output_write_failed())
            }
            _ => Ok(()),
        }
    }

    pub fn write_result(&mut self, result: &CommandResult) -> Result<u8, CliError> {
        let exit_code = result
            .as_ref()
            .map_or_else(|error| error.exit_code(), |_| 0);
        match (self.mode, result) {
            (OutputMode::Human | OutputMode::Plain, Ok(outcome))
                if outcome.payload.data["streamed"] == true && self.live_visible.is_some() =>
            {
                let answer = super::error::sanitize_output_text(
                    outcome.payload.data["assistant_text"]
                        .as_str()
                        .unwrap_or_default(),
                );
                let visible = self.live_visible.take().unwrap();
                let tail = answer
                    .strip_prefix(&visible)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("\n{answer}"));
                self.write_stdout(format!("{tail}\n").as_bytes())?;
            }
            (OutputMode::Human, Ok(outcome)) => {
                let encoded = super::error::sanitize_output_text(&super::human::encode(outcome));
                self.write_stdout(encoded.as_bytes())?
            }
            (OutputMode::Plain, Ok(outcome)) => {
                let encoded = super::error::sanitize_output_text(&super::plain::encode(outcome));
                self.write_stdout(encoded.as_bytes())?
            }
            (OutputMode::Json, _) => {
                let encoded = super::json::encode_result(result)
                    .map_err(|_| CliError::output_write_failed())?;
                self.write_stdout(&encoded)?;
            }
            (OutputMode::Jsonl, _) => {
                let encoded = super::jsonl::encode_result_with_sequence(result, &mut self.sequence)
                    .map_err(|_| CliError::output_write_failed())?;
                self.write_stdout(&encoded)?;
            }
            (OutputMode::Quiet, Ok(_)) => {}
            (OutputMode::Human | OutputMode::Plain | OutputMode::Quiet, Err(error)) => {
                let summary = format!(
                    "{}[{}]: {}\n",
                    error.category.as_str(),
                    error.code,
                    error.message
                );
                self.write_stderr(summary.as_bytes())?;
            }
        }
        Ok(exit_code)
    }

    pub fn write_batch(&mut self, batch: &BatchOutcome) -> Result<u8, CliError> {
        let exit_code = batch.final_error.as_ref().map_or(0, CliError::exit_code);
        match self.mode {
            OutputMode::Json => {
                let encoded = super::json::encode_batch(batch)
                    .map_err(|_| CliError::output_write_failed())?;
                self.write_stdout(&encoded)?;
            }
            OutputMode::Jsonl => {
                let encoded = super::jsonl::encode_batch(batch)
                    .map_err(|_| CliError::output_write_failed())?;
                self.write_stdout(&encoded)?;
            }
            OutputMode::Human | OutputMode::Plain => {
                for item in &batch.items {
                    let _ = self.write_result(&item.result)?;
                }
            }
            OutputMode::Quiet => {
                if let Some(error) = &batch.final_error {
                    let summary = format!(
                        "{}[{}]: {}\n",
                        error.category.as_str(),
                        error.code,
                        error.message
                    );
                    self.write_stderr(summary.as_bytes())?;
                }
            }
        }
        Ok(exit_code)
    }

    fn write_stdout(&mut self, bytes: &[u8]) -> Result<(), CliError> {
        self.stdout
            .write_all(bytes)
            .and_then(|()| self.stdout.flush())
            .map_err(|_| CliError::output_write_failed())
    }

    fn write_stderr(&mut self, bytes: &[u8]) -> Result<(), CliError> {
        self.stderr
            .write_all(bytes)
            .and_then(|()| self.stderr.flush())
            .map_err(|_| CliError::output_write_failed())
    }
}
