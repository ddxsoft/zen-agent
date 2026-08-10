use std::io::Write;

use crate::compatibility::DeprecationNotice;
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
        }
    }

    pub fn write_result(&mut self, result: &CommandResult) -> Result<u8, CliError> {
        let exit_code = result
            .as_ref()
            .map_or_else(|error| error.exit_code(), |_| 0);
        match (self.mode, result) {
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
                let encoded = super::jsonl::encode_result(result)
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

    pub fn write_notice(&mut self, notice: DeprecationNotice) -> Result<(), CliError> {
        writeln!(
            self.stderr,
            "{}",
            super::error::sanitize_output_text(&notice.render())
        )
        .and_then(|()| self.stderr.flush())
        .map_err(|_| CliError::output_write_failed())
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
