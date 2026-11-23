//! Exact-plan-bound, once-only workspace output mutation description.

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde::Deserialize;

use crate::{
    canonical_bytes, domain_digest, BackendGeneration, BackendKind, CanonicalInteger,
    CanonicalJsonValue, ExecutionAuditState, ExecutionIdentity, LeaseNonce, LeaseOwnerToken,
    PlatformResourceIdentity, PreparedEvidenceRecord, ResourceBinding, RiskClass,
    SandboxArtifactIdentity, SandboxErrorCode, SandboxRuntimeError, SecurityDigest,
};

const PLAN_DOMAIN: &str = "zen-agent/brokered-output-apply-plan/v1";
const CANDIDATE_DOMAIN: &str = "zen-agent/brokered-output-candidate/v1";
const MAX_PLAN_FILES: u64 = 1024;
const MAX_PLAN_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokeredOutputCandidateEvidence {
    source_execution_id: ExecutionIdentity,
    candidate_digest: SecurityDigest,
    opaque_locator: SandboxArtifactIdentity,
    service_root_authority_digest: SecurityDigest,
    backend_generation: BackendGeneration,
    max_entries: u64,
    max_total_bytes: u64,
    evidence_digest: SecurityDigest,
}

impl BrokeredOutputCandidateEvidence {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source_execution_id: ExecutionIdentity,
        candidate_digest: SecurityDigest,
        opaque_locator: SandboxArtifactIdentity,
        service_root_authority_digest: SecurityDigest,
        backend_generation: BackendGeneration,
        max_entries: u64,
        max_total_bytes: u64,
    ) -> Result<Self> {
        if opaque_locator.as_str() != format!("docker-output-v1:{source_execution_id}") {
            bail!("candidate locator is not the opaque source execution identity");
        }
        if !(1..=4096).contains(&max_entries) || !(1..=MAX_PLAN_BYTES).contains(&max_total_bytes) {
            bail!("candidate evidence limits are invalid");
        }
        let canonical = object(vec![
            ("schema_revision", integer(1)?),
            (
                "source_execution_id",
                string(source_execution_id.to_string()),
            ),
            ("candidate_digest", string(candidate_digest.as_str())),
            ("opaque_locator", string(opaque_locator.as_str())),
            (
                "service_root_authority_digest",
                string(service_root_authority_digest.as_str()),
            ),
            ("backend_generation", integer(backend_generation.value())?),
            ("max_entries", integer(max_entries)?),
            ("max_total_bytes", integer(max_total_bytes)?),
        ]);
        let evidence_digest = domain_digest(CANDIDATE_DOMAIN, &canonical_bytes(&canonical)?)?;
        Ok(Self {
            source_execution_id,
            candidate_digest,
            opaque_locator,
            service_root_authority_digest,
            backend_generation,
            max_entries,
            max_total_bytes,
            evidence_digest,
        })
    }

    pub fn source_execution_id(&self) -> &ExecutionIdentity {
        &self.source_execution_id
    }

    pub fn candidate_digest(&self) -> &SecurityDigest {
        &self.candidate_digest
    }

    pub fn opaque_locator(&self) -> &SandboxArtifactIdentity {
        &self.opaque_locator
    }

    pub fn service_root_authority_digest(&self) -> &SecurityDigest {
        &self.service_root_authority_digest
    }

    pub const fn backend_generation(&self) -> BackendGeneration {
        self.backend_generation
    }

    pub const fn max_entries(&self) -> u64 {
        self.max_entries
    }

    pub const fn max_total_bytes(&self) -> u64 {
        self.max_total_bytes
    }

    pub fn evidence_digest(&self) -> &SecurityDigest {
        &self.evidence_digest
    }

    pub fn persistence_record(
        &self,
        output_execution_id: &ExecutionIdentity,
        execution_plan_digest: &SecurityDigest,
        nonce: &LeaseNonce,
        owner_token: &LeaseOwnerToken,
    ) -> Result<PreparedEvidenceRecord, SandboxRuntimeError> {
        let canonical = object(vec![
            ("schema_revision", integer(1).map_err(invalid_evidence)?),
            ("kind", string("brokered_output_candidate")),
            (
                "output_execution_id",
                string(output_execution_id.to_string()),
            ),
            (
                "execution_plan_digest",
                string(execution_plan_digest.as_str()),
            ),
            ("lease_nonce", string(nonce.as_str())),
            ("owner_token", string(owner_token.as_str())),
            (
                "source_execution_id",
                string(self.source_execution_id.to_string()),
            ),
            ("candidate_digest", string(self.candidate_digest.as_str())),
            ("opaque_locator", string(self.opaque_locator.as_str())),
            (
                "service_root_authority_digest",
                string(self.service_root_authority_digest.as_str()),
            ),
            (
                "backend_generation",
                integer(self.backend_generation.value()).map_err(invalid_evidence)?,
            ),
            (
                "max_entries",
                integer(self.max_entries).map_err(invalid_evidence)?,
            ),
            (
                "max_total_bytes",
                integer(self.max_total_bytes).map_err(invalid_evidence)?,
            ),
            ("evidence_digest", string(self.evidence_digest.as_str())),
        ]);
        let bytes = canonical_bytes(&canonical).map_err(invalid_evidence)?;
        PreparedEvidenceRecord::from_opaque_json_bytes(bytes)
    }

    pub fn restore_persistence_record(
        record: &PreparedEvidenceRecord,
        expected_output_execution_id: &ExecutionIdentity,
        expected_execution_plan_digest: &SecurityDigest,
        expected_nonce: &LeaseNonce,
        expected_owner_token: &LeaseOwnerToken,
    ) -> Result<Self, SandboxRuntimeError> {
        let wire = serde_json::from_slice::<CandidateEvidenceWire>(record.bytes())
            .map_err(|_| invalid_evidence(()))?;
        if wire.schema_revision != 1
            || wire.kind != "brokered_output_candidate"
            || wire.output_execution_id != expected_output_execution_id.to_string()
            || wire.execution_plan_digest != expected_execution_plan_digest.as_str()
            || wire.lease_nonce != expected_nonce.as_str()
            || wire.owner_token != expected_owner_token.as_str()
        {
            return Err(invalid_evidence(()));
        }
        let candidate = Self::new(
            ExecutionIdentity::parse(&wire.source_execution_id)
                .map_err(|_| invalid_evidence(()))?,
            SecurityDigest::parse(wire.candidate_digest).map_err(|_| invalid_evidence(()))?,
            SandboxArtifactIdentity::parse(wire.opaque_locator)
                .map_err(|_| invalid_evidence(()))?,
            SecurityDigest::parse(wire.service_root_authority_digest)
                .map_err(|_| invalid_evidence(()))?,
            BackendGeneration::new(wire.backend_generation).map_err(|_| invalid_evidence(()))?,
            wire.max_entries,
            wire.max_total_bytes,
        )
        .map_err(|_| invalid_evidence(()))?;
        if candidate.evidence_digest.as_str() != wire.evidence_digest {
            return Err(invalid_evidence(()));
        }
        Ok(candidate)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateEvidenceWire {
    schema_revision: u16,
    kind: String,
    output_execution_id: String,
    execution_plan_digest: String,
    lease_nonce: String,
    owner_token: String,
    source_execution_id: String,
    candidate_digest: String,
    opaque_locator: String,
    service_root_authority_digest: String,
    backend_generation: u64,
    max_entries: u64,
    max_total_bytes: u64,
    evidence_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokeredOutputMutation {
    Create {
        relative_path: String,
        source_digest: SecurityDigest,
        max_bytes: u64,
    },
    Replace {
        relative_path: String,
        source_digest: SecurityDigest,
        expected_target: ResourceBinding,
        expected_target_digest: SecurityDigest,
        max_bytes: u64,
    },
}

impl BrokeredOutputMutation {
    pub fn relative_path(&self) -> &str {
        match self {
            Self::Create { relative_path, .. } | Self::Replace { relative_path, .. } => {
                relative_path
            }
        }
    }

    pub fn source_digest(&self) -> &SecurityDigest {
        match self {
            Self::Create { source_digest, .. } | Self::Replace { source_digest, .. } => {
                source_digest
            }
        }
    }

    pub const fn max_bytes(&self) -> u64 {
        match self {
            Self::Create { max_bytes, .. } | Self::Replace { max_bytes, .. } => *max_bytes,
        }
    }

    fn to_canonical_value(&self) -> Result<CanonicalJsonValue> {
        let mut fields = vec![
            ("relative_path", string(self.relative_path())),
            ("source_digest", string(self.source_digest().as_str())),
            ("max_bytes", integer(self.max_bytes())?),
        ];
        match self {
            Self::Create { .. } => fields.push(("kind", string("create"))),
            Self::Replace {
                expected_target,
                expected_target_digest,
                ..
            } => {
                fields.push(("kind", string("replace")));
                fields.push(("expected_target", expected_target.to_canonical_value()));
                fields.push((
                    "expected_target_digest",
                    string(expected_target_digest.as_str()),
                ));
            }
        }
        Ok(object(fields))
    }
}

#[derive(Debug, Clone)]
pub struct BrokeredOutputApplyPlanInput {
    pub source_execution_id: ExecutionIdentity,
    pub candidate_digest: SecurityDigest,
    pub candidate_evidence_digest: SecurityDigest,
    pub workspace_id: String,
    pub workspace_root: ResourceBinding,
    pub mutations: Vec<BrokeredOutputMutation>,
    pub max_files: u64,
    pub max_total_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct BrokeredOutputApplyPlan {
    input: BrokeredOutputApplyPlanInput,
    execution_plan_digest: SecurityDigest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokeredOutputPreviewEntry {
    relative_path: String,
    source_digest: SecurityDigest,
    bytes: u64,
}

impl BrokeredOutputPreviewEntry {
    pub fn new(relative_path: String, source_digest: SecurityDigest, bytes: u64) -> Result<Self> {
        validate_relative_path(&relative_path)?;
        if bytes > MAX_PLAN_BYTES {
            bail!("output preview entry byte count is invalid");
        }
        Ok(Self {
            relative_path,
            source_digest,
            bytes,
        })
    }

    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }

    pub fn source_digest(&self) -> &SecurityDigest {
        &self.source_digest
    }

    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokeredOutputPreview {
    candidate_digest: SecurityDigest,
    candidate_evidence_digest: SecurityDigest,
    max_entries: u64,
    max_total_bytes: u64,
    entries: Vec<BrokeredOutputPreviewEntry>,
}

impl BrokeredOutputPreview {
    pub fn from_candidate(candidate: &BrokeredOutputCandidateEvidence) -> Self {
        Self {
            candidate_digest: candidate.candidate_digest().clone(),
            candidate_evidence_digest: candidate.evidence_digest().clone(),
            max_entries: candidate.max_entries(),
            max_total_bytes: candidate.max_total_bytes(),
            entries: Vec::new(),
        }
    }

    pub fn new(
        candidate: &BrokeredOutputCandidateEvidence,
        entries: Vec<BrokeredOutputPreviewEntry>,
    ) -> Result<Self> {
        if entries.is_empty() || entries.len() as u64 > candidate.max_entries() {
            bail!("output preview file count is invalid");
        }
        let mut total = 0_u64;
        let mut unique = BTreeSet::new();
        for entry in &entries {
            total = total
                .checked_add(entry.bytes())
                .ok_or_else(|| anyhow::anyhow!("output preview byte count overflow"))?;
            if total > candidate.max_total_bytes()
                || !unique.insert(entry.relative_path().to_lowercase())
            {
                bail!("output preview exceeds evidence bounds or has duplicate files");
            }
        }
        let mut preview = Self::from_candidate(candidate);
        preview.entries = entries;
        Ok(preview)
    }

    pub fn candidate_digest(&self) -> &SecurityDigest {
        &self.candidate_digest
    }

    pub fn candidate_evidence_digest(&self) -> &SecurityDigest {
        &self.candidate_evidence_digest
    }

    pub const fn max_entries(&self) -> u64 {
        self.max_entries
    }

    pub const fn max_total_bytes(&self) -> u64 {
        self.max_total_bytes
    }

    pub fn entries(&self) -> &[BrokeredOutputPreviewEntry] {
        &self.entries
    }
}

#[derive(Debug, Clone)]
pub struct WorkspaceOutputApplyRuntimeRequest {
    candidate: BrokeredOutputCandidateEvidence,
    plan: BrokeredOutputApplyPlan,
}

impl WorkspaceOutputApplyRuntimeRequest {
    pub fn new(
        candidate: BrokeredOutputCandidateEvidence,
        plan: BrokeredOutputApplyPlan,
    ) -> Result<Self> {
        if plan.source_execution_id() != candidate.source_execution_id()
            || plan.candidate_digest() != candidate.candidate_digest()
            || plan.candidate_evidence_digest() != candidate.evidence_digest()
            || plan.mutations().len() as u64 > candidate.max_entries()
            || plan.max_total_bytes() > candidate.max_total_bytes()
        {
            bail!("output runtime request does not match candidate evidence");
        }
        Ok(Self { candidate, plan })
    }

    pub fn candidate(&self) -> &BrokeredOutputCandidateEvidence {
        &self.candidate
    }

    pub fn plan(&self) -> &BrokeredOutputApplyPlan {
        &self.plan
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceOutputApplyResult {
    applied_paths: Vec<String>,
}

impl WorkspaceOutputApplyResult {
    pub fn new(applied_paths: Vec<String>) -> Result<Self> {
        if applied_paths.is_empty() || applied_paths.len() > MAX_PLAN_FILES as usize {
            bail!("applied path result is empty or over limit");
        }
        let mut unique = BTreeSet::new();
        for path in &applied_paths {
            validate_relative_path(path)?;
            if !unique.insert(path.to_lowercase()) {
                bail!("applied path result contains duplicates");
            }
        }
        Ok(Self { applied_paths })
    }

    pub fn applied_paths(&self) -> &[String] {
        &self.applied_paths
    }
}

#[derive(Debug, Clone)]
pub struct BrokeredOutputStartupCandidate {
    execution_id: ExecutionIdentity,
    state: ExecutionAuditState,
    candidate: Option<BrokeredOutputCandidateEvidence>,
}

impl BrokeredOutputStartupCandidate {
    pub fn new(
        execution_id: ExecutionIdentity,
        state: ExecutionAuditState,
        candidate: Option<BrokeredOutputCandidateEvidence>,
    ) -> Result<Self> {
        if state.is_terminal() {
            bail!("terminal output execution is not a startup candidate");
        }
        Ok(Self {
            execution_id,
            state,
            candidate,
        })
    }

    pub fn execution_id(&self) -> &ExecutionIdentity {
        &self.execution_id
    }

    pub const fn state(&self) -> ExecutionAuditState {
        self.state
    }

    pub fn candidate(&self) -> Option<&BrokeredOutputCandidateEvidence> {
        self.candidate.as_ref()
    }
}

#[derive(Debug, Clone)]
pub struct BrokeredOutputStartupReconcileRequest {
    candidates: Vec<BrokeredOutputStartupCandidate>,
    pending_approvals: Vec<BrokeredOutputCandidateEvidence>,
    sweep_unclaimed: bool,
}

impl BrokeredOutputStartupReconcileRequest {
    pub fn new(candidates: Vec<BrokeredOutputStartupCandidate>) -> Result<Self> {
        Self::new_with_pending(candidates, Vec::new())
    }

    pub fn new_with_pending(
        candidates: Vec<BrokeredOutputStartupCandidate>,
        pending_approvals: Vec<BrokeredOutputCandidateEvidence>,
    ) -> Result<Self> {
        if candidates.len().saturating_add(pending_approvals.len()) > 256 {
            bail!("output startup reconciliation batch exceeds 256 candidates");
        }
        let mut source_ids = BTreeSet::new();
        for candidate in &pending_approvals {
            if !source_ids.insert(candidate.source_execution_id().to_string()) {
                bail!("duplicate pending output source execution");
            }
        }
        Ok(Self {
            candidates,
            pending_approvals,
            sweep_unclaimed: true,
        })
    }

    /// Preserve candidates outside a partial recovery page.
    pub fn claims_only(mut self) -> Self {
        self.sweep_unclaimed = false;
        self
    }

    pub fn sweep_unclaimed(&self) -> bool {
        self.sweep_unclaimed
    }

    pub fn candidates(&self) -> &[BrokeredOutputStartupCandidate] {
        &self.candidates
    }

    pub fn pending_approvals(&self) -> &[BrokeredOutputCandidateEvidence] {
        &self.pending_approvals
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrokeredOutputStartupReconcileReport {
    inspected: u64,
    discarded: u64,
    ambiguous: u64,
    disposed_unclaimed: u64,
}

impl BrokeredOutputStartupReconcileReport {
    pub fn new(
        inspected: u64,
        discarded: u64,
        ambiguous: u64,
        disposed_unclaimed: u64,
    ) -> Result<Self> {
        if discarded > inspected || ambiguous > inspected || discarded + ambiguous > inspected {
            bail!("output startup reconciliation counts are inconsistent");
        }
        Ok(Self {
            inspected,
            discarded,
            ambiguous,
            disposed_unclaimed,
        })
    }

    pub const fn inspected(self) -> u64 {
        self.inspected
    }

    pub const fn discarded(self) -> u64 {
        self.discarded
    }

    pub const fn ambiguous(self) -> u64 {
        self.ambiguous
    }

    pub const fn disposed_unclaimed(self) -> u64 {
        self.disposed_unclaimed
    }
}

impl BrokeredOutputApplyPlan {
    pub fn new(input: BrokeredOutputApplyPlanInput) -> Result<Self> {
        if input.workspace_id.is_empty()
            || input.workspace_id.len() > 256
            || input.workspace_id.trim() != input.workspace_id
            || input.workspace_id.chars().any(char::is_control)
        {
            bail!("workspace identity is invalid");
        }
        if matches!(
            input.workspace_root.resource_identity().platform(),
            PlatformResourceIdentity::Snapshot { .. }
        ) {
            bail!("workspace root must have a native resource identity");
        }
        if !(1..=MAX_PLAN_FILES).contains(&input.max_files)
            || !(1..=MAX_PLAN_BYTES).contains(&input.max_total_bytes)
            || input.mutations.is_empty()
            || input.mutations.len() as u64 > input.max_files
        {
            bail!("output apply limits are invalid");
        }
        let mut total = 0_u64;
        let mut destinations = BTreeSet::new();
        for mutation in &input.mutations {
            validate_relative_path(mutation.relative_path())?;
            if !destinations.insert(mutation.relative_path().to_lowercase()) {
                bail!("output apply plan contains duplicate destinations");
            }
            if mutation.max_bytes() == 0 || mutation.max_bytes() > input.max_total_bytes {
                bail!("output mutation exceeds its byte limit");
            }
            total = total
                .checked_add(mutation.max_bytes())
                .ok_or_else(|| anyhow::anyhow!("output byte limit overflow"))?;
            if total > input.max_total_bytes {
                bail!("aggregate output byte limit exceeded");
            }
            if let BrokeredOutputMutation::Replace {
                relative_path,
                expected_target,
                expected_target_digest,
                ..
            } = mutation
            {
                let root = input.workspace_root.display_path().replace('\\', "/");
                let expected_path = format!("{}/{}", root.trim_end_matches('/'), relative_path);
                if expected_target.display_path().replace('\\', "/") != expected_path
                    || expected_target.resource_identity().content_digest()
                        != Some(expected_target_digest)
                {
                    bail!("replacement target does not match its approved preimage");
                }
            }
        }

        let mutation_values = input
            .mutations
            .iter()
            .map(BrokeredOutputMutation::to_canonical_value)
            .collect::<Result<Vec<_>>>()?;
        let canonical = object(vec![
            ("schema_revision", integer(1)?),
            (
                "source_execution_id",
                string(input.source_execution_id.to_string()),
            ),
            ("candidate_digest", string(input.candidate_digest.as_str())),
            (
                "candidate_evidence_digest",
                string(input.candidate_evidence_digest.as_str()),
            ),
            ("workspace_id", string(&input.workspace_id)),
            ("workspace_root", input.workspace_root.to_canonical_value()),
            ("mutations", CanonicalJsonValue::Array(mutation_values)),
            ("max_files", integer(input.max_files)?),
            ("max_total_bytes", integer(input.max_total_bytes)?),
            ("risk_class", string(RiskClass::WorkspaceWrite.as_str())),
            ("backend", string(BackendKind::BrokeredInProcess.as_str())),
            ("brokered_writeback", CanonicalJsonValue::Bool(true)),
        ]);
        let execution_plan_digest = domain_digest(PLAN_DOMAIN, &canonical_bytes(&canonical)?)?;
        Ok(Self {
            input,
            execution_plan_digest,
        })
    }

    pub fn execution_plan_digest(&self) -> &SecurityDigest {
        &self.execution_plan_digest
    }

    pub const fn risk_class(&self) -> RiskClass {
        RiskClass::WorkspaceWrite
    }

    pub const fn backend(&self) -> BackendKind {
        BackendKind::BrokeredInProcess
    }

    pub const fn brokered_writeback(&self) -> bool {
        true
    }

    pub fn source_execution_id(&self) -> &ExecutionIdentity {
        &self.input.source_execution_id
    }

    pub fn candidate_digest(&self) -> &SecurityDigest {
        &self.input.candidate_digest
    }

    pub fn candidate_evidence_digest(&self) -> &SecurityDigest {
        &self.input.candidate_evidence_digest
    }

    pub fn workspace_id(&self) -> &str {
        &self.input.workspace_id
    }

    pub fn workspace_root(&self) -> &ResourceBinding {
        &self.input.workspace_root
    }

    pub fn mutations(&self) -> &[BrokeredOutputMutation] {
        &self.input.mutations
    }

    pub const fn max_files(&self) -> u64 {
        self.input.max_files
    }

    pub const fn max_total_bytes(&self) -> u64 {
        self.input.max_total_bytes
    }
}

fn validate_relative_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.len() > 1024
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
    {
        bail!("output path is not a bounded canonical relative path");
    }
    for component in path.split('/') {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.len() > 255
            || component.ends_with([' ', '.'])
        {
            bail!("output path has an invalid component");
        }
        let stem = component.split('.').next().unwrap_or_default().trim_end();
        let stem = stem.to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            bail!("output path contains a reserved device name");
        }
    }
    Ok(())
}

fn string(value: impl Into<String>) -> CanonicalJsonValue {
    CanonicalJsonValue::String(value.into())
}

fn integer(value: u64) -> Result<CanonicalJsonValue> {
    Ok(CanonicalJsonValue::Integer(CanonicalInteger::new(
        i64::try_from(value)?,
    )?))
}

fn object(fields: Vec<(&str, CanonicalJsonValue)>) -> CanonicalJsonValue {
    CanonicalJsonValue::Object(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn invalid_evidence<T>(_: T) -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid)
}
