//! Canonical conversation and work-domain argument types.

use clap::Subcommand;

use super::{
    chat::{AskArgs, ChatArgs},
    AuthCommand, CallArgs, ChannelCommand, CompletionShell, ConfigCommand, KnowledgeCommand,
    McpCommand, OpsCommand, ProgramCommand, SchedulerCommand, SkillCommand, TaskGraphCommand,
};

#[derive(Debug)]
pub enum CanonicalCommand {
    Daemon(super::DaemonCommand),
    Team(super::TeamCommand),
    Auth(AuthCommand),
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
    Program(ProgramCommand),
    Call(CallArgs),
    Completions(CompletionShell),
}

#[derive(Debug, Subcommand)]
pub enum SessionCommand {
    Create,
    /// Create a prepared Session with selected fixed file/artifact/project inputs.
    CreateWithInputs {
        workspace_id: String,
        /// Repeat a JSON source object with kind, source ID/version and target_path.
        #[arg(long = "input")]
        inputs: Vec<String>,
    },
    Files {
        workspace_id: String,
        #[command(subcommand)]
        command: WorkspaceFileCommand,
    },
    Repository {
        workspace_id: String,
        #[command(subcommand)]
        command: RepositoryCommand,
    },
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
}

#[derive(Debug, Subcommand)]
pub enum WorkspaceFileCommand {
    List,
    Upload {
        path: std::path::PathBuf,
        #[arg(long)]
        logical_path: String,
        #[arg(long)]
        expected_version: Option<u64>,
    },
    Download {
        file_id: String,
        version: u64,
        destination: std::path::PathBuf,
    },
    DownloadArtifact {
        artifact_id: String,
        destination: std::path::PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum RepositoryCommand {
    Get,
    Bind {
        remote_url: String,
        #[arg(long)]
        credential_id: String,
        #[arg(long, default_value = "refs/heads/main")]
        default_ref: String,
        #[arg(long)]
        publish_enabled: bool,
        #[arg(long)]
        expected_version: Option<u64>,
    },
    Unbind {
        #[arg(long)]
        expected_version: u64,
    },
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

pub fn into_canonical(command: super::Command) -> CanonicalCommand {
    match command {
        super::Command::Daemon { command } => CanonicalCommand::Daemon(command),
        super::Command::Workbench { command } => {
            CanonicalCommand::Ops(OpsCommand::Workbench { command })
        }
        super::Command::Auth { command } => CanonicalCommand::Auth(command),
        super::Command::Chat {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
            plain,
        } => CanonicalCommand::Chat(ChatArgs {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
            plain,
        }),
        super::Command::Ask(args) => CanonicalCommand::Ask(args),
        super::Command::Team { command, .. } => CanonicalCommand::Team(command),
        super::Command::Session { command } => CanonicalCommand::Session(command),
        super::Command::Task { command } => CanonicalCommand::Task(command),
        super::Command::Skill { command } => CanonicalCommand::Skill(command),
        super::Command::Mcp { command } => CanonicalCommand::Mcp(command),
        super::Command::Channel { command } => CanonicalCommand::Channel(command),
        super::Command::Knowledge { command } => CanonicalCommand::Knowledge(command),
        super::Command::Scheduler { command } => CanonicalCommand::Scheduler(command),
        super::Command::Ops { command } => CanonicalCommand::Ops(command),
        super::Command::Config { command } => CanonicalCommand::Config(command),
        super::Command::Program { command } => CanonicalCommand::Program(command),
        super::Command::Call { method, params } => {
            CanonicalCommand::Call(CallArgs { method, params })
        }
        super::Command::Completions { shell } => CanonicalCommand::Completions(shell),
    }
}
