use std::{collections::BTreeMap, sync::Arc};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeReasonCode, KnowledgeReasonMessage,
    KnowledgeRequestScope, KnowledgeStaticValidationError,
};
use zen_agent_ports::{
    KnowledgeBackendCheckPort, KnowledgeBackendRegistryPort, KnowledgeCheckProbe,
    KnowledgeDescriptorLookup, KnowledgeRetrieverLookup, KnowledgeRetrieverPort,
};

use super::filesystem::FilesystemKnowledgeRetriever;

#[derive(Clone)]
pub struct KnowledgeBackendRegistration {
    pub descriptor: KnowledgeBackendDescriptor,
    pub retriever: Arc<dyn KnowledgeRetrieverPort>,
}

#[derive(Clone)]
pub struct KnowledgeBackendCheckRegistration {
    pub backend_id: KnowledgeBackendId,
    pub checker: Arc<dyn KnowledgeBackendCheckPort>,
}

#[derive(Default)]
pub struct EmptyKnowledgeBackendRegistry;

pub struct StaticKnowledgeBackendRegistry {
    entries: BTreeMap<KnowledgeBackendId, KnowledgeBackendRegistration>,
    validation_errors: Vec<KnowledgeStaticValidationError>,
}

pub struct StaticKnowledgeBackendChecker {
    entries: BTreeMap<KnowledgeBackendId, Arc<dyn KnowledgeBackendCheckPort>>,
}

pub fn filesystem_knowledge_registration(
    descriptor: KnowledgeBackendDescriptor,
    authorization_root: std::path::PathBuf,
) -> std::result::Result<KnowledgeBackendRegistration, KnowledgeStaticValidationError> {
    let backend_id = descriptor.backend_id.clone();
    match FilesystemKnowledgeRetriever::new(descriptor.clone(), authorization_root) {
        Ok(retriever) => Ok(KnowledgeBackendRegistration {
            descriptor,
            retriever: Arc::new(retriever),
        }),
        Err(_) => Err(KnowledgeStaticValidationError {
            backend_id: Some(backend_id),
            reason_code: KnowledgeReasonCode::BackendInvalidConfig,
            message: KnowledgeReasonMessage::new(
                "filesystem knowledge backend configuration rejected",
            )
            .expect("static bounded message"),
        }),
    }
}

impl StaticKnowledgeBackendRegistry {
    pub fn new(
        registrations: Vec<KnowledgeBackendRegistration>,
        mut validation_errors: Vec<KnowledgeStaticValidationError>,
    ) -> Self {
        let mut counts = BTreeMap::<KnowledgeBackendId, usize>::new();
        for registration in &registrations {
            *counts
                .entry(registration.descriptor.backend_id.clone())
                .or_default() += 1;
        }
        let duplicate_ids = counts
            .iter()
            .filter_map(|(backend_id, count)| (*count > 1).then_some(backend_id.clone()))
            .collect::<Vec<_>>();
        let entries = registrations
            .into_iter()
            .filter(|registration| {
                counts
                    .get(&registration.descriptor.backend_id)
                    .is_some_and(|count| *count == 1)
            })
            .map(|registration| (registration.descriptor.backend_id.clone(), registration))
            .collect();
        validation_errors.extend(duplicate_ids.into_iter().map(|backend_id| {
            KnowledgeStaticValidationError {
                message: KnowledgeReasonMessage::new(format!(
                    "duplicate knowledge backend id: {backend_id}"
                ))
                .expect("bounded backend id produces a bounded validation message"),
                backend_id: Some(backend_id),
                reason_code: KnowledgeReasonCode::BackendInvalidConfig,
            }
        }));
        Self {
            entries,
            validation_errors,
        }
    }

    pub fn empty() -> Self {
        Self {
            entries: BTreeMap::new(),
            validation_errors: Vec::new(),
        }
    }
}

impl StaticKnowledgeBackendChecker {
    pub fn new(registrations: Vec<KnowledgeBackendCheckRegistration>) -> Self {
        Self {
            entries: registrations
                .into_iter()
                .map(|registration| (registration.backend_id, registration.checker))
                .collect(),
        }
    }

    pub fn empty() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }
}

#[async_trait]
impl KnowledgeBackendCheckPort for StaticKnowledgeBackendChecker {
    async fn check_backend(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        if !scope.allowed_backend_ids().contains(backend_id) {
            return Err(anyhow::anyhow!("knowledge backend check unavailable"));
        }
        let checker = self
            .entries
            .get(backend_id)
            .ok_or_else(|| anyhow::anyhow!("knowledge backend check unavailable"))?;
        checker.check_backend(scope, backend_id).await
    }
}

fn not_found_descriptor(backend_id: &KnowledgeBackendId) -> KnowledgeDescriptorLookup {
    KnowledgeDescriptorLookup::NotFound {
        backend_id: backend_id.clone(),
        reason_code: KnowledgeReasonCode::BackendNotFound,
    }
}

fn not_found_retriever(backend_id: &KnowledgeBackendId) -> KnowledgeRetrieverLookup {
    KnowledgeRetrieverLookup::NotFound {
        backend_id: backend_id.clone(),
        reason_code: KnowledgeReasonCode::BackendNotFound,
    }
}

#[async_trait]
impl KnowledgeBackendRegistryPort for EmptyKnowledgeBackendRegistry {
    async fn list_descriptors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        Ok(Vec::new())
    }

    async fn inspect_descriptor(
        &self,
        _scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        Ok(not_found_descriptor(backend_id))
    }

    async fn resolve_workspace_descriptors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        Ok(Vec::new())
    }

    async fn resolve_retriever(
        &self,
        _scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        Ok(not_found_retriever(backend_id))
    }

    async fn static_validation_errors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl KnowledgeBackendRegistryPort for StaticKnowledgeBackendRegistry {
    async fn list_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        Ok(self
            .entries
            .iter()
            .filter(|(backend_id, _)| scope.allowed_backend_ids().contains(*backend_id))
            .map(|(_, registration)| registration.descriptor.clone())
            .collect())
    }

    async fn inspect_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        Ok(if scope.allowed_backend_ids().contains(backend_id) {
            self.entries
                .get(backend_id)
                .map(|registration| {
                    KnowledgeDescriptorLookup::Found(registration.descriptor.clone())
                })
                .unwrap_or_else(|| not_found_descriptor(backend_id))
        } else {
            not_found_descriptor(backend_id)
        })
    }

    async fn resolve_workspace_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        Ok(self
            .entries
            .iter()
            .filter(|(backend_id, registration)| {
                scope.allowed_backend_ids().contains(*backend_id)
                    && registration.descriptor.policy.enabled
            })
            .map(|(_, registration)| registration.descriptor.clone())
            .collect())
    }

    async fn resolve_retriever(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        Ok(if scope.allowed_backend_ids().contains(backend_id) {
            self.entries
                .get(backend_id)
                .filter(|registration| registration.descriptor.policy.enabled)
                .map(|registration| {
                    KnowledgeRetrieverLookup::Found(Arc::clone(&registration.retriever))
                })
                .unwrap_or_else(|| not_found_retriever(backend_id))
        } else {
            not_found_retriever(backend_id)
        })
    }

    async fn static_validation_errors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        Ok(self
            .validation_errors
            .iter()
            .filter(|error| {
                error
                    .backend_id
                    .as_ref()
                    .is_none_or(|backend_id| scope.allowed_backend_ids().contains(backend_id))
            })
            .cloned()
            .collect())
    }
}
