mod mobile_common;
use mobile_common::Fixture;
use serde_json::json;
use std::sync::atomic::Ordering;
use zen_agent_service::{
    config::resolve_service_config,
    mobile::{ProfileOwner, ServiceComposition},
};

fn configure(f: &Fixture, value: serde_json::Value) {
    let path = &f.layout.service_config_path;
    let mut profile: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    profile["mobile_http"]["document_delivery"] = value;
    std::fs::write(path, serde_json::to_vec_pretty(&profile).unwrap()).unwrap();
}
#[tokio::test]
async fn missing_document_assets_report_setup_needed_without_model_or_global_startup_failure() {
    let f = Fixture::new(true, false).await.unwrap();
    configure(
        &f,
        json!({"enabled":true,"engine_lock_file":"document/missing.json","image_id":format!("sha256:{}","a".repeat(64))}),
    );
    let config = resolve_service_config(None, None, Some(f.layout.profile_dir.clone())).unwrap();
    assert_eq!(
        config
            .mobile_http
            .as_ref()
            .unwrap()
            .document_delivery
            .as_ref()
            .unwrap()
            .engine_lock_file,
        f.layout.profile_dir.join("document/missing.json")
    );
    let service = ServiceComposition::new(config).await.unwrap();
    let mobile = service.mobile().unwrap();
    let bearer = format!("Bearer {}", f.token);
    let p = mobile.authenticate(&[bearer.as_str()]).await.unwrap();
    let capability = mobile.capabilities(&p).await.unwrap();
    assert_eq!(capability["document_delivery"]["status"], "setup_needed");
    assert!(
        mobile.documents().is_ok(),
        "historical Ready data remains queryable"
    );
    assert_eq!(f.model.calls.load(Ordering::SeqCst), 0);
    service.shutdown().await.unwrap();
}
#[tokio::test]
async fn the_profile_lock_precedes_all_document_database_migration() {
    let f = Fixture::new(true, false).await.unwrap();
    let config = resolve_service_config(None, None, Some(f.layout.profile_dir.clone())).unwrap();
    let _owner = ProfileOwner::acquire(&f.layout.profile_dir).unwrap();
    let path = f.layout.profile_dir.join("access.sqlite3");
    std::fs::write(&path, b"sentinel, do not migrate").unwrap();
    let result = ServiceComposition::new(config).await;
    assert!(result.err().unwrap().to_string().contains("profile_in_use"));
    assert_eq!(std::fs::read(path).unwrap(), b"sentinel, do not migrate");
}
#[tokio::test]
async fn invalid_enabled_document_configuration_is_fatal_before_opening_databases() {
    let f = Fixture::new(true, false).await.unwrap();
    for value in [
        json!({"enabled":true}),
        json!({"enabled":true,"engine_lock_file":"document.json","image_id":"latest"}),
        json!({"enabled":true,"engine_lock_file":"","image_id":format!("sha256:{}","a".repeat(64))}),
    ] {
        configure(&f, value);
        assert!(resolve_service_config(None, None, Some(f.layout.profile_dir.clone())).is_err());
    }
}

#[test]
fn engine_metadata_is_strict_bounded_and_rejects_missing_font_identity_or_replaced_files() {
    use zen_agent_service::document_delivery::load_engine_lock;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("engine-lock.json");
    let value: serde_json::Value = serde_json::from_str(include_str!(
        "../../../packaging/document/v0.22.2/engine-lock.json"
    ))
    .unwrap();
    let image = value["engine"]["image_digest"].as_str().unwrap();
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(load_engine_lock(&path, image).unwrap().image_digest, image);
    assert_eq!(
        load_engine_lock(&path, &format!("sha256:{}", "0".repeat(64)))
            .unwrap_err()
            .code,
        "setup_needed"
    );
    let mut missing = value.clone();
    missing["engine"]
        .as_object_mut()
        .unwrap()
        .remove("font_bold_sha256");
    std::fs::write(&path, serde_json::to_vec(&missing).unwrap()).unwrap();
    assert_eq!(
        load_engine_lock(&path, image).unwrap_err().code,
        "setup_needed"
    );
    std::fs::write(&path, vec![b' '; 65537]).unwrap();
    assert_eq!(
        load_engine_lock(&path, image).unwrap_err().code,
        "setup_needed"
    );
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let link = dir.path().join("linked-lock.json");
    std::fs::hard_link(&path, &link).unwrap();
    assert_eq!(
        load_engine_lock(&link, image).unwrap_err().code,
        "setup_needed"
    );
}
