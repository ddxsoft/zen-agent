use uuid::Uuid;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
pub fn original() -> OutputRecord {
    OutputRecord::from_storage(
        serde_json::from_str(include_str!(
            "../../../zen-agent-app/tests/fixtures/document_delivery/ready-output.json"
        ))
        .unwrap(),
    )
    .unwrap()
}
pub fn identity() -> DocumentEngineIdentity {
    DocumentEngineIdentity {
        image_digest: format!("sha256:{}", "a".repeat(64)),
        worker_sha256: "b".repeat(64),
        template_sha256: "c".repeat(64),
        font_regular_sha256: "d".repeat(64),
        font_bold_sha256: "e".repeat(64),
        typst_version: "0.15.1".into(),
        poppler_version: "26.07.0".into(),
    }
}
pub fn input(output: &OutputRecord) -> DocumentEngineInput {
    let projection = serde_json::from_value(
        output.document.as_ref().unwrap()["provenance"]["report_projection"].clone(),
    )
    .unwrap();
    let report = ValidatedReport::from_ready_output(output, &projection).unwrap();
    DocumentEngineInput::new(
        Uuid::new_v4().to_string(),
        &report,
        output.frozen.sha256().into(),
        projection,
        identity(),
        time::OffsetDateTime::now_utc(),
    )
    .unwrap()
}

pub fn bundle(i: &DocumentEngineInput) -> DocumentBundle {
    let pdf = b"%PDF-1.7\nfixture\n%%EOF".to_vec();
    let png = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 255, 255, 63,
        0, 5, 254, 2, 254, 13, 239, 70, 184, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let files = vec![
        DocumentManifestFile {
            name: "report.pdf".into(),
            mime: "application/pdf".into(),
            bytes: pdf.len() as u64,
            sha256: document_sha256(&pdf),
            width: None,
            height: None,
        },
        DocumentManifestFile {
            name: "page-001.png".into(),
            mime: "image/png".into(),
            bytes: png.len() as u64,
            sha256: document_sha256(&png),
            width: Some(1),
            height: Some(1),
        },
    ];
    DocumentBundle::new(
        i,
        DocumentWorkerManifest {
            schema_version: "zen-document-bundle-v1".into(),
            export_id: i.export_id.clone(),
            input_sha256: i.digest().unwrap(),
            engine: i.engine.clone(),
            export_status: DocumentStageStatus::Succeeded,
            render_status: DocumentStageStatus::Succeeded,
            error_code: None,
            page_count: 1,
            files,
        },
        pdf,
        vec![png],
    )
    .unwrap()
}
