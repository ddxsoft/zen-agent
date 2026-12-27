//! Clap argument definitions for `zen`. No client/network/RPC.
use clap::{Args, Parser, Subcommand};

mod auth;
mod call;
mod chat;
mod config;
mod ops;
mod root;
mod skills;

pub use auth::AuthCommand;
pub use call::CallArgs;
pub use chat::{AskArgs, ChatArgs, SubagentPresetArg};
pub use config::{ConfigCommand, ConfigModelCommand, ProviderCommand};
pub use ops::{
    ApprovalCommand, ApprovalScopeArg, OpsCommand, OpsExecpolicyCommand, OpsMetricsCommand,
    OpsWorkbenchCommand,
};
pub use root::{
    into_canonical, CanonicalCommand, RepositoryCommand, SessionCommand, TaskCommand,
    WorkspaceFileCommand,
};
pub use skills::{SkillCommand, SkillStageCommand};

#[derive(Debug, Parser)]
#[command(name = "zen", version = env!("CARGO_PKG_VERSION"))]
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
    #[command(subcommand)]
    pub command: Option<Command>,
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
    Feedback {
        #[arg(long="session", value_parser=parse_non_blank)]
        session_id: String,
        #[arg(long, value_parser=parse_non_blank)]
        search_id: String,
        #[arg(long, value_parser=parse_non_blank)]
        request_id: String,
        #[arg(long, value_parser=["useful","not-useful","incorrect","outdated"])]
        label: String,
        #[arg(long, value_parser=parse_non_blank)]
        source_id: Option<String>,
        #[arg(long, value_parser=parse_non_blank, requires="source_id")]
        content_version: Option<String>,
        #[arg(long)]
        json: bool,
    },
    UsageReport {
        #[arg(long="session", value_parser=parse_non_blank)]
        session_id: String,
        #[arg(long,default_value_t=7,value_parser=clap::value_parser!(u8).range(1..=30))]
        days: u8,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DaemonCommand {
    /// Inspect local managed zen-personal daemon status.
    Status,
    /// Ensure local zen-personal daemon is started and healthy.
    Start,
    /// Gracefully stop the managed local zen-personal daemon.
    Stop,
}

#[derive(Debug, Subcommand)]
pub enum ProgramCommand {
    /// List declared fixed managed programs and validation diagnostics.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Inspect recorded fixed managed program runs from the durable ledger.
    Runs {
        #[arg(long)]
        json: bool,
        #[arg(long, value_parser = parse_non_blank)]
        workspace: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        session: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        intent: Option<String>,
        #[arg(long, value_parser = parse_non_blank)]
        program: Option<String>,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=200))]
        limit: u32,
    },
    /// Recompute a registered executable's SHA-256 and update `<profile>/programs.toml`.
    RefreshDigest {
        #[arg(value_parser = parse_non_blank)]
        program_id: String,
        #[arg(long)]
        json: bool,
    },
    /// Compare a registered program's subcommand classifications against a CLI command-schema JSON file.
    ValidateSchema {
        #[arg(value_parser = parse_non_blank)]
        program_id: String,
        #[arg(long = "schema-file")]
        schema_file: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Run offline preflight diagnostics for a registered managed program.
    Doctor {
        #[arg(value_parser = parse_non_blank)]
        program_id: String,
        #[arg(long = "schema-file")]
        schema_file: Option<std::path::PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage the local zen-personal background daemon.
    #[command(hide = true)]
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// Local personal web workbench commands (`zen workbench open|status`).
    Workbench {
        #[command(subcommand)]
        command: OpsWorkbenchCommand,
    },
    /// Team governance commands using the current authenticated login.
    Team {
        /// CLI result rendering (the audit export uses --output for its file).
        #[arg(long = "output-mode", global = true, value_enum)]
        output: Option<crate::output::OutputMode>,
        #[command(subcommand)]
        command: TeamCommand,
    },
    /// Manage the shared CLI/TUI/ACP service login.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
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
        #[arg(long, conflicts_with_all = ["message", "positional_message"])]
        plain: bool,
    },
    #[command(display_order = 3)]
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    #[command(display_order = 4)]
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    #[command(display_order = 5)]
    Skill {
        #[command(subcommand)]
        command: SkillCommand,
    },
    #[command(display_order = 6)]
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    #[command(display_order = 7)]
    Channel {
        #[command(subcommand)]
        command: ChannelCommand,
    },
    #[command(display_order = 8)]
    Knowledge {
        #[command(subcommand)]
        command: KnowledgeCommand,
    },
    #[command(display_order = 9)]
    Scheduler {
        #[command(subcommand)]
        command: SchedulerCommand,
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
    #[command(display_order = 11)]
    Program {
        #[command(subcommand)]
        command: ProgramCommand,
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
    Connect {
        server_id: String,
        #[arg(long)]
        session_id: String,
    },
    Disconnect {
        server_id: String,
        #[arg(long)]
        session_id: String,
    },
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
        workspace_id: Option<String>,
    },
    Explain {
        skill_name: String,
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        workspace_id: Option<String>,
    },
    Recommend {
        #[arg(long, value_parser = parse_non_empty_cli_value)]
        prompt: String,
        #[arg(long = "active-skill")]
        active_skills: Vec<String>,
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        #[arg(long)]
        workspace_id: Option<String>,
    },
    Create {
        name: String,
        #[arg(long)]
        description: String,
        #[arg(long)]
        category: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    Check {
        name: String,
    },
    DryRun {
        name: String,
        #[arg(long)]
        prompt: String,
    },
    FeedbackSummary {
        name: String,
    },
    Feedback {
        name: String,
        #[command(flatten)]
        choice: SkillFeedbackChoiceArgs,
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
    List {
        #[arg(long)]
        workspace_id: Option<String>,
    },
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
        #[arg(long)]
        workspace_id: Option<String>,
    },
    Enable {
        skill_name: String,
        #[arg(long)]
        workspace_id: Option<String>,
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

#[allow(clippy::large_enum_variant)]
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

#[allow(clippy::large_enum_variant)]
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

mod team;
pub use team::{
    TeamAuditCommand, TeamCommand, TeamProjectCommand, TeamProjectMemberCommand, TeamQuotaCommand,
    TeamQuotaScope, TeamUserCommand,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_supports_version_flag() {
        let err = Cli::try_parse_from(["zen", "--version"]).expect_err("--version prints version");
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayVersion);
        assert!(err.to_string().contains(env!("CARGO_PKG_VERSION")));
    }
}
