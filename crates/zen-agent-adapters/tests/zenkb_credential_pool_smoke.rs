use anyhow::Result;
use zen_agent_adapters::{CredentialDefinition, LocalCredentialPool};
use zen_agent_domain::{CredentialKind, CredentialReference, CredentialScope};
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort};

#[tokio::test]
async fn knowledge_secret_requires_exact_opt_in_and_is_resolved_fresh() -> Result<()> {
    let key = "ZEN_AGENT_M4_KNOWLEDGE_POOL_TEST";
    let reference = CredentialReference::new("kb.selected")?;
    let other = CredentialReference::new("kb.unselected")?;
    let pool = LocalCredentialPool::new(
        vec![reference.clone(), other.clone()]
            .into_iter()
            .map(|r| {
                CredentialDefinition::env(
                    r,
                    CredentialScope::Knowledge,
                    CredentialKind::BearerToken,
                    key,
                )
            })
            .collect(),
    );
    std::env::set_var(key, "synthetic-first");
    let request = CredentialLookupRequest {
        credential_ref: reference.clone(),
    };
    assert!(pool.resolve_secret(request.clone()).await.is_err());
    let pool = pool.with_knowledge_env_bearer_token(reference)?;
    let first = pool.resolve_secret(request.clone()).await?;
    std::env::set_var(key, "synthetic-rotated");
    let rotated = pool.resolve_secret(request.clone()).await?;
    let unselected = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: other,
        })
        .await;
    std::env::remove_var(key);
    assert!(first.expose() == "synthetic-first");
    assert!(rotated.expose() == "synthetic-rotated");
    assert!(unselected.is_err());
    assert!(pool.resolve_secret(request).await.is_err());
    Ok(())
}

#[test]
fn knowledge_opt_in_rejects_missing_duplicate_disabled_and_wrong_definition() -> Result<()> {
    let r = CredentialReference::new("kb.selected")?;
    assert!(LocalCredentialPool::empty()
        .with_knowledge_env_bearer_token(r.clone())
        .is_err());
    let valid = CredentialDefinition::env(
        r.clone(),
        CredentialScope::Knowledge,
        CredentialKind::BearerToken,
        "UNREAD_TEST_ENV",
    );
    assert!(LocalCredentialPool::new(vec![valid.clone(), valid.clone()])
        .with_knowledge_env_bearer_token(r.clone())
        .is_err());
    let mut disabled = valid.clone();
    disabled.disabled = true;
    for bad in [
        disabled,
        CredentialDefinition::env(
            r.clone(),
            CredentialScope::Provider,
            CredentialKind::BearerToken,
            "UNREAD_TEST_ENV",
        ),
        CredentialDefinition::env(
            r.clone(),
            CredentialScope::Knowledge,
            CredentialKind::ApiKey,
            "UNREAD_TEST_ENV",
        ),
        CredentialDefinition::env(
            r.clone(),
            CredentialScope::Knowledge,
            CredentialKind::BearerToken,
            "",
        ),
        CredentialDefinition::file_ref(r.clone(), CredentialScope::Knowledge, "unread".into()),
    ] {
        assert!(LocalCredentialPool::new(vec![bad])
            .with_knowledge_env_bearer_token(r.clone())
            .is_err());
    }
    Ok(())
}
