//! Immutable reusable approval authority and monotone coverage checks.

use std::collections::BTreeSet;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::{
    canonical_bytes, canonical_set, domain_digest, ApprovalMode, ApprovalScope, BackendKind,
    CanonicalInteger, CanonicalJsonValue, EnvironmentPolicy, MountAccess, MountRule, NetworkMode,
    PlatformResourceIdentity, ProcessOperationKind, ResourceBinding, ResourceLimits, RiskClass,
    SecurityDigest, GRANT_SCOPE_DOMAIN_V1,
};

pub const DEFAULT_APPROVAL_REQUEST_TTL_SECONDS: u64 = 600;
pub const MAX_SESSION_GRANT_TTL_SECONDS: u64 = 28_800;
pub const MAX_EXACT_RULE_GRANT_TTL_SECONDS: u64 = 86_400;
const MAX_GRANT_PERSISTENCE_JSON_BYTES: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalTtlPolicy {
    request_ttl_seconds: u64,
    session_grant_ttl_seconds: u64,
    exact_rule_grant_ttl_seconds: u64,
}

impl ApprovalTtlPolicy {
    pub fn new(request: u64, session: u64, exact: u64) -> Result<Self> {
        if !(1..=DEFAULT_APPROVAL_REQUEST_TTL_SECONDS).contains(&request)
            || !(1..=MAX_SESSION_GRANT_TTL_SECONDS).contains(&session)
            || !(1..=MAX_EXACT_RULE_GRANT_TTL_SECONDS).contains(&exact)
        {
            bail!("approval TTL exceeds a hard security ceiling or is zero");
        }
        Ok(Self {
            request_ttl_seconds: request,
            session_grant_ttl_seconds: session,
            exact_rule_grant_ttl_seconds: exact,
        })
    }

    pub const fn request_ttl_seconds(&self) -> u64 {
        self.request_ttl_seconds
    }

    pub const fn max_grant_ttl_seconds(&self, scope: ApprovalScope) -> Option<u64> {
        match scope {
            ApprovalScope::Once => None,
            ApprovalScope::Session => Some(self.session_grant_ttl_seconds),
            ApprovalScope::ExactRule => Some(self.exact_rule_grant_ttl_seconds),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GrantScopeInput {
    pub schema_revision: u16,
    pub policy_revision: String,
    pub scope: ApprovalScope,
    pub session_id: Option<String>,
    pub workspace_id: String,
    pub allowed_tool_family: String,
    pub allowed_tool_family_digest: SecurityDigest,
    pub process_operation: Option<ProcessOperationKind>,
    pub process_executable: Option<ResourceBinding>,
    pub process_contract_digest: Option<SecurityDigest>,
    pub allowed_risk_classes: BTreeSet<RiskClass>,
    pub approval_ceiling: ApprovalMode,
    pub backend: BackendKind,
    pub backend_trust_revision: String,
    pub authorization_root: ResourceBinding,
    pub mount_ceiling: Vec<MountRule>,
    pub network_ceiling: NetworkMode,
    pub environment_ceiling: EnvironmentPolicy,
    pub resource_ceiling: ResourceLimits,
    pub brokered_writeback: bool,
    pub normalized_action_digest: Option<SecurityDigest>,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct GrantScope {
    input: GrantScopeInput,
    grant_scope_digest: SecurityDigest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantCoverageRequest {
    pub presented_grant_scope_digest: SecurityDigest,
    pub schema_revision: u16,
    pub policy_revision: String,
    pub scope: ApprovalScope,
    pub session_id: Option<String>,
    pub workspace_id: String,
    pub allowed_tool_family: String,
    pub allowed_tool_family_digest: SecurityDigest,
    pub process_operation: Option<ProcessOperationKind>,
    pub process_executable: Option<ResourceBinding>,
    pub process_contract_digest: Option<SecurityDigest>,
    pub risk_classes: BTreeSet<RiskClass>,
    pub resolved_decision: ApprovalMode,
    pub backend: BackendKind,
    pub backend_trust_revision: String,
    pub authorization_root: ResourceBinding,
    pub requested_mounts: Vec<MountRule>,
    pub network: NetworkMode,
    pub environment: EnvironmentPolicy,
    pub resources: ResourceLimits,
    pub brokered_writeback: bool,
    pub normalized_action_digest: Option<SecurityDigest>,
}

impl GrantCoverageRequest {
    pub fn to_persistence_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_persistence_json(json: &str) -> Result<Self> {
        if json.len() > MAX_GRANT_PERSISTENCE_JSON_BYTES {
            bail!("grant coverage persistence JSON exceeds 65536 bytes");
        }
        Ok(serde_json::from_str(json)?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantCoverage {
    Covered,
    Expired,
    Revoked,
    DigestMismatch,
    StructuredScopeMismatch,
    AuthorityWidening,
}

impl GrantScope {
    pub fn new(
        mut input: GrantScopeInput,
        now: OffsetDateTime,
        ttl_policy: &ApprovalTtlPolicy,
    ) -> Result<Self> {
        input.mount_ceiling.sort_by_key(|mount| {
            canonical_bytes(&mount.to_canonical_value())
                .expect("validated mount ceiling canonicalizes")
        });
        let unique_targets = input
            .mount_ceiling
            .iter()
            .map(MountRule::target)
            .collect::<BTreeSet<_>>();
        if unique_targets.len() != input.mount_ceiling.len() {
            bail!("grant mount ceiling contains duplicate authority or target");
        }
        validate_grant(&input, now, ttl_policy)?;
        let grant_scope_digest = domain_digest(
            GRANT_SCOPE_DOMAIN_V1,
            &canonical_bytes(&grant_canonical_value(&input))?,
        )?;
        Ok(Self {
            input,
            grant_scope_digest,
        })
    }

    pub fn grant_scope_digest(&self) -> &SecurityDigest {
        &self.grant_scope_digest
    }

    pub fn to_persistence_json(&self) -> Result<String> {
        Ok(serde_json::to_string(&GrantScopePersistenceWireV1 {
            persistence_schema_revision: 1,
            grant: GrantScopeInputWireV1::from(&self.input),
        })?)
    }

    pub fn from_persistence_json(
        json: &str,
        grant_created_at: OffsetDateTime,
        ttl_policy: &ApprovalTtlPolicy,
    ) -> Result<Self> {
        if json.len() > MAX_GRANT_PERSISTENCE_JSON_BYTES {
            bail!("grant persistence JSON exceeds 65536 bytes");
        }
        let wire: GrantScopePersistenceWireV1 = serde_json::from_str(json)?;
        if wire.persistence_schema_revision != 1 {
            bail!("grant persistence schema revision must be 1");
        }
        Self::new(wire.grant.into(), grant_created_at, ttl_policy)
    }

    pub fn expires_at(&self) -> OffsetDateTime {
        self.input.expires_at
    }

    pub const fn scope(&self) -> ApprovalScope {
        self.input.scope
    }

    pub(crate) fn input(&self) -> &GrantScopeInput {
        &self.input
    }

    /// An exact structured coverage request. Callers may only replace the
    /// presented digest when looking up an existing grant with its original TTL.
    pub fn coverage_request(&self) -> GrantCoverageRequest {
        let input = &self.input;
        GrantCoverageRequest {
            presented_grant_scope_digest: self.grant_scope_digest.clone(),
            schema_revision: input.schema_revision,
            policy_revision: input.policy_revision.clone(),
            scope: input.scope,
            session_id: input.session_id.clone(),
            workspace_id: input.workspace_id.clone(),
            allowed_tool_family: input.allowed_tool_family.clone(),
            allowed_tool_family_digest: input.allowed_tool_family_digest.clone(),
            process_operation: input.process_operation,
            process_executable: input.process_executable.clone(),
            process_contract_digest: input.process_contract_digest.clone(),
            risk_classes: input.allowed_risk_classes.clone(),
            resolved_decision: input.approval_ceiling,
            backend: input.backend,
            backend_trust_revision: input.backend_trust_revision.clone(),
            authorization_root: input.authorization_root.clone(),
            requested_mounts: input.mount_ceiling.clone(),
            network: input.network_ceiling,
            environment: input.environment_ceiling.clone(),
            resources: input.resource_ceiling.clone(),
            brokered_writeback: input.brokered_writeback,
            normalized_action_digest: input.normalized_action_digest.clone(),
        }
    }

    pub fn covers(
        &self,
        candidate: &GrantCoverageRequest,
        now: OffsetDateTime,
        revoked: bool,
    ) -> GrantCoverage {
        if now >= self.input.expires_at {
            return GrantCoverage::Expired;
        }
        if revoked {
            return GrantCoverage::Revoked;
        }
        if candidate.presented_grant_scope_digest != self.grant_scope_digest {
            return GrantCoverage::DigestMismatch;
        }
        if candidate.schema_revision != self.input.schema_revision
            || candidate.policy_revision != self.input.policy_revision
            || candidate.scope != self.input.scope
            || candidate.session_id != self.input.session_id
            || candidate.workspace_id != self.input.workspace_id
            || candidate.allowed_tool_family != self.input.allowed_tool_family
            || candidate.allowed_tool_family_digest != self.input.allowed_tool_family_digest
            || candidate.process_operation != self.input.process_operation
            || candidate.process_executable != self.input.process_executable
            || candidate.process_contract_digest != self.input.process_contract_digest
            || candidate.backend != self.input.backend
            || candidate.backend_trust_revision != self.input.backend_trust_revision
            || candidate.authorization_root != self.input.authorization_root
            || (self.input.scope == ApprovalScope::ExactRule
                && candidate.normalized_action_digest != self.input.normalized_action_digest)
            || (self.input.scope == ApprovalScope::Session
                && candidate.normalized_action_digest.is_some())
        {
            return GrantCoverage::StructuredScopeMismatch;
        }

        if !candidate
            .risk_classes
            .is_subset(&self.input.allowed_risk_classes)
            || candidate
                .resolved_decision
                .restrictive_join(self.input.approval_ceiling)
                != self.input.approval_ceiling
            || candidate.network != self.input.network_ceiling
            || !candidate
                .environment
                .is_subset_of(&self.input.environment_ceiling)
            || !candidate.resources.is_within(&self.input.resource_ceiling)
            || !candidate.requested_mounts.iter().all(|requested| {
                self.input
                    .mount_ceiling
                    .iter()
                    .any(|ceiling| requested.is_within(ceiling))
            })
            || (!self.input.brokered_writeback && candidate.brokered_writeback)
        {
            return GrantCoverage::AuthorityWidening;
        }
        GrantCoverage::Covered
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantScopePersistenceWireV1 {
    persistence_schema_revision: u16,
    grant: GrantScopeInputWireV1,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantScopeInputWireV1 {
    schema_revision: u16,
    policy_revision: String,
    scope: ApprovalScope,
    session_id: Option<String>,
    workspace_id: String,
    allowed_tool_family: String,
    allowed_tool_family_digest: SecurityDigest,
    process_operation: Option<ProcessOperationKind>,
    process_executable: Option<ResourceBinding>,
    process_contract_digest: Option<SecurityDigest>,
    allowed_risk_classes: BTreeSet<RiskClass>,
    approval_ceiling: ApprovalMode,
    backend: BackendKind,
    backend_trust_revision: String,
    authorization_root: ResourceBinding,
    mount_ceiling: Vec<MountRule>,
    network_ceiling: NetworkMode,
    environment_ceiling: EnvironmentPolicy,
    resource_ceiling: ResourceLimits,
    brokered_writeback: bool,
    normalized_action_digest: Option<SecurityDigest>,
    expires_at: OffsetDateTime,
}

impl From<&GrantScopeInput> for GrantScopeInputWireV1 {
    fn from(input: &GrantScopeInput) -> Self {
        Self {
            schema_revision: input.schema_revision,
            policy_revision: input.policy_revision.clone(),
            scope: input.scope,
            session_id: input.session_id.clone(),
            workspace_id: input.workspace_id.clone(),
            allowed_tool_family: input.allowed_tool_family.clone(),
            allowed_tool_family_digest: input.allowed_tool_family_digest.clone(),
            process_operation: input.process_operation,
            process_executable: input.process_executable.clone(),
            process_contract_digest: input.process_contract_digest.clone(),
            allowed_risk_classes: input.allowed_risk_classes.clone(),
            approval_ceiling: input.approval_ceiling,
            backend: input.backend,
            backend_trust_revision: input.backend_trust_revision.clone(),
            authorization_root: input.authorization_root.clone(),
            mount_ceiling: input.mount_ceiling.clone(),
            network_ceiling: input.network_ceiling,
            environment_ceiling: input.environment_ceiling.clone(),
            resource_ceiling: input.resource_ceiling.clone(),
            brokered_writeback: input.brokered_writeback,
            normalized_action_digest: input.normalized_action_digest.clone(),
            expires_at: input.expires_at,
        }
    }
}

impl From<GrantScopeInputWireV1> for GrantScopeInput {
    fn from(input: GrantScopeInputWireV1) -> Self {
        Self {
            schema_revision: input.schema_revision,
            policy_revision: input.policy_revision,
            scope: input.scope,
            session_id: input.session_id,
            workspace_id: input.workspace_id,
            allowed_tool_family: input.allowed_tool_family,
            allowed_tool_family_digest: input.allowed_tool_family_digest,
            process_operation: input.process_operation,
            process_executable: input.process_executable,
            process_contract_digest: input.process_contract_digest,
            allowed_risk_classes: input.allowed_risk_classes,
            approval_ceiling: input.approval_ceiling,
            backend: input.backend,
            backend_trust_revision: input.backend_trust_revision,
            authorization_root: input.authorization_root,
            mount_ceiling: input.mount_ceiling,
            network_ceiling: input.network_ceiling,
            environment_ceiling: input.environment_ceiling,
            resource_ceiling: input.resource_ceiling,
            brokered_writeback: input.brokered_writeback,
            normalized_action_digest: input.normalized_action_digest,
            expires_at: input.expires_at,
        }
    }
}

fn validate_grant(
    input: &GrantScopeInput,
    now: OffsetDateTime,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<()> {
    if input.schema_revision != 1 {
        bail!("grant schema revision must be 1");
    }
    for (label, value, max) in [
        ("policy revision", input.policy_revision.as_str(), 1024),
        ("workspace ID", input.workspace_id.as_str(), 1024),
        ("tool family", input.allowed_tool_family.as_str(), 128),
        (
            "backend trust revision",
            input.backend_trust_revision.as_str(),
            1024,
        ),
    ] {
        validate_text(label, value, max)?;
    }
    if let Some(session_id) = &input.session_id {
        validate_text("session ID", session_id, 1024)?;
    }
    if input.scope == ApprovalScope::Once {
        bail!("once authority binds to an execution-plan digest, not a reusable grant");
    }
    match input.scope {
        ApprovalScope::Session
            if input.session_id.is_none() || input.normalized_action_digest.is_some() =>
        {
            bail!("session grants require session identity and exclude normalized action")
        }
        ApprovalScope::ExactRule if input.normalized_action_digest.is_none() => {
            bail!("exact-rule grants require normalized action identity")
        }
        _ => {}
    }
    let max_ttl = ttl_policy
        .max_grant_ttl_seconds(input.scope)
        .context("once grants have no reusable TTL")?;
    if input.expires_at <= now {
        bail!("grant is already expired");
    }
    let latest = now
        .checked_add(Duration::seconds(max_ttl as i64))
        .context("grant TTL overflow")?;
    if input.expires_at > latest {
        bail!("grant expiry exceeds operator-shortened TTL");
    }
    if input.approval_ceiling != ApprovalMode::Approve {
        bail!("reusable grants require an approve ceiling");
    }
    if input.allowed_risk_classes.is_empty()
        || input.allowed_risk_classes.iter().any(|risk| {
            matches!(
                risk,
                RiskClass::Network
                    | RiskClass::Install
                    | RiskClass::Destructive
                    | RiskClass::CredentialAccess
                    | RiskClass::HostElevation
            )
        })
    {
        bail!("high-risk authority is once-only");
    }
    if matches!(
        input.backend,
        BackendKind::RemoteEgress | BackendKind::HostElevated
    ) {
        bail!("remote egress and host elevation are once-only boundaries");
    }

    match input.process_operation {
        Some(ProcessOperationKind::SessionContainerProgram) => validate_session_program_grant(input),
        None => validate_brokered_workspace_grant(input),
        Some(
            ProcessOperationKind::ManagedRuntimeVersionProbe
            | ProcessOperationKind::ReadonlyGitQuery,
        ) => validate_closed_process_grant(input),
        Some(
            ProcessOperationKind::ConstrainedSnapshotBuild
            | ProcessOperationKind::ConstrainedSnapshotTest,
        ) => validate_constrained_snapshot_grant(input),
        Some(ProcessOperationKind::FixedProgram) => validate_fixed_program_read_grant(input),
        Some(_) => bail!("open-ended process operations are once-only"),
    }
}

fn validate_fixed_program_read_grant(input: &GrantScopeInput) -> Result<()> {
    validate_closed_process_grant(input)?;
    let Some(executable) = &input.process_executable else {
        unreachable!("closed-process validation requires executable")
    };
    let valid_tool_family = input.allowed_tool_family.starts_with("native.program.run:")
        && input.allowed_tool_family.ends_with(":read")
        && input.allowed_tool_family.len() > "native.program.run::read".len();
    let matches_native = |binding: &ResourceBinding| {
        matches!(
            (input.backend, binding.resource_identity().platform()),
            (BackendKind::LinuxNative, PlatformResourceIdentity::Linux { .. })
                | (
                    BackendKind::WindowsNative,
                    PlatformResourceIdentity::Windows { .. }
                )
        )
    };
    if input.scope != ApprovalScope::Session
        || !valid_tool_family
        || !matches!(
            input.backend,
            BackendKind::LinuxNative | BackendKind::WindowsNative
        )
        || !matches_native(&input.authorization_root)
        || !matches_native(executable)
        || input
            .mount_ceiling
            .iter()
            .any(|mount| !matches_native(mount.source()))
        || input.allowed_risk_classes
            != BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute])
        || input.brokered_writeback
        || !input
            .mount_ceiling
            .iter()
            .all(|mount| mount.access() == MountAccess::ReadOnly)
    {
        bail!(
            "fixed program reusable grants are restricted to native local read-only session grants"
        );
    }
    Ok(())
}

fn validate_session_program_grant(input: &GrantScopeInput) -> Result<()> {
    let PlatformResourceIdentity::SessionContainer { configuration_digest } =
        input.authorization_root.resource_identity().platform()
    else {
        bail!("Session program grants require a private configuration identity");
    };
    if input.scope != ApprovalScope::Session
        || input.backend != BackendKind::Docker
        || input.process_contract_digest.as_ref() != Some(configuration_digest)
        || input.process_executable.as_ref().is_none_or(|executable| {
            executable.display_path() != "/opt/zen-agent/session-worker"
                || executable.resource_identity() != input.authorization_root.resource_identity()
        })
        || input.authorization_root.display_path() != "/workspace"
        || input.brokered_writeback
        || input.allowed_risk_classes != BTreeSet::from([RiskClass::ProcessExecute])
        || !input.mount_ceiling.is_empty()
    {
        bail!("Session program grants require exact private-container authority");
    }
    // Mounts, image environment and container limits are sealed by the complete
    // configuration digest. They are not one-shot snapshot mount permissions.
    Ok(())
}

fn validate_brokered_workspace_grant(input: &GrantScopeInput) -> Result<()> {
    if input.backend != BackendKind::BrokeredInProcess
        || input.process_executable.is_some()
        || input.process_contract_digest.is_some()
        || !input.allowed_risk_classes.is_subset(&BTreeSet::from([
            RiskClass::Read,
            RiskClass::WorkspaceWrite,
        ]))
    {
        bail!("brokered workspace grants must remain inside the in-process file broker");
    }
    Ok(())
}

fn validate_closed_process_grant(input: &GrantScopeInput) -> Result<()> {
    if input.process_executable.is_none()
        || input.process_contract_digest.is_none()
        || !input.allowed_risk_classes.is_subset(&BTreeSet::from([
            RiskClass::Read,
            RiskClass::ProcessExecute,
        ]))
        || input.backend == BackendKind::BrokeredInProcess
    {
        bail!("closed process grants require executable, grammar and sandbox binding");
    }
    Ok(())
}

fn validate_constrained_snapshot_grant(input: &GrantScopeInput) -> Result<()> {
    validate_closed_process_grant(input)?;
    let Some(executable) = &input.process_executable else {
        unreachable!("closed-process validation requires executable")
    };
    if input.backend != BackendKind::Docker
        || !input.brokered_writeback
        || !is_snapshot(&input.authorization_root)
        || !is_snapshot(executable)
        || input
            .mount_ceiling
            .iter()
            .any(|mount| !is_snapshot(mount.source()))
    {
        bail!("constrained build/test grants require Docker snapshot identities and writeback");
    }
    let has_readonly_source = input
        .mount_ceiling
        .iter()
        .any(|mount| mount.access() == MountAccess::ReadOnly);
    let has_scratch = input.mount_ceiling.iter().any(|mount| {
        mount.target() == "/scratch"
            && mount.access() == MountAccess::ReadWrite
            && mount.max_bytes().is_some()
            && mount.max_files().is_some()
    });
    let has_output = input.mount_ceiling.iter().any(|mount| {
        mount.target() == "/output"
            && mount.access() == MountAccess::ReadWrite
            && mount.max_bytes().is_some()
            && mount.max_files().is_some()
    });
    let writes_real_workspace = input.mount_ceiling.iter().any(|mount| {
        mount.access() == MountAccess::ReadWrite
            && mount.target() != "/scratch"
            && mount.target() != "/output"
    });
    if !has_readonly_source || !has_scratch || !has_output || writes_real_workspace {
        bail!("constrained build/test grants require read-only source and bounded scratch/output");
    }
    Ok(())
}

fn is_snapshot(binding: &ResourceBinding) -> bool {
    matches!(
        binding.resource_identity().platform(),
        PlatformResourceIdentity::Snapshot { .. }
    )
}

fn grant_canonical_value(input: &GrantScopeInput) -> CanonicalJsonValue {
    let mut fields = vec![
        ("allowed_tool_family", string(&input.allowed_tool_family)),
        (
            "allowed_tool_family_digest",
            string(input.allowed_tool_family_digest.as_str()),
        ),
        (
            "allowed_risk_classes",
            canonical_strings(input.allowed_risk_classes.iter().map(|risk| risk.as_str())),
        ),
        ("approval_ceiling", string(input.approval_ceiling.as_str())),
        (
            "authorization_root",
            input.authorization_root.to_canonical_value(),
        ),
        ("backend", string(input.backend.as_str())),
        (
            "backend_trust_revision",
            string(&input.backend_trust_revision),
        ),
        (
            "brokered_writeback",
            CanonicalJsonValue::Bool(input.brokered_writeback),
        ),
        (
            "environment_ceiling",
            input.environment_ceiling.to_canonical_value(),
        ),
        (
            "mount_ceiling",
            CanonicalJsonValue::Array(
                input
                    .mount_ceiling
                    .iter()
                    .map(MountRule::to_canonical_value)
                    .collect(),
            ),
        ),
        ("network_ceiling", string(input.network_ceiling.as_str())),
        ("policy_revision", string(&input.policy_revision)),
        (
            "resource_ceiling",
            input.resource_ceiling.to_canonical_value(),
        ),
        ("schema_revision", integer(input.schema_revision as u64)),
        ("scope", string(input.scope.as_str())),
        ("workspace_id", string(&input.workspace_id)),
    ];
    if let Some(value) = &input.session_id {
        fields.push(("session_id", string(value)));
    }
    if let Some(value) = input.process_operation {
        fields.push(("process_operation", string(value.as_str())));
    }
    if let Some(value) = &input.process_executable {
        fields.push(("process_executable", value.to_canonical_value()));
    }
    if let Some(value) = &input.process_contract_digest {
        fields.push(("process_contract_digest", string(value.as_str())));
    }
    if let Some(value) = &input.normalized_action_digest {
        fields.push(("normalized_action_digest", string(value.as_str())));
    }
    CanonicalJsonValue::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn validate_text(label: &str, value: &str, max_bytes: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("{label} must be trimmed, control-free, and 1..={max_bytes} bytes");
    }
    Ok(())
}

fn integer(value: u64) -> CanonicalJsonValue {
    CanonicalJsonValue::Integer(
        CanonicalInteger::new(i64::try_from(value).expect("security integer fits i64"))
            .expect("security integer is I-JSON safe"),
    )
}

fn string(value: impl AsRef<str>) -> CanonicalJsonValue {
    CanonicalJsonValue::String(value.as_ref().to_owned())
}

fn canonical_strings<T>(values: impl IntoIterator<Item = T>) -> CanonicalJsonValue
where
    T: AsRef<str>,
{
    canonical_set(
        values
            .into_iter()
            .map(|value| string(value.as_ref()))
            .collect(),
    )
    .expect("validated unique string set canonicalizes")
}
