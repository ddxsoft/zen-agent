//! Canonical conversation and work-domain argument types.

use clap::{Args, Subcommand};

use super::{
    CallArgs, ChannelCommand, CompletionShell, ConfigCommand, KnowledgeCommand, McpCommand,
    OpsCommand, SchedulerCommand, SessionSkillsCommand, SkillCommand, TaskGraphCommand,
};

#[derive(Debug)]
pub enum CanonicalCommand {
    Chat(ChatArgs),
    Ask(AskArgs),
    Session(SessionCommand),
    Task(TaskCommand),
    Skill(SkillCommand),
    Mcp(McpCommand),
    Channel(ChannelCommand),
    Knowledge(KnowledgeCommand),
    Scheduler(SchedulerCommand),
    Ops(OpsCommand),
    Config(ConfigCommand),
    Call(CallArgs),
    Completions(CompletionShell),
}

#[derive(Debug, Args)]
pub struct AskArgs {
    #[arg(long)]
    pub session_id: String,
    #[arg(value_name = "MESSAGE")]
    pub prompt_text: String,
    #[arg(long = "skill")]
    pub skill_names: Vec<String>,
    #[arg(long)]
    pub stream: bool,
    #[arg(long, default_value_t = 16)]
    pub stream_limit: usize,
}

#[derive(Debug)]
pub struct ChatArgs {
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: crate::chat_repl::ChatEventModeArg,
    pub message: Option<String>,
    pub positional_message: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum SessionCommand {
    Create,
    Inspect {
        session_id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 12)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    Transcript {
        session_id: String,
        #[arg(long)]
        json: bool,
    },
    Interrupt {
        session_id: String,
    },
    Resume {
        session_id: String,
    },
    Events {
        session_id: String,
        #[arg(long, default_value_t = 1)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 0)]
        replay_limit: u32,
        #[arg(long, default_value_t = 2)]
        limit: usize,
    },
    Skills {
        #[command(subcommand)]
        command: SessionSkillsCommand,
    },
}

#[derive(Debug, Args)]
#[command(
    args_conflicts_with_subcommands = true,
    subcommand_precedence_over_arg = true
)]
pub struct TaskArgs {
    #[command(subcommand)]
    pub command: Option<TaskCommand>,
    #[arg(value_name = "TASK_ID", hide = true)]
    pub legacy_task_id: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum TaskCommand {
    List {
        #[arg(long)]
        json: bool,
    },
    Get {
        task_id: String,
    },
    Inspect {
        task_id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 12)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    Cancel {
        task_id: String,
        #[arg(long, default_value = "operator canceled")]
        note: String,
    },
    Watch {
        task_id: String,
        #[arg(long, default_value_t = 3)]
        limit: usize,
    },
    Graph {
        #[command(subcommand)]
        command: TaskGraphCommand,
    },
}
