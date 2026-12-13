//! Closed, server-owned descriptor used by the M6 Docker alpha count host.
//!
//! This is deliberately not a general executable registry. Production/default
//! catalogs never construct one; the M6 test host supplies one immutable
//! workload bundle and the descriptor accepts only two closed case identifiers.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
#[cfg(any(test, feature = "test-support"))]
use zen_agent_domain::ResourceIdentity;
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, EnvironmentPolicy,
    ExecutionIdentity, ExecutionMode, ExecutionOrigin, GrantCoverageRequest, GrantScope,
    GrantScopeInput, MountAccess, MountRule, NetworkMode, ProcessOperationKind, ProcessPolicy,
    ResourceBinding, ResourceLimits, RiskAssessment, RiskClass, SandboxAttestation,
    SandboxExecRequest, SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxRequestIdentity,
    SecurityDigest, ToolAvailability, ToolBackend, ToolCategory, ToolExecutionMode,
    ToolInputSchema, ToolPermissionLevel, ToolScope, ToolSource, ToolSpec,
};

#[cfg(any(test, feature = "test-support"))]
const DESCRIPTOR_SCHEMA: &str = "v0.20.0-m6-constrained-descriptor-v1";
const TOOL_NAME: &str = "constrained.snapshot.test";
#[cfg(any(test, feature = "test-support"))]
const OPERATION: &str = "constrained_snapshot_test";
#[cfg(any(test, feature = "test-support"))]
const ARGV_CONTRACT_REVISION: &str = "constrained-snapshot-argv-v1";
const POLICY_REVISION: &str = "v0.20.0-m6-constrained-policy-v1";

#[doc(hidden)]
pub fn constrained_process_tool_spec_for_test() -> ToolSpec {
    ToolSpec {
        name: TOOL_NAME.to_owned(),
        description: "M6 closed constrained snapshot test fixture".to_owned(),
        execution_mode: ToolExecutionMode::Native,
        backend: ToolBackend::LocalPluginExecutable,
        risk_class: Some(zen_agent_domain::ToolRiskClass::ExecuteProcess),
        input_schema: ToolInputSchema::object(vec![
            ("descriptor_id".to_owned(), "string".to_owned()),
            ("case_id".to_owned(), "string".to_owned()),
        ]),
        is_high_frequency: false,
        category: ToolCategory::Shell,
        scope: ToolScope::CliRpcOnly,
        permission_level: ToolPermissionLevel::Execute,
        toolset: "m6_alpha_test_host".to_owned(),
        required_sandbox_capabilities: vec![
            "filesystem_read".to_owned(),
            "local_process".to_owned(),
        ],
        requires_approval_hint: true,
        max_result_bytes: Some(65_536),
        default_compaction_rule: "bounded_process_output".to_owned(),
        concurrency_safe: false,
        source: ToolSource::StaticBuiltin,
        availability: ToolAvailability::Available,
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone)]
pub struct ConstrainedProcessDescriptorRegistration {
    pub descriptor_file: PathBuf,
    pub authorization_root: PathBuf,
    pub source_root: PathBuf,
    pub bundle_root: PathBuf,
    pub expected_executable_sha256: SecurityDigest,
    pub image_platform: String,
}

#[derive(Debug, Clone)]
pub struct ConstrainedProcessBuildContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub origin: ExecutionOrigin,
    pub attestation: SandboxAttestation,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct PreparedConstrainedProcess {
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
    pub reusable_candidate: GrantScope,
    pub reusable_coverage: GrantCoverageRequest,
}

#[derive(Debug, Clone)]
pub struct ConstrainedProcessDescriptor {
    descriptor_id: String,
    executable: ResourceBinding,
    authorization_root: ResourceBinding,
    source_root: ResourceBinding,
    scratch_root: ResourceBinding,
    output_root: ResourceBinding,
    descriptor_digest: SecurityDigest,
    process_contract_digest: SecurityDigest,
    allowed_case_ids: BTreeSet<String>,
    entry: String,
    resources: ResourceLimits,
    authorization_root_path: PathBuf,
    source_root_path: PathBuf,
    executable_path: PathBuf,
    executable_digest: SecurityDigest,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DescriptorFile {
    schema_revision: String,
    descriptor_id: String,
    tool_name: String,
    operation: String,
    argv_contract_revision: String,
    entry: String,
    allowed_case_ids: Vec<String>,
    max_input_bytes: u64,
    max_output_bytes: u64,
    network: String,
    environment: String,
    brokered_writeback: bool,
    shipped_by_default: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConstrainedInput {
    descriptor_id: String,
    case_id: String,
}

impl ConstrainedProcessDescriptor {
    #[cfg(any(test, feature = "test-support"))]
    pub fn register(input: ConstrainedProcessDescriptorRegistration) -> Result<Self> {
        let bytes = std::fs::read(&input.descriptor_file).context("read constrained descriptor")?;
        ensure!(bytes.len() <= 16 * 1024, "constrained descriptor too large");
        let file: DescriptorFile = serde_json::from_slice(&bytes)?;
        ensure!(
            file.schema_revision == DESCRIPTOR_SCHEMA,
            "descriptor schema mismatch"
        );
        ensure!(file.tool_name == TOOL_NAME, "descriptor tool mismatch");
        ensure!(file.operation == OPERATION, "descriptor operation mismatch");
        ensure!(
            file.argv_contract_revision == ARGV_CONTRACT_REVISION,
            "descriptor argv contract mismatch"
        );
        ensure!(file.network == "none", "descriptor network must be none");
        ensure!(
            file.environment == "empty",
            "descriptor environment must be empty"
        );
        ensure!(
            file.brokered_writeback,
            "descriptor requires brokered writeback"
        );
        ensure!(
            !file.shipped_by_default,
            "test descriptor cannot ship by default"
        );
        validate_token("descriptor id", &file.descriptor_id, 128)?;
        validate_relative_file_name(&file.entry)?;
        ensure!(
            file.allowed_case_ids == ["emit-alpha", "emit-beta"],
            "descriptor case set mismatch"
        );
        ensure!(
            file.max_input_bytes == 1_048_576,
            "descriptor input ceiling mismatch"
        );
        ensure!(
            file.max_output_bytes == 65_536,
            "descriptor output ceiling mismatch"
        );

        let authorization_root_path = canonical_plain_directory(&input.authorization_root)?;
        let source_root_path = canonical_plain_directory(&input.source_root)?;
        let bundle_root = canonical_plain_directory(&input.bundle_root)?;
        ensure!(
            source_root_path.starts_with(&authorization_root_path),
            "source escapes authorization root"
        );
        ensure!(
            bundle_root.starts_with(&authorization_root_path),
            "bundle escapes authorization root"
        );
        let executable_path = bundle_root.join(&file.entry);
        ensure!(
            plain_regular_file(&executable_path)?,
            "descriptor executable is not a plain file"
        );
        let executable_bytes = std::fs::read(&executable_path)?;
        let executable_digest = digest_bytes(&executable_bytes)?;
        ensure!(
            executable_digest == input.expected_executable_sha256,
            "descriptor executable digest mismatch"
        );
        zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
            &bundle_root,
            &input.image_platform,
        )
        .map_err(|_| anyhow::anyhow!("descriptor workload bundle ABI mismatch"))?;

        let scratch_path = authorization_root_path.join("scratch");
        let output_path = authorization_root_path.join("output");
        ensure!(
            scratch_path.is_dir() && output_path.is_dir(),
            "bounded roots missing"
        );
        let authorization_root = snapshot_binding(
            &authorization_root_path,
            directory_digest(&authorization_root_path)?,
        )?;
        let source_root =
            snapshot_binding(&source_root_path, directory_digest(&source_root_path)?)?;
        let scratch_root = snapshot_binding(&scratch_path, directory_digest(&scratch_path)?)?;
        let output_root = snapshot_binding(&output_path, directory_digest(&output_path)?)?;
        let executable = snapshot_binding(&executable_path, executable_digest.clone())?;
        let descriptor_digest = digest_join(&[
            DESCRIPTOR_SCHEMA,
            &file.descriptor_id,
            TOOL_NAME,
            ARGV_CONTRACT_REVISION,
            executable_digest.as_str(),
        ])?;
        let process_contract_digest = digest_join(&[
            "zen-agent/constrained-snapshot-argv/v1",
            ARGV_CONTRACT_REVISION,
            "emit-alpha",
            "emit-beta",
        ])?;
        let resources = ResourceLimits::new(
            1_000,
            64 * 1024 * 1024,
            8,
            1024 * 1024,
            1024 * 1024,
            1024 * 1024,
            1024 * 1024,
            15_000,
            file.max_input_bytes,
            file.max_output_bytes,
        )?;
        Ok(Self {
            descriptor_id: file.descriptor_id,
            executable,
            authorization_root,
            source_root,
            scratch_root,
            output_root,
            descriptor_digest,
            process_contract_digest,
            allowed_case_ids: file.allowed_case_ids.into_iter().collect(),
            entry: file.entry,
            resources,
            authorization_root_path,
            source_root_path,
            executable_path,
            executable_digest,
        })
    }

    pub fn tool_name(&self) -> &'static str {
        TOOL_NAME
    }

    pub fn build(
        &self,
        input_json: &str,
        context: ConstrainedProcessBuildContext,
    ) -> Result<PreparedConstrainedProcess> {
        self.revalidate_registered_content()?;
        ensure!(input_json.len() <= 256, "constrained input exceeds ceiling");
        let input: ConstrainedInput = serde_json::from_str(input_json)?;
        ensure!(
            input.descriptor_id == self.descriptor_id,
            "descriptor id mismatch"
        );
        ensure!(
            self.allowed_case_ids.contains(&input.case_id),
            "unknown constrained case"
        );
        ensure!(
            context.attestation.backend() == BackendKind::Docker,
            "Docker attestation required"
        );
        ensure!(
            !matches!(
                context.origin,
                ExecutionOrigin::RemoteHttp | ExecutionOrigin::RemoteSse
            ),
            "remote egress origin is not a local process route"
        );

        let mounts = self.mounts()?;
        let argv = vec![
            format!("/.zen-bundle/{}", self.entry),
            "constrained-snapshot".to_owned(),
            input.case_id.clone(),
        ];
        let exec =
            SandboxExecRequest::new(argv.clone(), Vec::new(), self.resources.max_output_bytes())?;
        let normalized_action_digest = digest_join(&[
            "zen-agent/constrained-snapshot-action/v1",
            &self.descriptor_id,
            &input.case_id,
        ])?;
        let risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
        let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::new(),
            schema_revision: 1,
            policy_revision: POLICY_REVISION.to_owned(),
            workspace_id: context.workspace_id.clone(),
            session_id: context.session_id.clone(),
            task_id: context.task_id,
            origin: context.origin,
            tool_name: TOOL_NAME.to_owned(),
            tool_descriptor_digest: self.descriptor_digest.clone(),
            backend: BackendKind::Docker,
            backend_version: context.attestation.backend_version().to_owned(),
            backend_attestation_digest: context.attestation.attestation_digest().clone(),
            authorization_root: self.authorization_root.clone(),
            working_directory: self.source_root.clone(),
            executable: self.executable.clone(),
            inputs: Vec::new(),
            request_identity: SandboxRequestIdentity::from_normalized(
                &argv,
                digest_bytes(&[])?,
                0,
            )?,
            mounts: mounts.clone(),
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            environment_values: BTreeMap::new(),
            resources: self.resources.clone(),
            process: ProcessPolicy {
                operation: ProcessOperationKind::ConstrainedSnapshotTest,
                mode: ExecutionMode::OneShot,
                allow_children: false,
                kill_process_tree: true,
            },
            process_session_ttl_seconds: None,
            normalized_action_digest,
            risk: RiskAssessment::new(risk_classes.clone(), ["sandbox.constrained_snapshot_test"])?,
            approval_mode: ApprovalMode::Approve,
            legal_approval_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
            required_controls: context.attestation.supported_controls().clone(),
        })?);
        context.attestation.verify_plan(&plan)?;
        let expires_at = context.now
            + Duration::seconds(
                context
                    .ttl_policy
                    .max_grant_ttl_seconds(ApprovalScope::Session)
                    .context("session TTL missing")? as i64,
            );
        let reusable_candidate = GrantScope::new(
            GrantScopeInput {
                schema_revision: 1,
                policy_revision: POLICY_REVISION.to_owned(),
                scope: ApprovalScope::Session,
                session_id: Some(context.session_id.clone()),
                workspace_id: context.workspace_id.clone(),
                allowed_tool_family: TOOL_NAME.to_owned(),
                allowed_tool_family_digest: self.descriptor_digest.clone(),
                process_operation: Some(ProcessOperationKind::ConstrainedSnapshotTest),
                process_executable: Some(self.executable.clone()),
                process_contract_digest: Some(self.process_contract_digest.clone()),
                allowed_risk_classes: risk_classes.clone(),
                approval_ceiling: ApprovalMode::Approve,
                backend: BackendKind::Docker,
                backend_trust_revision: context
                    .attestation
                    .attestation_digest()
                    .as_str()
                    .to_owned(),
                authorization_root: self.authorization_root.clone(),
                mount_ceiling: mounts.clone(),
                network_ceiling: NetworkMode::None,
                environment_ceiling: EnvironmentPolicy::empty(),
                resource_ceiling: self.resources.clone(),
                brokered_writeback: true,
                normalized_action_digest: None,
                expires_at,
            },
            context.now,
            &context.ttl_policy,
        )?;
        let reusable_coverage = GrantCoverageRequest {
            presented_grant_scope_digest: reusable_candidate.grant_scope_digest().clone(),
            schema_revision: 1,
            policy_revision: POLICY_REVISION.to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some(context.session_id),
            workspace_id: context.workspace_id,
            allowed_tool_family: TOOL_NAME.to_owned(),
            allowed_tool_family_digest: self.descriptor_digest.clone(),
            process_operation: Some(ProcessOperationKind::ConstrainedSnapshotTest),
            process_executable: Some(self.executable.clone()),
            process_contract_digest: Some(self.process_contract_digest.clone()),
            risk_classes,
            resolved_decision: ApprovalMode::Approve,
            backend: BackendKind::Docker,
            backend_trust_revision: context.attestation.attestation_digest().as_str().to_owned(),
            authorization_root: self.authorization_root.clone(),
            requested_mounts: mounts,
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            resources: self.resources.clone(),
            brokered_writeback: true,
            normalized_action_digest: None,
        };
        Ok(PreparedConstrainedProcess {
            plan,
            exec,
            reusable_candidate,
            reusable_coverage,
        })
    }

    pub(crate) fn revalidate_plan(&self, plan: &SandboxExecutionPlan) -> Result<()> {
        ensure!(plan.tool_name() == TOOL_NAME, "descriptor tool drift");
        ensure!(
            plan.tool_descriptor_digest() == &self.descriptor_digest,
            "descriptor identity drift"
        );
        ensure!(
            plan.executable() == &self.executable,
            "descriptor executable drift"
        );
        ensure!(
            plan.authorization_root() == &self.authorization_root,
            "descriptor snapshot drift"
        );
        ensure!(
            plan.working_directory() == &self.source_root,
            "descriptor working snapshot drift"
        );
        ensure!(
            plan.mounts() == self.mounts()?.as_slice(),
            "descriptor mount drift"
        );
        ensure!(
            plan.network() == NetworkMode::None,
            "descriptor network drift"
        );
        ensure!(
            plan.environment() == &EnvironmentPolicy::empty(),
            "descriptor environment drift"
        );
        ensure!(
            plan.resources() == &self.resources,
            "descriptor resource drift"
        );
        self.revalidate_registered_content()
    }

    fn revalidate_registered_content(&self) -> Result<()> {
        ensure!(
            plain_regular_file(&self.executable_path)?
                && digest_bytes(&std::fs::read(&self.executable_path)?)? == self.executable_digest,
            "descriptor executable content drift"
        );
        ensure!(
            directory_digest(&self.authorization_root_path)?
                == self
                    .authorization_root
                    .resource_identity()
                    .content_digest()
                    .context("snapshot digest missing")?
                    .clone(),
            "descriptor authorization snapshot drift"
        );
        ensure!(
            directory_digest(&self.source_root_path)?
                == self
                    .source_root
                    .resource_identity()
                    .content_digest()
                    .context("source snapshot digest missing")?
                    .clone(),
            "descriptor source snapshot drift"
        );
        Ok(())
    }

    fn mounts(&self) -> Result<Vec<MountRule>> {
        Ok(vec![
            MountRule::new(
                self.authorization_root.clone(),
                "/workspace",
                MountAccess::ReadOnly,
                None,
                None,
            )?,
            MountRule::new(
                self.scratch_root.clone(),
                "/scratch",
                MountAccess::ReadWrite,
                Some(self.resources.scratch_bytes()),
                Some(64),
            )?,
            MountRule::new(
                self.output_root.clone(),
                "/output",
                MountAccess::ReadWrite,
                Some(self.resources.output_root_bytes()),
                Some(64),
            )?,
        ])
    }
}

#[cfg(any(test, feature = "test-support"))]
fn validate_token(label: &str, value: &str, max: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("invalid {label}");
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn validate_relative_file_name(value: &str) -> Result<()> {
    validate_token("entry", value, 128)?;
    let path = Path::new(value);
    ensure!(
        path.components().count() == 1 && !path.is_absolute(),
        "entry must be one relative file name"
    );
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn canonical_plain_directory(path: &Path) -> Result<PathBuf> {
    let canonical = path.canonicalize()?;
    let metadata = std::fs::symlink_metadata(&canonical)?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "not a plain directory"
    );
    Ok(canonical)
}

fn plain_regular_file(path: &Path) -> Result<bool> {
    let metadata = std::fs::symlink_metadata(path)?;
    Ok(metadata.is_file() && !metadata.file_type().is_symlink())
}

#[cfg(any(test, feature = "test-support"))]
fn snapshot_binding(path: &Path, digest: SecurityDigest) -> Result<ResourceBinding> {
    ResourceBinding::new(
        path.to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap_or(&path.to_string_lossy())
            .replace('\\', "/"),
        ResourceIdentity::snapshot(digest)?,
    )
}

fn digest_bytes(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
}

fn digest_join(parts: &[&str]) -> Result<SecurityDigest> {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/m6-constrained-descriptor/v1\0");
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn directory_digest(root: &Path) -> Result<SecurityDigest> {
    let mut records = Vec::new();
    let mut seen = HashSet::new();
    collect_directory_records(root, root, &mut records, &mut seen)?;
    records.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent-docker-snapshot-v1\0");
    for (kind, relative, bytes) in records {
        hasher.update([kind]);
        hasher.update(b"\0");
        hasher.update(relative.replace('\\', "/").as_bytes());
        hasher.update(b"\0");
        if kind == b'f' {
            hasher.update((bytes.len() as u64).to_be_bytes());
            hasher.update(Sha256::digest(&bytes));
        }
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn collect_directory_records(
    root: &Path,
    directory: &Path,
    records: &mut Vec<(u8, String, Vec<u8>)>,
    seen: &mut HashSet<PathBuf>,
) -> Result<()> {
    let canonical = directory.canonicalize()?;
    ensure!(seen.insert(canonical), "directory cycle");
    let mut entries = std::fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "descriptor snapshot contains symlink"
        );
        let relative = path.strip_prefix(root)?.to_string_lossy().into_owned();
        if metadata.is_dir() {
            records.push((b'd', relative, Vec::new()));
            collect_directory_records(root, &path, records, seen)?;
        } else if metadata.is_file() {
            records.push((b'f', relative, std::fs::read(path)?));
        } else {
            bail!("descriptor snapshot contains non-regular entry");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{BackendGeneration, CapabilitySet, GrantCoverage, SandboxControl};

    #[test]
    fn closed_descriptor_reuses_only_the_same_session_envelope() -> Result<()> {
        let fixture = DescriptorFixture::new()?;
        let descriptor = fixture.register()?;
        let now = OffsetDateTime::now_utc();
        let first = descriptor.build(
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha"}"#,
            context(now),
        )?;
        let second = descriptor.build(
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-beta"}"#,
            context(now),
        )?;

        assert_ne!(
            first.plan.execution_plan_digest(),
            second.plan.execution_plan_digest()
        );
        assert_eq!(
            first.reusable_candidate.grant_scope_digest(),
            second.reusable_candidate.grant_scope_digest()
        );
        assert_eq!(
            first
                .reusable_candidate
                .covers(&second.reusable_coverage, now, false),
            GrantCoverage::Covered
        );
        assert_eq!(
            first.plan.process().operation,
            zen_agent_domain::ProcessOperationKind::ConstrainedSnapshotTest
        );
        assert_eq!(first.plan.network(), NetworkMode::None);
        assert!(first.plan.environment().variable_names().is_empty());
        assert!(first.plan.environment().secret_references().is_empty());
        assert!(first
            .plan
            .mounts()
            .iter()
            .any(|mount| mount.target() == "/scratch" && mount.max_bytes().is_some()));
        assert!(first
            .plan
            .mounts()
            .iter()
            .any(|mount| mount.target() == "/output" && mount.max_files().is_some()));
        Ok(())
    }

    #[test]
    fn descriptor_rejects_open_ended_or_drifted_inputs() -> Result<()> {
        let fixture = DescriptorFixture::new()?;
        let descriptor = fixture.register()?;
        let now = OffsetDateTime::now_utc();
        for rejected in [
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"unknown"}"#,
            r#"{"descriptor_id":"other","case_id":"emit-alpha"}"#,
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha","argv":["sh"]}"#,
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha","command":"echo"}"#,
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha","executable":"/bin/sh"}"#,
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha","environment":{"TOKEN":"x"}}"#,
        ] {
            assert!(
                descriptor.build(rejected, context(now)).is_err(),
                "{rejected}"
            );
        }

        let prepared = descriptor.build(
            r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha"}"#,
            context(now),
        )?;
        let grant = &prepared.reusable_candidate;
        let mut drift = prepared.reusable_coverage.clone();
        drift.policy_revision.push_str("-drift");
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.workspace_id.push_str("-drift");
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.backend = BackendKind::LinuxNative;
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.network = NetworkMode::None;
        drift.environment = EnvironmentPolicy::new(["TOKEN".to_owned()], Vec::<String>::new())?;
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.resources = ResourceLimits::bounded_defaults();
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.backend_trust_revision.push_str("-drift");
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.process_executable = None;
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.process_contract_digest =
            Some(SecurityDigest::parse(format!("sha256:{}", "4".repeat(64)))?);
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.authorization_root = drift.process_executable.clone().unwrap();
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.requested_mounts.pop();
        assert_eq!(grant.covers(&drift, now, false), GrantCoverage::Covered);
        let mut drift = prepared.reusable_coverage.clone();
        drift.requested_mounts.push(MountRule::new(
            drift.authorization_root.clone(),
            "/forbidden",
            MountAccess::ReadOnly,
            None,
            None,
        )?);
        assert_ne!(grant.covers(&drift, now, false), GrantCoverage::Covered);

        let wrong_hash =
            ConstrainedProcessDescriptor::register(ConstrainedProcessDescriptorRegistration {
                descriptor_file: fixture.descriptor.clone(),
                authorization_root: fixture.root.clone(),
                source_root: fixture.source.clone(),
                bundle_root: fixture.bundle.clone(),
                expected_executable_sha256: SecurityDigest::parse(format!(
                    "sha256:{}",
                    "5".repeat(64)
                ))?,
                image_platform: "linux/amd64".to_owned(),
            });
        assert!(wrong_hash.is_err());
        Ok(())
    }

    #[test]
    fn descriptor_rechecks_registered_content_before_each_execution() -> Result<()> {
        let source_fixture = DescriptorFixture::new()?;
        let source_descriptor = source_fixture.register()?;
        std::fs::write(source_fixture.source.join("input.txt"), b"drifted-source")?;
        assert!(source_descriptor
            .build(
                r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha"}"#,
                context(OffsetDateTime::now_utc()),
            )
            .is_err());

        let executable_fixture = DescriptorFixture::new()?;
        let executable_descriptor = executable_fixture.register()?;
        std::fs::write(
            executable_fixture.bundle.join("tool"),
            b"drifted executable",
        )?;
        assert!(executable_descriptor
            .build(
                r#"{"descriptor_id":"m6-alpha-count-v1","case_id":"emit-alpha"}"#,
                context(OffsetDateTime::now_utc()),
            )
            .is_err());
        Ok(())
    }

    struct DescriptorFixture {
        _directory: tempfile::TempDir,
        root: PathBuf,
        source: PathBuf,
        bundle: PathBuf,
        descriptor: PathBuf,
        executable_digest: SecurityDigest,
    }

    impl DescriptorFixture {
        fn new() -> Result<Self> {
            let directory = tempfile::tempdir()?;
            let root = directory.path().join("snapshot");
            let source = root.join("source");
            let bundle = root.join("bundle");
            std::fs::create_dir_all(&source)?;
            std::fs::create_dir_all(&bundle)?;
            std::fs::create_dir_all(root.join("scratch"))?;
            std::fs::create_dir_all(root.join("output"))?;
            std::fs::write(source.join("input.txt"), b"retained-source")?;
            let executable = elf();
            let executable_digest = digest_bytes(&executable)?;
            std::fs::write(bundle.join("tool"), &executable)?;
            std::fs::write(
                bundle.join("manifest.json"),
                serde_json::to_vec(&serde_json::json!({
                    "schema_revision": "v0.20.0-workload-bundle-v1",
                    "platform": "linux",
                    "entry": "tool",
                    "entry_sha256": executable_digest.as_str(),
                    "interpreter": null,
                    "dependencies": []
                }))?,
            )?;
            let descriptor = directory.path().join("descriptor.json");
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../scripts/fixtures/v0200-m6-constrained-test/descriptor.json"),
                &descriptor,
            )?;
            Ok(Self {
                _directory: directory,
                root,
                source,
                bundle,
                descriptor,
                executable_digest,
            })
        }

        fn register(&self) -> Result<ConstrainedProcessDescriptor> {
            ConstrainedProcessDescriptor::register(ConstrainedProcessDescriptorRegistration {
                descriptor_file: self.descriptor.clone(),
                authorization_root: self.root.clone(),
                source_root: self.source.clone(),
                bundle_root: self.bundle.clone(),
                expected_executable_sha256: self.executable_digest.clone(),
                image_platform: "linux/amd64".to_owned(),
            })
        }
    }

    fn context(now: OffsetDateTime) -> ConstrainedProcessBuildContext {
        ConstrainedProcessBuildContext {
            workspace_id: "workspace-1".to_owned(),
            session_id: "550e8400-e29b-41d4-a716-446655440002".to_owned(),
            task_id: "550e8400-e29b-41d4-a716-446655440003".to_owned(),
            origin: ExecutionOrigin::LocalInteractive,
            attestation: SandboxAttestation::new(
                BackendKind::Docker,
                "docker-test-v1".to_owned(),
                controls(),
                Some(SecurityDigest::parse(format!("sha256:{}", "9".repeat(64))).unwrap()),
                BackendGeneration::new(1).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            ttl_policy: ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
            now,
        }
    }

    fn controls() -> CapabilitySet {
        CapabilitySet::new([
            SandboxControl::FilesystemPolicy,
            SandboxControl::NetworkIsolation,
            SandboxControl::EnvironmentAllowlist,
            SandboxControl::SuspendedStart,
            SandboxControl::ProcessTreeContainment,
            SandboxControl::CpuLimit,
            SandboxControl::MemoryLimit,
            SandboxControl::PidsLimit,
            SandboxControl::DiskLimit,
            SandboxControl::WritableLayerLimit,
            SandboxControl::ScratchLimit,
            SandboxControl::WallClockLimit,
            SandboxControl::InputLimit,
            SandboxControl::OutputLimit,
            SandboxControl::ResourceIdentity,
            SandboxControl::ReadOnlyRoot,
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ])
    }

    fn elf() -> Vec<u8> {
        let mut bytes = vec![0_u8; 120];
        let size = bytes.len() as u64;
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&62_u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
        bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
        bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
        bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
        bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
        bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        bytes[96..104].copy_from_slice(&size.to_le_bytes());
        bytes[104..112].copy_from_slice(&size.to_le_bytes());
        bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
        bytes
    }
}
