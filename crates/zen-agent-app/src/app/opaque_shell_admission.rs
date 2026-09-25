//! Once-only opaque shell admission for `native.shell.run`.
//!
//! The plan is a fresh Docker one-shot. It does not carry a reusable grant,
//! so a constrained-snapshot session grant cannot cover a later shell call.

use std::{collections::BTreeSet, path::Path, sync::Arc};

use anyhow::{ensure, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendKind, EnvironmentPolicy, ExecutionIdentity, ExecutionMode,
    ExecutionOrigin, MountAccess, MountRule, NetworkMode, ProcessOperationKind, ProcessPolicy,
    ResourceBinding, ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass,
    SandboxAttestation, SandboxExecRequest, SandboxExecutionPlan, SandboxExecutionPlanInput,
    SandboxRequestIdentity, SecurityDigest,
};

const TOOL_NAME: &str = "native.shell.run";
const POLICY_REVISION: &str = "v0.20.0-opaque-shell-once-v1";
const COMMAND_LIMIT: usize = 4096;

pub(crate) struct OpaqueShellBuildContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub authorization_root: std::path::PathBuf,
    pub origin: ExecutionOrigin,
    pub attestation: SandboxAttestation,
}

pub(crate) struct PreparedOpaqueShell {
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
}

pub(crate) fn prepare_opaque_shell(
    input_json: &str,
    context: OpaqueShellBuildContext,
) -> Result<PreparedOpaqueShell> {
    ensure!(
        context.attestation.backend() == BackendKind::Docker,
        "opaque_shell.docker_required"
    );
    let command = parse_command(input_json)?;
    let display = workspace_display(&context.authorization_root)?;
    let workspace_digest = digest_text("zen-agent/opaque-shell-workspace/v1", &display)?;
    let executable_digest = digest_text("zen-agent/opaque-shell-executable/v1", "/bin/sh")?;
    let action_digest = digest_text("zen-agent/opaque-shell-action/v1", &command)?;
    let tool_digest = digest_text("zen-agent/opaque-shell-tool/v1", TOOL_NAME)?;
    let workspace = ResourceBinding::new(display, ResourceIdentity::snapshot(workspace_digest)?)?;
    let executable =
        ResourceBinding::new("/bin/sh", ResourceIdentity::snapshot(executable_digest)?)?;
    let argv = vec!["/bin/sh".to_owned(), "-c".to_owned(), command];
    let resources = ResourceLimits::bounded_defaults();
    let exec = SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes())?;
    let request_identity = SandboxRequestIdentity::from_normalized(&argv, digest_bytes(&[])?, 0)?;
    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: POLICY_REVISION.to_owned(),
        workspace_id: context.workspace_id,
        session_id: context.session_id,
        task_id: context.task_id,
        origin: context.origin,
        tool_name: TOOL_NAME.to_owned(),
        tool_descriptor_digest: tool_digest,
        backend: BackendKind::Docker,
        backend_version: context.attestation.backend_version().to_owned(),
        backend_attestation_digest: context.attestation.attestation_digest().clone(),
        authorization_root: workspace.clone(),
        working_directory: workspace.clone(),
        executable,
        inputs: Vec::new(),
        request_identity,
        mounts: vec![MountRule::new(
            workspace,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )?],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: action_digest,
        risk: RiskAssessment::new(
            [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
            ["sandbox.opaque_shell"],
        )?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: context.attestation.supported_controls().clone(),
    })?);
    context.attestation.verify_plan(&plan)?;
    Ok(PreparedOpaqueShell { plan, exec })
}

fn parse_command(input_json: &str) -> Result<String> {
    let input: OpaqueShellInput = serde_json::from_str(input_json)?;
    ensure!(
        !input.command.is_empty()
            && input.command.len() <= COMMAND_LIMIT
            && !input.command.chars().any(char::is_control),
        "opaque_shell.command_required"
    );
    Ok(input.command)
}

fn workspace_display(path: &Path) -> Result<String> {
    let text = path.to_string_lossy();
    let stripped = text
        .strip_prefix(r"\\?\")
        .unwrap_or(text.as_ref())
        .replace('\\', "/");
    let mut display = stripped;
    if display.len() >= 2 && display.as_bytes()[1] == b':' {
        display.replace_range(0..1, &display[0..1].to_ascii_uppercase());
    }
    if display.len() > 1 && display.ends_with('/') {
        display.pop();
    }
    ensure!(!display.is_empty(), "opaque_shell.workspace_required");
    Ok(display)
}

fn digest_text(domain: &str, value: &str) -> Result<SecurityDigest> {
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    hasher.update([0]);
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value.as_bytes());
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn digest_bytes(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpaqueShellInput {
    command: String,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use zen_agent_domain::{BackendGeneration, CapabilitySet, SandboxControl};

    #[test]
    fn opaque_shell_plan_is_once_only_and_command_bound() {
        let prepared = prepare_opaque_shell(
            r#"{"command":"echo hello"}"#,
            context(ExecutionOrigin::LocalInteractive),
        )
        .expect("opaque shell plan");
        let plan = prepared.plan.as_ref();
        assert_eq!(plan.tool_name(), TOOL_NAME);
        assert_eq!(plan.process().operation, ProcessOperationKind::OpaqueShell);
        assert_eq!(plan.process().mode, ExecutionMode::OneShot);
        assert_eq!(plan.approval_mode(), ApprovalMode::ApproveOnce);
        assert_eq!(
            plan.legal_approval_scopes(),
            &BTreeSet::from([ApprovalScope::Once])
        );
        assert!(plan.risk().classes().contains(&RiskClass::WorkspaceWrite));
        assert_eq!(
            prepared.exec.argv(),
            [
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "echo hello".to_owned()
            ]
        );
        assert_eq!(plan.authorization_root().display_path(), expected_display());
        let other = prepare_opaque_shell(
            r#"{"command":"echo other"}"#,
            context(ExecutionOrigin::LocalInteractive),
        )
        .expect("second command");
        assert_ne!(
            plan.normalized_action_digest(),
            other.plan.normalized_action_digest()
        );
        match prepare_opaque_shell(
            r#"{"command":""}"#,
            context(ExecutionOrigin::LocalInteractive),
        ) {
            Err(error) => assert!(error.to_string().contains("opaque_shell.command_required")),
            Ok(_) => panic!("empty command"),
        }
        assert!(prepare_opaque_shell(
            r#"{"command":"echo hello","extra":1}"#,
            context(ExecutionOrigin::LocalInteractive),
        )
        .is_err());
        assert!(prepare_opaque_shell(
            r#"{"command":"echo hello"}"#,
            context(ExecutionOrigin::RemoteHttp),
        )
        .is_err());
    }

    fn context(origin: ExecutionOrigin) -> OpaqueShellBuildContext {
        OpaqueShellBuildContext {
            workspace_id: "workspace-1".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            authorization_root: authorization_root(),
            origin,
            attestation: docker_attestation(),
        }
    }

    fn authorization_root() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"\\?\E:\opaque-shell")
        } else {
            PathBuf::from("/opaque-shell")
        }
    }

    fn expected_display() -> &'static str {
        if cfg!(windows) {
            "E:/opaque-shell"
        } else {
            "/opaque-shell"
        }
    }

    fn docker_attestation() -> SandboxAttestation {
        SandboxAttestation::new(
            BackendKind::Docker,
            "docker-28.0.4".to_owned(),
            docker_controls(),
            None,
            BackendGeneration::new(1).expect("generation"),
            Vec::new(),
        )
        .expect("attestation")
    }

    fn docker_controls() -> CapabilitySet {
        CapabilitySet::new([
            SandboxControl::ReadOnlyRoot,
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
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ])
    }
}
