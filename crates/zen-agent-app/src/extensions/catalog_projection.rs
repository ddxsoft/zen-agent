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

use crate::learning::workflow::skill_registry::stable_name_for_filesystem_package;

use super::catalog_snapshot::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogEffectivenessSummaryInput,
    SkillCatalogEntryIdentityInput, SkillCatalogEntrySnapshotInput,
    SkillCatalogLifecycleSummaryInput, SkillCatalogProjection, SkillCatalogReadinessSummaryInput,
    SkillCatalogScopeSnapshot, SkillCatalogSourceIdentityInput, SkillCatalogSourceScopeInput,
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

#[derive(Debug, Clone)]
pub enum SkillCatalogCacheLookup {
    Hit(SkillCatalogProjection),
    Missing,
    Expired,
}

#[derive(Debug)]
pub struct SkillCatalogProjectionCache {
    ttl: Duration,
    max_entries: usize,
    entries: Mutex<HashMap<SkillCatalogProjectionCacheKey, CachedSkillCatalogProjection>>,
    in_flight: Arc<Mutex<HashMap<SkillCatalogProjectionCacheKey, InFlightBuildSlot>>>,
}

#[derive(Debug, Clone)]
struct CachedSkillCatalogProjection {
    inserted_at: Instant,
    projection: SkillCatalogProjection,
}

#[derive(Debug)]
struct InFlightBuildSlot {
    mutex: Arc<tokio::sync::Mutex<()>>,
    reservations: usize,
}

#[derive(Debug)]
struct SkillCatalogBuildReservation {
    key: SkillCatalogProjectionCacheKey,
    mutex: Arc<tokio::sync::Mutex<()>>,
    in_flight: Arc<Mutex<HashMap<SkillCatalogProjectionCacheKey, InFlightBuildSlot>>>,
}

impl Drop for SkillCatalogBuildReservation {
    fn drop(&mut self) {
        let mut in_flight = self.in_flight.lock().expect("skill catalog in-flight lock");
        let remove = in_flight.get_mut(&self.key).is_some_and(|slot| {
            if !Arc::ptr_eq(&slot.mutex, &self.mutex) {
                return false;
            }
            slot.reservations = slot.reservations.saturating_sub(1);
            slot.reservations == 0
        });
        if remove {
            in_flight.remove(&self.key);
        }
    }
}

#[derive(Debug)]
pub struct SkillCatalogBuildGuard {
    joined_existing: bool,
    _lock: OwnedMutexGuard<()>,
    _reservation: SkillCatalogBuildReservation,
}

impl SkillCatalogBuildGuard {
    pub fn joined_existing(&self) -> bool {
        self.joined_existing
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

    pub fn lookup(&self, key: &SkillCatalogProjectionCacheKey) -> SkillCatalogCacheLookup {
        let mut entries = self.entries.lock().expect("skill catalog cache lock");
        let Some(entry) = entries.get(key) else {
            prune_expired_entries(&mut entries, self.ttl);
            return SkillCatalogCacheLookup::Missing;
        };
        if Instant::now().duration_since(entry.inserted_at) > self.ttl {
            entries.remove(key);
            return SkillCatalogCacheLookup::Expired;
        }
        SkillCatalogCacheLookup::Hit(entry.projection.clone())
    }

    pub fn get(&self, key: &SkillCatalogProjectionCacheKey) -> Option<SkillCatalogProjection> {
        match self.lookup(key) {
            SkillCatalogCacheLookup::Hit(projection) => Some(projection),
            SkillCatalogCacheLookup::Missing | SkillCatalogCacheLookup::Expired => None,
        }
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
        let (mutex, joined_existing) = {
            let mut in_flight = self.in_flight.lock().expect("skill catalog in-flight lock");
            let joined_existing = in_flight.contains_key(key);
            let slot = in_flight
                .entry(key.clone())
                .or_insert_with(|| InFlightBuildSlot {
                    mutex: Arc::new(tokio::sync::Mutex::new(())),
                    reservations: 0,
                });
            slot.reservations += 1;
            (slot.mutex.clone(), joined_existing)
        };
        let reservation = SkillCatalogBuildReservation {
            key: key.clone(),
            mutex: mutex.clone(),
            in_flight: self.in_flight.clone(),
        };
        let lock = mutex.lock_owned().await;
        SkillCatalogBuildGuard {
            joined_existing,
            _lock: lock,
            _reservation: reservation,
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
        let before = entries.len();
        entries.retain(|key, _| key.workspace_id != workspace_id.0);
        tracing::debug!(
            target: "skill_catalog",
            removed_entry_count = before - entries.len(),
            "skill catalog projection cache invalidated"
        );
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
    let environment = super::skill_admission::current_skill_environment(&[]);
    assemble_skill_catalog_projection_with_environment(input, &environment)
}

pub(crate) fn assemble_skill_catalog_projection_with_environment(
    input: SkillCatalogProjectionAssemblyInput,
    environment: &super::skill_attachment_evaluator::SkillRuntimeEnvironmentSnapshot,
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
        let filesystem_lifecycle_name = stable_name_for_filesystem_package(&stable_name);
        let registry_entry = registry_entries
            .get(&stable_name)
            .or_else(|| registry_entries.get(&filesystem_lifecycle_name));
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
        let admission = super::skill_admission::evaluate_skill_admission(
            &package,
            environment,
            &super::skill_attachment_evaluator::SkillAttachmentPolicy {
                disabled_skill_names: if package_disabled {
                    vec![stable_name.clone()]
                } else {
                    vec![]
                },
            },
        );
        let missing_requirement_names = admission.missing_names.clone();
        let missing_requirement_kinds = admission.missing_kinds.clone();
        let setup_required =
            admission.posture == super::skill_admission::SkillAdmissionPosture::Setup;
        let budget_blocked = admission
            .reason_codes
            .iter()
            .any(|code| code == "budget_blocked");
        let mut readiness_input = readiness_summary(
            package_disabled,
            &package.scan.verdict,
            setup_required,
            missing_requirement_kinds,
            missing_requirement_names,
        );
        if admission.posture == super::skill_admission::SkillAdmissionPosture::Blocked {
            readiness_input.posture = "blocked".to_owned();
            if budget_blocked {
                readiness_input
                    .reason_codes
                    .push(SkillReasonCode::BudgetBlocked);
            }
        }
        if matches!(
            admission.posture,
            super::skill_admission::SkillAdmissionPosture::Fallback
                | super::skill_admission::SkillAdmissionPosture::Unavailable
        ) {
            readiness_input.posture = "unavailable".to_owned();
        }
        let diagnostics_input = diagnostic_summary(diagnostic);
        let effectiveness_input = effectiveness_summary(effectiveness);
        let lifecycle_input = SkillCatalogLifecycleSummaryInput {
            has_registry_entry: registry_entry.is_some(),
            has_active_version: active_version.is_some(),
            rollback_available,
            readiness_posture: if lifecycle_review_needed {
                "review_needed"
            } else if no_active_version {
                "no_active_version"
            } else {
                "ready"
            }
            .to_owned(),
        };
        let human_summary = if package_disabled {
            format!("{} is disabled.", package.metadata.name)
        } else if package.scan.verdict == SkillPackageScanVerdict::Block {
            format!("{} is blocked by scan.", package.metadata.name)
        } else if budget_blocked {
            format!(
                "{} exceeds its fixed context budget.",
                package.metadata.name
            )
        } else if setup_required {
            format!("{} requires setup.", package.metadata.name)
        } else if !super::skill_admission::model_candidate_allowed(&admission.decision) {
            format!(
                "{} is unavailable in the current environment.",
                package.metadata.name
            )
        } else {
            format!("{} is ready to use.", package.metadata.name)
        };
        let entry_input = SkillCatalogEntrySnapshotInput {
            identity: SkillCatalogEntryIdentityInput {
                source_kind: package.source.kind.clone(),
                root_label: package.source.root_label.clone(),
                relative_package_path: package.source.relative_package_path.clone(),
                stable_name: stable_name.clone(),
            },
            display_name: package.metadata.name.clone(),
            description: package.metadata.description.clone(),
            category: package.metadata.category.clone(),
            tags: package.metadata.tags.clone(),
            package_version: Some(package.metadata.version.clone()),
            manifest_sha256: package.source.manifest_sha256.clone(),
            stages: package.conditions.stages.clone(),
            exclusive_group: package.conditions.exclusive_group.clone(),
            format: package.format.clone(),
            runtime_state: if package_disabled {
                "disabled"
            } else {
                "enabled"
            }
            .to_owned(),
            scan_verdict: package.scan.verdict.clone(),
            is_attachable: super::skill_admission::model_candidate_allowed(&admission.decision),
            diagnostics: diagnostics_input,
            readiness: readiness_input,
            effectiveness: effectiveness_input,
            lifecycle: lifecycle_input,
            availability_input: SkillAvailabilityEvaluationInput {
                package_disabled,
                scan_blocked: package.scan.verdict == SkillPackageScanVerdict::Block,
                budget_blocked,
                setup_required,
                required_tool_missing: admission.reason_codes.iter().any(|code| {
                    code == "missing_required_tool" || code == "missing_required_toolset"
                }),
                required_runtime_missing: matches!(
                    admission.posture,
                    super::skill_admission::SkillAdmissionPosture::Fallback
                        | super::skill_admission::SkillAdmissionPosture::Unavailable
                ),
                lifecycle_review_needed: false,
                no_active_version: false,
                scan_warning: package.scan.verdict == SkillPackageScanVerdict::Warn,
                authoring_diagnostics_present: diagnostic
                    .is_some_and(|item| !item.issues.is_empty()),
                rollback_available,
                effectiveness_insufficient_data,
                source_shadowed: !shadowed_sources.is_empty(),
            },
            shadowed_sources,
            human_summary,
        };
        let built_entry = match build_skill_catalog_entry_snapshot(entry_input.clone()) {
            Ok(entry) => entry,
            Err(_) => {
                // Isolate single-entry metadata validation failures so one bad skill package
                // does not break the entire workspace catalog projection.
                let mut fallback = entry_input;
                fallback.display_name = stable_name.clone();
                fallback.description = "[omitted:unsafe_metadata]".to_owned();
                fallback.category = "uncategorized".to_owned();
                fallback.tags = Vec::new();
                fallback.package_version = None;
                fallback.manifest_sha256 = None;
                fallback.stages = Vec::new();
                fallback.exclusive_group = None;
                fallback.is_attachable = false;
                fallback.availability_input.authoring_diagnostics_present = true;
                fallback.human_summary = format!("{stable_name} metadata was sanitized.");
                build_skill_catalog_entry_snapshot(fallback).map_err(|error| {
                    anyhow::anyhow!("invalid skill catalog projection input: {}", error.field())
                })?
            }
        };
        entries.push(built_entry);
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
            feedback: None,
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![SkillReasonCode::EffectivenessInsufficientData],
        };
    };
    SkillCatalogEffectivenessSummaryInput {
        feedback: None,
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
