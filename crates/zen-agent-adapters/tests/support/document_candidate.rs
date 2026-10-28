#[path = "document_dacl.rs"]
mod dacl;
use std::collections::BTreeMap;
use zen_agent_adapters::*;
use zen_agent_domain::{document_delivery::*, *};
pub fn files(bundle: &DocumentBundle) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::from([
        (
            "manifest.json".into(),
            serde_json::to_vec(bundle.manifest()).unwrap(),
        ),
        ("report.pdf".into(), bundle.pdf().clone()),
    ]);
    for (index, page) in bundle.pages().iter().enumerate() {
        files.insert(format!("page-{:03}.png", index + 1), page.clone());
    }
    files
}
pub fn stage(
    root: &std::path::Path,
    files: BTreeMap<String, Vec<u8>>,
) -> (
    FilesystemWorkspaceOutputBroker,
    BrokeredOutputCandidateEvidence,
    std::path::PathBuf,
) {
    dacl::protect_fixture_dacl(root);
    let policy = inspect_docker_service_root_policy(root).unwrap();
    let store = DockerSnapshotStore::new(policy.clone(), 32).unwrap();
    let mut tar = tar::Builder::new(Vec::new());
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes.as_slice())
            .unwrap();
    }
    let candidate = store
        .stage_output_tar(
            &ExecutionIdentity::new(),
            std::io::Cursor::new(tar.into_inner().unwrap()),
            DockerOutputLimits::new(DOCUMENT_BUNDLE_MAX, 22, 32).unwrap(),
        )
        .unwrap();
    let broker = FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
        policy,
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();
    let evidence = broker.capture_staged_candidate(&candidate).unwrap();
    (broker, evidence, candidate.root().to_owned())
}
