use std::path::Path;

use anyhow::Result;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_app::{
    ConstrainedProcessBuildContextForTest, ConstrainedProcessDescriptorForTest,
    ConstrainedProcessDescriptorRegistrationForTest,
};
use zen_agent_domain::{
    ApprovalTtlPolicy, BackendGeneration, BackendKind, CapabilitySet, EnvironmentPolicy,
    ExecutionOrigin, GrantCoverage, MountAccess, MountRule, NetworkMode, ResourceLimits,
    SandboxAttestation, SandboxControl, SecurityDigest,
};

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

    let wrong_hash = ConstrainedProcessDescriptorForTest::register(
        ConstrainedProcessDescriptorRegistrationForTest {
            descriptor_file: fixture.descriptor.clone(),
            authorization_root: fixture.root.clone(),
            source_root: fixture.source.clone(),
            bundle_root: fixture.bundle.clone(),
            expected_executable_sha256: SecurityDigest::parse(format!(
                "sha256:{}",
                "5".repeat(64)
            ))?,
            image_platform: "linux/amd64".to_owned(),
        },
    );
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
    root: std::path::PathBuf,
    source: std::path::PathBuf,
    bundle: std::path::PathBuf,
    descriptor: std::path::PathBuf,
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
        let executable_digest = digest(&executable)?;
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

    fn register(&self) -> Result<ConstrainedProcessDescriptorForTest> {
        ConstrainedProcessDescriptorForTest::register(
            ConstrainedProcessDescriptorRegistrationForTest {
                descriptor_file: self.descriptor.clone(),
                authorization_root: self.root.clone(),
                source_root: self.source.clone(),
                bundle_root: self.bundle.clone(),
                expected_executable_sha256: self.executable_digest.clone(),
                image_platform: "linux/amd64".to_owned(),
            },
        )
    }
}

fn context(now: OffsetDateTime) -> ConstrainedProcessBuildContextForTest {
    ConstrainedProcessBuildContextForTest {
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

fn digest(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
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
