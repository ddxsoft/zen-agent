//! Clap argument definitions for `zen`. No client/network/RPC.
use clap::{Args, Parser, Subcommand};

mod approval;
mod autonomy;
mod call;
mod channels;
mod chat;
mod config;
mod core;
mod diagnostics;
mod extensions;
mod knowledge;
mod mcp;
mod memory;
mod ops;
mod profile;
mod provider;
mod registry;
mod root;
mod scheduler;
mod session;
mod skills;
mod sources;
mod stewardship;
mod task;

pub use call::CallArgs;
pub use config::{ConfigCommand, ConfigModelCommand, ProviderCommand};
pub use ops::{ApprovalCommand, OpsCommand};
pub use chat::{AskArgs, ChatArgs};
pub use root::{CanonicalCommand, SessionCommand, TaskArgs, TaskCommand};
pub use skills::SkillCommand;

#[derive(Debug, Parser)]
pub struct Cli {
    #[arg(long)]
    pub endpoint: Option<String>,
    #[arg(long)]
    pub profile_dir: Option<std::path::PathBuf>,
    #[arg(long, global = true, value_enum)]
    pub output: Option<crate::output::OutputMode>,
    #[arg(long, global = true, value_enum, default_value_t)]
    pub color: crate::output::ColorMode,
    #[arg(long, global = true, hide = true)]
    pub json: bool,
    #[arg(long, value_enum)]
    pub ui: Option<ExplicitUiArg>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ExplicitUiArg {
    Legacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CompletionShell {
    Bash,
    Zsh,
    Fish,
    #[value(name = "powershell")]
    PowerShell,
}

fn parse_non_blank(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        Err("value must not be blank".to_owned())
    } else {
        Ok(value.to_owned())
    }
}

#[derive(Debug, Subcommand)]
pub enum KnowledgeCommand {
    List {
        #[arg(long)]
        json: bool,
    },
    Inspect {
        #[arg(value_parser = parse_non_blank)]
        backend_id: String,
        #[arg(long)]
        json: bool,
    },
    Check {
        #[arg(value_parser = parse_non_blank)]
        backend_id: String,
        #[arg(long)]
        json: bool,
    },
    Search {
        #[arg(value_parser = parse_non_blank)]
        query: String,
        #[arg(long = "backend", value_parser = parse_non_blank)]
        backend_ids: Vec<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(hide = true)]
    Status {
        #[arg(long)]
        json: bool,
    },
    #[command(hide = true)]
    Doctor {
        #[arg(long)]
        json: bool,
        #[arg(long = "continue")]
        continue_on_failure: bool,
    },
    #[command(display_order = 13)]
    Completions {
        #[arg(value_enum)]
        shell: CompletionShell,
    },
    #[command(display_order = 12)]
    Call {
        #[arg(long)]
        method: String,
        #[arg(long, default_value = "{}")]
        params: String,
    },
    #[command(hide = true)]
    StartSession,
    #[command(hide = true)]
    Prompt {
        session_id: String,
        prompt_text: String,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
        #[arg(long)]
        stream: bool,
        #[arg(long, default_value_t = 16)]
        stream_limit: usize,
    },
    #[command(display_order = 2)]
    Ask(AskArgs),
    #[command(display_order = 1)]
    Chat {
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
        #[arg(
            long,
            value_enum,
            default_value_t = crate::chat_repl::ChatEventModeArg::Stream
        )]
        event_mode: crate::chat_repl::ChatEventModeArg,
        #[arg(short = 'm', long = "message")]
        message: Option<String>,
        #[arg(value_name = "MESSAGE")]
        positional_message: Option<String>,
        #[arg(
            long,
            conflicts_with_all = ["message", "positional_message", "ui"]
        )]
        plain: bool,
        #[arg(long, value_enum)]
        ui: Option<ExplicitUiArg>,
    },
    #[command(display_order = 3)]
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    #[command(hide = true)]
    Approve {
        approval_request_id: String,
        #[arg(long, default_value = "approved from cli")]
        note: String,
        #[arg(long)]
        remember: bool,
    },
    #[command(hide = true)]
    Deny {
        approval_request_id: String,
        #[arg(long, default_value = "denied from cli")]
        note: String,
    },
    #[command(hide = true)]
    Extensions,
    #[command(display_order = 6)]
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    #[command(hide = true)]
    Registry {
        #[command(subcommand)]
        command: RegistryCommand,
    },
    #[command(hide = true)]
    ExecutableSource {
        #[command(subcommand)]
        command: ExecutableSourceCommand,
    },
    #[command(hide = true)]
    SkillPackages {
        #[command(subcommand)]
        command: SkillPackageCommand,
    },
    #[command(hide = true)]
    Skills {
        #[command(subcommand)]
        command: SkillsCommand,
    },
    #[command(display_order = 5)]
    Skill {
        #[command(subcommand)]
        command: SkillCommand,
    },
    #[command(display_order = 10)]
    Ops {
        #[command(subcommand)]
        command: OpsCommand,
    },
    #[command(display_order = 11)]
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    #[command(hide = true)]
    SessionSkills {
        #[command(subcommand)]
        command: SessionSkillsCommand,
    },
    #[command(hide = true)]
    Compatibility,
    #[command(hide = true)]
    Models,
    #[command(hide = true)]
    ProviderStatus,
    #[command(hide = true)]
    ProviderProfiles,
    #[command(hide = true)]
    ProviderCheck { profile_name: Option<String> },
    #[command(hide = true)]
    Runtime {
        #[command(subcommand)]
        command: RuntimeCommand,
    },
    #[command(hide = true)]
    Dependency {
        #[command(subcommand)]
        command: DependencyCommand,
    },
    #[command(hide = true)]
    ExternalSourceTrust {
        #[command(subcommand)]
        command: ExternalSourceTrustCommand,
    },
    #[command(hide = true)]
    Readiness {
        #[arg(long = "session")]
        session_id: Option<String>,
        #[arg(long = "prompt")]
        prompt_text: Option<String>,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
        #[arg(long = "shell-command")]
        shell_command: Option<String>,
        #[arg(long = "path")]
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(hide = true)]
    SwitchModel { model: String },
    #[command(hide = true)]
    SwitchProviderProfile { profile_name: String },
    #[command(hide = true)]
    GatewaySend {
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
    },
    #[command(display_order = 7)]
    Channel {
        #[command(subcommand)]
        command: ChannelCommand,
    },
    #[command(display_order = 9)]
    Scheduler {
        #[command(subcommand)]
        command: SchedulerCommand,
    },
    #[command(display_order = 8)]
    Knowledge {
        #[command(subcommand)]
        command: KnowledgeCommand,
    },
    #[command(hide = true)]
    Stewardship {
        #[command(subcommand)]
        command: StewardshipCommand,
    },
    #[command(hide = true)]
    MemoryEvidence {
        workspace_id: String,
        #[arg(long)]
        goal_id: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long, default_value = "SESSION")]
        scope: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    #[command(hide = true)]
    Memory {
        #[command(subcommand)]
        command: OperatorMemoryCommand,
    },
    #[command(hide = true)]
    Autonomy {
        #[command(subcommand)]
        command: AutonomyCommand,
    },
    #[command(hide = true)]
    Diagnostics {
        #[command(subcommand)]
        command: DiagnosticsCommand,
    },
    #[command(hide = true)]
    Tasks {
        #[arg(long)]
        json: bool,
    },
    #[command(hide = true)]
    TaskGraph {
        #[command(subcommand)]
        command: TaskGraphCommand,
    },
    #[command(hide = true)]
    InspectSession {
        session_id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 12)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    #[command(display_order = 4)]
    Task(TaskArgs),
    #[command(hide = true)]
    InspectTask {
        task_id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 12)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    #[command(hide = true)]
    CancelTask {
        task_id: String,
        #[arg(long, default_value = "operator canceled")]
        note: String,
    },
    #[command(hide = true)]
    Transcript {
        session_id: String,
        #[arg(long)]
        json: bool,
    },
    #[command(hide = true)]
    InterruptSession { session_id: String },
    #[command(hide = true)]
    ResumeSession { session_id: String },
    #[command(hide = true)]
    RememberedApprovals,
    #[command(hide = true)]
    RevokeRememberedApproval { remembered_approval_id: String },
    #[command(hide = true)]
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    #[command(hide = true)]
    SkillCandidates {
        #[command(subcommand)]
        command: SkillCandidateCommand,
    },
    #[command(hide = true)]
    LearningIntents {
        #[command(subcommand)]
        command: LearningIntentCommand,
    },
    #[command(hide = true)]
    SkillLifecycle {
        #[command(subcommand)]
        command: SkillLifecycleCommand,
    },
    #[command(hide = true)]
    WatchEvents {
        session_id: String,
        #[arg(long, default_value_t = 1)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 0)]
        replay_limit: u32,
        #[arg(long, default_value_t = 2)]
        limit: usize,
    },
    #[command(hide = true)]
    WatchTask {
        task_id: String,
        #[arg(long, default_value_t = 3)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum ExternalSourceTrustCommand {
    List,
    Upsert {
        #[arg(long)]
        source_kind: String,
        #[arg(long)]
        source_id: String,
        #[arg(long)]
        transport: String,
        #[arg(long)]
        allow_network_egress: bool,
        #[arg(long)]
        allow_local_process: bool,
        #[arg(long, default_value = "mcp")]
        credential_scope: String,
        #[arg(long, default_value = "read")]
        permission: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    List,
    Inspect {
        server_id: String,
    },
    Enable {
        server_id: String,
    },
    Disable {
        server_id: String,
        #[arg(long, default_value = "operator disabled")]
        reason: String,
    },
    Check {
        server_id: String,
    },
    Authorize {
        #[arg(long)]
        pkce: bool,
        server_id: String,
    },
    AuthorizationStatus {
        server_id: String,
    },
    RevokeAuthorization {
        server_id: String,
    },
    RegistryApply {
        workspace_id: String,
        candidate_id: String,
        draft_digest: String,
        #[arg(long)]
        expected_config_revision: Option<String>,
    },
    Registry {
        #[command(subcommand)]
        command: RegistryCommand,
    },
    ExecutableSource {
        #[command(subcommand)]
        command: ExecutableSourceCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum RuntimeCommand {
    List,
    SourcePolicy {
        #[command(subcommand)]
        command: RuntimeSourcePolicyCommand,
    },
    Cache {
        #[command(subcommand)]
        command: RuntimeCacheCommand,
    },
    Bootstrap {
        runtime_kind: String,
        #[arg(long = "download-source")]
        download_source: String,
        #[arg(long)]
        checksum: String,
        #[arg(long = "cache-dir")]
        cache_dir: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum RuntimeSourcePolicyCommand {
    List,
}

#[derive(Debug, Subcommand)]
pub enum RuntimeCacheCommand {
    List {
        #[arg(long = "cache-dir")]
        cache_dir: Option<String>,
    },
    Inspect {
        #[arg(long = "cache-dir")]
        cache_dir: Option<String>,
        #[arg(long = "cache-key")]
        cache_key: String,
    },
    Verify {
        #[arg(long = "cache-dir")]
        cache_dir: Option<String>,
        #[arg(long = "cache-key")]
        cache_key: String,
    },
    Prune {
        #[arg(long = "cache-dir")]
        cache_dir: Option<String>,
    },
    Cleanup {
        #[arg(long = "cache-dir")]
        cache_dir: Option<String>,
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DependencyCommand {
    Inspect {
        #[arg(long)]
        manager: String,
        #[arg(long = "manifest")]
        manifest_path_label: String,
        #[arg(long = "lockfile")]
        lockfile_path_label: Option<String>,
        #[arg(long = "dependency-root")]
        dependency_root_label: Option<String>,
    },
    Prepare {
        #[arg(long)]
        manager: String,
        #[arg(long = "manifest")]
        manifest_path_label: String,
        #[arg(long = "lockfile")]
        lockfile_path_label: Option<String>,
        #[arg(long = "dependency-root")]
        dependency_root_label: Option<String>,
    },
    Review {
        #[arg(long = "proposal-id")]
        proposal_id: String,
        #[arg(long)]
        decision: String,
    },
    Run {
        #[arg(long = "proposal-id")]
        proposal_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum RegistryCommand {
    List,
    Inspect {
        registry_id: String,
    },
    Refresh {
        registry_id: String,
    },
    Catalog {
        registry_id: String,
    },
    Entry {
        registry_id: String,
        entry_id: String,
    },
    Review {
        registry_id: String,
        entry_id: String,
    },
    ApproveReview {
        review_id: String,
        #[arg(long, default_value = "operator:cli")]
        reviewed_by: String,
        #[arg(long, default_value = "approved from cli")]
        note: String,
    },
    RejectReview {
        review_id: String,
        #[arg(long, default_value = "operator:cli")]
        reviewed_by: String,
        #[arg(long, default_value = "rejected from cli")]
        note: String,
    },
    Proposals,
}

#[derive(Debug, Subcommand)]
pub enum ExecutableSourceCommand {
    Inspect {
        source_kind: String,
        source_id: String,
    },
    Enable {
        source_kind: String,
        source_id: String,
    },
    Disable {
        source_kind: String,
        source_id: String,
        #[arg(long, default_value = "operator disabled")]
        reason: String,
    },
    Degrade {
        source_kind: String,
        source_id: String,
        #[arg(long, default_value = "operator degraded")]
        reason: String,
    },
    Recover {
        source_kind: String,
        source_id: String,
    },
    RollbackEvidence {
        source_kind: String,
        source_id: String,
        #[arg(long, default_value = "operator recorded rollback evidence")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 16)]
        limit: u32,
    },
    Get {
        profile_fact_id: String,
    },
    Explain {
        profile_fact_id: String,
    },
    Disable {
        profile_fact_id: String,
        #[arg(long, default_value = "operator disabled")]
        reason: String,
    },
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum SkillCandidateCommand {
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    Inspect {
        skill_candidate_id: String,
    },
    Accept {
        skill_candidate_id: String,
        #[arg(long, default_value = "accepted from cli")]
        note: String,
    },
    Reject {
        skill_candidate_id: String,
        #[arg(long, default_value = "rejected from cli")]
        note: String,
    },
    Archive {
        skill_candidate_id: String,
        #[arg(long, default_value = "archived from cli")]
        note: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum LearningIntentCommand {
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    Approve {
        learning_intent_id: String,
        #[arg(long, default_value = "operator")]
        reviewed_by: String,
        #[arg(long, default_value = "approved from cli")]
        note: String,
    },
    Reject {
        learning_intent_id: String,
        #[arg(long, default_value = "operator")]
        reviewed_by: String,
        #[arg(long, default_value = "rejected from cli")]
        note: String,
    },
    Route {
        learning_intent_id: String,
        #[arg(long, default_value = "operator")]
        operator_id: String,
        #[arg(long, default_value = "routed from cli")]
        note: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SkillLifecycleCommand {
    Import {
        skill_candidate_id: String,
        #[arg(long, default_value = "imported from cli")]
        note: String,
    },
    ImportPackage {
        skill_name: String,
        #[arg(long)]
        note: String,
    },
    ExportPackage {
        skill_registry_entry_id: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        overwrite: bool,
        #[arg(long)]
        note: String,
    },
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    Activate {
        skill_registry_entry_id: String,
        skill_version_id: String,
    },
    Disable {
        skill_registry_entry_id: String,
    },
    Retire {
        skill_registry_entry_id: String,
    },
    Rollback {
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SkillsCommand {
    List {
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },
    Explain {
        skill_name: String,
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },
    Recommend {
        #[arg(long, value_parser = parse_non_empty_cli_value)]
        prompt: String,
        #[arg(long = "active-skill")]
        active_skills: Vec<String>,
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    Create {
        name: String,
        #[arg(long)]
        description: String,
        #[arg(long)]
        category: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    Check {
        name: String,
        #[arg(long)]
        json: bool,
    },
    DryRun {
        name: String,
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        json: bool,
    },
    FeedbackSummary {
        name: String,
        #[arg(long)]
        json: bool,
    },
    Feedback {
        name: String,
        #[command(flatten)]
        choice: SkillFeedbackChoiceArgs,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SessionSkillsCommand {
    Attach {
        #[arg(long)]
        session_id: String,
        skill_name: String,
        #[arg(long)]
        json: bool,
    },
    Detach {
        #[arg(long)]
        session_id: String,
        skill_name: String,
        #[arg(long)]
        json: bool,
    },
    Status {
        #[arg(long)]
        session_id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct SkillFeedbackChoiceArgs {
    #[arg(long)]
    pub helpful: bool,
    #[arg(long)]
    pub unhelpful: bool,
    #[arg(long)]
    pub needs_review: bool,
}

impl SkillFeedbackChoiceArgs {
    pub fn choice(&self) -> crate::client::ExplicitSkillFeedbackChoice {
        match (self.helpful, self.unhelpful, self.needs_review) {
            (true, false, false) => crate::client::ExplicitSkillFeedbackChoice::Helpful,
            (false, true, false) => crate::client::ExplicitSkillFeedbackChoice::Unhelpful,
            (false, false, true) => crate::client::ExplicitSkillFeedbackChoice::NeedsReview,
            _ => unreachable!("clap enforces exactly one feedback choice"),
        }
    }
}

fn parse_non_empty_cli_value(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err("value must not be empty".to_owned())
    } else {
        Ok(trimmed.to_owned())
    }
}
#[derive(Debug, Subcommand)]
pub enum SkillPackageCommand {
    List,
    Inspect {
        skill_name: String,
    },
    View {
        skill_name: String,
        relative_path: String,
    },
    Disable {
        skill_name: String,
        #[arg(long, default_value = "operator disabled")]
        reason: String,
    },
    Enable {
        skill_name: String,
    },
    Explain {
        skill_name: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ChannelCommand {
    List,
    Enable {
        adapter_id: String,
    },
    Disable {
        adapter_id: String,
    },
    Test {
        adapter_id: String,
    },
    TransportTest {
        adapter_id: String,
    },
    FeishuCheck {
        adapter_id: String,
    },
    TransportPoll {
        adapter_id: String,
        #[arg(long)]
        cursor: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Submit {
        adapter_id: String,
        external_message_id: String,
        external_thread_id: String,
        external_user_id: String,
        text: String,
    },
    Bindings {
        adapter_id: Option<String>,
    },
    Approve {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        #[arg(long = "workspace")]
        workspace_id: String,
        #[arg(long = "session")]
        session_id: Option<String>,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value = "operator:cli")]
        operator: String,
    },
    Reject {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        #[arg(long = "workspace", default_value = "default")]
        workspace_id: String,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value = "operator:cli")]
        operator: String,
    },
    Reset {
        #[command(subcommand)]
        command: ChannelResetCommand,
    },
    Rebind {
        thread_binding_id: String,
        session_id: String,
        #[arg(long = "workspace")]
        workspace_id: String,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value = "operator:cli")]
        operator: String,
    },
    Decisions {
        adapter_id: Option<String>,
        #[arg(default_value_t = 20)]
        limit: usize,
    },
    IngressDiagnostics {
        adapter_id: Option<String>,
        #[arg(default_value_t = 20)]
        limit: usize,
    },
    Threads {
        adapter_id: Option<String>,
    },
    Delivery {
        #[arg(default_value_t = 20)]
        limit: usize,
    },
    DeliveryTick {
        #[arg(default_value_t = 20)]
        limit: usize,
    },
    TransportDeliveryTick {
        adapter_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    PairingList {
        adapter_id: Option<String>,
        #[arg(default_value_t = 20)]
        limit: usize,
    },
    PairingSubmit {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        code: String,
        #[arg(default_value = "APPROVE")]
        action: String,
    },
    BindingStatus {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
    },
    TraceInspect {
        channel_trace_id: String,
    },
    TraceList {
        #[arg(default_value_t = 20)]
        limit: usize,
    },
    GatewaySend {
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum SchedulerCommand {
    Status {
        #[arg(long)]
        json: bool,
    },
    Queue {
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    Inspect {
        #[arg(long)]
        kind: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        json: bool,
    },
    Retry {
        #[arg(long)]
        kind: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        expected_state: String,
        #[arg(long)]
        expected_updated_at: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        json: bool,
    },
    Cancel {
        #[arg(long)]
        kind: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        expected_state: String,
        #[arg(long)]
        expected_updated_at: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        json: bool,
    },
    RecoverStale {
        #[command(subcommand)]
        command: SchedulerRecoverStaleCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum SchedulerRecoverStaleCommand {
    Preview {
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    Apply {
        #[arg(long)]
        preview_token: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ChannelResetCommand {
    Identity {
        binding_id: String,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value = "operator:cli")]
        operator: String,
    },
    Thread {
        binding_id: String,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value = "operator:cli")]
        operator: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum StewardshipCommand {
    Goal {
        #[command(subcommand)]
        command: StewardshipGoalCommand,
    },
    FollowUp {
        #[command(subcommand)]
        command: FollowUpCommand,
    },
    Trigger {
        #[command(subcommand)]
        command: TriggerCommand,
    },
    Schedule {
        #[command(subcommand)]
        command: ScheduleCommand,
    },
    ScheduledAutomation {
        #[command(subcommand)]
        command: ScheduledAutomationCommand,
    },
    Memory {
        #[command(subcommand)]
        command: MemoryCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum AutonomyCommand {
    Level {
        #[command(subcommand)]
        command: AutonomyLevelCommand,
    },
    Delegation {
        #[command(subcommand)]
        command: DelegationCommand,
    },
    Decide {
        workspace_id: String,
        action_kind: String,
        #[arg(long)]
        goal_id: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long = "channel")]
        channel_adapter_id: Option<String>,
        #[arg(long = "tool")]
        tool_name: Option<String>,
        #[arg(long, default_value = "operator requested autonomy decision")]
        reason: String,
    },
    Audit {
        #[command(subcommand)]
        command: AutonomyAuditCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum DiagnosticsCommand {
    Aggregate {
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long)]
        goal_id: Option<String>,
        #[arg(long)]
        channel_adapter_id: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    ReductionMetrics {
        workspace_id: String,
        #[arg(long, default_value_t = 0)]
        window_start_unix_secs: i64,
        #[arg(long, default_value_t = i64::MAX)]
        window_end_unix_secs: i64,
    },
    CanaryPromotion {
        #[command(subcommand)]
        command: CanaryPromotionCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum CanaryPromotionCommand {
    Record {
        #[arg(long = "workspace", default_value = "default")]
        workspace_id: String,
        #[arg(long)]
        baseline_policy_digest: String,
        #[arg(long)]
        canary_policy_digest: String,
        #[arg(long, default_value = "release_default")]
        baseline_policy_source: String,
        #[arg(long, default_value = "workspace_override")]
        canary_policy_source: String,
        #[arg(long, default_value = "stub")]
        provider: String,
        #[arg(long, default_value = "stub")]
        model: String,
        #[arg(long, default_value_t = 8000)]
        effective_max_context_units: u32,
        #[arg(long, default_value = "submit_prompt")]
        invocation_kind: String,
        #[arg(long, default_value_t = 1)]
        sample_schema_revision: u32,
        #[arg(long, default_value_t = 0)]
        baseline_window_start_unix_secs: i64,
        #[arg(long, default_value_t = i64::MAX)]
        baseline_window_end_unix_secs: i64,
        #[arg(long, default_value_t = 0)]
        canary_window_start_unix_secs: i64,
        #[arg(long, default_value_t = i64::MAX)]
        canary_window_end_unix_secs: i64,
        #[arg(long, default_value = "operator")]
        rollback_owner: String,
        #[arg(long)]
        operator_note: Option<String>,
        #[arg(long, default_value = "ASSESS")]
        intent: String,
    },
    Get {
        record_id: String,
    },
    List {
        #[arg(long = "workspace", default_value = "default")]
        workspace_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum TaskGraphCommand {
    List {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Inspect {
        task_id: String,
    },
    Plan {
        #[command(subcommand)]
        command: TaskGraphPlanCommand,
    },
    CancelChild {
        child_task_id: String,
        #[arg(long, default_value = "operator canceled child")]
        note: String,
    },
    Cancel {
        root_task_id: String,
        #[arg(long, default_value = "operator canceled graph")]
        note: String,
    },
    ResumeParent {
        parent_task_id: String,
        #[arg(long, default_value = "operator resumed parent from graph")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum TaskGraphPlanCommand {
    Create {
        parent_task_id: String,
        #[arg(long)]
        goal: String,
        #[arg(long = "toolset")]
        toolsets: Vec<String>,
        #[arg(long = "sandbox")]
        sandbox_capabilities: Vec<String>,
        #[arg(long = "budget", default_value_t = 1)]
        budget_cap_units: u32,
        #[arg(long = "approval-posture", default_value = "parent_or_stricter")]
        approval_posture: String,
        #[arg(long)]
        reason: String,
    },
    Approve {
        plan_id: String,
        #[arg(long, default_value = "approved from cli")]
        reason: String,
    },
    Reject {
        plan_id: String,
        #[arg(long, default_value = "rejected from cli")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum AutonomyLevelCommand {
    Set { workspace_id: String, level: String },
    Get { workspace_id: String },
}

#[derive(Debug, Subcommand)]
pub enum DelegationCommand {
    Grant {
        workspace_id: String,
        goal_id: String,
        level: String,
        #[arg(long = "action")]
        actions: Vec<String>,
        #[arg(long = "tool")]
        tools: Vec<String>,
        #[arg(long = "channel")]
        channels: Vec<String>,
        #[arg(long, default_value = "")]
        expires_at: String,
        #[arg(long, default_value = "operator granted delegation")]
        reason: String,
    },
    List {
        workspace_id: String,
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Revoke {
        delegation_scope_id: String,
        #[arg(long, default_value = "operator revoked")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum AutonomyAuditCommand {
    List {
        workspace_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum StewardshipGoalCommand {
    Create {
        title: String,
        success_criteria: String,
        scope: String,
    },
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Inspect {
        goal_id: String,
    },
    Close {
        goal_id: String,
        #[arg(long, default_value = "operator closed")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum FollowUpCommand {
    Create {
        goal_id: String,
        session_id: String,
        action_summary: String,
    },
    List {
        goal_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Inspect {
        follow_up_id: String,
    },
    Cancel {
        follow_up_id: String,
        #[arg(long, default_value = "operator canceled")]
        reason: String,
    },
    Explain {
        follow_up_id: String,
    },
    DraftResume {
        follow_up_id: String,
        #[arg(long, default_value = "operator draft resume")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum TriggerCommand {
    CreateTime {
        goal_id: String,
        follow_up_id: String,
        due_at_rfc3339: String,
    },
    List {
        goal_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Tick {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Resume {
        follow_up_id: String,
        #[arg(long, default_value = "operator resumed")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ScheduleCommand {
    Preview {
        schedule_intent_id: String,
        #[arg(long)]
        now: String,
    },
    Inspect {
        schedule_intent_id: String,
    },
    List {
        #[arg(long, default_value = "default")]
        workspace: String,
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Upcoming {
        #[arg(long, default_value = "default")]
        workspace: String,
        #[arg(long)]
        now: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Approve {
        schedule_intent_id: String,
        #[arg(long, default_value = "approved from cli")]
        reason: String,
    },
    Reject {
        schedule_intent_id: String,
        #[arg(long, default_value = "rejected from cli")]
        reason: String,
    },
    Activate {
        schedule_intent_id: String,
        #[arg(long, default_value = "activated from cli")]
        reason: String,
    },
    Pause {
        watch_trigger_id: String,
        #[arg(long, default_value = "paused from cli")]
        reason: String,
    },
    Resume {
        watch_trigger_id: String,
        #[arg(long, default_value = "resumed from cli")]
        reason: String,
    },
    Cancel {
        watch_trigger_id: String,
        #[arg(long, default_value = "canceled from cli")]
        reason: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ScheduledAutomationCommand {
    Tick {
        #[arg(long, default_value = "default")]
        workspace_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    List {
        goal_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum MemoryCommand {
    List {
        goal_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum OperatorMemoryCommand {
    Recall {
        #[arg(long)]
        workspace_id: String,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long)]
        query: String,
        #[arg(long = "scope")]
        scopes: Vec<String>,
        #[arg(long, default_value_t = 5)]
        limit: usize,
        #[arg(long)]
        min_score: Option<u32>,
        #[arg(long)]
        char_budget: Option<usize>,
        #[arg(long)]
        verbose_breakdown: bool,
    },
    Importance {
        #[command(subcommand)]
        command: MemoryImportanceCommand,
    },
    Quality {
        #[arg(long)]
        workspace_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum MemoryImportanceCommand {
    List {
        #[arg(long)]
        workspace_id: String,
        #[arg(long)]
        review_state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    Commit {
        #[arg(long)]
        workspace_id: String,
        #[arg(long)]
        memory_id: String,
        #[arg(long = "note", default_value = "operator committed")]
        operator_note: String,
    },
    Override {
        #[arg(long)]
        workspace_id: String,
        #[arg(long)]
        memory_id: String,
        #[arg(long)]
        tag: String,
        #[arg(long = "note", default_value = "operator override")]
        operator_note: String,
    },
}

#[cfg(test)]
mod parsing_tests {
    use super::*;
    use clap::Parser;
    use std::ffi::OsString;

    struct TestCli {
        command: Command,
    }

    impl TestCli {
        fn parse_from<I, T>(itr: I) -> Self
        where
            I: IntoIterator<Item = T>,
            T: Into<OsString> + Clone,
        {
            Self::try_parse_from(itr).unwrap_or_else(|error| error.exit())
        }

        fn try_parse_from<I, T>(itr: I) -> Result<Self, clap::Error>
        where
            I: IntoIterator<Item = T>,
            T: Into<OsString> + Clone,
        {
            let parsed = Cli::try_parse_from(itr)?;
            Ok(Self {
                command: parsed.command.expect("test argv must contain a command"),
            })
        }
    }

    #[test]
    fn parses_session_skill_commands_and_rejects_session_skill_flag() {
        for (verb, expected) in [("attach", "attach"), ("detach", "detach")] {
            let cli = TestCli::parse_from([
                "zen-agent-cli",
                "session-skills",
                verb,
                "--session-id",
                "session-1",
                "skill.safe-execution",
            ]);
            match (expected, cli.command) {
                (
                    "attach",
                    Command::SessionSkills {
                        command: SessionSkillsCommand::Attach { .. },
                    },
                ) => {}
                (
                    "detach",
                    Command::SessionSkills {
                        command: SessionSkillsCommand::Detach { .. },
                    },
                ) => {}
                _ => panic!("unexpected session skill command"),
            }
        }
        let status = TestCli::parse_from([
            "zen-agent-cli",
            "session-skills",
            "status",
            "--session-id",
            "session-1",
        ]);
        assert!(matches!(
            status.command,
            Command::SessionSkills {
                command: SessionSkillsCommand::Status { .. }
            }
        ));
        assert!(TestCli::try_parse_from([
            "zen-agent-cli",
            "chat",
            "--session-skill",
            "skill.safe-execution"
        ])
        .is_err());
    }

    #[test]
    fn cli_parser_accepts_memory_recall_command() {
        let cli = TestCli::parse_from([
            "zen",
            "memory",
            "recall",
            "--workspace-id",
            "default",
            "--session-id",
            "session-1",
            "--query",
            "concise plans",
            "--scope",
            "USER",
            "--scope",
            "WORKSPACE",
            "--limit",
            "5",
            "--min-score",
            "1",
            "--char-budget",
            "2048",
            "--verbose-breakdown",
        ]);
        match cli.command {
            Command::Memory {
                command:
                    OperatorMemoryCommand::Recall {
                        workspace_id,
                        session_id,
                        query,
                        scopes,
                        limit,
                        min_score,
                        char_budget,
                        verbose_breakdown,
                    },
            } => {
                assert_eq!(workspace_id, "default");
                assert_eq!(session_id.as_deref(), Some("session-1"));
                assert_eq!(query, "concise plans");
                assert_eq!(scopes, vec!["USER", "WORKSPACE"]);
                assert_eq!(limit, 5);
                assert_eq!(min_score, Some(1));
                assert_eq!(char_budget, Some(2048));
                assert!(verbose_breakdown);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn cli_parser_accepts_chat_workflow_commands() {
        let cli = TestCli::parse_from(["zen-agent-cli", "start-session"]);
        assert!(matches!(cli.command, Command::StartSession));

        let cli = TestCli::parse_from(["zen-agent-cli", "models"]);
        assert!(matches!(cli.command, Command::Models));

        let cli = TestCli::parse_from(["zen-agent-cli", "provider-profiles"]);
        assert!(matches!(cli.command, Command::ProviderProfiles));

        let cli = TestCli::parse_from(["zen-agent-cli", "task-graph", "list", "--limit", "5"]);
        match cli.command {
            Command::TaskGraph {
                command: TaskGraphCommand::List { limit },
            } => assert_eq!(limit, 5),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "task-graph", "inspect", "task-1"]);
        match cli.command {
            Command::TaskGraph {
                command: TaskGraphCommand::Inspect { task_id },
            } => assert_eq!(task_id, "task-1"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "task-graph",
            "plan",
            "create",
            "parent-1",
            "--goal",
            "child",
            "--toolset",
            "core",
            "--sandbox",
            "workspace_read",
            "--budget",
            "1",
            "--reason",
            "operator",
        ]);
        match cli.command {
            Command::TaskGraph {
                command:
                    TaskGraphCommand::Plan {
                        command:
                            TaskGraphPlanCommand::Create {
                                parent_task_id,
                                goal,
                                toolsets,
                                sandbox_capabilities,
                                budget_cap_units,
                                ..
                            },
                    },
            } => {
                assert_eq!(parent_task_id, "parent-1");
                assert_eq!(goal, "child");
                assert_eq!(toolsets, vec!["core"]);
                assert_eq!(sandbox_capabilities, vec!["workspace_read"]);
                assert_eq!(budget_cap_units, 1);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "task-graph", "plan", "approve", "plan-1"]);
        assert!(matches!(
            cli.command,
            Command::TaskGraph {
                command: TaskGraphCommand::Plan {
                    command: TaskGraphPlanCommand::Approve { .. }
                }
            }
        ));

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "skill-packages",
            "inspect",
            "skill.viewable",
        ]);
        match cli.command {
            Command::SkillPackages {
                command: SkillPackageCommand::Inspect { skill_name },
            } => assert_eq!(skill_name, "skill.viewable"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "switch-model", "stub-alt"]);
        match cli.command {
            Command::SwitchModel { model } => assert_eq!(model, "stub-alt"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "switch-provider-profile", "backup-stub"]);
        match cli.command {
            Command::SwitchProviderProfile { profile_name } => {
                assert_eq!(profile_name, "backup-stub")
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "prompt", "session-1", "hello"]);
        match cli.command {
            Command::Prompt {
                session_id,
                prompt_text,
                skill_names,
                stream,
                stream_limit,
            } => {
                assert_eq!(session_id, "session-1");
                assert_eq!(prompt_text, "hello");
                assert!(skill_names.is_empty());
                assert!(!stream);
                assert_eq!(stream_limit, 16);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "prompt",
            "session-1",
            "hello",
            "--skill",
            "skill.safe-execution",
        ]);
        match cli.command {
            Command::Prompt {
                session_id,
                prompt_text,
                skill_names,
                stream,
                stream_limit,
            } => {
                assert_eq!(session_id, "session-1");
                assert_eq!(prompt_text, "hello");
                assert_eq!(skill_names, vec!["skill.safe-execution".to_owned()]);
                assert!(!stream);
                assert_eq!(stream_limit, 16);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "prompt",
            "session-1",
            "hello",
            "--stream",
            "--stream-limit",
            "8",
        ]);
        match cli.command {
            Command::Prompt {
                session_id,
                prompt_text,
                stream,
                stream_limit,
                ..
            } => {
                assert_eq!(session_id, "session-1");
                assert_eq!(prompt_text, "hello");
                assert!(stream);
                assert_eq!(stream_limit, 8);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "readiness",
            "--session",
            "session-1",
            "--prompt",
            "tool:native.shell.run",
            "--skill",
            "skill.safe-execution",
            "--shell-command",
            "vim Cargo.toml",
            "--path",
            ".env",
            "--json",
        ]);
        match cli.command {
            Command::Readiness {
                session_id,
                prompt_text,
                skill_names,
                shell_command,
                path,
                json,
            } => {
                assert_eq!(session_id.as_deref(), Some("session-1"));
                assert_eq!(prompt_text.as_deref(), Some("tool:native.shell.run"));
                assert_eq!(skill_names, vec!["skill.safe-execution".to_owned()]);
                assert_eq!(shell_command.as_deref(), Some("vim Cargo.toml"));
                assert_eq!(path.as_deref(), Some(".env"));
                assert!(json);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "watch-events",
            "session-1",
            "--after-sequence-no",
            "7",
            "--replay-limit",
            "32",
            "--limit",
            "4",
        ]);
        match cli.command {
            Command::WatchEvents {
                session_id,
                after_sequence_no,
                replay_limit,
                limit,
            } => {
                assert_eq!(session_id, "session-1");
                assert_eq!(after_sequence_no, 7);
                assert_eq!(replay_limit, 32);
                assert_eq!(limit, 4);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "approve", "approval-1", "--note", "ok"]);
        match cli.command {
            Command::Approve {
                approval_request_id,
                note,
                remember,
            } => {
                assert_eq!(approval_request_id, "approval-1");
                assert_eq!(note, "ok");
                assert!(!remember);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "approve",
            "approval-1",
            "--note",
            "ok",
            "--remember",
        ]);
        match cli.command {
            Command::Approve {
                approval_request_id,
                note,
                remember,
            } => {
                assert_eq!(approval_request_id, "approval-1");
                assert_eq!(note, "ok");
                assert!(remember);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "deny", "approval-2", "--note", "no"]);
        match cli.command {
            Command::Deny {
                approval_request_id,
                note,
            } => {
                assert_eq!(approval_request_id, "approval-2");
                assert_eq!(note, "no");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "remembered-approvals"]);
        assert!(matches!(cli.command, Command::RememberedApprovals));

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "revoke-remembered-approval",
            "remembered-1",
        ]);
        match cli.command {
            Command::RevokeRememberedApproval {
                remembered_approval_id,
            } => {
                assert_eq!(remembered_approval_id, "remembered-1");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "profile", "list", "--state", "ACTIVE"]);
        match cli.command {
            Command::Profile { command } => match command {
                ProfileCommand::List { state, limit } => {
                    assert_eq!(state.as_deref(), Some("ACTIVE"));
                    assert_eq!(limit, 16);
                }
                other => panic!("unexpected profile command: {other:?}"),
            },
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "skill-candidates",
            "accept",
            "candidate-1",
            "--note",
            "reviewed",
        ]);
        match cli.command {
            Command::SkillCandidates { command } => match command {
                SkillCandidateCommand::Accept {
                    skill_candidate_id,
                    note,
                } => {
                    assert_eq!(skill_candidate_id, "candidate-1");
                    assert_eq!(note, "reviewed");
                }
                other => panic!("unexpected skill candidate command: {other:?}"),
            },
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "learning-intents",
            "approve",
            "intent-1",
            "--reviewed-by",
            "operator:test",
            "--note",
            "approved",
        ]);
        match cli.command {
            Command::LearningIntents { command } => match command {
                LearningIntentCommand::Approve {
                    learning_intent_id,
                    reviewed_by,
                    note,
                } => {
                    assert_eq!(learning_intent_id, "intent-1");
                    assert_eq!(reviewed_by, "operator:test");
                    assert_eq!(note, "approved");
                }
                other => panic!("unexpected learning intent command: {other:?}"),
            },
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "skill-lifecycle",
            "activate",
            "entry-1",
            "version-1",
        ]);
        match cli.command {
            Command::SkillLifecycle {
                command:
                    SkillLifecycleCommand::Activate {
                        skill_registry_entry_id,
                        skill_version_id,
                    },
            } => {
                assert_eq!(skill_registry_entry_id, "entry-1");
                assert_eq!(skill_version_id, "version-1");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "channel", "list"]);
        match cli.command {
            Command::Channel {
                command: ChannelCommand::List,
            } => {}
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "channel", "enable", "feishu.default"]);
        match cli.command {
            Command::Channel {
                command: ChannelCommand::Enable { adapter_id },
            } => assert_eq!(adapter_id, "feishu.default"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "channel",
            "approve",
            "feishu.default",
            "user-1",
            "thread-1",
            "--workspace",
            "default",
            "--reason",
            "operator approved",
        ]);
        match cli.command {
            Command::Channel {
                command:
                    ChannelCommand::Approve {
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        session_id,
                        reason,
                        operator,
                    },
            } => {
                assert_eq!(adapter_id, "feishu.default");
                assert_eq!(external_user_id, "user-1");
                assert_eq!(external_thread_id, "thread-1");
                assert_eq!(workspace_id, "default");
                assert_eq!(session_id, None);
                assert_eq!(reason, "operator approved");
                assert_eq!(operator, "operator:cli");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "channel",
            "reset",
            "thread",
            "thread-binding-1",
            "--reason",
            "operator reset",
        ]);
        match cli.command {
            Command::Channel {
                command:
                    ChannelCommand::Reset {
                        command:
                            ChannelResetCommand::Thread {
                                binding_id,
                                reason,
                                operator,
                            },
                    },
            } => {
                assert_eq!(binding_id, "thread-binding-1");
                assert_eq!(reason, "operator reset");
                assert_eq!(operator, "operator:cli");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "stewardship",
            "goal",
            "create",
            "Track reply",
            "Draft after reply.",
            "Draft only.",
        ]);
        match cli.command {
            Command::Stewardship {
                command:
                    StewardshipCommand::Goal {
                        command:
                            StewardshipGoalCommand::Create {
                                title,
                                success_criteria,
                                scope,
                            },
                    },
            } => {
                assert_eq!(title, "Track reply");
                assert_eq!(success_criteria, "Draft after reply.");
                assert_eq!(scope, "Draft only.");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "memory-evidence",
            "default",
            "--session-id",
            "session-1",
            "--scope",
            "SESSION",
            "--limit",
            "8",
        ]);
        match cli.command {
            Command::MemoryEvidence {
                workspace_id,
                session_id,
                scope,
                limit,
                ..
            } => {
                assert_eq!(workspace_id, "default");
                assert_eq!(session_id.as_deref(), Some("session-1"));
                assert_eq!(scope, "SESSION");
                assert_eq!(limit, 8);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "autonomy",
            "delegation",
            "grant",
            "default",
            "goal-1",
            "SCOPED_AUTO_ACTION",
            "--action",
            "DRAFT_RESPONSE",
            "--channel",
            "email",
            "--reason",
            "operator grant",
        ]);
        match cli.command {
            Command::Autonomy {
                command:
                    AutonomyCommand::Delegation {
                        command:
                            DelegationCommand::Grant {
                                workspace_id,
                                goal_id,
                                level,
                                actions,
                                channels,
                                reason,
                                ..
                            },
                    },
            } => {
                assert_eq!(workspace_id, "default");
                assert_eq!(goal_id, "goal-1");
                assert_eq!(level, "SCOPED_AUTO_ACTION");
                assert_eq!(actions, vec!["DRAFT_RESPONSE"]);
                assert_eq!(channels, vec!["email"]);
                assert_eq!(reason, "operator grant");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "autonomy",
            "level",
            "set",
            "default",
            "ASK_BEFORE_ACTION",
        ]);
        match cli.command {
            Command::Autonomy {
                command:
                    AutonomyCommand::Level {
                        command:
                            AutonomyLevelCommand::Set {
                                workspace_id,
                                level,
                            },
                    },
            } => {
                assert_eq!(workspace_id, "default");
                assert_eq!(level, "ASK_BEFORE_ACTION");
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn cli_parses_remote_registry_commands() {
        let cli = TestCli::parse_from(["zen-agent-cli", "registry", "list"]);
        assert!(matches!(
            cli.command,
            Command::Registry {
                command: RegistryCommand::List
            }
        ));

        let cli = TestCli::parse_from(["zen-agent-cli", "registry", "catalog", "registry.docs"]);
        assert!(matches!(cli.command, Command::Registry { .. }));

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "registry",
            "approve-review",
            "review.registry.docs.1",
            "--reviewed-by",
            "operator:test",
            "--note",
            "stage only",
        ]);
        match cli.command {
            Command::Registry {
                command:
                    RegistryCommand::ApproveReview {
                        review_id,
                        reviewed_by,
                        note,
                    },
            } => {
                assert_eq!(review_id, "review.registry.docs.1");
                assert_eq!(reviewed_by, "operator:test");
                assert_eq!(note, "stage only");
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn cli_parser_accepts_scheduled_automation_commands() {
        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "stewardship",
            "scheduled-automation",
            "tick",
            "--workspace-id",
            "default",
            "--limit",
            "5",
        ]);
        match cli.command {
            Command::Stewardship {
                command:
                    StewardshipCommand::ScheduledAutomation {
                        command:
                            ScheduledAutomationCommand::Tick {
                                workspace_id,
                                limit,
                            },
                    },
            } => {
                assert_eq!(workspace_id, "default");
                assert_eq!(limit, 5);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "stewardship",
            "scheduled-automation",
            "list",
            "goal-1",
        ]);
        assert!(matches!(
            cli.command,
            Command::Stewardship {
                command: StewardshipCommand::ScheduledAutomation {
                    command: ScheduledAutomationCommand::List { .. }
                }
            }
        ));
    }

    #[test]
    fn cli_parser_accepts_schedule_commands() {
        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "stewardship",
            "schedule",
            "preview",
            "sched-1",
            "--now",
            "2026-05-17T08:00:00Z",
        ]);
        match cli.command {
            Command::Stewardship {
                command:
                    StewardshipCommand::Schedule {
                        command:
                            ScheduleCommand::Preview {
                                schedule_intent_id,
                                now,
                            },
                    },
            } => {
                assert_eq!(schedule_intent_id, "sched-1");
                assert_eq!(now, "2026-05-17T08:00:00Z");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "stewardship",
            "schedule",
            "upcoming",
            "--workspace",
            "default",
            "--now",
            "2026-05-17T08:00:00Z",
            "--limit",
            "5",
        ]);
        match cli.command {
            Command::Stewardship {
                command:
                    StewardshipCommand::Schedule {
                        command:
                            ScheduleCommand::Upcoming {
                                workspace,
                                now,
                                limit,
                            },
                    },
            } => {
                assert_eq!(workspace, "default");
                assert_eq!(now, "2026-05-17T08:00:00Z");
                assert_eq!(limit, 5);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        for args in [
            ["stewardship", "schedule", "inspect", "sched-1"].as_slice(),
            ["stewardship", "schedule", "list"].as_slice(),
            ["stewardship", "schedule", "approve", "sched-1"].as_slice(),
            ["stewardship", "schedule", "reject", "sched-1"].as_slice(),
            ["stewardship", "schedule", "activate", "sched-1"].as_slice(),
            ["stewardship", "schedule", "pause", "trigger-1"].as_slice(),
            ["stewardship", "schedule", "resume", "trigger-1"].as_slice(),
            ["stewardship", "schedule", "cancel", "trigger-1"].as_slice(),
        ] {
            let mut full = vec!["zen-agent-cli"];
            full.extend_from_slice(args);
            assert!(matches!(
                TestCli::parse_from(full).command,
                Command::Stewardship {
                    command: StewardshipCommand::Schedule { .. }
                }
            ));
        }
    }

    #[test]
    fn cli_parses_mcp_operator_commands() {
        let cli = TestCli::parse_from(["zen-agent-cli", "mcp", "list"]);
        assert!(matches!(
            cli.command,
            Command::Mcp {
                command: McpCommand::List
            }
        ));

        let cli = TestCli::parse_from(["zen-agent-cli", "mcp", "inspect", "docs"]);
        assert!(matches!(
            cli.command,
            Command::Mcp {
                command: McpCommand::Inspect { .. }
            }
        ));

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "mcp",
            "disable",
            "docs",
            "--reason",
            "maintenance",
        ]);
        match cli.command {
            Command::Mcp {
                command: McpCommand::Disable { server_id, reason },
            } => {
                assert_eq!(server_id, "docs");
                assert_eq!(reason, "maintenance");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        for args in [
            ["mcp", "authorize", "docs"].as_slice(),
            ["mcp", "authorization-status", "docs"].as_slice(),
            ["mcp", "revoke-authorization", "docs"].as_slice(),
        ] {
            let mut full = vec!["zen-agent-cli"];
            full.extend_from_slice(args);
            assert!(matches!(
                TestCli::parse_from(full).command,
                Command::Mcp {
                    command: McpCommand::Authorize { .. }
                        | McpCommand::AuthorizationStatus { .. }
                        | McpCommand::RevokeAuthorization { .. }
                }
            ));
        }

        let cli = TestCli::parse_from(["zen-agent-cli", "mcp", "authorize", "--pkce", "docs"]);
        match cli.command {
            Command::Mcp {
                command: McpCommand::Authorize { pkce, server_id },
            } => {
                assert!(pkce);
                assert_eq!(server_id, "docs");
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn cli_parses_executable_lifecycle_commands() {
        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "executable-source",
            "inspect",
            "skill_package.local",
            "local-echo-tool",
        ]);
        assert!(matches!(
            cli.command,
            Command::ExecutableSource {
                command: ExecutableSourceCommand::Inspect { .. }
            }
        ));

        let cli = TestCli::parse_from([
            "zen-agent-cli",
            "executable-source",
            "degrade",
            "skill_package.local",
            "local-echo-tool",
            "--reason",
            "manifest invalid",
        ]);
        match cli.command {
            Command::ExecutableSource {
                command:
                    ExecutableSourceCommand::Degrade {
                        source_kind,
                        source_id,
                        reason,
                    },
            } => {
                assert_eq!(source_kind, "skill_package.local");
                assert_eq!(source_id, "local-echo-tool");
                assert_eq!(reason, "manifest invalid");
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn chat_cli_parses_message_flag_with_short_m() {
        let cli = TestCli::parse_from(["zen", "chat", "-m", "hello from flag"]);

        match cli.command {
            Command::Chat {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
                plain,
                ui,
            } => {
                assert!(session_id.is_none());
                assert!(skill_names.is_empty());
                assert_eq!(event_mode, crate::chat_repl::ChatEventModeArg::Stream);
                assert_eq!(message.as_deref(), Some("hello from flag"));
                assert!(positional_message.is_none());
                assert!(!plain);
                assert!(ui.is_none());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn chat_cli_parses_positional_message() {
        let cli = TestCli::parse_from(["zen", "chat", "hello positional"]);

        match cli.command {
            Command::Chat {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
                plain,
                ui,
            } => {
                assert!(session_id.is_none());
                assert!(skill_names.is_empty());
                assert_eq!(event_mode, crate::chat_repl::ChatEventModeArg::Stream);
                assert!(message.is_none());
                assert_eq!(positional_message.as_deref(), Some("hello positional"));
                assert!(!plain);
                assert!(ui.is_none());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn chat_cli_parses_session_skill_and_poll_event_mode() {
        let cli = TestCli::parse_from([
            "zen",
            "chat",
            "--session-id",
            "session-1",
            "--skill",
            "skill.safe-execution",
            "--skill",
            "skill.tool.use",
            "--event-mode",
            "poll",
        ]);

        match cli.command {
            Command::Chat {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
                plain,
                ui,
            } => {
                assert_eq!(session_id.as_deref(), Some("session-1"));
                assert_eq!(
                    skill_names,
                    vec![
                        "skill.safe-execution".to_owned(),
                        "skill.tool.use".to_owned()
                    ]
                );
                assert_eq!(event_mode, crate::chat_repl::ChatEventModeArg::Poll);
                assert!(message.is_none());
                assert!(positional_message.is_none());
                assert!(!plain);
                assert!(ui.is_none());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
    #[test]
    fn parses_skills_list_and_explain_commands() {
        let list = TestCli::parse_from(["zen-agent-cli", "skills", "list", "--refresh", "--json"]);
        assert!(matches!(
            list.command,
            Command::Skills {
                command: SkillsCommand::List {
                    refresh: true,
                    json: true,
                }
            }
        ));

        let explain = TestCli::parse_from([
            "zen-agent-cli",
            "skills",
            "explain",
            "skill.demo",
            "--refresh",
            "--json",
        ]);
        assert!(matches!(
            explain.command,
            Command::Skills {
                command: SkillsCommand::Explain {
                    skill_name,
                    refresh: true,
                    json: true,
                }
            } if skill_name == "skill.demo"
        ));
    }

    #[test]
    fn parses_skills_recommend_with_repeated_active_skills() {
        let cli = TestCli::try_parse_from([
            "zen",
            "skills",
            "recommend",
            "--prompt",
            "review rust code",
            "--active-skill",
            "skill.rust",
            "--active-skill",
            "skill.git",
            "--limit",
            "3",
            "--json",
        ])
        .unwrap();

        assert!(matches!(cli.command, Command::Skills {
            command: SkillsCommand::Recommend { prompt, active_skills, limit: 3, json: true }
        } if prompt == "review rust code" && active_skills == ["skill.rust", "skill.git"]));
    }

    #[test]
    fn skills_recommend_requires_prompt() {
        assert!(TestCli::try_parse_from(["zen", "skills", "recommend"]).is_err());
    }

    #[test]
    fn skills_recommend_rejects_blank_prompt_and_zero_limit() {
        assert!(TestCli::try_parse_from(["zen", "skills", "recommend", "--prompt", "",]).is_err());
        assert!(
            TestCli::try_parse_from(["zen", "skills", "recommend", "--prompt", "   ",]).is_err()
        );
        assert!(TestCli::try_parse_from([
            "zen",
            "skills",
            "recommend",
            "--prompt",
            "review rust",
            "--limit",
            "0",
        ])
        .is_err());
    }

    #[test]
    fn parses_skill_authoring_create_check_and_dry_run_commands() {
        let create = TestCli::try_parse_from([
            "zen",
            "skills",
            "create",
            "demo",
            "--description",
            "Demo skill",
            "--category",
            "ops",
            "--tag",
            "daily",
            "--tag",
            "safe",
            "--json",
        ])
        .unwrap();
        assert!(matches!(create.command, Command::Skills {
            command: SkillsCommand::Create { name, description, category: Some(category), tags, json: true }
        } if name == "demo" && description == "Demo skill" && category == "ops"
            && tags == vec!["daily", "safe"]));

        let check = TestCli::try_parse_from(["zen", "skills", "check", "demo", "--json"]).unwrap();
        assert!(matches!(check.command, Command::Skills {
            command: SkillsCommand::Check { name, json: true }
        } if name == "demo"));

        let dry_run = TestCli::try_parse_from([
            "zen",
            "skills",
            "dry-run",
            "demo",
            "--prompt",
            "inspect safely",
            "--json",
        ])
        .unwrap();
        assert!(matches!(dry_run.command, Command::Skills {
            command: SkillsCommand::DryRun { name, prompt, json: true }
        } if name == "demo" && prompt == "inspect safely"));
    }

    #[test]
    fn skill_authoring_parser_rejects_missing_inputs_and_power_flags() {
        assert!(TestCli::try_parse_from(["zen", "skills", "create", "demo"]).is_err());
        assert!(TestCli::try_parse_from(["zen", "skills", "dry-run", "demo"]).is_err());

        for flag in [
            "--force",
            "--fix",
            "--execute",
            "--remote-template",
            "--overwrite",
        ] {
            assert!(TestCli::try_parse_from([
                "zen",
                "skills",
                "create",
                "demo",
                "--description",
                "desc",
                flag
            ])
            .is_err());
            assert!(TestCli::try_parse_from(["zen", "skills", "check", "demo", flag]).is_err());
            assert!(TestCli::try_parse_from([
                "zen", "skills", "dry-run", "demo", "--prompt", "prompt", flag
            ])
            .is_err());
        }
    }

    #[test]
    fn skill_feedback_command_requires_exactly_one_closed_choice() {
        for flag in ["--helpful", "--unhelpful", "--needs-review"] {
            assert!(
                TestCli::try_parse_from(["zen", "skills", "feedback", "skill.demo", flag]).is_ok()
            );
        }
        assert!(TestCli::try_parse_from(["zen", "skills", "feedback", "skill.demo"]).is_err());
        assert!(TestCli::try_parse_from([
            "zen",
            "skills",
            "feedback",
            "skill.demo",
            "--helpful",
            "--unhelpful",
        ])
        .is_err());
        for forbidden in ["--note", "--comment", "--metadata"] {
            assert!(TestCli::try_parse_from([
                "zen",
                "skills",
                "feedback",
                "skill.demo",
                "--helpful",
                forbidden,
                "free text",
            ])
            .is_err());
        }
        assert!(TestCli::try_parse_from([
            "zen",
            "skills",
            "feedback-summary",
            "skill.demo",
            "--json",
        ])
        .is_ok());
    }

    #[test]
    fn knowledge_commands_parse_repeated_backends_and_json_positions() {
        for args in [
            vec!["zen", "knowledge", "list", "--json"],
            vec!["zen", "knowledge", "inspect", "--json", "docs"],
            vec!["zen", "knowledge", "inspect", "docs", "--json"],
            vec!["zen", "knowledge", "check", "--json", "docs"],
            vec!["zen", "knowledge", "check", "docs", "--json"],
            vec![
                "zen",
                "knowledge",
                "search",
                "--json",
                "hello",
                "--backend",
                "docs",
                "--backend",
                "archive",
            ],
            vec![
                "zen",
                "knowledge",
                "search",
                "hello",
                "--backend",
                "docs",
                "--json",
            ],
        ] {
            assert!(TestCli::try_parse_from(args).is_ok());
        }

        let parsed = TestCli::parse_from([
            "zen",
            "knowledge",
            "search",
            "hello",
            "--backend",
            "docs",
            "--backend",
            "archive",
        ]);
        assert!(matches!(
            parsed.command,
            Command::Knowledge {
                command: KnowledgeCommand::Search { backend_ids, .. }
            } if backend_ids == ["docs", "archive"]
        ));
    }

    #[test]
    fn knowledge_commands_reject_missing_or_blank_values() {
        for args in [
            vec!["zen", "knowledge", "inspect"],
            vec!["zen", "knowledge", "inspect", " "],
            vec!["zen", "knowledge", "check"],
            vec!["zen", "knowledge", "check", ""],
            vec!["zen", "knowledge", "search"],
            vec!["zen", "knowledge", "search", "\t"],
            vec!["zen", "knowledge", "search", "query", "--backend", " "],
        ] {
            assert!(TestCli::try_parse_from(args).is_err());
        }
    }

    #[test]
    fn completion_shell_contract_is_exact() {
        use clap::ValueEnum;

        let supported = [
            ("bash", CompletionShell::Bash),
            ("zsh", CompletionShell::Zsh),
            ("fish", CompletionShell::Fish),
            ("powershell", CompletionShell::PowerShell),
        ];
        for (value, expected) in supported {
            assert_eq!(CompletionShell::from_str(value, false), Ok(expected));
        }

        let possible_values = CompletionShell::value_variants()
            .iter()
            .filter_map(|shell| shell.to_possible_value())
            .map(|value| value.get_name().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            possible_values,
            vec![
                "bash".to_owned(),
                "zsh".to_owned(),
                "fish".to_owned(),
                "powershell".to_owned(),
            ]
        );

        for unsupported in ["elvish", "nu", "unknown"] {
            assert!(CompletionShell::from_str(unsupported, false).is_err());
        }
    }
    #[test]
    fn parses_doctor_command() {
        assert!(TestCli::try_parse_from(["zen", "doctor", "--json", "--continue"]).is_ok());
    }
}
