use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_adapters::EmptyKnowledgeBackendRegistry;
use zen_agent_adapters::{
    filesystem_knowledge_capabilities, filesystem_knowledge_registration,
    KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry,
};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeDocument,
    KnowledgePromptRetrievalPolicy, KnowledgeReasonCode, KnowledgeReasonMessage,
    KnowledgeReference, KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSearchResult,
    KnowledgeStaticValidationError, KnowledgeTitle, KnowledgeUri, WorkspaceId,
};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeRetrieverLookup,
    KnowledgeRetrieverPort,
};

fn trusted_scope(allowed_backend_ids: &[&str]) -> KnowledgeRequestScope {
    KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace".to_owned()),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        None,
        KnowledgeRequestOrigin::Operator,
        allowed_backend_ids
            .iter()
            .map(|backend_id| KnowledgeBackendId::new(*backend_id).unwrap()),
    )
    .unwrap()
}

struct PanicRetriever;

#[async_trait]
impl KnowledgeRetrieverPort for PanicRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        panic!("registry must not call retriever capabilities")
    }

    async fn search(
        &self,
        _query: zen_agent_domain::KnowledgeQuery,
    ) -> Result<KnowledgeSearchResult> {
        panic!("registry must not call retriever search")
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        panic!("registry must not call retriever fetch")
    }
}

fn descriptor(backend_id: &str, enabled: bool, required: bool) -> KnowledgeBackendDescriptor {
    KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new(backend_id).unwrap(),
        KnowledgeTitle::new(format!("{backend_id} backend")).unwrap(),
        KnowledgeAdapterKind::new("test").unwrap(),
        KnowledgeBackendPolicy {
            enabled,
            required,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        },
        KnowledgeBackendLocation::Endpoint(
            KnowledgeUri::new(format!("https://{backend_id}.example")).unwrap(),
        ),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        KnowledgeBackendCapabilities::new(
            true, false, false, true, true, true, true, 4_096, 10, 10, 32_768,
        )
        .unwrap(),
    )
    .unwrap()
}

fn filesystem_descriptor(backend_id: &str, root: PathBuf) -> Result<KnowledgeBackendDescriptor> {
    KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new(backend_id)?,
        KnowledgeTitle::new(format!("{backend_id} filesystem"))?,
        KnowledgeAdapterKind::new("filesystem")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required: false,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        },
        KnowledgeBackendLocation::FilesystemRoot(root),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        filesystem_knowledge_capabilities(),
    )
}

fn registration(descriptor: KnowledgeBackendDescriptor) -> KnowledgeBackendRegistration {
    KnowledgeBackendRegistration {
        descriptor,
        retriever: Arc::new(PanicRetriever),
    }
}

fn validation_error(backend_id: Option<&str>, message: &str) -> KnowledgeStaticValidationError {
    KnowledgeStaticValidationError {
        backend_id: backend_id.map(|value| KnowledgeBackendId::new(value).unwrap()),
        reason_code: KnowledgeReasonCode::BackendInvalidConfig,
        message: KnowledgeReasonMessage::new(message).unwrap(),
    }
}

#[tokio::test]
async fn empty_knowledge_registry_is_production_safe() {
    let registry: Arc<dyn KnowledgeBackendRegistryPort> = Arc::new(EmptyKnowledgeBackendRegistry);
    let scope = trusted_scope(&["docs"]);
    let docs = KnowledgeBackendId::new("docs").unwrap();

    assert!(registry.list_descriptors(&scope).await.unwrap().is_empty());
    assert!(registry
        .resolve_workspace_descriptors(&scope)
        .await
        .unwrap()
        .is_empty());
    assert!(registry
        .static_validation_errors(&scope)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        registry.inspect_descriptor(&scope, &docs).await.unwrap(),
        KnowledgeDescriptorLookup::NotFound {
            backend_id: docs.clone(),
            reason_code: KnowledgeReasonCode::BackendNotFound,
        }
    );
    assert!(matches!(
        registry.resolve_retriever(&scope, &docs).await.unwrap(),
        KnowledgeRetrieverLookup::NotFound {
            backend_id,
            reason_code: KnowledgeReasonCode::BackendNotFound,
        } if backend_id == docs
    ));
}

#[tokio::test]
async fn static_registry_enforces_scope_and_enabled_policy() {
    let registry = StaticKnowledgeBackendRegistry::new(
        vec![
            registration(descriptor("docs", true, false)),
            registration(descriptor("disabled", false, true)),
            registration(descriptor("hidden", true, false)),
        ],
        vec![
            validation_error(None, "invalid source"),
            validation_error(Some("hidden"), "hidden invalid source"),
        ],
    );
    let scope = trusted_scope(&["disabled", "docs"]);

    let listed = registry.list_descriptors(&scope).await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|descriptor| descriptor.backend_id.as_str())
            .collect::<Vec<_>>(),
        vec!["disabled", "docs"]
    );
    assert!(listed[0].policy.required);

    let resolved = registry
        .resolve_workspace_descriptors(&scope)
        .await
        .unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].backend_id.as_str(), "docs");

    let disabled = KnowledgeBackendId::new("disabled").unwrap();
    assert!(matches!(
        registry.resolve_retriever(&scope, &disabled).await.unwrap(),
        KnowledgeRetrieverLookup::NotFound {
            reason_code: KnowledgeReasonCode::BackendNotFound,
            ..
        }
    ));
    let errors = registry.static_validation_errors(&scope).await.unwrap();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].backend_id.is_none());
}

#[tokio::test]
async fn duplicate_ids_are_rejected_with_scope_bounded_evidence() {
    let registry = StaticKnowledgeBackendRegistry::new(
        vec![
            registration(descriptor("docs", true, false)),
            registration(descriptor("docs", true, true)),
            registration(descriptor("other", true, false)),
        ],
        vec![validation_error(None, "loader error")],
    );
    let allowed = trusted_scope(&["docs", "other"]);
    let docs = KnowledgeBackendId::new("docs").unwrap();

    assert!(matches!(
        registry.resolve_retriever(&allowed, &docs).await.unwrap(),
        KnowledgeRetrieverLookup::NotFound { .. }
    ));
    assert!(matches!(
        registry.inspect_descriptor(&allowed, &docs).await.unwrap(),
        KnowledgeDescriptorLookup::NotFound { .. }
    ));
    let errors = registry.static_validation_errors(&allowed).await.unwrap();
    assert_eq!(errors.len(), 2);
    assert!(errors[0].backend_id.is_none());
    assert_eq!(errors[1].backend_id.as_ref(), Some(&docs));
    assert_eq!(
        errors[1].reason_code,
        KnowledgeReasonCode::BackendInvalidConfig
    );

    let hidden = trusted_scope(&["other"]);
    let hidden_errors = registry.static_validation_errors(&hidden).await.unwrap();
    assert_eq!(hidden_errors.len(), 1);
    assert!(hidden_errors[0].backend_id.is_none());
}

#[tokio::test]
async fn filesystem_registration_preserves_invalid_backend_evidence() -> Result<()> {
    let authorization = tempfile::TempDir::new()?;
    let outside = tempfile::TempDir::new()?;
    let valid_root = authorization.path().join("docs");
    std::fs::create_dir_all(&valid_root)?;
    let valid = filesystem_knowledge_registration(
        filesystem_descriptor("docs", valid_root)?,
        authorization.path().to_path_buf(),
    )
    .expect("valid filesystem registration");
    let invalid = match filesystem_knowledge_registration(
        filesystem_descriptor("outside", outside.path().to_path_buf())?,
        authorization.path().to_path_buf(),
    ) {
        Ok(_) => panic!("outside root must be rejected"),
        Err(error) => error,
    };
    let registry = StaticKnowledgeBackendRegistry::new(vec![valid], vec![invalid]);
    let scope = KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace".to_owned()),
        authorization.path().to_path_buf(),
        None,
        KnowledgeRequestOrigin::Operator,
        [
            KnowledgeBackendId::new("docs")?,
            KnowledgeBackendId::new("outside")?,
        ],
    )?;

    assert!(matches!(
        registry
            .resolve_retriever(&scope, &KnowledgeBackendId::new("docs")?)
            .await?,
        KnowledgeRetrieverLookup::Found(_)
    ));
    assert!(matches!(
        registry
            .resolve_retriever(&scope, &KnowledgeBackendId::new("outside")?)
            .await?,
        KnowledgeRetrieverLookup::NotFound { .. }
    ));
    let errors = registry.static_validation_errors(&scope).await?;
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].reason_code,
        KnowledgeReasonCode::BackendInvalidConfig
    );
    assert_eq!(
        errors[0].message.as_str(),
        "filesystem knowledge backend configuration rejected"
    );

    Ok(())
}
