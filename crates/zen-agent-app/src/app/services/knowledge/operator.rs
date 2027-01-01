use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeBackendLocation, KnowledgePromptRetrievalPolicy,
    KnowledgeReasonCode, KnowledgeRequestOrigin, KnowledgeRequestScope,
};
use zen_agent_ports::{KnowledgeCheckEvidence, KnowledgeDescriptorLookup};

use crate::app::runtime_builder::{KnowledgeOperatorSourceInput, RuntimeKnowledgeOperatorDeps};

use super::{
    bounded_u32, service_error, service_error_with_reason, KnowledgeBackendDescriptorSnapshot,
    KnowledgeBackendOperatorSnapshot, KnowledgeCheckSnapshot, KnowledgeListSnapshot,
    KnowledgeOperatorSearchRequest, KnowledgeReadinessSnapshot, KnowledgeSearchResponse,
    KnowledgeService, KnowledgeServiceError, KnowledgeServiceErrorKind,
};

impl KnowledgeService {
    pub(crate) async fn list_for_operator(
        &self,
    ) -> Result<KnowledgeListSnapshot, KnowledgeServiceError> {
        let runtime = self.deps.runtime.snapshot();
        let Some(operator) = runtime.operator.as_ref() else {
            return Ok(KnowledgeListSnapshot::default());
        };
        let scope = self.operator_scope(&runtime, operator)?;
        let mut descriptors = runtime
            .registry
            .list_descriptors(&scope)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::RegistryUnavailable))?;
        descriptors.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
        let checks = operator
            .check_store
            .list_latest()
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::PersistenceUnavailable))?
            .into_iter()
            .map(|evidence| (evidence.backend_id.clone(), evidence))
            .collect::<std::collections::BTreeMap<_, _>>();
        let backends = descriptors
            .into_iter()
            .map(|descriptor| {
                let backend_id = descriptor.backend_id.clone();
                KnowledgeBackendOperatorSnapshot {
                    descriptor: descriptor_snapshot(descriptor),
                    source: final_source_for(&operator.catalog.sources, &backend_id),
                    latest_check: checks.get(&backend_id).cloned(),
                    backend_id,
                }
            })
            .collect();
        let mut sources = operator.catalog.sources.clone();
        sources.sort_by(|left, right| left.source_label.cmp(&right.source_label));
        let invalid_sources = sources
            .iter()
            .filter(|source| source.state == "invalid")
            .cloned()
            .collect::<Vec<_>>();
        Ok(KnowledgeListSnapshot {
            backends,
            sources,
            invalid_sources,
            validation_errors: operator.catalog.validation_errors.clone(),
        })
    }

    pub(crate) async fn inspect_for_operator(
        &self,
        raw_backend_id: String,
    ) -> Result<KnowledgeBackendOperatorSnapshot, KnowledgeServiceError> {
        let backend_id = parse_backend_id(raw_backend_id)?;
        let runtime = self.deps.runtime.snapshot();
        let operator = operator_or_not_found(&runtime, Some(backend_id.clone()))?;
        let scope = self.operator_scope(&runtime, operator)?;
        let descriptor = self
            .visible_descriptor(&runtime, &scope, &backend_id)
            .await?;
        let latest_check = operator
            .check_store
            .latest(&backend_id)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::PersistenceUnavailable))?;
        Ok(KnowledgeBackendOperatorSnapshot {
            backend_id: backend_id.clone(),
            descriptor: descriptor_snapshot(descriptor),
            source: final_source_for(&operator.catalog.sources, &backend_id),
            latest_check,
        })
    }

    pub(crate) async fn check_for_operator(
        &self,
        raw_backend_id: String,
    ) -> Result<KnowledgeCheckSnapshot, KnowledgeServiceError> {
        let backend_id = parse_backend_id(raw_backend_id)?;
        let runtime = self.deps.runtime.snapshot();
        let operator = operator_or_not_found(&runtime, Some(backend_id.clone()))?;
        let scope = self.operator_scope(&runtime, operator)?;
        self.visible_descriptor(&runtime, &scope, &backend_id)
            .await?;
        let probe = operator
            .checker
            .check_backend(&scope, &backend_id)
            .await
            .map_err(|_| {
                service_error_with_reason(
                    KnowledgeServiceErrorKind::CheckUnavailable,
                    Some(backend_id.clone()),
                    KnowledgeReasonCode::BackendFailed,
                )
            })?;
        let evidence = operator
            .check_store
            .upsert_latest(KnowledgeCheckEvidence {
                backend_id: backend_id.clone(),
                state: probe.state,
                reason_code: probe.reason_code,
                inspected_count: probe.inspected_count,
                readable_count: probe.readable_count,
                failure_count: probe.failure_count,
                latency_bucket: probe.latency_bucket,
                checked_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::PersistenceUnavailable))?;
        Ok(KnowledgeCheckSnapshot {
            backend_id,
            evidence,
        })
    }

    pub(crate) async fn search_for_operator(
        &self,
        mut request: KnowledgeOperatorSearchRequest,
    ) -> Result<KnowledgeSearchResponse, KnowledgeServiceError> {
        let runtime = self.deps.runtime.snapshot();
        let operator = runtime.operator.as_ref().ok_or_else(|| {
            service_error_with_reason(
                KnowledgeServiceErrorKind::RegistryUnavailable,
                None,
                KnowledgeReasonCode::BackendNoneConfigured,
            )
        })?;
        let scope = self.operator_scope(&runtime, operator)?;
        let explicitly_filtered = !request.backend_ids.is_empty();
        request
            .backend_ids
            .retain(|backend_id| scope.allowed_backend_ids().contains(backend_id));
        request.backend_ids.sort();
        request.backend_ids.dedup();
        if explicitly_filtered && request.backend_ids.is_empty() {
            return Err(service_error_with_reason(
                KnowledgeServiceErrorKind::NotFound,
                None,
                KnowledgeReasonCode::BackendNotFound,
            ));
        }
        self.search_in_scope(scope, request).await
    }

    pub(crate) async fn readiness_for_operator(
        &self,
        now: OffsetDateTime,
    ) -> Result<KnowledgeReadinessSnapshot, KnowledgeServiceError> {
        let list = self.list_for_operator().await?;
        let configured_sources = list
            .sources
            .iter()
            .filter(|source| source.final_source || source.state == "invalid")
            .collect::<Vec<_>>();
        let configured_count = if configured_sources.is_empty() {
            bounded_u32(list.backends.len())
        } else {
            bounded_u32(configured_sources.len())
        };
        let enabled_count = bounded_u32(
            list.backends
                .iter()
                .filter(|backend| backend.descriptor.policy.enabled)
                .count()
                + configured_sources
                    .iter()
                    .filter(|source| source.state == "invalid" && source.enabled == Some(true))
                    .count(),
        );
        let required_count = bounded_u32(
            list.backends
                .iter()
                .filter(|backend| backend.descriptor.policy.required)
                .count()
                + configured_sources
                    .iter()
                    .filter(|source| source.state == "invalid" && source.required == Some(true))
                    .count(),
        );
        let automatic_count = bounded_u32(
            list.backends
                .iter()
                .filter(|backend| {
                    backend.descriptor.policy.prompt_retrieval
                        == KnowledgePromptRetrievalPolicy::Automatic
                })
                .count()
                + configured_sources
                    .iter()
                    .filter(|source| {
                        source.state == "invalid"
                            && source.prompt_retrieval
                                == Some(KnowledgePromptRetrievalPolicy::Automatic)
                    })
                    .count(),
        );
        let invalid_sources = configured_sources
            .iter()
            .filter(|source| source.state == "invalid")
            .collect::<Vec<_>>();
        let invalid_count = bounded_u32(invalid_sources.len());
        let invalid_blockers = invalid_sources
            .iter()
            .filter(|source| {
                source.enabled == Some(true)
                    && source.required == Some(true)
                    && source.prompt_retrieval == Some(KnowledgePromptRetrievalPolicy::Automatic)
            })
            .count();
        let mut blocker_count = invalid_blockers;
        let mut warning_count = invalid_sources.len().saturating_sub(invalid_blockers);
        let mut ready_check_count = 0usize;
        let mut stale = false;
        let mut blocked_if_selected = invalid_sources.iter().any(|source| {
            source.required == Some(true)
                && (source.enabled != Some(true)
                    || source.prompt_retrieval != Some(KnowledgePromptRetrievalPolicy::Automatic))
        });
        for backend in &list.backends {
            let required_automatic = backend.descriptor.policy.enabled
                && backend.descriptor.policy.required
                && backend.descriptor.policy.prompt_retrieval
                    == KnowledgePromptRetrievalPolicy::Automatic;
            if !backend.descriptor.policy.enabled && backend.descriptor.policy.required {
                warning_count = warning_count.saturating_add(1);
                blocked_if_selected = true;
            }
            let Some(check) = &backend.latest_check else {
                continue;
            };
            if now - check.checked_at > time::Duration::hours(24) {
                warning_count = warning_count.saturating_add(1);
                stale = true;
                continue;
            }
            match check.state {
                zen_agent_ports::KnowledgeCheckState::Ready => {
                    ready_check_count = ready_check_count.saturating_add(1);
                }
                zen_agent_ports::KnowledgeCheckState::Degraded
                | zen_agent_ports::KnowledgeCheckState::Blocked
                    if required_automatic =>
                {
                    blocker_count = blocker_count.saturating_add(1);
                }
                zen_agent_ports::KnowledgeCheckState::Degraded
                | zen_agent_ports::KnowledgeCheckState::Blocked => {
                    warning_count = warning_count.saturating_add(1);
                }
            }
        }
        let (state, reason_code) = if configured_count == 0 {
            (
                "ready",
                KnowledgeReasonCode::BackendNoneConfigured
                    .as_str()
                    .to_owned(),
            )
        } else if blocker_count > 0 {
            (
                "blocked",
                if invalid_blockers > 0 {
                    KnowledgeReasonCode::BackendInvalidConfig.as_str()
                } else {
                    KnowledgeReasonCode::BackendFailed.as_str()
                }
                .to_owned(),
            )
        } else if warning_count > 0 {
            (
                "warning",
                if stale {
                    "knowledge.backend.check_stale"
                } else if blocked_if_selected {
                    "knowledge.backend.blocked_if_selected"
                } else if invalid_count > 0 {
                    KnowledgeReasonCode::BackendInvalidConfig.as_str()
                } else {
                    KnowledgeReasonCode::SearchDegraded.as_str()
                }
                .to_owned(),
            )
        } else {
            (
                "ready",
                KnowledgeReasonCode::BackendCheckReady.as_str().to_owned(),
            )
        };
        Ok(KnowledgeReadinessSnapshot {
            configured_count,
            enabled_count,
            required_count,
            invalid_count,
            automatic_count,
            ready_check_count: bounded_u32(ready_check_count),
            warning_count: bounded_u32(warning_count),
            blocker_count: bounded_u32(blocker_count),
            state: state.to_owned(),
            reason_code,
            backends: list.backends,
            side_effects: "none".to_owned(),
        })
    }

    fn operator_scope(
        &self,
        runtime: &crate::RuntimeKnowledgeDeps,
        operator: &RuntimeKnowledgeOperatorDeps,
    ) -> Result<KnowledgeRequestScope, KnowledgeServiceError> {
        KnowledgeRequestScope::from_trusted_context(
            operator.workspace_id.clone(),
            operator.authorization_root.clone(),
            None,
            KnowledgeRequestOrigin::Operator,
            runtime.allowed_backend_ids.iter().cloned(),
        )
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))
    }

    async fn visible_descriptor(
        &self,
        runtime: &crate::RuntimeKnowledgeDeps,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<zen_agent_domain::KnowledgeBackendDescriptor, KnowledgeServiceError> {
        match runtime
            .registry
            .inspect_descriptor(scope, backend_id)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::RegistryUnavailable))?
        {
            KnowledgeDescriptorLookup::Found(descriptor) => Ok(descriptor),
            KnowledgeDescriptorLookup::NotFound { .. } => Err(service_error_with_reason(
                KnowledgeServiceErrorKind::NotFound,
                Some(backend_id.clone()),
                KnowledgeReasonCode::BackendNotFound,
            )),
        }
    }
}

fn operator_or_not_found<'a>(
    runtime: &'a crate::RuntimeKnowledgeDeps,
    backend_id: Option<KnowledgeBackendId>,
) -> Result<&'a RuntimeKnowledgeOperatorDeps, KnowledgeServiceError> {
    runtime.operator.as_ref().ok_or_else(|| {
        service_error_with_reason(
            KnowledgeServiceErrorKind::NotFound,
            backend_id,
            KnowledgeReasonCode::BackendNotFound,
        )
    })
}

fn parse_backend_id(raw: String) -> Result<KnowledgeBackendId, KnowledgeServiceError> {
    KnowledgeBackendId::new(raw)
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))
}

fn final_source_for(
    sources: &[KnowledgeOperatorSourceInput],
    backend_id: &KnowledgeBackendId,
) -> Option<KnowledgeOperatorSourceInput> {
    sources
        .iter()
        .find(|source| source.final_source && source.backend_id.as_ref() == Some(backend_id))
        .cloned()
}

fn descriptor_snapshot(
    descriptor: zen_agent_domain::KnowledgeBackendDescriptor,
) -> KnowledgeBackendDescriptorSnapshot {
    let location_label = match descriptor.location {
        KnowledgeBackendLocation::FilesystemRoot(_) => "filesystem:authorized-root".to_owned(),
        KnowledgeBackendLocation::Endpoint(_) => "endpoint:redacted".to_owned(),
    };
    KnowledgeBackendDescriptorSnapshot {
        backend_id: descriptor.backend_id,
        display_name: descriptor.display_name.as_str().to_owned(),
        adapter_kind: descriptor.adapter_kind.as_str().to_owned(),
        policy: descriptor.policy,
        source_scope: descriptor.source_scope,
        location_label,
        access_policy: descriptor.access_policy,
        capabilities: descriptor.capabilities,
    }
}
