use anyhow::Result;
use serde_json::json;
use std::sync::Arc;
use zen_agent_domain::{
    KnowledgeBackendFailure, KnowledgeBackendFailureKind as Kind, KnowledgeFetchError,
};
use zen_agent_ports::KnowledgeRetrieverPort;
#[path = "support/zenkb_http.rs"]
mod support;
use support::HttpCase;
fn kind(e: &anyhow::Error) -> Kind {
    e.downcast_ref::<KnowledgeBackendFailure>().unwrap().kind
}

#[tokio::test]
async fn complete_port_reads_original_unicode_evidence_and_old_versions() -> Result<()> {
    let c = HttpCase::start().await?;
    let port: Arc<dyn KnowledgeRetrieverPort> = c.retriever();
    assert!(port.capabilities().await?.fetch);
    let r = port
        .search(c.query())
        .await?
        .hits
        .remove(0)
        .citation
        .reference;
    let mut p = c.resolve_fixture();
    p["superseded"] = json!(true);
    p["current_revision_id"] = json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
    c.enqueue_resolve(200, p);
    let doc = port
        .fetch_with_request(c.fetch_request(r.clone()))
        .await?
        .unwrap();
    assert_eq!(doc.citation.reference, r);
    assert_eq!(doc.content.as_str(), support::TEXT);
    assert_eq!(
        doc.metadata.as_map().get("superseded").map(String::as_str),
        Some("true")
    );
    let q = c.requests().last().unwrap().body.clone();
    assert_eq!(q["before"], 0);
    assert_eq!(q["after"], 0);
    assert_eq!(q["text_budget_bytes"], 65536);
    assert_eq!(q["reference"], support::citation()["reference"]);
    c.close().await
}
#[tokio::test]
async fn missing_restarted_or_modified_bindings_never_issue_http() -> Result<()> {
    let c = HttpCase::start().await?;
    let e = c
        .retriever()
        .fetch_with_request(c.fetch_request(c.reference()))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), Kind::BindingUnavailable);
    assert_eq!(c.request_count(), 0);
    let r = c.prime_search().await?;
    let before = c.request_count();
    let e = c
        .retriever_for(c.config.clone())
        .fetch_with_request(c.fetch_request(r.clone()))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), Kind::BindingUnavailable);
    let mut modified = r;
    modified.uri = None;
    let e = c
        .retriever()
        .fetch_with_request(c.fetch_request(modified))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), Kind::BindingUnavailable);
    assert_eq!(c.request_count(), before);
    c.close().await
}
#[tokio::test]
async fn identity_token_locator_and_full_hash_drift_are_resource_changed() -> Result<()> {
    let c = HttpCase::start().await?;
    let r = c.prime_search().await?;
    for mode in 0..13 {
        let mut p = c.resolve_fixture();
        let other = json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        match mode {
            0 => p["text"] = json!("伪造正文"),
            1 => p["citation"]["reference"] = json!("replacement-token"),
            2 => p["citation"]["key_id"] = json!("rotated"),
            3 => p["collection_id"] = other,
            4 => p["document_id"] = other,
            5 => p["revision_id"] = other,
            6 => p["chunk_id"] = other,
            7 => p["chunk_set_id"] = other,
            8 => p["citation"]["instance_id"] = other,
            9 => p["locator"]["end_char"] = json!(999),
            10 => p["text_hash"] = json!("0".repeat(64)),
            11 => p["citation"]["version_uri"] = json!("zenkb://changed"),
            _ => p["citation"]["schema_version"] = json!(2),
        }
        c.enqueue_resolve(200, p);
        let e = c
            .retriever()
            .fetch_with_request(c.fetch_request(r.clone()))
            .await
            .unwrap_err();
        assert_eq!(
            e.downcast_ref::<KnowledgeFetchError>(),
            Some(&KnowledgeFetchError::ResourceChanged),
            "mode {mode}: {e}"
        );
    }
    c.close().await
}
#[tokio::test]
async fn truncation_size_and_codepoint_span_are_checked_before_returning_body() -> Result<()> {
    let c = HttpCase::start().await?;
    let r = c.prime_search().await?;
    for mode in 0..4 {
        let mut p = c.resolve_fixture();
        match mode {
            0 => p["truncated"] = json!(true),
            1 => p["text"] = json!("中".repeat(21846)),
            2 => p["text"] = json!(""),
            _ => {
                p["neighbors"] = json!([{"chunk_id":support::CHUNK,"text":"extra","text_hash":"0".repeat(64),"locator":support::locator(),"truncated":false}])
            }
        };
        c.enqueue_resolve(200, p);
        let e = c
            .retriever()
            .fetch_with_request(c.fetch_request(r.clone()))
            .await
            .unwrap_err();
        if mode < 2 {
            assert_eq!(kind(&e), Kind::ResponseLimit)
        } else {
            assert_eq!(
                e.downcast_ref::<KnowledgeFetchError>(),
                Some(&KnowledgeFetchError::ResourceChanged)
            )
        }
    }
    c.close().await
}
#[tokio::test]
async fn deleted_conflicting_and_revoked_evidence_are_not_cached_success() -> Result<()> {
    let c = HttpCase::start().await?;
    let r = c.prime_search().await?;
    for (status, code) in [
        (404, "resource_unavailable"),
        (409, "citation_mismatch"),
        (403, "scope_denied"),
    ] {
        c.enqueue_resolve(status,json!({"request_id":"safe-id","error":{"code":code,"message":"private-body","retryable":false,"details":{}}}));
        let result = c
            .retriever()
            .fetch_with_request(c.fetch_request(r.clone()))
            .await;
        match status {
            404 => assert!(result?.is_none()),
            409 => assert_eq!(
                result.unwrap_err().downcast_ref::<KnowledgeFetchError>(),
                Some(&KnowledgeFetchError::ResourceChanged)
            ),
            _ => assert_eq!(kind(&result.unwrap_err()), Kind::ScopeDenied),
        }
    }
    c.close().await
}
#[tokio::test]
async fn first_native_token_survives_signing_rotation_and_deadline_is_shared() -> Result<()> {
    let c = HttpCase::start().await?;
    let r = c.prime_search().await?;
    let mut p = c.search_fixture();
    p["hits"][0]["citation"]["reference"] = json!("new-signature");
    p["hits"][0]["citation"]["key_id"] = json!("new-key");
    c.enqueue_search(200, p);
    c.retriever().search(c.query()).await?;
    assert!(c.retriever().fetch(r.clone()).await?.is_some());
    assert_eq!(
        c.requests().last().unwrap().body["reference"],
        support::citation()["reference"]
    );
    let before = c.request_count();
    let mut req = c.fetch_request(r);
    req.deadline = time::OffsetDateTime::now_utc() - time::Duration::seconds(1);
    assert_eq!(
        kind(&c.retriever().fetch_with_request(req).await.unwrap_err()),
        Kind::Timeout
    );
    assert_eq!(c.request_count(), before);
    c.close().await
}
#[tokio::test]
async fn dependency_factory_is_static_and_legacy_loader_reports_missing_credentials() -> Result<()>
{
    let c = HttpCase::start().await?;
    let root = c.scope().authorization_root().to_path_buf();
    let legacy = zen_agent_adapters::load_knowledge_backend_configs(&c.profile_path(), &root)?;
    assert!(legacy.registrations.is_empty());
    assert!(legacy
        .validation_errors
        .iter()
        .any(|e| e.reason_code == zen_agent_domain::KnowledgeReasonCode::BackendCredentialMissing));
    let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
        &c.profile_path(),
        &root,
        c.credentials.clone(),
        c.trust.clone(),
    )?;
    assert_eq!(report.registrations.len(), 1);
    assert_eq!(report.zenkb_authorizations.len(), 1);
    assert!(report.validation_errors.is_empty());
    assert_eq!(c.request_count(), 0);
    let port = &report.registrations[0].retriever;
    let r = port
        .search(c.query())
        .await?
        .hits
        .remove(0)
        .citation
        .reference;
    assert_eq!(
        port.fetch_with_request(c.fetch_request(r.clone()))
            .await?
            .unwrap()
            .citation
            .reference,
        r
    );
    c.close().await
}

#[tokio::test]
async fn factory_accepts_narrowed_override_without_false_invalid_profile() -> Result<()> {
    let c = HttpCase::start().await?;
    let workspace = c.scope().authorization_root().to_path_buf();
    let dir = workspace.join(".zen-agent/knowledge");
    std::fs::create_dir_all(&dir)?;
    let text = std::fs::read_to_string(c.profile_path().join("knowledge/kb.toml"))?;
    std::fs::write(
        dir.join("kb.toml"),
        text.replace("max_top_k = 20", "max_top_k = 1"),
    )?;
    let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
        &c.profile_path(),
        &workspace,
        c.credentials.clone(),
        c.trust.clone(),
    )?;
    assert_eq!(report.registrations.len(), 1);
    assert!(
        report.validation_errors.is_empty(),
        "{:?}",
        report.validation_errors
    );
    assert_eq!(report.registrations[0].descriptor.capabilities.max_top_k, 1);
    assert_eq!(
        report
            .zenkb_authorizations
            .values()
            .next()
            .unwrap()
            .max_top_k,
        20
    );
    assert_eq!(c.request_count(), 0);
    c.close().await
}
#[tokio::test]
async fn factory_loads_same_physical_profile_directory_once() -> Result<()> {
    let c = HttpCase::start().await?;
    let workspace = c.scope().authorization_root().to_path_buf();
    let profile = workspace.join(".zen-agent");
    std::fs::create_dir_all(profile.join("knowledge"))?;
    std::fs::copy(
        c.profile_path().join("knowledge/kb.toml"),
        profile.join("knowledge/kb.toml"),
    )?;
    let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
        &profile,
        &workspace,
        c.credentials.clone(),
        c.trust.clone(),
    )?;
    assert_eq!(report.registrations.len(), 1);
    assert!(report.validation_errors.is_empty());
    assert_eq!(report.source_evidence.len(), 1);
    assert_eq!(c.request_count(), 0);
    c.close().await
}
#[tokio::test]
async fn factory_rejects_cross_kind_workspace_override() -> Result<()> {
    let c = HttpCase::start().await?;
    let workspace = c.scope().authorization_root().to_path_buf();
    let dir = workspace.join(".zen-agent/knowledge");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("kb.toml"),format!("backend_id = \"{}\"\ndisplay_name = \"collision\"\nadapter_kind = \"filesystem\"\nroot = \".\"\n",c.backend_id()))?;
    let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
        &c.profile_path(),
        &workspace,
        c.credentials.clone(),
        c.trust.clone(),
    )?;
    assert!(report.registrations.is_empty());
    assert!(!report.validation_errors.is_empty());
    assert_eq!(c.request_count(), 0);
    c.close().await
}
