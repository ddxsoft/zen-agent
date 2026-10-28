#[path = "support/document_delivery.rs"]
mod fixture;
use serde_json::json;
use zen_agent_app::{
    document_delivery::projection::project_report,
    mobile_access::output_presets::load_output_presets,
};
use zen_agent_domain::mobile_access::OutputPhase;

#[tokio::test]
async fn trusted_ready_report_projects_only_frozen_sources() {
    let output = fixture::ready(true).await;
    let report = project_report(&output).unwrap();
    assert_eq!(report.report().title, "中文资料分析报告");
    assert_eq!(report.sources().len(), 2);
    for source in report.sources() {
        assert!(output
            .command
            .artifact_refs
            .iter()
            .any(|r| r.artifact_id == source.artifact_id));
        assert_eq!(source.frozen_context_sha256, output.frozen.sha256());
        assert!(source.locator.starts_with("artifact:"));
        assert!(source.knowledge_reference.is_none());
    }
}

#[tokio::test]
async fn unknown_duplicate_and_cross_output_references_cannot_export() {
    let original = fixture::ready(true).await;
    let other = fixture::ready(true).await;
    let other_context: serde_json::Value = serde_json::from_str(other.frozen.json()).unwrap();
    for replacement in [
        json!([uuid::Uuid::new_v4().to_string()]),
        json!([other_context["sources"][0]["evidence_id"]]),
        json!([
            "11111111-1111-4111-8111-111111111111",
            "11111111-1111-4111-8111-111111111111"
        ]),
    ] {
        let mut output = original.clone();
        output.document.as_mut().unwrap()["draft"]["sections"][0]["paragraphs"][0]
            ["evidence_ids"] = replacement;
        assert_eq!(
            project_report(&output).unwrap_err().code,
            "invalid_document_reference"
        );
    }
}

#[tokio::test]
async fn legacy_non_ready_and_changed_projection_are_not_guessed() {
    assert_eq!(
        project_report(&fixture::ready(false).await)
            .unwrap_err()
            .code,
        "document_not_exportable"
    );
    let original = fixture::ready(true).await;
    let mut not_ready = original.clone();
    not_ready.phase = OutputPhase::Validating;
    assert_eq!(
        project_report(&not_ready).unwrap_err().code,
        "document_not_exportable"
    );
    let mut changed = original;
    changed.document.as_mut().unwrap()["provenance"]["report_projection"]["schema_sha256"] =
        json!("0".repeat(64));
    assert_eq!(
        project_report(&changed).unwrap_err().code,
        "document_not_exportable"
    );
}

#[test]
fn projection_configuration_must_pin_the_shipped_report_contract() {
    for (field, value) in [
        ("revision", "arbitrary".to_string()),
        ("report_pointer", "/context".to_string()),
        ("schema_sha256", "0".repeat(64)),
    ] {
        let mut f = fixture::report_contracts(true);
        f.config["presets"][0]["report_projection"][field] = json!(value);
        let root = f.directory.path();
        std::fs::write(root.join("output-presets.json"), f.config.to_string()).unwrap();
        assert!(
            load_output_presets(&root.join("output-presets.json"), root, f.bindings.as_ref())
                .is_err(),
            "{field}"
        );
    }
}

#[test]
fn report_projection_cannot_be_bound_to_an_unrelated_draft_schema() {
    let mut f = fixture::report_contracts(true);
    let old = fixture::contracts().unwrap();
    f.config["presets"][0]["draft_schema"] = old.config["presets"][0]["draft_schema"].clone();
    let root = f.directory.path();
    std::fs::write(root.join("output-presets.json"), f.config.to_string()).unwrap();
    assert!(
        load_output_presets(&root.join("output-presets.json"), root, f.bindings.as_ref()).is_err()
    );
}

#[tokio::test]
async fn changing_stored_draft_or_provenance_invalidates_the_ready_binding() {
    let original = fixture::ready(true).await;
    for pointer in [
        "/draft/sections/0/paragraphs/0/text",
        "/provenance/context_sha256",
        "/provenance/preset_digest",
    ] {
        let mut output = original.clone();
        *output
            .document
            .as_mut()
            .unwrap()
            .pointer_mut(pointer)
            .unwrap() = json!("changed");
        assert_eq!(project_report(&output).unwrap_err().code, "invalid_result");
    }
}

#[test]
fn stored_ready_fixtures_retain_the_original_projection_decision() {
    let report = project_report(&fixture::stored_ready(true)).unwrap();
    assert_eq!(report.sources().len(), 2);
    assert_eq!(
        project_report(&fixture::stored_ready(false))
            .unwrap_err()
            .code,
        "document_not_exportable"
    );
}
