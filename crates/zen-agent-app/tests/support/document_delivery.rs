#![allow(dead_code)]
#[path = "mobile_outputs.rs"]
pub mod outputs;
pub use outputs::{contracts, sha, ContractFixture};
use serde_json::json;
use zen_agent_domain::mobile_access::{OutputPhase, OutputRecord};

pub fn report_contracts(projected: bool) -> ContractFixture {
    let mut fixture = contracts().unwrap();
    if projected {
        let report_schema =
            include_str!("../../../../examples/document-delivery/report.schema.json");
        std::fs::write(
            fixture.directory.path().join("report.schema.json"),
            report_schema,
        )
        .unwrap();
        let document_schema =
            include_str!("../../../../examples/document-delivery/document.schema.json");
        std::fs::write(
            fixture.directory.path().join("document.schema.json"),
            document_schema,
        )
        .unwrap();
        fixture.config["presets"][0]["document_schema"] =
            json!({"path":"document.schema.json","pointer":"","sha256":sha(document_schema)});
        fixture.config["presets"][0]["draft_schema"] =
            json!({"path":"report.schema.json","pointer":"","sha256":sha(report_schema)});
        fixture.config["presets"][0]["report_projection"] = json!({"revision":"zen-report-v1","report_pointer":"/draft","schema_sha256":sha(report_schema)});
    }
    std::fs::write(
        fixture.directory.path().join("output-presets.json"),
        fixture.config.to_string(),
    )
    .unwrap();
    fixture
}

pub async fn ready(projected: bool) -> OutputRecord {
    let fixture = outputs::fixture_with_contracts(report_contracts(projected), "report", false)
        .await
        .unwrap();
    let accepted = fixture
        .outputs
        .accept_output(
            &fixture.principal,
            &fixture.session_id,
            fixture.command.clone(),
        )
        .await
        .unwrap();
    let record = outputs::terminal(&fixture, &accepted.output_id).await;
    assert_eq!(record.phase, OutputPhase::Ready);
    assert_eq!(fixture.calls.lock().unwrap().len(), 1);
    if std::env::var_os("ZEN_AGENT_CAPTURE_DOCUMENT_FIXTURES").is_some() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/document_delivery");
        std::fs::create_dir_all(&root).unwrap();
        let name = if projected {
            "ready-output.json"
        } else {
            "legacy-ready-output.json"
        };
        std::fs::write(
            root.join(name),
            serde_json::to_string_pretty(&record).unwrap() + "\n",
        )
        .unwrap();
    }
    record
}

pub fn stored_ready(projected: bool) -> OutputRecord {
    let name = if projected {
        "ready-output.json"
    } else {
        "legacy-ready-output.json"
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/document_delivery")
        .join(name);
    OutputRecord::from_storage(serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap())
        .unwrap()
}
