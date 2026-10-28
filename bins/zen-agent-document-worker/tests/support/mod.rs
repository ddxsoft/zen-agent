use zen_agent_domain::{document_delivery::*, mobile_access::OutputRecord};
pub fn input() -> DocumentEngineInput {
    let output = OutputRecord::from_storage(
        serde_json::from_str(include_str!(
            "../../../../crates/zen-agent-app/tests/fixtures/document_delivery/ready-output.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let projection = serde_json::from_value(
        output.document.as_ref().unwrap()["provenance"]["report_projection"].clone(),
    )
    .unwrap();
    let report = ValidatedReport::from_ready_output(&output, &projection).unwrap();
    let engine = DocumentEngineIdentity {
        image_digest: format!("sha256:{}", "a".repeat(64)),
        worker_sha256: "b".repeat(64),
        template_sha256: "c".repeat(64),
        font_regular_sha256: "d".repeat(64),
        font_bold_sha256: "e".repeat(64),
        typst_version: "0.15.1".into(),
        poppler_version: "26.07.0".into(),
    };
    DocumentEngineInput::new(
        uuid::Uuid::new_v4().to_string(),
        &report,
        output.frozen.sha256().into(),
        projection,
        engine,
        time::OffsetDateTime::now_utc(),
    )
    .unwrap()
}
