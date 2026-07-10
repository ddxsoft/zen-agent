use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use tokio::sync::OwnedMutexGuard;
use zen_agent_domain::{
    SkillAuthoringDiagnosticSeverity, SkillAuthoringDiagnostics, SkillAvailabilityEvaluationInput,
    SkillPackageDescriptor, SkillPackageRuntimeState, SkillPackageScanVerdict,
    SkillPackageSourceKind, SkillPackageStateRecord, SkillReasonCode, SkillRegistryEntry,
    SkillRegistryEntryState, SkillVersion, SkillVersionEffectiveness, SkillVersionRolloutState,
    WorkspaceId,
};
use zen_agent_ports::SkillPackageCatalogSourceRevision;

use super::catalog_snapshot::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogEffectivenessSummaryInput,
    SkillCatalogEntryIdentityInput, SkillCatalogEntrySnapshotInput, SkillCatalogProjection,
    SkillCatalogReadinessSummaryInput, SkillCatalogScopeSnapshot, SkillCatalogSourceIdentityInput,
    SkillCatalogSourceScopeInput,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListSkillCatalogRequest {
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainSkillCatalogRequest {
    pub skill_name: String,
    pub refresh: bool,
}

#[derive(Debug, Clone)]
pub struct SkillCatalogProjectionAssemblyInput {
    pub workspace_id: WorkspaceId,
    pub source_revisions: Vec<SkillPackageCatalogSourceRevision>,
    pub runtime_readiness_fingerprint: String,
    pub package_state_revision: String,
    pub lifecycle_revision: String,
    pub packages: Vec<SkillPackageDescriptor>,
    pub package_states: Vec<SkillPackageStateRecord>,
    pub authoring_diagnostics: Vec<SkillAuthoringDiagnostics>,
    pub registry_entries: Vec<SkillRegistryEntry>,
    pub versions: Vec<SkillVersion>,
    pub generated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SkillCatalogProjectionCacheKey {
    workspace_id: String,
    catalog_revision: String,
    package_state_revision: String,
    lifecycle_revision: String,
    runtime_readiness_revision: String,
}

pub fn skill_catalog_cache_key(
    workspace_id: &WorkspaceId,
    source_revisions: &[SkillPackageCatalogSourceRevision],
    package_state_revision: &str,
    lifecycle_revision: &str,
    runtime_readiness_revision: &str,
) -> SkillCatalogProjectionCacheKey {
    let mut revisions = source_revisions.to_vec();
    revisions.sort_by(|left, right| {
        source_precedence(&left.source_kind)
            .cmp(&source_precedence(&right.source_kind))
            .then_with(|| left.root_label.cmp(&right.root_label))
    });
    let mut hasher = Sha256::new();
    for revision in revisions {
        hasher.update(format!("{:?}", revision.source_kind).as_bytes());
        hasher.update(revision.root_label.as_bytes());
        hasher.update(revision.source_fingerprint.as_bytes());
    }
    SkillCatalogProjectionCacheKey {
        workspace_id: workspace_id.0.clone(),
        catalog_revision: format!("sha256:{:x}", hasher.finalize()),
        package_state_revision: package_state_revision.to_owned(),
        lifecycle_revision: lifecycle_revision.to_owned(),
        runtime_readiness_revision: runtime_readiness_revision.to_owned(),
    }
}

#[derive(Debug)]
pub struct SkillCatalogProjectionCache {
    ttl: Duration,
    max_entries: usize,
    entries: Mutex<HashMap<SkillCatalogProjectionCacheKey, CachedSkillCatalogProjection>>,
    in_flight: Arc<Mutex<HashMap<SkillCatalogProjectionCacheKey, Arc<tokio::sync::Mutex<()>>>>>,
}

#[derive(Debug, Clone)]
struct CachedSkillCatalogProjection {
    inserted_at: Instant,
    projection: SkillCatalogProjection,
}

#[derive(Debug)]
pub struct SkillCatalogBuildGuard {
    key: SkillCatalogProjectionCacheKey,
    slot: Arc<tokio::sync::Mutex<()>>,
    in_flight: Arc<Mutex<HashMap<SkillCatalogProjectionCacheKey, Arc<tokio::sync::Mutex<()>>>>>,
    _lock: OwnedMutexGuard<()>,
}

impl Drop for SkillCatalogBuildGuard {
    fn drop(&mut self) {
        let mut in_flight = self.in_flight.lock().expect("skill catalog in-flight lock");
        if Arc::strong_count(&self.slot) <= 3 {
            in_flight.remove(&self.key);
        }
    }
}

impl SkillCatalogProjectionCache {
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries: max_entries.max(1),
            entries: Mutex::new(HashMap::new()),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn get(&self, key: &SkillCatalogProjectionCacheKey) -> Option<SkillCatalogProjection> {
        let mut entries = self.entries.lock().expect("skill catalog cache lock");
        prune_expired_entries(&mut entries, self.ttl);
        entries.get(key).map(|entry| entry.projection.clone())
    }

    pub fn insert(
        &self,
        key: SkillCatalogProjectionCacheKey,
        projection: SkillCatalogProjection,
    ) -> SkillCatalogProjection {
        let mut entries = self.entries.lock().expect("skill catalog cache lock");
        prune_expired_entries(&mut entries, self.ttl);
        while entries.len() >= self.max_entries {
            if let Some(oldest_key) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.inserted_at)
                .map(|(key, _)| key.clone())
            {
                entries.remove(&oldest_key);
            } else {
                break;
            }
        }
        entries.insert(
            key,
            CachedSkillCatalogProjection {
                inserted_at: Instant::now(),
                projection: projection.clone(),
            },
        );
        projection
    }

    pub async fn acquire_build_guard(
        &self,
        key: &SkillCatalogProjectionCacheKey,
    ) -> SkillCatalogBuildGuard {
        let slot = {
            let mut in_flight = self.in_flight.lock().expect("skill catalog in-flight lock");
            in_flight
                .entry(key.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let lock = slot.clone().lock_owned().await;
        SkillCatalogBuildGuard {
            key: key.clone(),
            slot,
            in_flight: self.in_flight.clone(),
            _lock: lock,
        }
    }

    pub fn entry_count(&self) -> usize {
        let mut entries = self.entries.lock().expect("skill catalog cache lock");
        prune_expired_entries(&mut entries, self.ttl);
        entries.len()
    }

    pub fn in_flight_len(&self) -> usize {
        self.in_flight
            .lock()
            .expect("skill catalog in-flight lock")
            .len()
    }

    pub fn invalidate_workspace(&self, workspace_id: &WorkspaceId) {
        let mut entries = self.entries.lock().expect("skill catalog cache lock");
        entries.retain(|key, _| key.workspace_id != workspace_id.0);
    }
}
fn prune_expired_entries(
    entries: &mut HashMap<SkillCatalogProjectionCacheKey, CachedSkillCatalogProjection>,
    ttl: Duration,
) {
    let now = Instant::now();
    entries.retain(|_, entry| now.duration_since(entry.inserted_at) <= ttl);
}
pub fn assemble_skill_catalog_projection(
    input: SkillCatalogProjectionAssemblyInput,
) -> Result<SkillCatalogProjection> {
    let SkillCatalogProjectionAssemblyInput {
        workspace_id,
        source_revisions,
        runtime_readiness_fingerprint,
        packages,
        package_states,
        authoring_diagnostics,
        registry_entries,
        versions,
        generated_at,
        ..
    } = input;
    let package_states = package_states
        .into_iter()
        .map(|record| (record.skill_name.clone(), record))
        .collect::<HashMap<_, _>>();
    let diagnostics = authoring_diagnostics
        .into_iter()
        .map(|diagnostic| (diagnostic.skill_name.clone(), diagnostic))
        .collect::<HashMap<_, _>>();
    let registry_entries = registry_entries
        .into_iter()
        .map(|entry| (entry.stable_name.clone(), entry))
        .collect::<HashMap<_, _>>();
    let versions_by_id = versions
        .iter()
        .map(|version| (version.skill_version_id.clone(), version))
        .collect::<HashMap<_, _>>();

    let mut groups = BTreeMap::<String, Vec<SkillPackageDescriptor>>::new();
    for package in packages {
        groups
            .entry(package.metadata.name.clone())
            .or_default()
            .push(package);
    }

    let mut entries = Vec::new();
    for (stable_name, mut group) in groups {
        group.sort_by(package_order);
        let package = group.remove(0);
        let shadowed_sources = group
            .iter()
            .map(|shadowed| SkillCatalogSourceIdentityInput {
                source_kind: shadowed.source.kind.clone(),
                root_label: shadowed.source.root_label.clone(),
                relative_package_path: shadowed.source.relative_package_path.clone(),
            })
            .collect::<Vec<_>>();
        let package_disabled = package_states
            .get(&stable_name)
            .is_some_and(|state| state.runtime_state == SkillPackageRuntimeState::Disabled);
        let diagnostic = diagnostics.get(&stable_name);
        let registry_entry = registry_entries.get(&stable_name);
        let active_version = registry_entry
            .and_then(|entry| entry.active_version_id.as_ref())
            .and_then(|id| versions_by_id.get(id).copied());
        let no_active_version = active_version.is_none();
        let lifecycle_review_needed =
            registry_entry.is_some_and(|entry| entry.state != SkillRegistryEntryState::Active);
        let rollback_available = registry_entry.is_some_and(|entry| {
            versions.iter().any(|version| {
                version.skill_registry_entry_id == entry.skill_registry_entry_id
                    && (version.rollback_target_version_id.is_some()
                        || version.rollout_state == SkillVersionRolloutState::RolledBack)
            })
        });
        let effectiveness = active_version.map(|version| &version.effectiveness);
        let effectiveness_insufficient_data =
            effectiveness.is_none() || effectiveness.is_some_and(|value| value.usage_count == 0);
        let missing_requirement_names = package
            .readiness
            .required_environment_variables
            .iter()
            .chain(package.readiness.required_config_keys.iter())
            .cloned()
            .collect::<Vec<_>>();
        let missing_requirement_kinds = [
            (!package.readiness.required_environment_variables.is_empty())
                .then(|| "environment".to_owned()),
            (!package.readiness.required_config_keys.is_empty())
                .then(|| "configuration".to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        let setup_required = !missing_requirement_names.is_empty();
        let readiness_input = readiness_summary(
            package_disabled,
            &package.scan.verdict,
            setup_required,
            missing_requirement_kinds,
            missing_requirement_names,
        );
        let diagnostics_input = diagnostic_summary(diagnostic);
        let effectiveness_input = effectiveness_summary(effectiveness);
        entries.push(
            build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
                identity: SkillCatalogEntryIdentityInput {
                    source_kind: package.source.kind.clone(),
                    root_label: package.source.root_label.clone(),
                    relative_package_path: package.source.relative_package_path.clone(),
                    stable_name,
                },
                display_name: package.metadata.name.clone(),
                description: package.metadata.description.clone(),
                category: package.metadata.category.clone(),
                tags: package.metadata.tags.clone(),
                format: package.format.clone(),
                runtime_state: if package_disabled {
                    "disabled"
                } else {
                    "enabled"
                }
                .to_owned(),
                scan_verdict: package.scan.verdict.clone(),
                is_attachable: package.is_attachable,
                diagnostics: diagnostics_input,
                readiness: readiness_input,
                effectiveness: effectiveness_input,
                availability_input: SkillAvailabilityEvaluationInput {
                    package_disabled,
                    scan_blocked: package.scan.verdict == SkillPackageScanVerdict::Block,
                    setup_required,
                    required_tool_missing: false,
                    required_runtime_missing: false,
                    lifecycle_review_needed,
                    no_active_version,
                    scan_warning: package.scan.verdict == SkillPackageScanVerdict::Warn,
                    authoring_diagnostics_present: diagnostic
                        .is_some_and(|item| !item.issues.is_empty()),
                    rollback_available,
                    effectiveness_insufficient_data,
                    source_shadowed: !shadowed_sources.is_empty(),
                },
                shadowed_sources,
            })
            .map_err(|error| {
                anyhow::anyhow!("invalid skill catalog projection input: {}", error.field())
            })?,
        );
    }

    let scope = SkillCatalogScopeSnapshot::new(
        workspace_id.0,
        source_revisions
            .into_iter()
            .map(|revision| SkillCatalogSourceScopeInput {
                source_kind: revision.source_kind,
                root_label: revision.root_label,
                root_fingerprint: revision.source_fingerprint,
            })
            .collect(),
        runtime_readiness_fingerprint,
    );
    Ok(build_skill_catalog_projection(scope, entries, generated_at))
}

fn package_order(
    left: &SkillPackageDescriptor,
    right: &SkillPackageDescriptor,
) -> std::cmp::Ordering {
    source_precedence(&left.source.kind)
        .cmp(&source_precedence(&right.source.kind))
        .then_with(|| left.source.root_label.cmp(&right.source.root_label))
        .then_with(|| {
            left.source
                .relative_package_path
                .cmp(&right.source.relative_package_path)
        })
}

fn source_precedence(kind: &SkillPackageSourceKind) -> u8 {
    match kind {
        SkillPackageSourceKind::Workspace => 0,
        SkillPackageSourceKind::Profile => 1,
        SkillPackageSourceKind::Static => 2,
    }
}

fn readiness_summary(
    package_disabled: bool,
    scan_verdict: &SkillPackageScanVerdict,
    setup_required: bool,
    missing_requirement_kinds: Vec<String>,
    missing_requirement_names: Vec<String>,
) -> SkillCatalogReadinessSummaryInput {
    let mut reason_codes = Vec::new();
    let posture = if package_disabled {
        reason_codes.push(SkillReasonCode::PackageDisabled);
        "disabled"
    } else if matches!(scan_verdict, SkillPackageScanVerdict::Block) {
        reason_codes.push(SkillReasonCode::ScanBlocked);
        "blocked"
    } else if setup_required {
        reason_codes.push(SkillReasonCode::SetupRequired);
        "setup_needed"
    } else if matches!(scan_verdict, SkillPackageScanVerdict::Warn) {
        reason_codes.push(SkillReasonCode::ScanWarning);
        "warnings"
    } else {
        "ready"
    };
    SkillCatalogReadinessSummaryInput {
        posture: posture.to_owned(),
        missing_requirement_kinds,
        missing_requirement_names,
        reason_codes,
    }
}
fn diagnostic_summary(
    diagnostic: Option<&SkillAuthoringDiagnostics>,
) -> SkillCatalogDiagnosticsSummaryInput {
    let Some(diagnostic) = diagnostic else {
        return SkillCatalogDiagnosticsSummaryInput {
            posture: "clean".to_owned(),
            highest_severity: None,
            reason_codes: vec![],
            issue_count: 0,
            source_categories: vec![],
        };
    };
    let highest = diagnostic
        .issues
        .iter()
        .map(|issue| issue.severity)
        .max_by_key(|severity| match severity {
            SkillAuthoringDiagnosticSeverity::Info => 0,
            SkillAuthoringDiagnosticSeverity::Warning => 1,
            SkillAuthoringDiagnosticSeverity::Error => 2,
        });
    SkillCatalogDiagnosticsSummaryInput {
        posture: diagnostic.status.as_str().to_owned(),
        highest_severity: highest.map(|severity| severity.as_str().to_owned()),
        reason_codes: (!diagnostic.issues.is_empty())
            .then_some(SkillReasonCode::AuthoringDiagnosticsPresent)
            .into_iter()
            .collect(),
        issue_count: diagnostic.issues.len() as u32,
        source_categories: (!diagnostic.issues.is_empty())
            .then_some("authoring".to_owned())
            .into_iter()
            .collect(),
    }
}

fn effectiveness_summary(
    effectiveness: Option<&SkillVersionEffectiveness>,
) -> SkillCatalogEffectivenessSummaryInput {
    let Some(effectiveness) = effectiveness else {
        return SkillCatalogEffectivenessSummaryInput {
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![SkillReasonCode::EffectivenessInsufficientData],
        };
    };
    SkillCatalogEffectivenessSummaryInput {
        posture: if effectiveness.usage_count == 0 {
            "insufficient_data"
        } else {
            "observed"
        }
        .to_owned(),
        usage_count: effectiveness.usage_count.try_into().unwrap_or(u32::MAX),
        success_count: effectiveness
            .successful_usage_count
            .try_into()
            .unwrap_or(u32::MAX),
        failure_count: effectiveness
            .failed_usage_count
            .try_into()
            .unwrap_or(u32::MAX),
        reason_codes: (effectiveness.usage_count == 0)
            .then_some(SkillReasonCode::EffectivenessInsufficientData)
            .into_iter()
            .collect(),
    }
}
