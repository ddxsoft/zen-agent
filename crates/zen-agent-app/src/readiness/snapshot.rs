#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadinessRequest {
    pub session_id: Option<String>,
    pub prompt_text: Option<String>,
    pub skill_names: Vec<String>,
    pub shell_command: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessCheckSnapshot {
    pub check_id: String,
    pub category: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
    pub evidence_json: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadinessSummarySnapshot {
    pub ready_count: u32,
    pub warning_count: u32,
    pub blocked_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessSnapshot {
    pub snapshot_id: String,
    pub generated_at: String,
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub overall_state: String,
    pub checks: Vec<ReadinessCheckSnapshot>,
    pub summary: ReadinessSummarySnapshot,
    pub next_actions: Vec<String>,
    pub side_effects: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxReadinessInput {
    pub configured: bool,
    pub backend: String,
    pub backend_state: String,
    pub backend_reason: Option<String>,
    pub capability_state: String,
    pub attestation: Option<String>,
    pub authority_store_state: String,
    pub authority_schema: String,
    pub runtime_epoch: Option<u64>,
    pub audit_breaker_state: String,
    pub unresolved_incidents: Option<u64>,
    pub image_state: String,
    pub image_digest: Option<String>,
    pub docker_cli_state: String,
    pub docker_daemon_state: String,
    pub output_broker_state: String,
    pub startup_recovery_state: String,
    pub startup_more_work: Option<bool>,
    pub blocking_reasons: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct SandboxReadinessProvider {
    input: std::sync::RwLock<SandboxReadinessInput>,
}

impl SandboxReadinessProvider {
    pub(crate) fn new(input: SandboxReadinessInput) -> Self {
        Self {
            input: std::sync::RwLock::new(input),
        }
    }

    pub(crate) fn snapshot(&self) -> SandboxReadinessInput {
        self.input
            .read()
            .expect("sandbox readiness provider lock poisoned")
            .clone()
    }

    pub(crate) fn replace(&self, input: SandboxReadinessInput) {
        *self
            .input
            .write()
            .expect("sandbox readiness provider lock poisoned") = input;
    }
}
