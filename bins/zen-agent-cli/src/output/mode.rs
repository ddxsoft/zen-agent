use clap::ValueEnum;

use super::error::CliError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputMode {
    Human,
    Plain,
    Json,
    Jsonl,
    Quiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

impl Default for ColorMode {
    fn default() -> Self {
        Self::Auto
    }
}

pub fn resolve_output_mode(
    explicit: Option<OutputMode>,
    json_alias: bool,
) -> Result<OutputMode, CliError> {
    match (explicit, json_alias) {
        (Some(OutputMode::Json), _) | (None, true) => Ok(OutputMode::Json),
        (Some(mode), false) => Ok(mode),
        (None, false) => Ok(OutputMode::Human),
        (Some(_), true) => Err(CliError::usage(
            "OUTPUT_MODE_CONFLICT",
            "--json conflicts with the selected --output mode",
        )),
    }
}

pub const fn color_enabled(
    output: OutputMode,
    color: ColorMode,
    stdout_is_terminal: bool,
) -> bool {
    if !matches!(output, OutputMode::Human) {
        return false;
    }
    match color {
        ColorMode::Auto => stdout_is_terminal,
        ColorMode::Always => true,
        ColorMode::Never => false,
    }
}

