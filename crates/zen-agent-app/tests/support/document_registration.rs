#![allow(dead_code)]
#[path = "../../../zen-agent-adapters/tests/support/document_dacl.rs"]
mod dacl;
#[path = "../../../zen-agent-adapters/tests/support/document_bundle.rs"]
mod support;
use super::DocumentWorkloadRegistration;
use zen_agent_domain::{document_delivery::*, *};
pub fn fixture() -> (
    tempfile::TempDir,
    DocumentWorkloadRegistration,
    SandboxAttestation,
    DocumentEngineInput,
) {
    let d = tempfile::tempdir().unwrap();
    let bundle = d.path().join("bundle");
    let staging = d.path().join("private");
    std::fs::create_dir(&bundle).unwrap();
    std::fs::create_dir(&staging).unwrap();
    dacl::protect_fixture_dacl(&staging);
    // Static ELF admission fixture only; it is never a product renderer.
    let mut elf = vec![0u8; 128];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16..18].copy_from_slice(&2u16.to_le_bytes());
    elf[18..20].copy_from_slice(&62u16.to_le_bytes());
    elf[20..24].copy_from_slice(&1u32.to_le_bytes());
    elf[24..32].copy_from_slice(&0x400000u64.to_le_bytes());
    elf[32..40].copy_from_slice(&64u64.to_le_bytes());
    elf[52..54].copy_from_slice(&64u16.to_le_bytes());
    elf[54..56].copy_from_slice(&56u16.to_le_bytes());
    elf[56..58].copy_from_slice(&1u16.to_le_bytes());
    elf[64..68].copy_from_slice(&1u32.to_le_bytes());
    elf[68..72].copy_from_slice(&5u32.to_le_bytes());
    elf[80..88].copy_from_slice(&0x400000u64.to_le_bytes());
    elf[96..104].copy_from_slice(&128u64.to_le_bytes());
    elf[104..112].copy_from_slice(&128u64.to_le_bytes());
    elf[112..120].copy_from_slice(&4096u64.to_le_bytes());
    let mut i = support::input(&support::original());
    i.engine.worker_sha256 = document_sha256(&elf);
    std::fs::write(bundle.join("zen-agent-document-worker"), elf).unwrap();
    std::fs::write(bundle.join("manifest.json"),serde_json::to_vec(&serde_json::json!({"schema_revision":"v0.20.0-workload-bundle-v1","platform":"linux","entry":"zen-agent-document-worker","entry_sha256":format!("sha256:{}",i.engine.worker_sha256),"interpreter":null,"dependencies":[]})).unwrap()).unwrap();
    let controls: Vec<SandboxControl>=serde_json::from_str("[\"read_only_root\",\"filesystem_policy\",\"network_isolation\",\"environment_allowlist\",\"suspended_start\",\"process_tree_containment\",\"cpu_limit\",\"memory_limit\",\"pids_limit\",\"disk_limit\",\"writable_layer_limit\",\"scratch_limit\",\"wall_clock_limit\",\"input_limit\",\"output_limit\",\"resource_identity\",\"no_new_privileges\",\"run_as_non_root\"]").unwrap();
    let a = SandboxAttestation::new(
        BackendKind::Docker,
        "fixture".into(),
        CapabilitySet::new(controls),
        Some(SecurityDigest::parse(&i.engine.image_digest).unwrap()),
        BackendGeneration::new(1).unwrap(),
        vec![],
    )
    .unwrap();
    (
        d,
        DocumentWorkloadRegistration {
            bundle_root: bundle,
            staging_root: staging,
            image_platform: "linux/amd64".into(),
            engine: i.engine.clone(),
        },
        a,
        i,
    )
}
