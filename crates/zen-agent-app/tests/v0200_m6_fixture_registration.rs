use std::path::PathBuf;

use zen_agent_app::{ConstrainedProcessDescriptorRegistrationForTest, RuntimeBuilder};
use zen_agent_domain::SecurityDigest;

#[tokio::test]
async fn explicit_fixture_registration_is_validated_without_docker_bootstrap() {
    let missing = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/m6-descriptor-intentionally-missing.json");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let registration = ConstrainedProcessDescriptorRegistrationForTest {
        descriptor_file: missing,
        authorization_root: root.clone(),
        source_root: root.clone(),
        bundle_root: root,
        expected_executable_sha256: SecurityDigest::parse(format!("sha256:{}", "a".repeat(64)))
            .unwrap(),
        image_platform: "linux/amd64".to_owned(),
    };
    assert!(RuntimeBuilder::sqlite_defaults()
        .with_constrained_process_descriptor_for_test(registration)
        .build()
        .await
        .is_err());
}
