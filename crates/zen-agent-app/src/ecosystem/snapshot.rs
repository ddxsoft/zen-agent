#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalEcosystemBuildInput {
    pub sources: Vec<EcosystemSourceProjectionInput>,
    pub tools: Vec<EcosystemToolProjectionInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcosystemSourceProjectionInput {
    pub source_id: String,
    pub display_name: String,
    pub source_kind: String,
    pub state: String,
    pub reason_code: String,
    pub trust_state: Option<String>,
    pub credential_refs: Vec<String>,
    pub lifecycle_state: Option<String>,
    pub recoverable: bool,
    pub rollback_posture: Option<String>,
    pub latest_evidence: Option<String>,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcosystemToolProjectionInput {
    pub tool_name: String,
    pub source_id: String,
    pub model_visible: bool,
    pub reason_code: String,
    pub requires_approval: bool,
    pub required_sandbox_capabilities: Vec<String>,
}
