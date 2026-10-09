//! Bind a complete private query view to both the original source identity and
//! the immutable executable/grammar/image. Only trusted session facts enter.
use super::readonly_git_runtime::ReadonlyGitRuntime;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    copy_readonly_git_workload, prepare_readonly_git_snapshot, PreparedReadonlyGitSnapshot,
    ReadonlyGitPrivateDirectory, ReadonlyGitSnapshotLimits,
};
use zen_agent_domain::*;
use zen_agent_ports::ReadonlyGitRequest;

const POLICY: &str = "v0.22.0-readonly-git-policy-v1";
pub(crate) struct ReadonlyGitBuildContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub origin: ExecutionOrigin,
    pub attestation: SandboxAttestation,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
}
pub(crate) struct PreparedReadonlyGit {
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
    pub reusable_candidate: GrantScope,
    pub reusable_coverage: GrantCoverageRequest,
    pub query: ReadonlyGitQueryWire,
    // Drop the repository guard before its exact private parent directory.
    snapshot: Mutex<Option<PreparedReadonlyGitSnapshot>>,
    staging: Mutex<Option<ReadonlyGitPrivateDirectory>>,
    view_digest: SecurityDigest,
}
impl PreparedReadonlyGit {
    pub(crate) fn revalidate(
        &self,
        runtime: &ReadonlyGitRuntime,
        plan: &SandboxExecutionPlan,
        exec: &SandboxExecRequest,
    ) -> Result<()> {
        runtime.revalidate()?;
        self.snapshot
            .lock()
            .map_err(|_| anyhow::anyhow!("git.prepared_view.unavailable"))?
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("git.prepared_view.cleaned"))?
            .revalidate()?;
        ensure!(
            self.staging
                .lock()
                .map_err(|_| anyhow::anyhow!("git.prepared_view.unavailable"))?
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("git.prepared_view.cleaned"))?
                .digest()?
                == self.view_digest
                && plan.execution_plan_digest() == self.plan.execution_plan_digest()
                && plan.tool_descriptor_digest() == &runtime.descriptor_digest
                && exec == &self.exec,
            "git.resource_changed"
        );
        Ok(())
    }
    pub(crate) fn cleanup(&self) -> Result<()> {
        let mut failed = false;
        if let Some(snapshot) = self
            .snapshot
            .lock()
            .map_err(|_| anyhow::anyhow!("git.prepared_view.unavailable"))?
            .take()
        {
            failed |= snapshot.discard().is_err();
        }
        if let Some(staging) = self
            .staging
            .lock()
            .map_err(|_| anyhow::anyhow!("git.prepared_view.unavailable"))?
            .take()
        {
            failed |= staging.discard().is_err();
        }
        ensure!(!failed, "git.snapshot.cleanup_failed");
        Ok(())
    }
}
pub(crate) fn prepare_readonly_git(
    request: &ReadonlyGitRequest,
    runtime: &ReadonlyGitRuntime,
    context: ReadonlyGitBuildContext,
) -> Result<Arc<PreparedReadonlyGit>> {
    ensure!(
        request.workspace_root == context.authorization_root.to_string_lossy()
            && request.working_directory == context.working_directory.to_string_lossy(),
        "git.workspace.binding_mismatch"
    );
    ensure!(
        context.attestation.backend() == BackendKind::Docker
            && context.attestation.image_digest() == Some(&runtime.image_digest),
        "git.backend_unavailable"
    );
    ensure!(
        !matches!(
            context.origin,
            ExecutionOrigin::RemoteHttp | ExecutionOrigin::RemoteSse
        ),
        "git.origin.unsupported"
    );
    runtime.revalidate().context("git.prepare.workload")?;
    let query = ReadonlyGitQueryWire {
        schema_revision: READONLY_GIT_QUERY_REVISION.into(),
        query_kind: request.query_kind,
        ref_name: request.ref_name.clone(),
        pathspecs: request.pathspecs.clone(),
        include_branch: request.include_branch,
        max_count: request.max_count,
        scope: request.scope,
        max_output_bytes: request.max_output_bytes,
    };
    query.validate()?;
    let stdin = serde_json::to_vec(&query)?;
    ensure!(stdin.len() <= 65_536, "git.query.budget_exceeded");
    let staging = ReadonlyGitPrivateDirectory::create(&runtime.staging_root)
        .context("git.prepare.staging")?;
    let snapshot = prepare_readonly_git_snapshot(
        &context.authorization_root,
        &context.working_directory,
        staging.root(),
        ReadonlyGitSnapshotLimits::default(),
    )
    .context("git.prepare.repository")?;
    let bundle = staging
        .create_directory("workload")
        .context("git.prepare.bundle_directory")?;
    ensure!(
        copy_readonly_git_workload(
            &runtime.registration.bundle_root,
            &bundle,
            &runtime.registration.expected_worker_sha256
        )? == runtime.manifest_digest,
        "git.workload.resource_changed"
    );
    zen_agent_sandbox_init::WorkloadBundleManifest::load_and_verify_linux_abi(
        &bundle,
        &runtime.image_platform,
    )
    .map_err(|_| anyhow::anyhow!("git.workload.unsupported_abi"))?;
    let source_bytes = serde_json::to_vec(&snapshot.source_binding_record())?;
    let source_path = staging
        .write_source_binding(&source_bytes)
        .context("git.prepare.source_record")?;
    let source_digest = digest(&source_bytes)?;
    let view_digest = staging.digest().context("git.prepare.view_digest")?;
    let authorization = binding(staging.root(), view_digest.clone())?;
    let working = binding(&snapshot.root, snapshot.digest.clone())?;
    let executable = binding(
        &bundle.join("zen-agent-git-query"),
        runtime.registration.expected_worker_sha256.clone(),
    )?;
    let source_record = binding(&source_path, source_digest.clone())?;
    let mounts = vec![MountRule::new(
        working.clone(),
        "/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )?];
    let argv = vec![
        "/.zen-bundle/zen-agent-git-query".into(),
        "--protocol".into(),
        READONLY_GIT_QUERY_REVISION.into(),
    ];
    let resources = ResourceLimits::new(
        1000,
        512 * 1024 * 1024,
        32,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        10_000,
        65_536,
        512 * 1024,
    )?;
    let exec = SandboxExecRequest::new(argv.clone(), stdin.clone(), resources.max_output_bytes())?;
    let action = digest(&serde_json::to_vec(
        &serde_json::json!({"revision":POLICY,"query":query,"original_source":source_digest,"grammar":runtime.grammar_digest,"descriptor":runtime.descriptor_digest}),
    )?)?;
    let risks = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
    let tool_name = tool_name(query.query_kind).to_owned();
    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: POLICY.into(),
        workspace_id: context.workspace_id.clone(),
        session_id: context.session_id.clone(),
        task_id: context.task_id,
        origin: context.origin,
        tool_name: tool_name.clone(),
        tool_descriptor_digest: runtime.descriptor_digest.clone(),
        backend: BackendKind::Docker,
        backend_version: context.attestation.backend_version().into(),
        backend_attestation_digest: context.attestation.attestation_digest().clone(),
        authorization_root: authorization.clone(),
        working_directory: working,
        executable: executable.clone(),
        inputs: vec![source_record],
        request_identity: SandboxRequestIdentity::from_normalized(
            &argv,
            digest(&stdin)?,
            stdin.len() as u64,
        )?,
        mounts: mounts.clone(),
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources: resources.clone(),
        process: ProcessPolicy {
            operation: ProcessOperationKind::ReadonlyGitQuery,
            mode: ExecutionMode::OneShot,
            allow_children: false,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: action.clone(),
        risk: RiskAssessment::new(risks.clone(), ["sandbox.readonly_git_query"])?,
        approval_mode: ApprovalMode::Approve,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        required_controls: context.attestation.supported_controls().clone(),
    })?);
    context.attestation.verify_plan(&plan)?;
    let reusable_candidate = GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: POLICY.into(),
            scope: ApprovalScope::Session,
            session_id: Some(context.session_id.clone()),
            workspace_id: context.workspace_id.clone(),
            allowed_tool_family: tool_name.clone(),
            allowed_tool_family_digest: runtime.descriptor_digest.clone(),
            process_operation: Some(ProcessOperationKind::ReadonlyGitQuery),
            process_executable: Some(executable.clone()),
            process_contract_digest: Some(action.clone()),
            allowed_risk_classes: risks.clone(),
            approval_ceiling: ApprovalMode::Approve,
            backend: BackendKind::Docker,
            backend_trust_revision: context.attestation.attestation_digest().as_str().into(),
            authorization_root: authorization.clone(),
            mount_ceiling: mounts.clone(),
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::empty(),
            resource_ceiling: resources.clone(),
            brokered_writeback: false,
            // Session grants bind the fixed query/source contract through the
            // process contract and exact private resources. Their normalized
            // action field is reserved for ExactRule by the existing authority.
            normalized_action_digest: None,
            expires_at: context.now
                + Duration::seconds(
                    context
                        .ttl_policy
                        .max_grant_ttl_seconds(ApprovalScope::Session)
                        .ok_or_else(|| anyhow::anyhow!("git.ttl.missing"))?
                        as i64,
                ),
        },
        context.now,
        &context.ttl_policy,
    )?;
    let reusable_coverage = GrantCoverageRequest {
        presented_grant_scope_digest: reusable_candidate.grant_scope_digest().clone(),
        schema_revision: 1,
        policy_revision: POLICY.into(),
        scope: ApprovalScope::Session,
        session_id: Some(context.session_id),
        workspace_id: context.workspace_id,
        allowed_tool_family: tool_name,
        allowed_tool_family_digest: runtime.descriptor_digest.clone(),
        process_operation: Some(ProcessOperationKind::ReadonlyGitQuery),
        process_executable: Some(executable),
        process_contract_digest: Some(action),
        risk_classes: risks,
        resolved_decision: ApprovalMode::Approve,
        backend: BackendKind::Docker,
        backend_trust_revision: context.attestation.attestation_digest().as_str().into(),
        authorization_root: authorization,
        requested_mounts: mounts,
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources,
        brokered_writeback: false,
        normalized_action_digest: None,
    };
    Ok(Arc::new(PreparedReadonlyGit {
        plan,
        exec,
        reusable_candidate,
        reusable_coverage,
        query,
        snapshot: Mutex::new(Some(snapshot)),
        staging: Mutex::new(Some(staging)),
        view_digest,
    }))
}
pub(crate) fn is_git_tool(name: &str) -> bool {
    matches!(
        name,
        "native.git.status" | "native.git.log" | "native.git.diff" | "native.git.show"
    )
}
pub(crate) fn tool_name(kind: ReadonlyGitQueryKind) -> &'static str {
    match kind {
        ReadonlyGitQueryKind::Status => "native.git.status",
        ReadonlyGitQueryKind::Log => "native.git.log",
        ReadonlyGitQueryKind::Diff => "native.git.diff",
        ReadonlyGitQueryKind::Show => "native.git.show",
    }
}
pub(crate) fn digest(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
}
fn binding(path: &Path, digest: SecurityDigest) -> Result<ResourceBinding> {
    ResourceBinding::new(
        path.to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap_or(&path.to_string_lossy())
            .replace('\\', "/"),
        ResourceIdentity::snapshot(digest)?,
    )
}
