#[path = "support/document_dacl.rs"]
mod dacl;
#[path = "support/document_bundle.rs"]
mod support;
use std::collections::BTreeMap;
use zen_agent_adapters::*;
use zen_agent_domain::{document_delivery::*, *};
use zen_agent_ports::{document_delivery::DocumentBundleReadPort, WorkspaceOutputApplyPort};

fn files(i: &DocumentEngineInput) -> BTreeMap<String, Vec<u8>> {
    let b = support::bundle(i);
    BTreeMap::from([
        (
            "manifest.json".into(),
            serde_json::to_vec(&b.manifest).unwrap(),
        ),
        ("report.pdf".into(), b.pdf),
        ("page-001.png".into(), b.pages[0].clone()),
    ])
}
fn stage(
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
        let mut h = tar::Header::new_gnu();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o600);
        h.set_cksum();
        tar.append_data(&mut h, name, bytes.as_slice()).unwrap();
    }
    let c = store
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
    let evidence = broker.capture_staged_candidate(&c).unwrap();
    (broker, evidence, c.root().to_owned())
}
#[tokio::test]
async fn sealed_document_is_read_without_applying_any_workspace_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let i = support::input(&support::original());
    let (broker, c, path) = stage(dir.path(), files(&i));
    let b = broker.read_sealed(&c, &i).await.unwrap();
    b.validate(&i).unwrap();
    assert_eq!(b.pages.len(), 1);
    assert!(path.exists());
    broker.discard(&c).await.unwrap();
    assert!(!path.exists());
}
#[tokio::test]
async fn forged_candidate_extra_files_changed_bytes_and_bad_manifest_are_rejected() {
    for variant in 0..7 {
        let dir = tempfile::tempdir().unwrap();
        let i = support::input(&support::original());
        let mut f = files(&i);
        if variant == 0 {
            f.insert("extra.txt".into(), b"unexpected".to_vec());
        }
        if (1..=4).contains(&variant) {
            let mut m: serde_json::Value = serde_json::from_slice(&f["manifest.json"]).unwrap();
            match variant {
                1 => m["files"][0]["name"] = "../report.pdf".into(),
                2 => m["files"][0]["sha256"] = "0".repeat(64).into(),
                3 => m["engine"]["font_bold_sha256"] = "0".repeat(64).into(),
                _ => m["unexpected"] = true.into(),
            };
            f.insert("manifest.json".into(), serde_json::to_vec(&m).unwrap());
        }
        let (broker, mut c, path) = stage(dir.path(), f);
        if variant == 5 {
            std::fs::write(path.join("report.pdf"), b"tampered").unwrap();
        }
        if variant == 6 {
            c = BrokeredOutputCandidateEvidence::new(
                c.source_execution_id().clone(),
                c.candidate_digest().clone(),
                c.opaque_locator().clone(),
                SecurityDigest::parse(format!("sha256:{}", "0".repeat(64))).unwrap(),
                c.backend_generation(),
                c.max_entries(),
                c.max_total_bytes(),
            )
            .unwrap();
        }
        assert!(
            broker.read_sealed(&c, &i).await.is_err(),
            "variant {variant}"
        );
    }
}
#[tokio::test]
async fn a_hard_link_cannot_be_read_even_when_content_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let i = support::input(&support::original());
    let (broker, c, path) = stage(dir.path(), files(&i));
    std::fs::hard_link(path.join("report.pdf"), dir.path().join("alias.pdf")).unwrap();
    assert!(broker.read_sealed(&c, &i).await.is_err());
}

#[tokio::test]
async fn a_symbolic_link_or_junction_cannot_replace_the_sealed_root() {
    let dir = tempfile::tempdir().unwrap();
    let i = support::input(&support::original());
    let (broker, c, path) = stage(dir.path(), files(&i));
    let moved = dir.path().join("moved-candidate");
    std::fs::rename(&path, &moved).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&moved, &path).unwrap();
    #[cfg(windows)]
    {
        let result = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&path)
            .arg(&moved)
            .output()
            .unwrap();
        assert!(result.status.success(), "junction fixture must exist");
    }
    assert!(broker.read_sealed(&c, &i).await.is_err());
    #[cfg(unix)]
    std::fs::remove_file(&path).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&moved, &path).unwrap();
    broker.discard(&c).await.unwrap();
}
