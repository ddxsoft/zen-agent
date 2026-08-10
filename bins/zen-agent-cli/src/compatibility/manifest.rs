pub const DEPRECATED_COMMAND_WARNING: &str = "ZEN0183_DEPRECATED_COMMAND";
pub const LEGACY_COMMAND_REMOVAL: &str = "v0.18.4";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyCommandMapping {
    pub warning_code: &'static str,
    pub replacement: &'static str,
    pub removal: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationDisposition {
    Canonical,
    Deprecated(LegacyCommandMapping),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandMigration {
    pub historical_variant: &'static str,
    pub historical_path: &'static str,
    pub canonical_path: &'static str,
    pub argument_policy: &'static str,
    pub disposition: MigrationDisposition,
}

const fn deprecated(replacement: &'static str) -> MigrationDisposition {
    MigrationDisposition::Deprecated(LegacyCommandMapping {
        warning_code: DEPRECATED_COMMAND_WARNING,
        replacement,
        removal: LEGACY_COMMAND_REMOVAL,
    })
}

macro_rules! canonical {
    ($variant:literal, $path:literal) => {
        CommandMigration {
            historical_variant: $variant,
            historical_path: $path,
            canonical_path: $path,
            argument_policy: "unchanged",
            disposition: MigrationDisposition::Canonical,
        }
    };
}

macro_rules! deprecated {
    ($variant:literal, $historical:literal, $canonical:literal) => {
        CommandMigration {
            historical_variant: $variant,
            historical_path: $historical,
            canonical_path: $canonical,
            argument_policy: "reparented-unchanged",
            disposition: deprecated($canonical),
        }
    };
    ($variant:literal, $historical:literal, $canonical:literal, $policy:literal) => {
        CommandMigration {
            historical_variant: $variant,
            historical_path: $historical,
            canonical_path: $canonical,
            argument_policy: $policy,
            disposition: deprecated($canonical),
        }
    };
}

/// Frozen migration inventory for the 53 root variants present at the M1 baseline.
///
/// Order is significant and mirrors `args::Command` at baseline commit `8b8375c2`.
pub const COMMAND_MIGRATIONS: &[CommandMigration] = &[
    deprecated!("Status", "status", "ops status"),
    deprecated!("Doctor", "doctor", "ops doctor"),
    canonical!("Completions", "completions"),
    canonical!("Call", "call"),
    deprecated!("StartSession", "start-session", "session create"),
    deprecated!("Prompt", "prompt", "ask"),
    canonical!("Chat", "chat"),
    deprecated!("Approve", "approve", "ops approval approve"),
    deprecated!("Deny", "deny", "ops approval deny"),
    deprecated!("Extensions", "extensions", "skill extensions"),
    canonical!("Mcp", "mcp"),
    deprecated!("Registry", "registry", "mcp registry"),
    deprecated!(
        "ExecutableSource",
        "executable-source",
        "mcp executable-source"
    ),
    deprecated!("SkillPackages", "skill-packages", "skill packages"),
    deprecated!("Skills", "skills", "skill catalog"),
    deprecated!("SessionSkills", "session-skills", "session skills"),
    deprecated!("Compatibility", "compatibility", "ops compatibility"),
    deprecated!("Models", "models", "config models"),
    deprecated!(
        "ProviderStatus",
        "provider-status",
        "config provider status"
    ),
    deprecated!(
        "ProviderProfiles",
        "provider-profiles",
        "config provider profiles"
    ),
    deprecated!("ProviderCheck", "provider-check", "config provider check"),
    deprecated!("Runtime", "runtime", "config runtime"),
    deprecated!("Dependency", "dependency", "config dependency"),
    deprecated!(
        "ExternalSourceTrust",
        "external-source-trust",
        "config external-source-trust"
    ),
    deprecated!("Readiness", "readiness", "ops readiness"),
    deprecated!("SwitchModel", "switch-model", "config model switch"),
    deprecated!(
        "SwitchProviderProfile",
        "switch-provider-profile",
        "config provider switch-profile"
    ),
    deprecated!("GatewaySend", "gateway-send", "channel gateway-send"),
    canonical!("Channel", "channel"),
    canonical!("Scheduler", "scheduler"),
    canonical!("Knowledge", "knowledge"),
    deprecated!("Stewardship", "stewardship", "ops stewardship"),
    deprecated!("MemoryEvidence", "memory-evidence", "ops memory-evidence"),
    deprecated!("Memory", "memory", "ops memory"),
    deprecated!("Autonomy", "autonomy", "config autonomy"),
    deprecated!("Diagnostics", "diagnostics", "ops diagnostics"),
    deprecated!("Tasks", "tasks", "task list"),
    deprecated!("TaskGraph", "task-graph", "task graph"),
    deprecated!("InspectSession", "inspect-session", "session inspect"),
    deprecated!("Task", "task <id>", "task get <id>", "positional-id-to-get"),
    deprecated!("InspectTask", "inspect-task", "task inspect"),
    deprecated!("CancelTask", "cancel-task", "task cancel"),
    deprecated!("Transcript", "transcript", "session transcript"),
    deprecated!("InterruptSession", "interrupt-session", "session interrupt"),
    deprecated!("ResumeSession", "resume-session", "session resume"),
    deprecated!(
        "RememberedApprovals",
        "remembered-approvals",
        "ops approval remembered"
    ),
    deprecated!(
        "RevokeRememberedApproval",
        "revoke-remembered-approval",
        "ops approval revoke-remembered"
    ),
    deprecated!("Profile", "profile", "config profile"),
    deprecated!("SkillCandidates", "skill-candidates", "skill candidates"),
    deprecated!(
        "LearningIntents",
        "learning-intents",
        "skill learning-intents"
    ),
    deprecated!("SkillLifecycle", "skill-lifecycle", "skill lifecycle"),
    deprecated!("WatchEvents", "watch-events", "session events"),
    deprecated!("WatchTask", "watch-task", "task watch"),
];
