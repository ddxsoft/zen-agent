use std::io::Write;

use crate::dispatch::CommandResult;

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
        let exit_code = result.as_ref().map_or_else(|error| error.exit_code(), |_| 0);
        match (self.mode, result) {
            (OutputMode::Human, Ok(outcome)) => {
                self.write_stdout(super::human::encode(outcome).as_bytes())?
            }
            (OutputMode::Plain, Ok(outcome)) => {
                self.write_stdout(super::plain::encode(outcome).as_bytes())?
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
