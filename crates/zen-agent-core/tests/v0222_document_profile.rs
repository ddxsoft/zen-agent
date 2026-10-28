use serde_json::{json, Value};
use zen_agent_core::MobileHttpProfileConfig;
fn mobile() -> Value {
    json!({"enabled":true,"listen_address":"127.0.0.1:8080","public_base_url":"https://mobile.example","identity_file":"identity.json","bindings_file":"bindings.json","bindings_root":"contracts","access_database_path":"access.sqlite3"})
}
#[test]
fn older_mobile_configuration_keeps_document_delivery_disabled() {
    let c: MobileHttpProfileConfig = serde_json::from_value(mobile()).unwrap();
    assert!(serde_json::to_value(c).unwrap()["document_delivery"].is_null());
}
#[test]
fn explicit_document_configuration_round_trips_without_extra_authority() {
    let mut value = mobile();
    let doc = json!({"enabled":true,"engine_lock_file":"document/engine-lock.json","image_id":format!("sha256:{}","a".repeat(64))});
    value["document_delivery"] = doc.clone();
    let config: MobileHttpProfileConfig =
        serde_json::from_value(value.clone()).expect("document settings accepted");
    assert_eq!(
        serde_json::to_value(config).unwrap()["document_delivery"],
        doc
    );
    value["document_delivery"]["authority"] = json!("once");
    assert!(serde_json::from_value::<MobileHttpProfileConfig>(value).is_err());
}
