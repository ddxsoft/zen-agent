use super::{
    readonly_git_admission::*, readonly_git_runtime::*,
    sandbox_process_bridge::SandboxProcessBridge,
};
use crate::sandbox_execution::{
    tests::support::{
        one_shot_fixture_for_operation, RecordingApprovalAuthorityStore, ScriptedSandboxRuntime,
    },
    EffectAdmissionGate,
};
use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::ReadonlyGitRequest;

struct Fixture {
    runtime: ReadonlyGitRuntime,
    source: PathBuf,
    bundle: PathBuf,
    staging: PathBuf,
    attestation: SandboxAttestation,
    _root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        let bundle = root.path().join("bundle");
        let staging = root.path().join("private");
        for path in [&source, &bundle, &staging] {
            std::fs::create_dir(path)?;
        }
        protect(&staging);
        repository(&source)?;
        // Synthetic static ELF proves registration/ABI/budgets only. It is
        // never activated and is not product-query evidence.
        let mut elf = vec![0_u8; 2 * 1024 * 1024];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..18].copy_from_slice(&2_u16.to_le_bytes());
        elf[18..20].copy_from_slice(&62_u16.to_le_bytes());
        elf[20..24].copy_from_slice(&1_u32.to_le_bytes());
        elf[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        elf[32..40].copy_from_slice(&64_u64.to_le_bytes());
        elf[52..54].copy_from_slice(&64_u16.to_le_bytes());
        elf[54..56].copy_from_slice(&56_u16.to_le_bytes());
        elf[56..58].copy_from_slice(&1_u16.to_le_bytes());
        elf[64..68].copy_from_slice(&1_u32.to_le_bytes());
        elf[68..72].copy_from_slice(&5_u32.to_le_bytes());
        elf[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        let size = elf.len() as u64;
        elf[96..104].copy_from_slice(&size.to_le_bytes());
        elf[104..112].copy_from_slice(&size.to_le_bytes());
        elf[112..120].copy_from_slice(&4096_u64.to_le_bytes());
        let sha = digest(&elf)?;
        std::fs::write(bundle.join("zen-agent-git-query"), elf)?;
        std::fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec(
                &serde_json::json!({"schema_revision":"v0.20.0-workload-bundle-v1","platform":"linux","entry":"zen-agent-git-query","entry_sha256":sha,"interpreter":null,"dependencies":[]}),
            )?,
        )?;
        let reference = one_shot_fixture_for_operation(
            ProcessOperationKind::ReadonlyGitQuery,
            CancellationToken::new(),
        );
        let image = digest(b"fixed test image")?;
        let attestation = SandboxAttestation::new(
            BackendKind::Docker,
            "docker-fixture".into(),
            reference.request.plan.required_controls().clone(),
            Some(image.clone()),
            BackendGeneration::new(1)?,
            vec![],
        )?;
        let store = RecordingApprovalAuthorityStore::new(vec![], vec![], vec![], vec![]);
        let backend = ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![])
            .with_health(BackendHealth::Ready(attestation.clone()));
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = Arc::new(SandboxProcessBridge::new(store, backend, gate));
        let runtime = ReadonlyGitRuntime::register(
            ReadonlyGitWorkloadRegistration {
                bundle_root: bundle.clone(),
                expected_worker_sha256: sha,
            },
            staging.clone(),
            "linux/amd64".into(),
            image,
            bridge,
        )?;
        Ok(Self {
            runtime,
            source,
            bundle,
            staging,
            attestation,
            _root: root,
        })
    }
    fn context(&self, source: &Path) -> ReadonlyGitBuildContext {
        ReadonlyGitBuildContext {
            workspace_id: "workspace-test".into(),
            session_id: "00000000-0000-0000-0000-000000000111".into(),
            task_id: "00000000-0000-0000-0000-000000000222".into(),
            authorization_root: source.into(),
            working_directory: source.into(),
            origin: ExecutionOrigin::LocalInteractive,
            attestation: self.attestation.clone(),
            ttl_policy: ApprovalTtlPolicy::new(300, 3600, 3600).unwrap(),
            now: OffsetDateTime::now_utc(),
        }
    }
    fn request(&self, source: &Path) -> ReadonlyGitRequest {
        ReadonlyGitRequest {
            workspace_root: source.to_string_lossy().into(),
            working_directory: source.to_string_lossy().into(),
            query_kind: ReadonlyGitQueryKind::Status,
            ref_name: None,
            pathspecs: vec![],
            include_branch: true,
            max_count: 20,
            scope: ReadonlyGitDiffScope::WorkingTree,
            max_output_bytes: 65536,
        }
    }
    fn prepare(&self) -> Result<Arc<PreparedReadonlyGit>> {
        prepare_readonly_git(
            &self.request(&self.source),
            &self.runtime,
            self.context(&self.source),
        )
    }
    fn staging_entries(&self) -> usize {
        std::fs::read_dir(&self.staging).unwrap().count()
    }
}
fn repository(root: &Path) -> Result<()> {
    std::fs::create_dir_all(root.join(".git/refs/heads"))?;
    std::fs::create_dir_all(root.join(".git/objects"))?;
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n")?;
    std::fs::write(
        root.join(".git/config"),
        "[core]\nrepositoryformatversion=0\nfilemode=false\nbare=false\n",
    )?;
    std::fs::write(root.join("notes.txt"), "source\n")?;
    std::fs::write(root.join(".env"), "SYNTHETIC_SOURCE_SECRET\n")?;
    Ok(())
}

#[test]
fn readonly_git_admission_binds_source_and_fixed_limits_and_seals_beyond_stdin() -> Result<()> {
    let f = Fixture::new()?;
    let prepared = f.prepare()?;
    let plan = &prepared.plan;
    assert_eq!(
        plan.process().operation,
        ProcessOperationKind::ReadonlyGitQuery
    );
    assert_eq!(plan.process().mode, ExecutionMode::OneShot);
    assert_eq!(plan.network(), NetworkMode::None);
    assert!(!plan.process().allow_children);
    assert_eq!(plan.resources().wall_clock_ms(), 10_000);
    assert_eq!(plan.resources().max_input_bytes(), 65_536);
    assert_eq!(plan.resources().max_output_bytes(), 512 * 1024);
    assert_eq!(plan.inputs().len(), 1);
    let source: serde_json::Value =
        serde_json::from_slice(&std::fs::read(plan.inputs()[0].display_path())?)?;
    assert_eq!(
        source["authorization_root"],
        serde_json::to_value(&f.source)?
    );
    assert!(
        source.get("source_repository_identity").is_some()
            && source.get("source_version").is_some()
    );
    assert!(!Path::new(plan.working_directory().display_path())
        .join(".env")
        .exists());
    prepared.revalidate(&f.runtime, plan, &prepared.exec)?;
    let policy = zen_agent_adapters::inspect_docker_service_root_policy(&f.staging)?;
    let store = zen_agent_adapters::DockerSnapshotStore::new(policy, 10_000)?;
    let approved: Vec<_> = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect();
    // The production prepare path uses the same operation-specific ceiling.
    assert!(store
        .seal_plan_bindings(
            &ExecutionIdentity::new(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes()
        )
        .is_err());
    let sealed = store.seal_plan_bindings(
        plan.execution_id(),
        plan.authorization_root(),
        &approved,
        zen_agent_adapters::READONLY_GIT_EXECUTION_VIEW_BYTES,
    )?;
    sealed.revalidate()?;
    prepared.cleanup()?;
    Ok(())
}

#[test]
fn readonly_git_grants_cannot_cross_workspace_or_source_version() -> Result<()> {
    let f = Fixture::new()?;
    let first = f.prepare()?;
    let other = f._root.path().join("other-source");
    std::fs::create_dir(&other)?;
    repository(&other)?;
    let second = prepare_readonly_git(&f.request(&other), &f.runtime, f.context(&other))?;
    assert_ne!(
        first.plan.normalized_action_digest(),
        second.plan.normalized_action_digest()
    );
    let mut coverage = second.reusable_coverage.clone();
    coverage.presented_grant_scope_digest = first.reusable_candidate.grant_scope_digest().clone();
    assert_ne!(
        first
            .reusable_candidate
            .covers(&coverage, OffsetDateTime::now_utc(), false),
        GrantCoverage::Covered
    );
    std::fs::write(f.source.join("notes.txt"), "changed\n")?;
    assert!(first
        .revalidate(&f.runtime, &first.plan, &first.exec)
        .is_err());
    let third = f.prepare()?;
    assert_ne!(
        first.plan.normalized_action_digest(),
        third.plan.normalized_action_digest()
    );
    for prepared in [&first, &second, &third] {
        prepared.cleanup()?;
    }
    assert_eq!(f.staging_entries(), 1); // registered workload only
    Ok(())
}

#[test]
fn readonly_git_sealed_view_changes_and_cleanup_are_explicit() -> Result<()> {
    let f = Fixture::new()?;
    let prepared = f.prepare()?;
    assert_eq!(f.staging_entries(), 2);
    std::fs::write(
        Path::new(prepared.plan.working_directory().display_path()).join("notes.txt"),
        "tampered\n",
    )?;
    assert!(prepared
        .revalidate(&f.runtime, &prepared.plan, &prepared.exec)
        .is_err());
    prepared.cleanup()?;
    prepared.cleanup()?;
    assert_eq!(f.staging_entries(), 1);
    assert_eq!(
        std::fs::read_to_string(f.source.join("notes.txt"))?,
        "source\n"
    );
    Ok(())
}

#[tokio::test]
async fn readonly_git_readiness_rechecks_artifact_after_backend_recovers() -> Result<()> {
    let f = Fixture::new()?;
    assert!(f.runtime.ready().await);
    std::fs::write(f.bundle.join("zen-agent-git-query"), b"MZ changed artifact")?;
    assert!(!f.runtime.ready().await);
    assert!(f.prepare().is_err());
    assert_eq!(f.staging_entries(), 1);
    Ok(())
}

#[test]
fn readonly_git_bad_manifest_abi_and_request_leave_no_view() -> Result<()> {
    let f = Fixture::new()?;
    let mut request = f.request(&f.source);
    request.workspace_root = "different workspace".into();
    assert!(prepare_readonly_git(&request, &f.runtime, f.context(&f.source)).is_err());
    request = f.request(&f.source);
    request.max_count = 101;
    assert!(prepare_readonly_git(&request, &f.runtime, f.context(&f.source)).is_err());
    std::fs::write(f.bundle.join("zen-agent-git-query"), b"MZ windows exe")?;
    let sha = digest(b"MZ windows exe")?;
    std::fs::write(
        f.bundle.join("manifest.json"),
        serde_json::to_vec(
            &serde_json::json!({"schema_revision":"v0.20.0-workload-bundle-v1","platform":"linux","entry":"zen-agent-git-query","entry_sha256":sha,"interpreter":null,"dependencies":[]}),
        )?,
    )?;
    assert!(ReadonlyGitRuntime::register(
        ReadonlyGitWorkloadRegistration {
            bundle_root: f.bundle.clone(),
            expected_worker_sha256: sha
        },
        f.staging.clone(),
        "linux/amd64".into(),
        f.runtime.image_digest.clone(),
        f.runtime.bridge.clone()
    )
    .is_err());
    assert_eq!(f.staging_entries(), 1);
    Ok(())
}

async fn handoff_fixture(
    f: &Fixture,
    prepared: Arc<PreparedReadonlyGit>,
) -> Result<(
    super::scoped_approval_handoff::ScopedApprovalHandoff,
    Arc<zen_agent_adapters::SqliteApprovalAuthorityStore>,
    String,
)> {
    use super::scoped_approval_handoff::*;
    let database = f
        ._root
        .path()
        .join(format!("authority-{}.db", uuid::Uuid::new_v4()));
    zen_agent_adapters::migrate_approval_authority_v0200(&database).await?;
    let ttl = f.context(&f.source).ttl_policy;
    let store = Arc::new(
        zen_agent_adapters::SqliteApprovalAuthorityStore::connect_v0200_fenced(
            &database,
            ttl.clone(),
        )
        .await?,
    );
    let handoff = ScopedApprovalHandoff::new(store.clone(), ttl);
    let outcome = handoff
        .admit(ScopedApprovalHandoffInput {
            ingress: crate::session::api::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse()?,
                Some("127.0.0.1:50052".parse()?),
            )?,
            plan: prepared.plan.clone(),
            exec: prepared.exec.clone(),
            staging: None,
            readonly_git: Some(prepared.clone()),
            turn_id: "git-test-turn".into(),
            tool_call_id: "git-test-call".into(),
            input_json: "{}".into(),
            completion_mode: "tool_prompt".into(),
            sandbox_profile_name: "WORKSPACE_SHELL".into(),
            estimated_tool_units: 1,
            reusable_candidate: Some(prepared.reusable_candidate.clone()),
            reusable_coverage: Some(prepared.reusable_coverage.clone()),
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    match outcome {
        ScopedApprovalAdmission::Waiting(request) => Ok((handoff, store, request.request_id)),
        _ => anyhow::bail!("test.git_approval_missing"),
    }
}

#[tokio::test]
async fn readonly_git_pending_denial_expiry_and_turn_cancel_clean_views() -> Result<()> {
    for action in ["deny", "expire", "cancel"] {
        let f = Fixture::new()?;
        let prepared = f.prepare()?;
        let (handoff, _, id) = handoff_fixture(&f, prepared.clone()).await?;
        assert_eq!(f.staging_entries(), 2);
        match action {
            "deny" => handoff.discard_registered(&id)?,
            "expire" => {
                handoff
                    .expire_readonly_git_views(
                        OffsetDateTime::now_utc() + time::Duration::hours(1),
                        100,
                    )
                    .await?;
                assert_eq!(
                    handoff.get_scoped_request(&id).await?.unwrap().state,
                    ApprovalRequestLifecycle::Expired
                );
            }
            _ => handoff.discard_turn(
                &SessionId(uuid::Uuid::parse_str(prepared.plan.session_id())?),
                "git-test-turn",
            )?,
        }
        assert_eq!(f.staging_entries(), 1);
        assert!(prepared
            .revalidate(&f.runtime, &prepared.plan, &prepared.exec)
            .is_err());
    }
    Ok(())
}

#[tokio::test]
async fn readonly_git_approved_continuation_keeps_view_until_execution_cleanup() -> Result<()> {
    use zen_agent_ports::{
        ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
        DecideScopedApprovalOutcome,
    };
    let f = Fixture::new()?;
    let prepared = f.prepare()?;
    let (handoff, store, id) = handoff_fixture(&f, prepared.clone()).await?;
    let record = handoff.get_scoped_request(&id).await?.unwrap();
    assert!(matches!(
        store
            .decide_scoped_request(DecideScopedApprovalCommand {
                trusted_actor: None,
                request_id: record.request_id,
                expected_updated_at: record.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: ApprovalScope::Once,
                actor: "test-operator".into(),
                note: "approve fixed query".into(),
                ttl_policy: handoff.ttl_policy().clone(),
                now: OffsetDateTime::now_utc(),
            })
            .await?,
        DecideScopedApprovalOutcome::Resolved(_)
    ));
    let continuation = handoff
        .resume_registered(&id, OffsetDateTime::now_utc())
        .await?;
    prepared.revalidate(&f.runtime, continuation.plan(), continuation.exec())?;
    assert!(handoff
        .resume_registered(&id, OffsetDateTime::now_utc())
        .await
        .is_err());
    prepared.cleanup()?;
    assert_eq!(f.staging_entries(), 1);
    Ok(())
}

#[cfg(unix)]
fn protect(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}
#[cfg(windows)]
fn protect(root: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SetFileSecurityW,
            DACL_SECURITY_INFORMATION,
        },
    };
    let owner = zen_agent_adapters::inspect_docker_service_root_policy(root)
        .unwrap()
        .service_identity;
    let sddl: Vec<_> = format!("D:P(A;OICI;FA;;;{owner})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = std::ptr::null_mut();
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        },
        0
    );
    let path: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    assert_ne!(
        unsafe { SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
        0
    );
    unsafe {
        LocalFree(descriptor);
    }
}
