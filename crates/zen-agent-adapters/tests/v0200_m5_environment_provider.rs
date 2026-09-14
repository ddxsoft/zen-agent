use zen_agent_adapters::{
    DockerActivationEnvironmentProvider, EmptyProductionDockerActivationEnvironmentProvider,
};
use zen_agent_domain::{EnvironmentPolicy, SandboxErrorCode};

#[tokio::test]
async fn production_environment_provider_accepts_only_empty_policy() {
    let provider = EmptyProductionDockerActivationEnvironmentProvider::new();
    let identity = provider.identity_digest().clone();

    let resolved = provider
        .resolve(&EnvironmentPolicy::empty(), &identity)
        .await
        .expect("empty M5 environment policy");
    assert!(resolved
        .protocol_environment()
        .expect("empty protocol environment")
        .is_empty());

    let with_variable = EnvironmentPolicy::new(["TOKEN".to_owned()], []).unwrap();
    let variable_error = provider
        .resolve(&with_variable, &identity)
        .await
        .expect_err("variables remain unsupported in M5");
    assert_eq!(variable_error.code(), SandboxErrorCode::ExecutionPlanStale);

    let with_secret = EnvironmentPolicy::new([], ["TOKEN_SECRET".to_owned()]).unwrap();
    let secret_error = provider
        .resolve(&with_secret, &identity)
        .await
        .expect_err("secret references remain unsupported in M5");
    assert_eq!(secret_error.code(), SandboxErrorCode::ExecutionPlanStale);
}

#[tokio::test]
async fn production_environment_provider_rejects_identity_drift() {
    let provider = EmptyProductionDockerActivationEnvironmentProvider::new();
    let wrong =
        zen_agent_domain::SecurityDigest::parse(format!("sha256:{}", "0".repeat(64))).unwrap();

    let error = provider
        .resolve(&EnvironmentPolicy::empty(), &wrong)
        .await
        .expect_err("provider identity is plan-bound");
    assert_eq!(error.code(), SandboxErrorCode::ExecutionPlanStale);
}
