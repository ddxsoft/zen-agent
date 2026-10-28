use serde_json::{json, Value};
use zen_agent_domain::document_delivery::ReportDocument;

#[test]
fn export_command_rejects_extra_authority_and_non_fixed_options() {
    use zen_agent_domain::document_delivery::DocumentExportCommand;
    let valid = json!({"client_export_id":"11111111-1111-4111-8111-111111111111","format":"pdf","layout_id":"report-a4-v1"});
    let parsed: DocumentExportCommand = serde_json::from_value(valid.clone()).unwrap();
    assert!(parsed.validate().is_ok());
    for (field, value) in [
        ("format", "word"),
        ("layout_id", "arbitrary"),
        ("client_export_id", "not-a-uuid"),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = json!(value);
        assert!(
            serde_json::from_value::<DocumentExportCommand>(invalid)
                .unwrap()
                .validate()
                .is_err(),
            "{field}"
        );
    }
    let mut extra = valid;
    extra["owner"] = json!("another");
    assert!(serde_json::from_value::<DocumentExportCommand>(extra).is_err());
}

fn report() -> Value {
    json!({"schema_version":"zen-report-v1","title":"中文资料报告","sections":[
        {"heading":"结论","paragraphs":[{"text":"中文事实，#read(\"/etc/passwd\") 仅为文字。","evidence_ids":["11111111-1111-4111-8111-111111111111"]}]}
    ]})
}

#[test]
fn chinese_report_and_code_like_text_are_preserved_as_data() {
    let value = report();
    let parsed = ReportDocument::from_json(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), value);
}

#[test]
fn report_rejects_unknown_fields_and_missing_citations() {
    for pointer in ["/", "/sections/0", "/sections/0/paragraphs/0"] {
        let mut value = report();
        let object = if pointer == "/" {
            &mut value
        } else {
            value.pointer_mut(pointer).unwrap()
        };
        object["injected"] = json!("ignored fields are unsafe");
        assert!(ReportDocument::from_json(value).is_err(), "{pointer}");
    }
    let mut value = report();
    value["sections"][0]["paragraphs"][0]["evidence_ids"] = json!([]);
    assert!(ReportDocument::from_json(value).is_err());
    for pointer in [
        "/title",
        "/sections/0/heading",
        "/sections/0/paragraphs/0/text",
    ] {
        let mut value = report();
        *value.pointer_mut(pointer).unwrap() = json!(" \n\t");
        assert!(ReportDocument::from_json(value).is_err());
    }
    let mut value = report();
    value["schema_version"] = json!("zen-report-v2");
    assert!(ReportDocument::from_json(value).is_err());
}

#[test]
fn report_checks_utf8_byte_limits_and_counts() {
    for (pointer, allowed) in [
        ("/title", 256),
        ("/sections/0/heading", 256),
        ("/sections/0/paragraphs/0/text", 4096),
    ] {
        let mut value = report();
        *value.pointer_mut(pointer).unwrap() = json!("x".repeat(allowed));
        assert!(
            ReportDocument::from_json(value.clone()).is_ok(),
            "{pointer} boundary"
        );
        *value.pointer_mut(pointer).unwrap() = json!("x".repeat(allowed + 1));
        assert!(
            ReportDocument::from_json(value.clone()).is_err(),
            "{pointer} overflow"
        );
        *value.pointer_mut(pointer).unwrap() = json!("中".repeat(allowed / 3 + 1));
        assert!(
            ReportDocument::from_json(value).is_err(),
            "{pointer} UTF-8 bytes"
        );
    }
    for count in [0, 21] {
        let mut value = report();
        value["sections"] = json!(vec![value["sections"][0].clone(); count]);
        assert!(ReportDocument::from_json(value).is_err());
        let mut value = report();
        value["sections"][0]["paragraphs"] =
            json!(vec![value["sections"][0]["paragraphs"][0].clone(); count]);
        assert!(ReportDocument::from_json(value).is_err());
    }
}

#[test]
fn report_rejects_duplicate_or_invalid_evidence_and_total_budget_overflow() {
    for ids in [
        json!(["bad"]),
        json!([
            "11111111-1111-4111-8111-111111111111",
            "11111111-1111-4111-8111-111111111111"
        ]),
    ] {
        let mut value = report();
        value["sections"][0]["paragraphs"][0]["evidence_ids"] = ids;
        assert!(ReportDocument::from_json(value).is_err());
    }
    let mut value = report();
    value["sections"][0]["paragraphs"][0]["text"] = json!("x".repeat(4096));
    let paragraph = value["sections"][0]["paragraphs"][0].clone();
    value["sections"][0]["paragraphs"] = json!(vec![paragraph; 4]);
    assert!(
        ReportDocument::from_json(value).is_err(),
        "encoded draft JSON stays within 16384 bytes"
    );
    let mut value = report();
    let paragraph = json!({"text":"x","evidence_ids":["11111111-1111-4111-8111-111111111111"]});
    let section = json!({"heading":"x","paragraphs":vec![paragraph;20]});
    value["sections"] = json!(vec![section; 6]);
    assert!(
        ReportDocument::from_json(value).is_err(),
        "at most 100 paragraphs"
    );
}

#[test]
fn report_accepts_exact_count_boundaries_and_refuses_a_fifth_citation() {
    let mut value = report();
    let section = value["sections"][0].clone();
    value["sections"] = json!(vec![section; 20]);
    assert!(ReportDocument::from_json(value).is_ok());
    let paragraph = json!({"text":"x","evidence_ids":["11111111-1111-4111-8111-111111111111"]});
    let section = json!({"heading":"x","paragraphs":vec![paragraph;20]});
    let mut value = report();
    value["sections"] = json!(vec![section; 5]);
    assert!(
        ReportDocument::from_json(value).is_ok(),
        "exactly 100 paragraphs"
    );
    let ids = (0..5)
        .map(|_| uuid::Uuid::new_v4().to_string())
        .collect::<Vec<_>>();
    let mut value = report();
    value["sections"][0]["paragraphs"][0]["evidence_ids"] = json!(&ids[..4]);
    assert!(ReportDocument::from_json(value.clone()).is_ok());
    value["sections"][0]["paragraphs"][0]["evidence_ids"] = json!(ids);
    assert!(ReportDocument::from_json(value).is_err());
}
