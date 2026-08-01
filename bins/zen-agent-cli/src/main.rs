use anyhow::Result;
use clap::{Args, Parser, Subcommand};

mod completions {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/completions.rs"));
}

#[derive(Debug, Parser)]
pub(crate) struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    profile_dir: Option<std::path::PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum CompletionShell {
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
pub(crate) enum KnowledgeCommand {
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
pub(crate) enum Command {
    Status {
        #[arg(long)]
        json: bool,
    },
    Doctor {
        #[arg(long)]
        json: bool,
        #[arg(long = "continue")]
        continue_on_failure: bool,
    },
    Completions {
        #[arg(value_enum)]
        shell: CompletionShell,
    },
    Call {
        #[arg(long)]
        method: String,
        #[arg(long, default_value = "{}")]
        params: String,
    },
    StartSession,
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
    Chat {
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
        #[arg(
            long,
            value_enum,
            default_value_t = zen_agent_cli::chat_repl::ChatEventModeArg::Stream
        )]
        event_mode: zen_agent_cli::chat_repl::ChatEventModeArg,
        #[arg(short = 'm', long = "message")]
        message: Option<String>,
        #[arg(value_name = "MESSAGE")]
        positional_message: Option<String>,
    },
    Approve {
        approval_request_id: String,
        #[arg(long, default_value = "approved from cli")]
        note: String,
        #[arg(long)]
        remember: bool,
    },
    Deny {
        approval_request_id: String,
        #[arg(long, default_value = "denied from cli")]
        note: String,
    },
    Extensions,
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    Registry {
        #[command(subcommand)]
        command: RegistryCommand,
    },
    ExecutableSource {
        #[command(subcommand)]
        command: ExecutableSourceCommand,
    },
    SkillPackages {
        #[command(subcommand)]
        command: SkillPackageCommand,
    },
    Skills {
        #[command(subcommand)]
        command: SkillsCommand,
    },
    SessionSkills {
        #[command(subcommand)]
        command: SessionSkillsCommand,
    },
    Compatibility,
    Models,
    ProviderStatus,
    ProviderProfiles,
    ProviderCheck {
        profile_name: Option<String>,
    },
    Runtime {
        #[command(subcommand)]
        command: RuntimeCommand,
    },
    Dependency {
        #[command(subcommand)]
        command: DependencyCommand,
    },
    ExternalSourceTrust {
        #[command(subcommand)]
        command: ExternalSourceTrustCommand,
    },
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
    SwitchModel {
        model: String,
    },
    SwitchProviderProfile {
        profile_name: String,
    },
    GatewaySend {
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        #[arg(long = "skill")]
        skill_names: Vec<String>,
    },
    Channel {
        #[command(subcommand)]
        command: ChannelCommand,
    },
    Scheduler {
        #[command(subcommand)]
        command: SchedulerCommand,
    },
    Knowledge {
        #[command(subcommand)]
        command: KnowledgeCommand,
    },
    Stewardship {
        #[command(subcommand)]
        command: StewardshipCommand,
    },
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
    Memory {
        #[command(subcommand)]
        command: OperatorMemoryCommand,
    },
    Autonomy {
        #[command(subcommand)]
        command: AutonomyCommand,
    },
    Diagnostics {
        #[command(subcommand)]
        command: DiagnosticsCommand,
    },
    Tasks {
        #[arg(long)]
        json: bool,
    },
    TaskGraph {
        #[command(subcommand)]
        command: TaskGraphCommand,
    },
    InspectSession {
        session_id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 12)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    Task {
        task_id: String,
    },
    InspectTask {
        task_id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 12)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    CancelTask {
        task_id: String,
        #[arg(long, default_value = "operator canceled")]
        note: String,
    },
    Transcript {
        session_id: String,
        #[arg(long)]
        json: bool,
    },
    InterruptSession {
        session_id: String,
    },
    ResumeSession {
        session_id: String,
    },
    RememberedApprovals,
    RevokeRememberedApproval {
        remembered_approval_id: String,
    },
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    SkillCandidates {
        #[command(subcommand)]
        command: SkillCandidateCommand,
    },
    LearningIntents {
        #[command(subcommand)]
        command: LearningIntentCommand,
    },
    SkillLifecycle {
        #[command(subcommand)]
        command: SkillLifecycleCommand,
    },
    WatchEvents {
        session_id: String,
        #[arg(long, default_value_t = 1)]
        after_sequence_no: u64,
        #[arg(long, default_value_t = 0)]
        replay_limit: u32,
        #[arg(long, default_value_t = 2)]
        limit: usize,
    },
    WatchTask {
        task_id: String,
        #[arg(long, default_value_t = 3)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ExternalSourceTrustCommand {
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
pub(crate) enum McpCommand {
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
}

#[derive(Debug, Subcommand)]
pub(crate) enum RuntimeCommand {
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
pub(crate) enum RuntimeSourcePolicyCommand {
    List,
}

#[derive(Debug, Subcommand)]
pub(crate) enum RuntimeCacheCommand {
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
pub(crate) enum DependencyCommand {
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
pub(crate) enum RegistryCommand {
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
pub(crate) enum ExecutableSourceCommand {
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
pub(crate) enum ProfileCommand {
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
pub(crate) enum SkillCandidateCommand {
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
pub(crate) enum LearningIntentCommand {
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
pub(crate) enum SkillLifecycleCommand {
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
pub(crate) enum SkillsCommand {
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
pub(crate) enum SessionSkillsCommand {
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
pub(crate) struct SkillFeedbackChoiceArgs {
    #[arg(long)]
    helpful: bool,
    #[arg(long)]
    unhelpful: bool,
    #[arg(long)]
    needs_review: bool,
}

impl SkillFeedbackChoiceArgs {
    fn choice(&self) -> zen_agent_cli::client::ExplicitSkillFeedbackChoice {
        match (self.helpful, self.unhelpful, self.needs_review) {
            (true, false, false) => zen_agent_cli::client::ExplicitSkillFeedbackChoice::Helpful,
            (false, true, false) => zen_agent_cli::client::ExplicitSkillFeedbackChoice::Unhelpful,
            (false, false, true) => zen_agent_cli::client::ExplicitSkillFeedbackChoice::NeedsReview,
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
pub(crate) enum SkillPackageCommand {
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
pub(crate) enum ChannelCommand {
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
}

#[derive(Debug, Subcommand)]
pub(crate) enum SchedulerCommand {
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
pub(crate) enum SchedulerRecoverStaleCommand {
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
pub(crate) enum ChannelResetCommand {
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
pub(crate) enum StewardshipCommand {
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
pub(crate) enum AutonomyCommand {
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
pub(crate) enum DiagnosticsCommand {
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
pub(crate) enum CanaryPromotionCommand {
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
pub(crate) enum TaskGraphCommand {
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
pub(crate) enum TaskGraphPlanCommand {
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
pub(crate) enum AutonomyLevelCommand {
    Set { workspace_id: String, level: String },
    Get { workspace_id: String },
}

#[derive(Debug, Subcommand)]
pub(crate) enum DelegationCommand {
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
pub(crate) enum AutonomyAuditCommand {
    List {
        workspace_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum StewardshipGoalCommand {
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
pub(crate) enum FollowUpCommand {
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
pub(crate) enum TriggerCommand {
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
pub(crate) enum ScheduleCommand {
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
pub(crate) enum ScheduledAutomationCommand {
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
pub(crate) enum MemoryCommand {
    List {
        goal_id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum OperatorMemoryCommand {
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
pub(crate) enum MemoryImportanceCommand {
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
mod tests {
    use super::{
        AutonomyCommand, AutonomyLevelCommand, ChannelCommand, ChannelResetCommand, Cli, Command,
        CompletionShell, DelegationCommand, ExecutableSourceCommand, KnowledgeCommand,
        LearningIntentCommand, McpCommand, OperatorMemoryCommand, ProfileCommand, RegistryCommand,
        ScheduleCommand, ScheduledAutomationCommand, SessionSkillsCommand, SkillCandidateCommand,
        SkillLifecycleCommand, SkillPackageCommand, SkillsCommand, StewardshipCommand,
        StewardshipGoalCommand, TaskGraphCommand, TaskGraphPlanCommand,
    };
    use clap::Parser;

    #[test]
    fn parses_session_skill_commands_and_rejects_session_skill_flag() {
        for (verb, expected) in [("attach", "attach"), ("detach", "detach")] {
            let cli = Cli::parse_from([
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
        let status = Cli::parse_from([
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
        assert!(Cli::try_parse_from([
            "zen-agent-cli",
            "chat",
            "--session-skill",
            "skill.safe-execution"
        ])
        .is_err());
    }

    #[test]
    fn cli_parser_accepts_memory_recall_command() {
        let cli = Cli::parse_from([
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
        let cli = Cli::parse_from(["zen-agent-cli", "start-session"]);
        assert!(matches!(cli.command, Command::StartSession));

        let cli = Cli::parse_from(["zen-agent-cli", "models"]);
        assert!(matches!(cli.command, Command::Models));

        let cli = Cli::parse_from(["zen-agent-cli", "provider-profiles"]);
        assert!(matches!(cli.command, Command::ProviderProfiles));

        let cli = Cli::parse_from(["zen-agent-cli", "task-graph", "list", "--limit", "5"]);
        match cli.command {
            Command::TaskGraph {
                command: TaskGraphCommand::List { limit },
            } => assert_eq!(limit, 5),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::parse_from(["zen-agent-cli", "task-graph", "inspect", "task-1"]);
        match cli.command {
            Command::TaskGraph {
                command: TaskGraphCommand::Inspect { task_id },
            } => assert_eq!(task_id, "task-1"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from(["zen-agent-cli", "task-graph", "plan", "approve", "plan-1"]);
        assert!(matches!(
            cli.command,
            Command::TaskGraph {
                command: TaskGraphCommand::Plan {
                    command: TaskGraphPlanCommand::Approve { .. }
                }
            }
        ));

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from(["zen-agent-cli", "switch-model", "stub-alt"]);
        match cli.command {
            Command::SwitchModel { model } => assert_eq!(model, "stub-alt"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::parse_from(["zen-agent-cli", "switch-provider-profile", "backup-stub"]);
        match cli.command {
            Command::SwitchProviderProfile { profile_name } => {
                assert_eq!(profile_name, "backup-stub")
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::parse_from(["zen-agent-cli", "prompt", "session-1", "hello"]);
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from(["zen-agent-cli", "approve", "approval-1", "--note", "ok"]);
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from(["zen-agent-cli", "deny", "approval-2", "--note", "no"]);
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

        let cli = Cli::parse_from(["zen-agent-cli", "remembered-approvals"]);
        assert!(matches!(cli.command, Command::RememberedApprovals));

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from(["zen-agent-cli", "profile", "list", "--state", "ACTIVE"]);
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from(["zen-agent-cli", "channel", "list"]);
        match cli.command {
            Command::Channel {
                command: ChannelCommand::List,
            } => {}
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::parse_from(["zen-agent-cli", "channel", "enable", "feishu.default"]);
        match cli.command {
            Command::Channel {
                command: ChannelCommand::Enable { adapter_id },
            } => assert_eq!(adapter_id, "feishu.default"),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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
        let cli = Cli::parse_from(["zen-agent-cli", "registry", "list"]);
        assert!(matches!(
            cli.command,
            Command::Registry {
                command: RegistryCommand::List
            }
        ));

        let cli = Cli::parse_from(["zen-agent-cli", "registry", "catalog", "registry.docs"]);
        assert!(matches!(cli.command, Command::Registry { .. }));

        let cli = Cli::parse_from([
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
        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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
        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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
                Cli::parse_from(full).command,
                Command::Stewardship {
                    command: StewardshipCommand::Schedule { .. }
                }
            ));
        }
    }

    #[test]
    fn cli_parses_mcp_operator_commands() {
        let cli = Cli::parse_from(["zen-agent-cli", "mcp", "list"]);
        assert!(matches!(
            cli.command,
            Command::Mcp {
                command: McpCommand::List
            }
        ));

        let cli = Cli::parse_from(["zen-agent-cli", "mcp", "inspect", "docs"]);
        assert!(matches!(
            cli.command,
            Command::Mcp {
                command: McpCommand::Inspect { .. }
            }
        ));

        let cli = Cli::parse_from([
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
                Cli::parse_from(full).command,
                Command::Mcp {
                    command: McpCommand::Authorize { .. }
                        | McpCommand::AuthorizationStatus { .. }
                        | McpCommand::RevokeAuthorization { .. }
                }
            ));
        }

        let cli = Cli::parse_from(["zen-agent-cli", "mcp", "authorize", "--pkce", "docs"]);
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
        let cli = Cli::parse_from([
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

        let cli = Cli::parse_from([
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
        let cli = Cli::parse_from(["zen", "chat", "-m", "hello from flag"]);

        match cli.command {
            Command::Chat {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
            } => {
                assert!(session_id.is_none());
                assert!(skill_names.is_empty());
                assert_eq!(
                    event_mode,
                    zen_agent_cli::chat_repl::ChatEventModeArg::Stream
                );
                assert_eq!(message.as_deref(), Some("hello from flag"));
                assert!(positional_message.is_none());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn chat_cli_parses_positional_message() {
        let cli = Cli::parse_from(["zen", "chat", "hello positional"]);

        match cli.command {
            Command::Chat {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
            } => {
                assert!(session_id.is_none());
                assert!(skill_names.is_empty());
                assert_eq!(
                    event_mode,
                    zen_agent_cli::chat_repl::ChatEventModeArg::Stream
                );
                assert!(message.is_none());
                assert_eq!(positional_message.as_deref(), Some("hello positional"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn chat_cli_parses_session_skill_and_poll_event_mode() {
        let cli = Cli::parse_from([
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
            } => {
                assert_eq!(session_id.as_deref(), Some("session-1"));
                assert_eq!(
                    skill_names,
                    vec![
                        "skill.safe-execution".to_owned(),
                        "skill.tool.use".to_owned()
                    ]
                );
                assert_eq!(event_mode, zen_agent_cli::chat_repl::ChatEventModeArg::Poll);
                assert!(message.is_none());
                assert!(positional_message.is_none());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
    #[test]
    fn parses_skills_list_and_explain_commands() {
        let list = Cli::parse_from(["zen-agent-cli", "skills", "list", "--refresh", "--json"]);
        assert!(matches!(
            list.command,
            Command::Skills {
                command: SkillsCommand::List {
                    refresh: true,
                    json: true,
                }
            }
        ));

        let explain = Cli::parse_from([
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
        let cli = Cli::try_parse_from([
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
        assert!(Cli::try_parse_from(["zen", "skills", "recommend"]).is_err());
    }

    #[test]
    fn skills_recommend_rejects_blank_prompt_and_zero_limit() {
        assert!(Cli::try_parse_from(["zen", "skills", "recommend", "--prompt", "",]).is_err());
        assert!(Cli::try_parse_from(["zen", "skills", "recommend", "--prompt", "   ",]).is_err());
        assert!(Cli::try_parse_from([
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
        let create = Cli::try_parse_from([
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

        let check = Cli::try_parse_from(["zen", "skills", "check", "demo", "--json"]).unwrap();
        assert!(matches!(check.command, Command::Skills {
            command: SkillsCommand::Check { name, json: true }
        } if name == "demo"));

        let dry_run = Cli::try_parse_from([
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
        assert!(Cli::try_parse_from(["zen", "skills", "create", "demo"]).is_err());
        assert!(Cli::try_parse_from(["zen", "skills", "dry-run", "demo"]).is_err());

        for flag in [
            "--force",
            "--fix",
            "--execute",
            "--remote-template",
            "--overwrite",
        ] {
            assert!(Cli::try_parse_from([
                "zen",
                "skills",
                "create",
                "demo",
                "--description",
                "desc",
                flag
            ])
            .is_err());
            assert!(Cli::try_parse_from(["zen", "skills", "check", "demo", flag]).is_err());
            assert!(Cli::try_parse_from([
                "zen", "skills", "dry-run", "demo", "--prompt", "prompt", flag
            ])
            .is_err());
        }
    }

    #[test]
    fn skill_feedback_command_requires_exactly_one_closed_choice() {
        for flag in ["--helpful", "--unhelpful", "--needs-review"] {
            assert!(Cli::try_parse_from(["zen", "skills", "feedback", "skill.demo", flag]).is_ok());
        }
        assert!(Cli::try_parse_from(["zen", "skills", "feedback", "skill.demo"]).is_err());
        assert!(Cli::try_parse_from([
            "zen",
            "skills",
            "feedback",
            "skill.demo",
            "--helpful",
            "--unhelpful",
        ])
        .is_err());
        for forbidden in ["--note", "--comment", "--metadata"] {
            assert!(Cli::try_parse_from([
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
        assert!(Cli::try_parse_from(
            ["zen", "skills", "feedback-summary", "skill.demo", "--json",]
        )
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
            assert!(Cli::try_parse_from(args).is_ok());
        }

        let parsed = Cli::parse_from([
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
            assert!(Cli::try_parse_from(args).is_err());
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
        assert!(Cli::try_parse_from(["zen", "doctor", "--json", "--continue"]).is_ok());
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Command::Completions { shell } = &cli.command {
        let stdout = std::io::stdout();
        completions::write_completions(*shell, &mut stdout.lock())?;
        return Ok(());
    }
    let handle = std::thread::Builder::new()
        .name("zen-cli-runtime".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?;
            let result = runtime.block_on(run_cli(cli));
            runtime.shutdown_timeout(std::time::Duration::from_millis(100));
            result
        })?;

    match handle.join() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            eprint!("{}", format_cli_error(&error));
            std::process::exit(1);
        }
        Err(_) => {
            eprint!("category: runtime\nerror: zen cli runtime thread panicked\n");
            std::process::exit(1);
        }
    }
}

fn format_cli_error(error: &anyhow::Error) -> String {
    let message = error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(zen_agent_client::format_client_error)
        .unwrap_or_else(|| format!("{error:?}"));
    zen_agent_cli::format_operator_error(&message)
}

async fn print_json_command_result<F>(future: F) -> Result<()>
where
    F: std::future::Future<Output = Result<String>>,
{
    match future.await {
        Ok(output) => {
            print!("{output}");
            Ok(())
        }
        Err(error) => {
            let (code, message) = json_cli_error(&error);
            print!(
                "{}",
                zen_agent_cli::json_output::error_envelope(&code, &message)?
            );
            std::process::exit(1);
        }
    }
}

fn json_cli_error(error: &anyhow::Error) -> (String, String) {
    if let Some(client_error) = error.downcast_ref::<zen_agent_client::ClientError>() {
        let code = match client_error {
            zen_agent_client::ClientError::Unreachable { .. } => "UNREACHABLE".to_owned(),
            zen_agent_client::ClientError::InvalidEndpoint { .. } => "INVALID_ENDPOINT".to_owned(),
            zen_agent_client::ClientError::Timeout { .. } => "TIMEOUT".to_owned(),
            zen_agent_client::ClientError::RpcFailed { code, .. } => code.clone(),
            zen_agent_client::ClientError::InvalidResponse { .. } => "INVALID_RESPONSE".to_owned(),
        };
        return (code, zen_agent_client::format_client_error(client_error));
    }

    (
        "CLI_ERROR".to_owned(),
        zen_agent_client::redact_sensitive(&format!("{error:?}")),
    )
}

async fn run_cli(cli: Cli) -> Result<()> {
    let Cli {
        endpoint,
        profile_dir,
        command,
    } = cli;

    match command {
        Command::Completions { .. } => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
        Command::Call { method, params } => {
            let endpoint =
                match zen_agent_cli::config::service_endpoint_with_profile(endpoint, profile_dir) {
                    Ok(endpoint) => endpoint,
                    Err(error) => {
                        let error = anyhow::Error::new(error);
                        let (code, message) = json_cli_error(&error);
                        print!(
                            "{}",
                            zen_agent_cli::json_output::error_envelope(&code, &message)?
                        );
                        std::process::exit(1);
                    }
                };
            print_json_command_result(zen_agent_cli::run_call_command(endpoint, method, params))
                .await?;
            Ok(())
        }
        Command::Doctor {
            json,
            continue_on_failure,
        } => {
            let report =
                zen_agent_cli::doctor::run_doctor_command(zen_agent_cli::doctor::DoctorOptions {
                    endpoint,
                    profile_dir,
                    continue_on_failure,
                })
                .await;
            let rendered = if json {
                zen_agent_cli::doctor::render_doctor_json(&report)?
            } else {
                zen_agent_cli::doctor::render_doctor_human(&report)
            };
            print!("{rendered}");
            if report.exit_code != 0 {
                std::process::exit(report.exit_code);
            }
            Ok(())
        }
        command => {
            let endpoint =
                zen_agent_cli::config::service_endpoint_with_profile(endpoint, profile_dir)?;
            run_cli_command(endpoint, command).await
        }
    }
}

async fn run_cli_command(endpoint: String, command: Command) -> Result<()> {
    match command {
        Command::Completions { .. } => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
        Command::Status { json } => {
            if json {
                print_json_command_result(zen_agent_cli::run_status_json_command(endpoint)).await?;
            } else {
                print!("{}", zen_agent_cli::run_status_command(endpoint).await?);
            }
        }
        Command::Call { .. } => unreachable!("call command is handled before endpoint resolution"),
        Command::Doctor { .. } => {
            unreachable!("doctor is handled before endpoint resolution")
        }
        Command::StartSession => {
            print!(
                "{}",
                zen_agent_cli::run_start_session_command(endpoint).await?
            );
        }
        Command::Prompt {
            session_id,
            prompt_text,
            skill_names,
            stream,
            stream_limit,
        } => {
            let output = if stream {
                zen_agent_cli::run_streaming_prompt_command_with_skills(
                    endpoint,
                    session_id,
                    prompt_text,
                    skill_names,
                    stream_limit,
                )
                .await?
            } else {
                zen_agent_cli::run_prompt_command_with_skills(
                    endpoint,
                    session_id,
                    prompt_text,
                    skill_names,
                )
                .await?
            };
            print!("{output}");
        }
        Command::Chat {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
        } => {
            let args = zen_agent_cli::chat_repl::ChatCommandArgs {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
            };
            zen_agent_cli::chat_repl::run_chat_command(endpoint, args).await?;
        }
        Command::Approve {
            approval_request_id,
            note,
            remember,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_approve_command_with_remember(
                    endpoint,
                    approval_request_id,
                    note,
                    remember,
                )
                .await?
            );
        }
        Command::Deny {
            approval_request_id,
            note,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_deny_command(endpoint, approval_request_id, note).await?
            );
        }
        Command::Extensions => {
            print!("{}", zen_agent_cli::run_extensions_command(endpoint).await?);
        }
        Command::Mcp { command } => match command {
            McpCommand::List => {
                print!("{}", zen_agent_cli::run_mcp_list_command(endpoint).await?);
            }
            McpCommand::Inspect { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_inspect_command(endpoint, server_id).await?
                );
            }
            McpCommand::Enable { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_set_enabled_command(
                        endpoint,
                        server_id,
                        true,
                        "operator enabled".to_owned(),
                    )
                    .await?
                );
            }
            McpCommand::Disable { server_id, reason } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_set_enabled_command(endpoint, server_id, false, reason)
                        .await?
                );
            }
            McpCommand::Check { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_check_command(endpoint, server_id).await?
                );
            }
            McpCommand::Authorize { pkce, server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_authorize_command(endpoint, server_id, pkce).await?
                );
            }
            McpCommand::AuthorizationStatus { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_authorization_status_command(endpoint, server_id)
                        .await?
                );
            }
            McpCommand::RevokeAuthorization { server_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_revoke_authorization_command(endpoint, server_id)
                        .await?
                );
            }
            McpCommand::RegistryApply {
                workspace_id,
                candidate_id,
                draft_digest,
                expected_config_revision,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_mcp_registry_apply_command(
                        endpoint,
                        workspace_id,
                        candidate_id,
                        draft_digest,
                        expected_config_revision
                    )
                    .await?
                );
            }
        },
        Command::Registry { command } => match command {
            RegistryCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_list_command(endpoint).await?
                );
            }
            RegistryCommand::Inspect { registry_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_inspect_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Refresh { registry_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_refresh_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Catalog { registry_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_catalog_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Entry {
                registry_id,
                entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_entry_command(endpoint, registry_id, entry_id)
                        .await?
                );
            }
            RegistryCommand::Review {
                registry_id,
                entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_review_command(endpoint, registry_id, entry_id)
                        .await?
                );
            }
            RegistryCommand::ApproveReview {
                review_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_approve_review_command(
                        endpoint,
                        review_id,
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            RegistryCommand::RejectReview {
                review_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_reject_review_command(
                        endpoint,
                        review_id,
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            RegistryCommand::Proposals => {
                print!(
                    "{}",
                    zen_agent_cli::run_registry_proposals_command(endpoint).await?
                );
            }
        },
        Command::ExecutableSource { command } => match command {
            ExecutableSourceCommand::Inspect {
                source_kind,
                source_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_inspect_command(
                        endpoint,
                        source_kind,
                        source_id,
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Enable {
                source_kind,
                source_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "enable".to_owned(),
                        "operator enabled".to_owned(),
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Disable {
                source_kind,
                source_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "disable".to_owned(),
                        reason,
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Degrade {
                source_kind,
                source_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "degrade".to_owned(),
                        reason,
                        "evidence_only".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Recover {
                source_kind,
                source_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "recover".to_owned(),
                        "operator recovered".to_owned(),
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::RollbackEvidence {
                source_kind,
                source_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "rollback_evidence".to_owned(),
                        reason,
                        "evidence_only".to_owned(),
                    )
                    .await?
                );
            }
        },
        Command::SessionSkills { command } => match command {
            SessionSkillsCommand::Attach {
                session_id,
                skill_name,
                json,
            } => print!(
                "{}",
                zen_agent_cli::run_session_skill_attach_command(
                    endpoint, session_id, skill_name, json
                )
                .await?
            ),
            SessionSkillsCommand::Detach {
                session_id,
                skill_name,
                json,
            } => print!(
                "{}",
                zen_agent_cli::run_session_skill_detach_command(
                    endpoint, session_id, skill_name, json
                )
                .await?
            ),
            SessionSkillsCommand::Status { session_id, json } => print!(
                "{}",
                zen_agent_cli::run_session_skill_status_command(endpoint, session_id, json).await?
            ),
        },
        Command::Skills { command } => match command {
            SkillsCommand::List { refresh, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_list_json_command(endpoint, refresh).await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_list_command(endpoint, refresh).await?
                    );
                }
            }
            SkillsCommand::Explain {
                skill_name,
                refresh,
                json,
            } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_explain_json_command(
                            endpoint, skill_name, refresh
                        )
                        .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_explain_command(endpoint, skill_name, refresh)
                            .await?
                    );
                }
            }
            SkillsCommand::Recommend {
                prompt,
                active_skills,
                limit,
                json,
            } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_recommend_json_command(
                            endpoint,
                            prompt,
                            active_skills,
                            limit
                        )
                        .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_recommend_command(
                            endpoint,
                            prompt,
                            active_skills,
                            limit
                        )
                        .await?
                    );
                }
            }
            SkillsCommand::Create {
                name,
                description,
                category,
                tags,
                json,
            } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_create_json_command(
                            endpoint,
                            name,
                            description,
                            category,
                            tags
                        )
                        .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_create_command(
                            endpoint,
                            name,
                            description,
                            category,
                            tags
                        )
                        .await?
                    );
                }
            }
            SkillsCommand::Check { name, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_check_json_command(endpoint, name).await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_check_command(endpoint, name).await?
                    );
                }
            }
            SkillsCommand::DryRun { name, prompt, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_dry_run_json_command(endpoint, name, prompt)
                            .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skills_dry_run_command(endpoint, name, prompt).await?
                    );
                }
            }
            SkillsCommand::FeedbackSummary { name, json } => {
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_skill_feedback_summary_json_command(endpoint, name)
                            .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_skill_feedback_summary_command(endpoint, name).await?
                    );
                }
            }
            SkillsCommand::Feedback { name, choice, json } => {
                let request = zen_agent_cli::build_explicit_skill_feedback_request(
                    name,
                    None,
                    choice.choice(),
                )?;
                if json {
                    print!(
                        "{}",
                        zen_agent_cli::run_record_skill_feedback_json_command(endpoint, request)
                            .await?
                    );
                } else {
                    print!(
                        "{}",
                        zen_agent_cli::run_record_skill_feedback_command(endpoint, request).await?
                    );
                }
            }
        },
        Command::SkillPackages { command } => match command {
            SkillPackageCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_list_command(endpoint).await?
                );
            }
            SkillPackageCommand::Inspect { skill_name } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_inspect_command(endpoint, skill_name).await?
                );
            }
            SkillPackageCommand::View {
                skill_name,
                relative_path,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_view_command(
                        endpoint,
                        skill_name,
                        relative_path
                    )
                    .await?
                );
            }
            SkillPackageCommand::Disable { skill_name, reason } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_disable_command(endpoint, skill_name, reason)
                        .await?
                );
            }
            SkillPackageCommand::Enable { skill_name } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_enable_command(endpoint, skill_name).await?
                );
            }
            SkillPackageCommand::Explain { skill_name } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_packages_explain_command(endpoint, skill_name).await?
                );
            }
        },
        Command::Compatibility => {
            print!(
                "{}",
                zen_agent_cli::run_compatibility_command(endpoint).await?
            );
        }
        Command::Models => {
            print!("{}", zen_agent_cli::run_models_command(endpoint).await?);
        }
        Command::ProviderStatus => {
            print!(
                "{}",
                zen_agent_cli::run_provider_status_command(endpoint).await?
            );
        }
        Command::ProviderProfiles => {
            print!(
                "{}",
                zen_agent_cli::run_provider_profiles_command(endpoint).await?
            );
        }
        Command::ProviderCheck { profile_name } => {
            print!(
                "{}",
                zen_agent_cli::run_provider_check_command(endpoint, profile_name).await?
            );
        }
        Command::Runtime { command } => match command {
            RuntimeCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_runtime_list_command(endpoint).await?
                );
            }
            RuntimeCommand::SourcePolicy { command } => match command {
                RuntimeSourcePolicyCommand::List => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_source_policy_list_command(endpoint).await?
                    );
                }
            },
            RuntimeCommand::Cache { command } => match command {
                RuntimeCacheCommand::List { cache_dir } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_list_command(endpoint, cache_dir).await?
                    );
                }
                RuntimeCacheCommand::Inspect {
                    cache_dir,
                    cache_key,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_inspect_command(
                            endpoint, cache_dir, cache_key,
                        )
                        .await?
                    );
                }
                RuntimeCacheCommand::Verify {
                    cache_dir,
                    cache_key,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_verify_command(
                            endpoint, cache_dir, cache_key,
                        )
                        .await?
                    );
                }
                RuntimeCacheCommand::Prune { cache_dir } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_prune_command(endpoint, cache_dir).await?
                    );
                }
                RuntimeCacheCommand::Cleanup { cache_dir, apply } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_runtime_cache_cleanup_command(
                            endpoint, cache_dir, apply,
                        )
                        .await?
                    );
                }
            },
            RuntimeCommand::Bootstrap {
                runtime_kind,
                download_source,
                checksum,
                cache_dir,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_runtime_bootstrap_command(
                        endpoint,
                        runtime_kind,
                        download_source,
                        checksum,
                        cache_dir,
                    )
                    .await?
                );
            }
        },
        Command::Dependency { command } => match command {
            DependencyCommand::Inspect {
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            } => print!(
                "{}",
                zen_agent_cli::run_dependency_inspect_command(
                    endpoint,
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                )
                .await?
            ),
            DependencyCommand::Prepare {
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            } => print!(
                "{}",
                zen_agent_cli::run_dependency_prepare_command(
                    endpoint,
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                )
                .await?
            ),
            DependencyCommand::Review {
                proposal_id,
                decision,
            } => print!(
                "{}",
                zen_agent_cli::run_dependency_review_command(endpoint, proposal_id, decision,)
                    .await?
            ),
            DependencyCommand::Run { proposal_id } => print!(
                "{}",
                zen_agent_cli::run_dependency_run_command(endpoint, proposal_id).await?
            ),
        },
        Command::ExternalSourceTrust { command } => match command {
            ExternalSourceTrustCommand::List => print!(
                "{}",
                zen_agent_cli::run_external_source_trust_command(endpoint).await?
            ),
            ExternalSourceTrustCommand::Upsert {
                source_kind,
                source_id,
                transport,
                allow_network_egress,
                allow_local_process,
                credential_scope,
                permission,
            } => print!(
                "{}",
                zen_agent_cli::run_external_source_trust_upsert_command(
                    endpoint,
                    zen_agent_cli::client::ExternalSourceTrustUpsertRequest {
                        source_kind,
                        source_id,
                        transport,
                        allow_network_egress,
                        allow_local_process,
                        credential_scope,
                        permission,
                    },
                )
                .await?
            ),
        },
        Command::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_readiness_command(
                    endpoint,
                    zen_agent_cli::client::ReadinessCommand {
                        session_id,
                        prompt_text,
                        skill_names,
                        shell_command,
                        path,
                    },
                    json,
                )
                .await?
            );
        }
        Command::SwitchModel { model } => {
            print!(
                "{}",
                zen_agent_cli::run_switch_model_command(endpoint, model).await?
            );
        }
        Command::SwitchProviderProfile { profile_name } => {
            print!(
                "{}",
                zen_agent_cli::run_switch_provider_profile_command(endpoint, profile_name).await?
            );
        }
        Command::GatewaySend {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_gateway_send_command(
                    endpoint,
                    gateway_name,
                    external_thread_id,
                    prompt_text,
                    skill_names,
                )
                .await?
            );
        }
        Command::Channel { command } => match command {
            ChannelCommand::List => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_list_command(endpoint).await?
                );
            }
            ChannelCommand::Enable { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_set_enabled_command(endpoint, adapter_id, true)
                        .await?
                );
            }
            ChannelCommand::Disable { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_set_enabled_command(endpoint, adapter_id, false)
                        .await?
                );
            }
            ChannelCommand::Test { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_test_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::TransportTest { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_transport_test_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::FeishuCheck { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_feishu_check_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::TransportPoll {
                adapter_id,
                cursor,
                limit,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_transport_poll_command(
                        endpoint, adapter_id, cursor, limit
                    )
                    .await?
                );
            }
            ChannelCommand::Submit {
                adapter_id,
                external_message_id,
                external_thread_id,
                external_user_id,
                text,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_submit_command(
                        endpoint,
                        adapter_id,
                        external_message_id,
                        external_thread_id,
                        external_user_id,
                        text,
                    )
                    .await?
                );
            }
            ChannelCommand::Bindings { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_bindings_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::Approve {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                session_id,
                reason,
                operator,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_approve_command(
                        endpoint,
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        session_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Reject {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                reason,
                operator,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_reject_command(
                        endpoint,
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Reset { command } => match command {
                ChannelResetCommand::Identity {
                    binding_id,
                    reason,
                    operator,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_channel_reset_command(
                            endpoint,
                            "identity".to_owned(),
                            binding_id,
                            reason,
                            operator,
                        )
                        .await?
                    );
                }
                ChannelResetCommand::Thread {
                    binding_id,
                    reason,
                    operator,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_channel_reset_command(
                            endpoint,
                            "thread".to_owned(),
                            binding_id,
                            reason,
                            operator,
                        )
                        .await?
                    );
                }
            },
            ChannelCommand::Rebind {
                thread_binding_id,
                session_id,
                workspace_id,
                reason,
                operator,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_rebind_command(
                        endpoint,
                        thread_binding_id,
                        session_id,
                        workspace_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Decisions { adapter_id, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_decisions_command(endpoint, adapter_id, limit)
                        .await?
                );
            }
            ChannelCommand::IngressDiagnostics { adapter_id, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_ingress_diagnostics_command(
                        endpoint, adapter_id, limit
                    )
                    .await?
                );
            }
            ChannelCommand::Threads { adapter_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_threads_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::Delivery { limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_delivery_command(endpoint, limit).await?
                );
            }
            ChannelCommand::DeliveryTick { limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_delivery_tick_command(endpoint, limit).await?
                );
            }
            ChannelCommand::PairingList { adapter_id, limit } => print!(
                "{}",
                zen_agent_cli::run_channel_pairing_list_command(endpoint, adapter_id, limit)
                    .await?
            ),
            ChannelCommand::PairingSubmit {
                adapter_id,
                external_user_id,
                external_thread_id,
                code,
                action,
            } => print!(
                "{}",
                zen_agent_cli::run_channel_pairing_submit_command(
                    endpoint,
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    code,
                    action
                )
                .await?
            ),
            ChannelCommand::BindingStatus {
                adapter_id,
                external_user_id,
                external_thread_id,
            } => print!(
                "{}",
                zen_agent_cli::run_channel_binding_status_command(
                    endpoint,
                    adapter_id,
                    external_user_id,
                    external_thread_id
                )
                .await?
            ),
            ChannelCommand::TraceInspect { channel_trace_id } => print!(
                "{}",
                zen_agent_cli::run_channel_trace_inspect_command(endpoint, channel_trace_id)
                    .await?
            ),
            ChannelCommand::TraceList { limit } => print!(
                "{}",
                zen_agent_cli::run_channel_trace_list_command(endpoint, limit).await?
            ),
            ChannelCommand::TransportDeliveryTick { adapter_id, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_channel_transport_delivery_tick_command(
                        endpoint, adapter_id, limit
                    )
                    .await?
                );
            }
        },
        Command::Scheduler { command } => match command {
            SchedulerCommand::Status { json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_status_command(endpoint, json).await?
                );
            }
            SchedulerCommand::Queue {
                kind,
                state,
                limit,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_queue_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerQueueQuery {
                            kind,
                            execution_state: state,
                            limit,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Inspect { kind, id, json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_inspect_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerWorkRef { kind, work_id: id },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Retry {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_retry_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerMutationRequest {
                            work: zen_agent_cli::client::SchedulerWorkRef { kind, work_id: id },
                            expected_state,
                            expected_updated_at,
                            operator_reason: reason,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Cancel {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_scheduler_cancel_command(
                        endpoint,
                        zen_agent_cli::client::SchedulerMutationRequest {
                            work: zen_agent_cli::client::SchedulerWorkRef { kind, work_id: id },
                            expected_state,
                            expected_updated_at,
                            operator_reason: reason,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::RecoverStale { command } => match command {
                SchedulerRecoverStaleCommand::Preview { kind, limit, json } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduler_recover_stale_preview_command(
                            endpoint, kind, limit, json,
                        )
                        .await?
                    );
                }
                SchedulerRecoverStaleCommand::Apply {
                    preview_token,
                    reason,
                    json,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduler_recover_stale_apply_command(
                            endpoint,
                            preview_token,
                            reason,
                            json,
                        )
                        .await?
                    );
                }
            },
        },
        Command::Knowledge { command } => match command {
            KnowledgeCommand::List { json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_list_command(endpoint, json).await?
                );
            }
            KnowledgeCommand::Inspect { backend_id, json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_inspect_command(endpoint, backend_id, json)
                        .await?
                );
            }
            KnowledgeCommand::Check { backend_id, json } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_check_command(endpoint, backend_id, json).await?
                );
            }
            KnowledgeCommand::Search {
                query,
                backend_ids,
                json,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_knowledge_search_command(
                        endpoint,
                        zen_agent_cli::client::KnowledgeSearchCommand {
                            query_text: query,
                            backend_ids,
                            source_ids: Vec::new(),
                            metadata_filter: std::collections::BTreeMap::new(),
                            top_k: 8,
                            token_budget: 2_048,
                            timeout_ms: 2_000,
                        },
                        json,
                    )
                    .await?
                );
            }
        },
        Command::Stewardship { command } => match command {
            StewardshipCommand::Goal { command } => match command {
                StewardshipGoalCommand::Create {
                    title,
                    success_criteria,
                    scope,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_create_command(
                            endpoint,
                            title,
                            success_criteria,
                            scope,
                        )
                        .await?
                    );
                }
                StewardshipGoalCommand::List { state, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_list_command(endpoint, state, limit)
                            .await?
                    );
                }
                StewardshipGoalCommand::Inspect { goal_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_inspect_command(endpoint, goal_id)
                            .await?
                    );
                }
                StewardshipGoalCommand::Close { goal_id, reason } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_stewardship_goal_close_command(
                            endpoint, goal_id, reason,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::FollowUp { command } => match command {
                FollowUpCommand::Create {
                    goal_id,
                    session_id,
                    action_summary,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_create_command(
                            endpoint,
                            goal_id,
                            session_id,
                            action_summary,
                        )
                        .await?
                    );
                }
                FollowUpCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_list_command(endpoint, goal_id, limit).await?
                    );
                }
                FollowUpCommand::Inspect { follow_up_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_inspect_command(endpoint, follow_up_id)
                            .await?
                    );
                }
                FollowUpCommand::Cancel {
                    follow_up_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_cancel_command(
                            endpoint,
                            follow_up_id,
                            reason,
                        )
                        .await?
                    );
                }
                FollowUpCommand::Explain { follow_up_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_explain_command(endpoint, follow_up_id)
                            .await?
                    );
                }
                FollowUpCommand::DraftResume {
                    follow_up_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_follow_up_draft_resume_command(
                            endpoint,
                            follow_up_id,
                            reason,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::Trigger { command } => match command {
                TriggerCommand::CreateTime {
                    goal_id,
                    follow_up_id,
                    due_at_rfc3339,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_create_time_command(
                            endpoint,
                            goal_id,
                            follow_up_id,
                            due_at_rfc3339,
                        )
                        .await?
                    );
                }
                TriggerCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_list_command(endpoint, goal_id, limit).await?
                    );
                }
                TriggerCommand::Tick { limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_tick_command(endpoint, limit).await?
                    );
                }
                TriggerCommand::Resume {
                    follow_up_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_trigger_resume_command(endpoint, follow_up_id, reason)
                            .await?
                    );
                }
            },
            StewardshipCommand::Schedule { command } => match command {
                ScheduleCommand::Preview {
                    schedule_intent_id,
                    now,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_preview_command(
                            endpoint,
                            schedule_intent_id,
                            now,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Inspect { schedule_intent_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_intent_inspect_command(
                            endpoint,
                            schedule_intent_id,
                        )
                        .await?
                    );
                }
                ScheduleCommand::List {
                    workspace,
                    state,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_intent_list_command(
                            endpoint, workspace, state, limit,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Upcoming {
                    workspace,
                    now,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_upcoming_command(
                            endpoint, workspace, now, limit,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Approve {
                    schedule_intent_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_approve_command(
                            endpoint,
                            schedule_intent_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Reject {
                    schedule_intent_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_reject_command(
                            endpoint,
                            schedule_intent_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Activate {
                    schedule_intent_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_activate_command(
                            endpoint,
                            schedule_intent_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Pause {
                    watch_trigger_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_pause_command(
                            endpoint,
                            watch_trigger_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Resume {
                    watch_trigger_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_resume_command(
                            endpoint,
                            watch_trigger_id,
                            reason,
                        )
                        .await?
                    );
                }
                ScheduleCommand::Cancel {
                    watch_trigger_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_schedule_cancel_command(
                            endpoint,
                            watch_trigger_id,
                            reason,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::ScheduledAutomation { command } => match command {
                ScheduledAutomationCommand::Tick {
                    workspace_id,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduled_automation_tick_command(
                            endpoint,
                            workspace_id,
                            limit,
                        )
                        .await?
                    );
                }
                ScheduledAutomationCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_scheduled_automation_list_command(
                            endpoint, goal_id, limit,
                        )
                        .await?
                    );
                }
            },
            StewardshipCommand::Memory { command } => match command {
                MemoryCommand::List { goal_id, limit } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_goal_memory_list_command(endpoint, goal_id, limit)
                            .await?
                    );
                }
            },
        },
        Command::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_memory_evidence_list_command(
                    endpoint,
                    workspace_id,
                    goal_id,
                    session_id,
                    scope,
                    limit,
                )
                .await?
            );
        }
        Command::Memory { command } => match command {
            OperatorMemoryCommand::Recall {
                workspace_id,
                session_id,
                query,
                scopes,
                limit,
                min_score,
                char_budget,
                verbose_breakdown,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_memory_recall_command_with_options(
                        endpoint,
                        workspace_id,
                        session_id,
                        query,
                        scopes,
                        limit,
                        min_score,
                        char_budget,
                        verbose_breakdown,
                    )
                    .await?
                );
            }
            OperatorMemoryCommand::Importance { command } => match command {
                MemoryImportanceCommand::List {
                    workspace_id,
                    review_state,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_memory_importance_list_command(
                            endpoint,
                            workspace_id,
                            review_state,
                            limit,
                        )
                        .await?
                    );
                }
                MemoryImportanceCommand::Commit {
                    workspace_id,
                    memory_id,
                    operator_note,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_memory_importance_commit_command(
                            endpoint,
                            workspace_id,
                            memory_id,
                            operator_note,
                        )
                        .await?
                    );
                }
                MemoryImportanceCommand::Override {
                    workspace_id,
                    memory_id,
                    tag,
                    operator_note,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_memory_importance_override_command(
                            endpoint,
                            workspace_id,
                            memory_id,
                            tag,
                            operator_note,
                        )
                        .await?
                    );
                }
            },
            OperatorMemoryCommand::Quality { workspace_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_memory_quality_command(endpoint, workspace_id).await?
                );
            }
        },
        Command::Autonomy { command } => match command {
            AutonomyCommand::Level { command } => match command {
                AutonomyLevelCommand::Set {
                    workspace_id,
                    level,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_autonomy_level_set_command(
                            endpoint,
                            workspace_id,
                            level
                        )
                        .await?
                    );
                }
                AutonomyLevelCommand::Get { workspace_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_autonomy_level_get_command(endpoint, workspace_id)
                            .await?
                    );
                }
            },
            AutonomyCommand::Delegation { command } => match command {
                DelegationCommand::Grant {
                    workspace_id,
                    goal_id,
                    level,
                    actions,
                    tools,
                    channels,
                    expires_at,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_delegation_grant_command(
                            endpoint,
                            zen_agent_cli::client::GrantDelegationScopeCommand {
                                workspace_id,
                                goal_id,
                                autonomy_level: level,
                                allowed_actions: actions,
                                allowed_tools: tools,
                                allowed_channels: channels,
                                starts_at: String::new(),
                                expires_at,
                                grant_reason: reason,
                            },
                        )
                        .await?
                    );
                }
                DelegationCommand::List {
                    workspace_id,
                    state,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_delegation_list_command(
                            endpoint,
                            workspace_id,
                            state,
                            limit
                        )
                        .await?
                    );
                }
                DelegationCommand::Revoke {
                    delegation_scope_id,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_delegation_revoke_command(
                            endpoint,
                            delegation_scope_id,
                            reason
                        )
                        .await?
                    );
                }
            },
            AutonomyCommand::Decide {
                workspace_id,
                action_kind,
                goal_id,
                session_id,
                channel_adapter_id,
                tool_name,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_autonomy_decide_command(
                        endpoint,
                        zen_agent_cli::client::DecideAutonomyCommand {
                            workspace_id,
                            action_kind,
                            goal_id,
                            session_id,
                            channel_adapter_id,
                            tool_name,
                            reason,
                        },
                    )
                    .await?
                );
            }
            AutonomyCommand::Audit { command } => match command {
                AutonomyAuditCommand::List {
                    workspace_id,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_autonomy_audit_list_command(
                            endpoint,
                            workspace_id,
                            limit
                        )
                        .await?
                    );
                }
            },
        },
        Command::Diagnostics { command } => match command {
            DiagnosticsCommand::Aggregate {
                session_id,
                goal_id,
                channel_adapter_id,
                limit,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_aggregated_diagnostics_command(
                        endpoint,
                        session_id,
                        goal_id,
                        channel_adapter_id,
                        limit,
                    )
                    .await?
                );
            }
            DiagnosticsCommand::ReductionMetrics {
                workspace_id,
                window_start_unix_secs,
                window_end_unix_secs,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_reduction_metrics_command(
                        endpoint,
                        workspace_id,
                        window_start_unix_secs,
                        window_end_unix_secs,
                    )
                    .await?
                );
            }
            DiagnosticsCommand::CanaryPromotion { command } => match command {
                CanaryPromotionCommand::Record {
                    workspace_id,
                    baseline_policy_digest,
                    canary_policy_digest,
                    baseline_policy_source,
                    canary_policy_source,
                    provider,
                    model,
                    effective_max_context_units,
                    invocation_kind,
                    sample_schema_revision,
                    baseline_window_start_unix_secs,
                    baseline_window_end_unix_secs,
                    canary_window_start_unix_secs,
                    canary_window_end_unix_secs,
                    rollback_owner,
                    operator_note,
                    intent,
                } => {
                    let baseline_key = zen_agent_cli::client::ReductionMetricsRollupKeySnapshot {
                        workspace_id: workspace_id.clone(),
                        policy_digest: baseline_policy_digest,
                        policy_source: baseline_policy_source,
                        provider: provider.clone(),
                        model: model.clone(),
                        effective_max_context_units,
                        invocation_kind: invocation_kind.clone(),
                        sample_schema_revision,
                    };
                    let canary_key = zen_agent_cli::client::ReductionMetricsRollupKeySnapshot {
                        workspace_id: workspace_id.clone(),
                        policy_digest: canary_policy_digest,
                        policy_source: canary_policy_source,
                        provider,
                        model,
                        effective_max_context_units,
                        invocation_kind,
                        sample_schema_revision,
                    };
                    print!(
                        "{}",
                        zen_agent_cli::run_canary_promotion_record_command(
                            endpoint,
                            zen_agent_cli::client::RecordCanaryPromotionAssessmentInput {
                                workspace_id,
                                baseline_key,
                                canary_key,
                                baseline_window_start_unix_secs,
                                baseline_window_end_unix_secs,
                                canary_window_start_unix_secs,
                                canary_window_end_unix_secs,
                                rollback_owner,
                                operator_note,
                                intent,
                            },
                        )
                        .await?
                    );
                }
                CanaryPromotionCommand::Get { record_id } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_canary_promotion_get_command(endpoint, record_id)
                            .await?
                    );
                }
                CanaryPromotionCommand::List {
                    workspace_id,
                    limit,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_canary_promotion_list_command(
                            endpoint,
                            workspace_id,
                            limit,
                        )
                        .await?
                    );
                }
            },
        },
        Command::Tasks { json } => {
            if json {
                print_json_command_result(zen_agent_cli::run_tasks_json_command(endpoint)).await?;
            } else {
                print!("{}", zen_agent_cli::run_tasks_command(endpoint).await?);
            }
        }
        Command::TaskGraph { command } => match command {
            TaskGraphCommand::List { limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_list_command(endpoint, limit).await?
                );
            }
            TaskGraphCommand::Inspect { task_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_inspect_command(endpoint, task_id).await?
                );
            }
            TaskGraphCommand::Plan { command } => match command {
                TaskGraphPlanCommand::Create {
                    parent_task_id,
                    goal,
                    toolsets,
                    sandbox_capabilities,
                    budget_cap_units,
                    approval_posture,
                    reason,
                } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_task_graph_plan_create_command(
                            endpoint,
                            zen_agent_cli::client::CreateDelegatedTaskPlanCommand {
                                parent_task_id,
                                goal,
                                requested_toolsets: toolsets,
                                requested_sandbox_capabilities: sandbox_capabilities,
                                requested_budget_cap_units: budget_cap_units,
                                requested_approval_posture: approval_posture,
                                operator_reason: reason,
                            },
                        )
                        .await?
                    );
                }
                TaskGraphPlanCommand::Approve { plan_id, reason } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_task_graph_plan_review_command(
                            endpoint,
                            plan_id,
                            "APPROVED".to_owned(),
                            reason,
                        )
                        .await?
                    );
                }
                TaskGraphPlanCommand::Reject { plan_id, reason } => {
                    print!(
                        "{}",
                        zen_agent_cli::run_task_graph_plan_review_command(
                            endpoint,
                            plan_id,
                            "REJECTED".to_owned(),
                            reason,
                        )
                        .await?
                    );
                }
            },
            TaskGraphCommand::CancelChild {
                child_task_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_cancel_child_command(
                        endpoint,
                        child_task_id,
                        note,
                    )
                    .await?
                );
            }
            TaskGraphCommand::Cancel { root_task_id, note } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_cancel_command(endpoint, root_task_id, note)
                        .await?
                );
            }
            TaskGraphCommand::ResumeParent {
                parent_task_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_task_graph_resume_parent_command(
                        endpoint,
                        parent_task_id,
                        reason,
                    )
                    .await?
                );
            }
        },
        Command::InspectSession {
            session_id,
            after_sequence_no,
            limit,
            json,
        } => {
            if json {
                print_json_command_result(zen_agent_cli::run_inspect_session_json_command(
                    endpoint,
                    session_id,
                    after_sequence_no,
                    limit,
                ))
                .await?;
            } else {
                print!(
                    "{}",
                    zen_agent_cli::run_inspect_session_command(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        limit,
                    )
                    .await?
                );
            }
        }
        Command::Task { task_id } => {
            print!(
                "{}",
                zen_agent_cli::run_task_command(endpoint, task_id).await?
            );
        }
        Command::InspectTask {
            task_id,
            after_sequence_no,
            limit,
            json,
        } => {
            if json {
                print_json_command_result(zen_agent_cli::run_inspect_task_json_command(
                    endpoint,
                    task_id,
                    after_sequence_no,
                    limit,
                ))
                .await?;
            } else {
                print!(
                    "{}",
                    zen_agent_cli::run_inspect_task_command(
                        endpoint,
                        task_id,
                        after_sequence_no,
                        limit
                    )
                    .await?
                );
            }
        }
        Command::CancelTask { task_id, note } => {
            print!(
                "{}",
                zen_agent_cli::run_cancel_task_command(endpoint, task_id, note).await?
            );
        }
        Command::Transcript { session_id, json } => {
            if json {
                print_json_command_result(zen_agent_cli::run_transcript_json_command(
                    endpoint, session_id,
                ))
                .await?;
            } else {
                print!(
                    "{}",
                    zen_agent_cli::run_transcript_command(endpoint, session_id).await?
                );
            }
        }
        Command::InterruptSession { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_interrupt_session_command(endpoint, session_id).await?
            );
        }
        Command::ResumeSession { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_resume_session_command(endpoint, session_id).await?
            );
        }
        Command::RememberedApprovals => {
            print!(
                "{}",
                zen_agent_cli::run_remembered_approvals_command(endpoint).await?
            );
        }
        Command::RevokeRememberedApproval {
            remembered_approval_id,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_revoke_remembered_approval_command(
                    endpoint,
                    remembered_approval_id,
                )
                .await?
            );
        }
        Command::Profile { command } => match command {
            ProfileCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_list_command(endpoint, state, limit as usize)
                        .await?
                );
            }
            ProfileCommand::Get { profile_fact_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_get_command(endpoint, profile_fact_id).await?
                );
            }
            ProfileCommand::Explain { profile_fact_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_explain_command(endpoint, profile_fact_id).await?
                );
            }
            ProfileCommand::Disable {
                profile_fact_id,
                reason,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_disable_command(endpoint, profile_fact_id, reason)
                        .await?
                );
            }
            ProfileCommand::Reset => {
                print!(
                    "{}",
                    zen_agent_cli::run_profile_reset_command(endpoint).await?
                );
            }
        },
        Command::SkillCandidates { command } => match command {
            SkillCandidateCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_list_command(
                        endpoint,
                        state,
                        limit as usize,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Inspect { skill_candidate_id } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_get_command(endpoint, skill_candidate_id)
                        .await?
                );
            }
            SkillCandidateCommand::Accept {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "ACCEPTED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Reject {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "REJECTED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Archive {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "ARCHIVED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
        },
        Command::LearningIntents { command } => match command {
            LearningIntentCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_list_command(
                        endpoint,
                        state,
                        limit as usize
                    )
                    .await?
                );
            }
            LearningIntentCommand::Approve {
                learning_intent_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_review_command(
                        endpoint,
                        learning_intent_id,
                        "APPROVED".to_owned(),
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            LearningIntentCommand::Reject {
                learning_intent_id,
                reviewed_by,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_review_command(
                        endpoint,
                        learning_intent_id,
                        "REJECTED".to_owned(),
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            LearningIntentCommand::Route {
                learning_intent_id,
                operator_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_learning_intent_route_command(
                        endpoint,
                        learning_intent_id,
                        operator_id,
                        note,
                    )
                    .await?
                );
            }
        },
        Command::SkillLifecycle { command } => match command {
            SkillLifecycleCommand::Import {
                skill_candidate_id,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_import_command(
                        endpoint,
                        skill_candidate_id,
                        note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::ImportPackage { skill_name, note } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_import_package_command(
                        endpoint, skill_name, note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::ExportPackage {
                skill_registry_entry_id,
                target,
                overwrite,
                note,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_export_package_command(
                        endpoint,
                        skill_registry_entry_id,
                        target,
                        overwrite,
                        note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::List { state, limit } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_list_command(
                        endpoint,
                        state,
                        limit as usize,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Activate {
                skill_registry_entry_id,
                skill_version_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_activate_command(
                        endpoint,
                        skill_registry_entry_id,
                        skill_version_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Disable {
                skill_registry_entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_disable_command(
                        endpoint,
                        skill_registry_entry_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Retire {
                skill_registry_entry_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_retire_command(
                        endpoint,
                        skill_registry_entry_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Rollback {
                skill_registry_entry_id,
                target_skill_version_id,
            } => {
                print!(
                    "{}",
                    zen_agent_cli::run_skill_lifecycle_rollback_command(
                        endpoint,
                        skill_registry_entry_id,
                        target_skill_version_id,
                    )
                    .await?
                );
            }
        },
        Command::WatchEvents {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        } => {
            print!(
                "{}",
                zen_agent_cli::run_watch_events_command(
                    endpoint,
                    session_id,
                    after_sequence_no,
                    replay_limit,
                    limit,
                )
                .await?
            );
        }
        Command::WatchTask { task_id, limit } => {
            print!(
                "{}",
                zen_agent_cli::run_watch_task_command(endpoint, task_id, limit).await?
            );
        }
    }

    Ok(())
}
