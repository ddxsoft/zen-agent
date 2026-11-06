use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use zen_agent_adapters::StaticSandboxProfileCatalog;
use zen_agent_app::retrieval_test_support::check_web_admission;
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::*;
use zen_agent_ports::*;

struct MetadataPool {
    metadata: Option<CredentialMetadataSnapshot>,
    lookups: AtomicUsize,
    secrets: AtomicUsize,
}
impl MetadataPool {
    fn ready() -> Self {
        Self {
            metadata: Some(CredentialMetadataSnapshot {
                credential_ref: CredentialReference::new("tavily-main").unwrap(),
                kind: CredentialKind::ApiKey,
                scope: CredentialScope::Provider,
                source: CredentialSource::TestStub,
                state: CredentialState::Configured,
                redaction_marker: "redacted".into(),
                missing_env_key: None,
                last_checked_at: None,
                rotation_hint: None,
                reason_code: None,
            }),
            lookups: AtomicUsize::new(0),
            secrets: AtomicUsize::new(0),
        }
    }
}
#[async_trait]
impl CredentialPoolPort for MetadataPool {
    async fn get_metadata(
        &self,
        _: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        Ok(self.metadata.clone())
    }
    async fn resolve_secret(&self, _: CredentialLookupRequest) -> Result<ResolvedCredentialSecret> {
        self.secrets.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("readiness must not resolve secret")
    }
    async fn list_metadata(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        unreachable!()
    }
    async fn readiness_snapshot(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        unreachable!()
    }
}
fn profile() -> WebRetrievalProfileConfig {
    WebRetrievalProfileConfig {
        enabled: true,
        credential_ref: "tavily-main".into(),
        ..Default::default()
    }
}
fn context() -> ToolExecutionContext {
    ToolExecutionContext {
        sandbox_profile: SandboxProfile::web_retrieval(),
        ..ToolExecutionContext::test_default()
    }
}
const INPUT: &str = r#"{"query":"Rust 中文文档"}"#;
#[derive(Default)]
struct CountingProvider(AtomicUsize);
#[async_trait]
impl WebRetrievalPort for CountingProvider {
    async fn search(&self, _: WebSearchRequest) -> Result<WebSearchResult> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected provider dispatch")
    }
    async fn extract(&self, _: WebExtractRequest) -> Result<WebExtractResult> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected provider dispatch")
    }
}

#[tokio::test]
async fn network_profile_is_network_only_and_defaults_stay_closed() {
    assert_eq!(
        SandboxProfile::web_retrieval().capabilities,
        vec![SandboxCapability::Network]
    );
    assert_eq!(
        StaticSandboxProfileCatalog
            .get_sandbox_profile("WEB_RETRIEVAL")
            .await
            .unwrap(),
        SandboxProfile::web_retrieval()
    );
    assert!(!SandboxProfile::filesystem_read().allows(SandboxCapability::Network));
    assert!(!SandboxProfile::no_external_access().allows(SandboxCapability::Network));
}
#[tokio::test]
async fn disabled_and_network_denied_never_enter_provider() {
    let pool = Arc::new(MetadataPool::ready());
    let provider = CountingProvider::default();
    for (cfg, ctx, code) in [
        (None, context(), "web.setup_needed"),
        (
            Some(WebRetrievalProfileConfig::default()),
            context(),
            "web.setup_needed",
        ),
        (
            Some(profile()),
            ToolExecutionContext::test_default(),
            "web.network_denied",
        ),
    ] {
        let result = check_web_admission(cfg, pool.clone(), ctx, "native.web.search", INPUT).await;
        if result.is_ok() {
            let _ = provider
                .search(WebSearchRequest {
                    input: serde_json::from_str(INPUT).unwrap(),
                    deadline: time::OffsetDateTime::now_utc() + time::Duration::seconds(30),
                })
                .await;
        }
        assert_eq!(result.unwrap_err().reason_code(), code);
    }
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
    assert_eq!(pool.secrets.load(Ordering::SeqCst), 0);
    assert_eq!(pool.lookups.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn credential_metadata_kind_state_scope_and_identity_are_rechecked() {
    for case in 0..6 {
        let mut pool = MetadataPool::ready();
        match case {
            0 => pool.metadata = None,
            1 => pool.metadata.as_mut().unwrap().state = CredentialState::Missing,
            2 => pool.metadata.as_mut().unwrap().scope = CredentialScope::Mcp,
            3 => pool.metadata.as_mut().unwrap().kind = CredentialKind::FileRef,
            4 => {
                pool.metadata.as_mut().unwrap().credential_ref =
                    CredentialReference::new("other").unwrap()
            }
            _ => pool.metadata.as_mut().unwrap().state = CredentialState::Disabled,
        }
        let pool = Arc::new(pool);
        assert_eq!(
            check_web_admission(
                Some(profile()),
                pool.clone(),
                context(),
                "native.web.search",
                INPUT
            )
            .await
            .unwrap_err()
            .reason_code(),
            "web.credential_missing"
        );
        assert_eq!(pool.lookups.load(Ordering::SeqCst), 1);
        assert_eq!(pool.secrets.load(Ordering::SeqCst), 0);
    }
}
#[tokio::test]
async fn valid_admission_has_stable_digests_and_conservative_cost() {
    let pool = Arc::new(MetadataPool::ready());
    let first = check_web_admission(
        Some(profile()),
        pool.clone(),
        context(),
        "native.web.search",
        INPUT,
    )
    .await
    .unwrap();
    assert_eq!(first.0.len(), 64);
    assert_eq!(first.1.len(), 64);
    assert_eq!(first.2, 1);
    let equivalent = check_web_admission(
        Some(profile()),
        pool.clone(),
        context(),
        "native.web.search",
        r#"{"max_results":5,"query":" Rust 中文文档 "}"#,
    )
    .await
    .unwrap();
    assert_eq!(first, equivalent);
    let mut advanced = profile();
    advanced.allow_advanced = true;
    let changed = check_web_admission(
        Some(advanced.clone()),
        pool.clone(),
        context(),
        "native.web.search",
        INPUT,
    )
    .await
    .unwrap();
    assert_ne!(first.0, changed.0);
    assert_eq!(
        check_web_admission(
            Some(advanced),
            pool.clone(),
            context(),
            "native.web.fetch",
            r#"{"urls":["https://docs.rs/"],"extract_depth":"advanced"}"#
        )
        .await
        .unwrap()
        .2,
        2
    );
    assert_eq!(
        check_web_admission(
            Some(profile()),
            pool.clone(),
            context(),
            "native.web.fetch",
            r#"{"cursor":"issued"}"#
        )
        .await
        .unwrap()
        .2,
        0
    );
    assert_eq!(pool.secrets.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn unsafe_urls_advanced_and_canonical_duplicates_are_rejected() {
    let pool = Arc::new(MetadataPool::ready());
    for input in [
        r#"{"urls":["http://127.1/"]}"#,
        r#"{"urls":["https://docs.rs/","https://DOCS.RS:443/"]}"#,
        r#"{"urls":["https://docs.rs/"],"extract_depth":"advanced"}"#,
    ] {
        assert!(check_web_admission(
            Some(profile()),
            pool.clone(),
            context(),
            "native.web.fetch",
            input
        )
        .await
        .is_err());
    }
    assert!(check_web_admission(
        Some(profile()),
        pool.clone(),
        context(),
        "native.web.search",
        r#"{"query":"Rust","search_depth":"advanced"}"#
    )
    .await
    .is_err());
    assert_eq!(pool.lookups.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn disabled_advanced_reports_actionable_reason_without_resolving_credentials() {
    let pool = Arc::new(MetadataPool::ready());
    for (tool, input) in [
        (
            "native.web.search",
            r#"{"query":"Rust","search_depth":"advanced"}"#,
        ),
        (
            "native.web.fetch",
            r#"{"urls":["https://docs.rs/"],"extract_depth":"advanced"}"#,
        ),
    ] {
        let error = check_web_admission(Some(profile()), pool.clone(), context(), tool, input)
            .await
            .unwrap_err();
        assert_eq!(error.reason_code(), "web.advanced_disabled");
        assert!(!error.dispatched());
    }
    assert_eq!(pool.lookups.load(Ordering::SeqCst), 0);
    assert_eq!(pool.secrets.load(Ordering::SeqCst), 0);
}
