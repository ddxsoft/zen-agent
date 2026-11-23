use std::fs;

use anyhow::Result;
use zen_agent_adapters::{
    inspect_docker_service_root_policy, DockerOutputLimits, DockerSnapshotStore,
    FilesystemWorkspaceOutputBroker,
};
use zen_agent_domain::{
    BackendGeneration, BrokeredOutputApplyPlan, BrokeredOutputApplyPlanInput,
    BrokeredOutputMutation, BrokeredOutputStartupReconcileRequest, ExecutionEffectKind,
    ExecutionIdentity, SandboxErrorCode, SecurityDigest,
};
use zen_agent_ports::WorkspaceOutputApplyPort;

#[test]
fn execution_effect_kind_has_closed_persistence_labels() {
    assert_eq!(
        ExecutionEffectKind::SandboxProcess.as_sql_label(),
        "SANDBOX_PROCESS"
    );
    assert_eq!(
        ExecutionEffectKind::BrokeredOutputApply.as_sql_label(),
        "BROKERED_OUTPUT_APPLY"
    );
    assert_eq!(
        ExecutionEffectKind::parse_sql_label("BROKERED_OUTPUT_APPLY").unwrap(),
        ExecutionEffectKind::BrokeredOutputApply
    );
    assert!(ExecutionEffectKind::parse_sql_label("HOST_PROCESS").is_err());
}

fn digest_bytes(bytes: &[u8]) -> SecurityDigest {
    use sha2::{Digest, Sha256};
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn tar_file(path: &str, bytes: &[u8]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    builder.append_data(&mut header, path, bytes).unwrap();
    builder.into_inner().unwrap()
}

fn broker(service_root: &std::path::Path) -> Result<FilesystemWorkspaceOutputBroker> {
    protect_fixture_dacl(service_root);
    let policy = inspect_docker_service_root_policy(service_root)?;
    Ok(
        FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
            policy,
            BackendGeneration::new(1)?,
        )?,
    )
}

#[cfg(windows)]
fn protect_fixture_dacl(root: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};

    let owner = inspect_docker_service_root_policy(root)
        .unwrap()
        .service_identity;
    let sddl = format!("D:P(A;OICI;FA;;;{owner})")
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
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
    let wide_path = root
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    assert_ne!(
        unsafe {
            SetFileSecurityW(
                wide_path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                descriptor.cast(),
            )
        },
        0
    );
    unsafe { LocalFree(descriptor) };
}

#[cfg(not(windows))]
fn protect_fixture_dacl(_: &std::path::Path) {}

#[test]
fn staging_accepts_tar_when_container_bind_output_is_not_private() {
    let directory = tempfile::tempdir().unwrap();
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root).unwrap();
    protect_fixture_dacl(&service_root);
    let policy = inspect_docker_service_root_policy(&service_root).unwrap();
    let snapshot = DockerSnapshotStore::new(policy, 16).unwrap();
    let execution_id = ExecutionIdentity::new();
    let output = service_root
        .join("sandbox")
        .join("docker")
        .join(execution_id.to_string())
        .join("output");
    fs::create_dir_all(&output).unwrap();
    poison_container_bind(&output);

    let candidate = snapshot
        .stage_output_tar(
            &execution_id,
            std::io::Cursor::new(tar_file("result.txt", b"answer")),
            DockerOutputLimits::new(6, 1, 2).unwrap(),
        )
        .unwrap();

    assert_eq!(
        fs::read(candidate.root().join("result.txt")).unwrap(),
        b"answer"
    );
}

#[test]
fn staging_strips_docker_cp_output_directory_prefix() {
    let directory = tempfile::tempdir().unwrap();
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root).unwrap();
    protect_fixture_dacl(&service_root);
    let policy = inspect_docker_service_root_policy(&service_root).unwrap();
    let snapshot = DockerSnapshotStore::new(policy, 16).unwrap();
    let execution_id = ExecutionIdentity::new();

    let candidate = snapshot
        .stage_output_tar(
            &execution_id,
            std::io::Cursor::new(tar_file("output/result.txt", b"alpha\n")),
            DockerOutputLimits::new(6, 1, 4).unwrap(),
        )
        .unwrap();

    assert_eq!(
        fs::read(candidate.root().join("result.txt")).unwrap(),
        b"alpha\n"
    );
    assert!(!candidate.root().join("output").exists());
}

#[cfg(unix)]
fn poison_container_bind(output: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(output, fs::Permissions::from_mode(0o777)).unwrap();
}

#[cfg(windows)]
fn poison_container_bind(output: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};

    let file = output.join("from-container.txt");
    fs::write(&file, b"from-container").unwrap();
    let sddl = "D:(A;;FA;;;WD)"
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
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
    let wide_path = file
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    assert_ne!(
        unsafe {
            SetFileSecurityW(
                wide_path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                descriptor.cast(),
            )
        },
        0
    );
    unsafe { LocalFree(descriptor) };
}

#[tokio::test]
async fn docker_candidate_handoff_becomes_path_free_broker_evidence() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root)?;
    protect_fixture_dacl(&service_root);
    let policy = inspect_docker_service_root_policy(&service_root)?;
    let snapshot = DockerSnapshotStore::new(policy.clone(), 16)?;
    let broker = FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
        policy,
        BackendGeneration::new(7)?,
    )?;
    let execution_id = ExecutionIdentity::new();
    let candidate = snapshot.stage_output_tar(
        &execution_id,
        std::io::Cursor::new(tar_file("result.txt", b"answer")),
        DockerOutputLimits::new(6, 1, 2)?,
    )?;

    let evidence = broker.capture_staged_candidate(&candidate)?;

    assert_eq!(evidence.source_execution_id(), &execution_id);
    assert_eq!(evidence.candidate_digest(), candidate.digest());
    assert_eq!(
        evidence.opaque_locator().as_str(),
        format!("docker-output-v1:{execution_id}")
    );
    assert!(!evidence
        .opaque_locator()
        .as_str()
        .contains(&service_root.to_string_lossy().to_string()));
    assert_eq!(evidence.backend_generation().value(), 7);
    let preview = broker.preview(&evidence).await?;
    assert_eq!(preview.entries().len(), 1);
    assert_eq!(preview.entries()[0].relative_path(), "result.txt");
    assert_eq!(
        preview.entries()[0].source_digest(),
        &digest_bytes(b"answer")
    );
    assert_eq!(preview.entries()[0].bytes(), 6);
    Ok(())
}

#[tokio::test]
async fn expired_output_discard_is_safe_after_startup_cleanup() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root)?;
    let broker = broker(&service_root)?;
    let execution_id = ExecutionIdentity::new();
    let staged = service_root
        .join("sandbox")
        .join("docker")
        .join(execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&staged)?;
    fs::write(staged.join("result.txt"), b"answer")?;
    let candidate = broker.capture_candidate(&execution_id, 1, 1024)?;
    broker.discard(&candidate).await?;
    broker.discard(&candidate).await?;
    Ok(())
}

#[tokio::test]
async fn broker_prepares_create_and_preimage_bound_replace_from_fresh_workspace_state() -> Result<()>
{
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    let workspace = directory.path().join("workspace");
    fs::create_dir(&service_root)?;
    fs::create_dir(&workspace)?;
    fs::write(workspace.join("replace.txt"), b"old value")?;
    let broker = broker(&service_root)?;
    let source_execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(source_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("create.txt"), b"created")?;
    fs::write(candidate_root.join("replace.txt"), b"replacement")?;
    let candidate = broker.capture_candidate(&source_execution_id, 2, 1024)?;

    let port: &dyn WorkspaceOutputApplyPort = &broker;
    let plan = port
        .prepare_apply_plan(&candidate, "workspace-a", &workspace)
        .await?;

    assert_eq!(plan.workspace_id(), "workspace-a");
    assert_eq!(plan.mutations().len(), 2);
    assert!(matches!(
        &plan.mutations()[0],
        BrokeredOutputMutation::Create { relative_path, .. } if relative_path == "create.txt"
    ));
    assert!(matches!(
        &plan.mutations()[1],
        BrokeredOutputMutation::Replace {
            relative_path,
            expected_target_digest,
            ..
        } if relative_path == "replace.txt"
            && expected_target_digest.as_str() == digest_bytes(b"old value").as_str()
    ));
    Ok(())
}

#[tokio::test]
async fn broker_create_is_no_replace_and_consumes_only_opaque_candidate() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    let workspace = directory.path().join("workspace");
    fs::create_dir(&service_root)?;
    fs::create_dir(&workspace)?;
    let broker =
        broker(&service_root).map_err(|error| anyhow::anyhow!("broker construction: {error:?}"))?;
    let source_execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(source_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("result.txt"), b"sandbox output")?;
    let candidate = broker
        .capture_candidate(&source_execution_id, 1, 1024)
        .map_err(|error| anyhow::anyhow!("candidate capture: {error:?}"))?;
    let plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: source_execution_id.clone(),
        candidate_digest: candidate.candidate_digest().clone(),
        candidate_evidence_digest: candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: broker
            .capture_workspace_root(&workspace)
            .map_err(|error| anyhow::anyhow!("workspace capture: {error:?}"))?,
        mutations: vec![BrokeredOutputMutation::Create {
            relative_path: "result.txt".to_owned(),
            source_digest: digest_bytes(b"sandbox output"),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })?;
    assert_eq!(
        broker
            .capture_candidate(&source_execution_id, 1, 1024)
            .map_err(|error| anyhow::anyhow!("candidate recapture: {error:?}"))?,
        candidate
    );
    assert_eq!(
        broker
            .capture_workspace_root(&workspace)
            .map_err(|error| anyhow::anyhow!("workspace recapture: {error:?}"))?,
        *plan.workspace_root()
    );

    let result = broker
        .apply_once(&candidate, &plan)
        .await
        .map_err(|error| anyhow::anyhow!("apply: {error:?}"))?;
    assert_eq!(result.applied_paths(), ["result.txt"]);
    assert_eq!(fs::read(workspace.join("result.txt"))?, b"sandbox output");
    assert!(!candidate_root.exists());

    let second_execution_id = ExecutionIdentity::new();
    let second_candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(second_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&second_candidate_root)?;
    fs::write(second_candidate_root.join("result.txt"), b"second")?;
    let second_candidate = broker.capture_candidate(&second_execution_id, 1, 1024)?;
    let second_plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: second_execution_id,
        candidate_digest: second_candidate.candidate_digest().clone(),
        candidate_evidence_digest: second_candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: broker.capture_workspace_root(&workspace)?,
        mutations: vec![BrokeredOutputMutation::Create {
            relative_path: "result.txt".to_owned(),
            source_digest: digest_bytes(b"second"),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })?;
    let conflict = broker
        .apply_once(&second_candidate, &second_plan)
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), SandboxErrorCode::OutputApplyConflict);
    assert_eq!(fs::read(workspace.join("result.txt"))?, b"sandbox output");
    assert_eq!(
        fs::read(second_candidate_root.join("result.txt"))?,
        b"second"
    );
    assert!(fs::read_dir(&workspace)?.all(|entry| {
        !entry
            .expect("workspace entry")
            .file_name()
            .to_string_lossy()
            .starts_with(".zen-output-")
    }));
    Ok(())
}

#[tokio::test]
async fn prepare_plan_replaces_preimage_larger_than_the_new_file() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    let workspace = directory.path().join("workspace");
    fs::create_dir(&service_root)?;
    fs::create_dir(&workspace)?;
    fs::write(workspace.join("result.txt"), b"alpha\n")?;
    let broker = broker(&service_root)?;
    let source_execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(source_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("result.txt"), b"beta\n")?;
    let candidate = broker.capture_candidate(&source_execution_id, 8, 1024)?;

    let plan = broker
        .prepare_apply_plan(&candidate, "workspace-a", &workspace)
        .await?;
    let result = broker.apply_once(&candidate, &plan).await?;

    assert_eq!(result.applied_paths(), ["result.txt"]);
    assert_eq!(fs::read(workspace.join("result.txt"))?, b"beta\n");
    Ok(())
}

#[tokio::test]
async fn broker_replace_requires_exact_preimage_and_leaves_no_quarantine() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    let workspace = directory.path().join("workspace");
    fs::create_dir(&service_root)?;
    fs::create_dir(&workspace)?;
    fs::write(workspace.join("result.txt"), b"approved preimage")?;
    let broker = broker(&service_root)?;
    let source_execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(source_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("result.txt"), b"replacement")?;
    let candidate = broker.capture_candidate(&source_execution_id, 1, 1024)?;
    let expected_target = broker.capture_workspace_file(&workspace, "result.txt", 1024)?;
    let plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id,
        candidate_digest: candidate.candidate_digest().clone(),
        candidate_evidence_digest: candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: broker.capture_workspace_root(&workspace)?,
        mutations: vec![BrokeredOutputMutation::Replace {
            relative_path: "result.txt".to_owned(),
            source_digest: digest_bytes(b"replacement"),
            expected_target,
            expected_target_digest: digest_bytes(b"approved preimage"),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })?;

    let result = broker.apply_once(&candidate, &plan).await?;
    assert_eq!(result.applied_paths(), ["result.txt"]);
    assert_eq!(fs::read(workspace.join("result.txt"))?, b"replacement");
    assert!(!candidate_root.exists());
    assert!(fs::read_dir(&workspace)?.all(|entry| {
        let name = entry.expect("workspace entry").file_name();
        let name = name.to_string_lossy();
        !name.starts_with(".zen-output-") && !name.starts_with(".zen-quarantine-")
    }));

    let stale_execution_id = ExecutionIdentity::new();
    let stale_candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(stale_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&stale_candidate_root)?;
    fs::write(stale_candidate_root.join("result.txt"), b"third")?;
    let stale_candidate = broker.capture_candidate(&stale_execution_id, 1, 1024)?;
    let approved_target = broker.capture_workspace_file(&workspace, "result.txt", 1024)?;
    let stale_plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: stale_execution_id,
        candidate_digest: stale_candidate.candidate_digest().clone(),
        candidate_evidence_digest: stale_candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: broker.capture_workspace_root(&workspace)?,
        mutations: vec![BrokeredOutputMutation::Replace {
            relative_path: "result.txt".to_owned(),
            source_digest: digest_bytes(b"third"),
            expected_target: approved_target,
            expected_target_digest: digest_bytes(b"replacement"),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })?;
    fs::write(workspace.join("result.txt"), b"external writer")?;
    let conflict = broker
        .apply_once(&stale_candidate, &stale_plan)
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), SandboxErrorCode::OutputApplyConflict);
    assert_eq!(fs::read(workspace.join("result.txt"))?, b"external writer");
    assert_eq!(fs::read(stale_candidate_root.join("result.txt"))?, b"third");
    Ok(())
}

#[tokio::test]
async fn startup_inventory_discards_unclaimed_service_owned_candidate() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root)?;
    protect_fixture_dacl(&service_root);
    let policy = inspect_docker_service_root_policy(&service_root)?;
    let snapshot = DockerSnapshotStore::new(policy.clone(), 16)?;
    let broker = FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
        policy,
        BackendGeneration::new(1)?,
    )?;
    let execution_id = ExecutionIdentity::new();
    let candidate = snapshot.stage_output_tar(
        &execution_id,
        std::io::Cursor::new(tar_file("orphan.txt", b"orphan")),
        DockerOutputLimits::new(6, 1, 2)?,
    )?;
    assert!(candidate.root().exists());

    let partial = broker
        .reconcile_startup(BrokeredOutputStartupReconcileRequest::new(Vec::new())?.claims_only())
        .await?;
    assert_eq!(partial.disposed_unclaimed(), 0);
    assert!(candidate.root().exists());

    let report = broker
        .reconcile_startup(BrokeredOutputStartupReconcileRequest::new(Vec::new())?)
        .await?;

    assert_eq!(report.inspected(), 0);
    assert_eq!(report.disposed_unclaimed(), 1);
    assert!(!candidate.root().exists());
    Ok(())
}

#[tokio::test]
async fn startup_inventory_preserves_only_verified_pending_approval_candidate() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root)?;
    protect_fixture_dacl(&service_root);
    let policy = inspect_docker_service_root_policy(&service_root)?;
    let snapshot = DockerSnapshotStore::new(policy.clone(), 16)?;
    let broker = FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
        policy,
        BackendGeneration::new(1)?,
    )?;
    let retained_id = ExecutionIdentity::new();
    let discarded_id = ExecutionIdentity::new();
    let retained = snapshot.stage_output_tar(
        &retained_id,
        std::io::Cursor::new(tar_file("retained.txt", b"retained")),
        DockerOutputLimits::new(32, 1, 1024)?,
    )?;
    let discarded = snapshot.stage_output_tar(
        &discarded_id,
        std::io::Cursor::new(tar_file("discarded.txt", b"discarded")),
        DockerOutputLimits::new(32, 1, 1024)?,
    )?;
    let evidence = broker.capture_candidate(&retained_id, 1, 1024)?;

    let report = broker
        .reconcile_startup(BrokeredOutputStartupReconcileRequest::new_with_pending(
            Vec::new(),
            vec![evidence],
        )?)
        .await?;

    assert_eq!(report.inspected(), 0);
    assert_eq!(report.disposed_unclaimed(), 1);
    assert!(retained.root().exists());
    assert!(!discarded.root().exists());
    Ok(())
}

#[tokio::test]
async fn startup_inventory_rejects_changed_pending_candidate_without_claiming_it() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root)?;
    protect_fixture_dacl(&service_root);
    let policy = inspect_docker_service_root_policy(&service_root)?;
    let snapshot = DockerSnapshotStore::new(policy.clone(), 16)?;
    let broker = FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
        policy,
        BackendGeneration::new(1)?,
    )?;
    let execution_id = ExecutionIdentity::new();
    let staged = snapshot.stage_output_tar(
        &execution_id,
        std::io::Cursor::new(tar_file("result.txt", b"original")),
        DockerOutputLimits::new(32, 1, 1024)?,
    )?;
    let evidence = broker.capture_candidate(&execution_id, 1, 1024)?;
    fs::write(staged.root().join("result.txt"), b"changed")?;

    let error = broker
        .reconcile_startup(BrokeredOutputStartupReconcileRequest::new_with_pending(
            Vec::new(),
            vec![evidence],
        )?)
        .await
        .unwrap_err();

    assert_eq!(error.code(), SandboxErrorCode::ResourceIdentityChanged);
    assert!(staged.root().exists());
    Ok(())
}

#[tokio::test]
async fn later_mutation_conflict_after_an_apply_is_ambiguous() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    let workspace = directory.path().join("workspace");
    fs::create_dir(&service_root)?;
    fs::create_dir(&workspace)?;
    fs::write(workspace.join("b.txt"), b"external")?;
    let broker = broker(&service_root)?;
    let source_execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(source_execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("a.txt"), b"first")?;
    fs::write(candidate_root.join("b.txt"), b"second")?;
    let candidate = broker.capture_candidate(&source_execution_id, 2, 1024)?;
    let plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id,
        candidate_digest: candidate.candidate_digest().clone(),
        candidate_evidence_digest: candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: broker.capture_workspace_root(&workspace)?,
        mutations: vec![
            BrokeredOutputMutation::Create {
                relative_path: "a.txt".to_owned(),
                source_digest: digest_bytes(b"first"),
                max_bytes: 64,
            },
            BrokeredOutputMutation::Create {
                relative_path: "b.txt".to_owned(),
                source_digest: digest_bytes(b"second"),
                max_bytes: 64,
            },
        ],
        max_files: 2,
        max_total_bytes: 1024,
    })?;

    let failure = broker.apply_once(&candidate, &plan).await.unwrap_err();

    assert_eq!(failure.code(), SandboxErrorCode::OutputApplyAmbiguous);
    assert_eq!(fs::read(workspace.join("a.txt"))?, b"first");
    assert_eq!(fs::read(workspace.join("b.txt"))?, b"external");
    assert!(candidate_root.exists());
    Ok(())
}

#[test]
fn candidate_capture_rejects_hardlinked_sources_before_approval() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    fs::create_dir(&service_root)?;
    let broker = broker(&service_root)?;
    let execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("first.txt"), b"same inode")?;
    fs::hard_link(
        candidate_root.join("first.txt"),
        candidate_root.join("second.txt"),
    )?;

    let failure = broker
        .capture_candidate(&execution_id, 2, 1024)
        .unwrap_err();

    assert_eq!(failure.code(), SandboxErrorCode::ResourceIdentityChanged);
    Ok(())
}

#[tokio::test]
async fn candidate_source_swap_is_rejected_before_workspace_mutation() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let service_root = directory.path().join("service");
    let workspace = directory.path().join("workspace");
    fs::create_dir(&service_root)?;
    fs::create_dir(&workspace)?;
    let broker = broker(&service_root)?;
    let execution_id = ExecutionIdentity::new();
    let candidate_root = service_root
        .join("sandbox")
        .join("docker")
        .join(execution_id.to_string())
        .join("output.staging");
    fs::create_dir_all(&candidate_root)?;
    fs::write(candidate_root.join("result.txt"), b"approved")?;
    let candidate = broker.capture_candidate(&execution_id, 1, 1024)?;
    let plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: execution_id,
        candidate_digest: candidate.candidate_digest().clone(),
        candidate_evidence_digest: candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: broker.capture_workspace_root(&workspace)?,
        mutations: vec![BrokeredOutputMutation::Create {
            relative_path: "result.txt".to_owned(),
            source_digest: digest_bytes(b"approved"),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })?;
    fs::write(candidate_root.join("result.txt"), b"swapped!")?;

    let failure = broker.apply_once(&candidate, &plan).await.unwrap_err();

    assert_eq!(failure.code(), SandboxErrorCode::ResourceIdentityChanged);
    assert!(!workspace.join("result.txt").exists());
    assert!(candidate_root.exists());
    Ok(())
}
