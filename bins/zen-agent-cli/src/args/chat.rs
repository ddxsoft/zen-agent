//! Canonical Chat and Ask argument types.

use clap::Args;

#[derive(Debug, Args)]
pub struct AskArgs {
    #[arg(long)]
    pub session_id: Option<String>,
    #[arg(
        short = 'm',
        long = "message",
        conflicts_with_all = ["positional_message", "each_line"]
    )]
    pub message: Option<String>,
    #[arg(value_name = "MESSAGE", conflicts_with = "each_line")]
    pub positional_message: Option<String>,
    #[arg(
        long,
        conflicts_with_all = ["message", "positional_message", "stream"]
    )]
    pub each_line: bool,
    #[arg(long = "skill")]
    pub skill_names: Vec<String>,
    #[arg(long, conflicts_with = "each_line")]
    pub stream: bool,
    #[arg(long, requires = "stream", value_enum)]
    pub subagent_preset: Option<SubagentPresetArg>,
    /// Enable bounded parallel web research.
    #[arg(long, requires = "stream", conflicts_with = "subagent_preset")]
    pub parallel_research: bool,
    #[arg(
        long,
        default_value_t = 16,
        help = "Maximum ready events per streaming batch"
    )]
    pub stream_limit: usize,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum SubagentPresetArg {
    Readonly,
    WebResearch,
}

impl AskArgs {
    pub fn explicit_message(&self) -> Option<&str> {
        self.message
            .as_deref()
            .or(self.positional_message.as_deref())
    }
}

#[derive(Debug)]
pub struct ChatArgs {
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: crate::chat_repl::ChatEventModeArg,
    pub message: Option<String>,
    pub positional_message: Option<String>,
    pub plain: bool,
}
