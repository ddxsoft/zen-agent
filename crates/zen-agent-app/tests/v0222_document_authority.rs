#[allow(dead_code)]
#[path = "../../zen-agent-adapters/tests/support/document_bundle.rs"]
mod support;
use zen_agent_app::sandbox_execution::document_export::*;
use zen_agent_domain::*;

#[path = "support/document_registration.rs"]
mod registration;
use registration::fixture;
#[test]
fn server_preparation_binds_only_frozen_report_and_fixed_worker() {
    let (_d, r, a, i) = fixture();
    let p = prepare_document_export(
        &i,
        &support::original(),
        "33ddcb57-8937-45d9-bc39-8357996d5cdc",
        &r,
        &a,
    )
    .unwrap();
    assert_eq!(p.plan().origin(), ExecutionOrigin::RemoteHttp);
    assert_eq!(
        p.plan().process().operation,
        ProcessOperationKind::DocumentRender
    );
    assert_eq!(p.plan().approval_mode(), ApprovalMode::ApproveOnce);
    assert_eq!(p.exec().argv(), ["/.zen-bundle/zen-agent-document-worker"]);
    let root = std::path::Path::new(p.plan().working_directory().display_path());
    assert_eq!(
        std::fs::read(root.join("report.json")).unwrap(),
        serde_json::to_vec(&i).unwrap()
    );
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
    p.revalidate(&r, &a).unwrap();
}
#[test]
fn parent_substitution_input_tampering_missing_workload_and_config_drift_fail_closed() {
    let (_d, mut r, a, i) = fixture();
    let mut changed = i.clone();
    changed.report_json = changed.report_json.replace("事实与证据", "被替换的内容");
    assert!(prepare_document_export(
        &changed,
        &support::original(),
        "33ddcb57-8937-45d9-bc39-8357996d5cdc",
        &r,
        &a
    )
    .is_err());
    let p = prepare_document_export(
        &i,
        &support::original(),
        "33ddcb57-8937-45d9-bc39-8357996d5cdc",
        &r,
        &a,
    )
    .unwrap();
    let input_path =
        std::path::Path::new(p.plan().working_directory().display_path()).join("report.json");
    std::fs::write(&input_path, b"changed after approval preparation").unwrap();
    assert!(p.revalidate(&r, &a).is_err());
    std::fs::write(&input_path, serde_json::to_vec(&i).unwrap()).unwrap();
    p.revalidate(&r, &a).unwrap();
    r.engine.font_bold_sha256 = "0".repeat(64);
    assert!(p.revalidate(&r, &a).is_err());
    r.engine = i.engine.clone();
    let original_staging = r.staging_root.clone();
    r.staging_root = r.bundle_root.clone();
    assert!(p.revalidate(&r, &a).is_err());
    r.staging_root = original_staging;
    std::fs::write(r.bundle_root.join("zen-agent-document-worker"), b"replaced").unwrap();
    assert!(p.revalidate(&r, &a).is_err());
    assert!(prepare_document_export(
        &i,
        &support::original(),
        "33ddcb57-8937-45d9-bc39-8357996d5cdc",
        &r,
        &a
    )
    .is_err());
}
