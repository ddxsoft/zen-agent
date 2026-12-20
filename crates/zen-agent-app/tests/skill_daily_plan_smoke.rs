use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, RwLock,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_app::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection,
    evaluate_skill_recommendations, focused_plan_from_catalog, recommended_plan_from_snapshot,
    validate_preview_skill_daily_plan_request, validate_recommend_skills_request,
    PreviewSkillDailyPlanRequest, RecommendSkillsRequest, RuntimeTestBuilder,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogEffectivenessSummaryInput,
    SkillCatalogEntryIdentityInput, SkillCatalogEntrySnapshot, SkillCatalogEntrySnapshotInput,
    SkillCatalogLifecycleSummaryInput, SkillCatalogProjection, SkillCatalogReadinessSummaryInput,
    SkillCatalogScopeSnapshot, SkillDailyPlanError,
};
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillActionReasonCode, SkillAuthoringDiagnostics,
    SkillAvailability, SkillAvailabilityEvaluationInput, SkillContextBlock, SkillDescriptor,
    SkillEffectivenessFeedbackSnapshot, SkillEffectivenessPosture, SkillEffectivenessSnapshotInput,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFileViewDescriptor,
    SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind, SkillReasonCode,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageCatalogSourceRevision, SkillPackageExportDescriptor,
    SkillPackageExportRequest,
};
#[test]
fn adapter_focus_projects_exact_catalog_truth() {
    let request = validated_focus_request("skill.pdf");
    let catalog = catalog_fixture(vec![catalog_entry(
        "skill.pdf",
        "PDF",
        SkillAvailabilityEvaluationInput::default(),
    )]);

    let plan = focused_plan_from_catalog(&request, &catalog, timestamp(20)).unwrap();

    assert_eq!(plan.catalog_generated_at(), catalog.generated_at());
    assert_eq!(plan.generated_at(), timestamp(20));
    assert_eq!(plan.items().len(), 1);
    assert_eq!(plan.items()[0].stable_name(), "skill.pdf");
    assert_eq!(plan.items()[0].availability(), &SkillAvailability::Ready);
    assert_eq!(
        plan.items()[0].next_action(),
        &SkillActionReasonCode::UseActiveVersion
    );
    assert_eq!(
        plan.items()[0]
            .effectiveness()
            .expect("effectiveness snapshot")
            .helpful_count,
        1
    );
    assert_eq!(
        plan.items()[0].reason_codes(),
        &[SkillReasonCode::ActiveVersionReady]
    );
}

#[test]
fn adapter_focus_returns_typed_not_found() {
    let error = focused_plan_from_catalog(
        &validated_focus_request("skill.missing"),
        &catalog_fixture(vec![]),
        timestamp(20),
    )
    .unwrap_err();

    assert_eq!(
        error,
        SkillDailyPlanError::SkillNotFound {
            stable_name: "skill.missing".into()
        }
    );
}

#[test]
fn adapter_recommendation_preserves_order_scores_and_unknown_names() {
    let request = validated_recommendation_request();
    let recommendation_request = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "pdf".into(),
        session_id: None,
        active_skill_names: vec!["skill.unknown".into()],
        limit: 5,
    })
    .unwrap();
    let catalog = catalog_fixture(vec![
        catalog_entry(
            "skill.z",
            "PDF Z",
            SkillAvailabilityEvaluationInput::default(),
        ),
        catalog_entry(
            "skill.a",
            "PDF A",
            SkillAvailabilityEvaluationInput::default(),
        ),
    ]);
    let recommendation = evaluate_skill_recommendations(&recommendation_request, &catalog);

    let plan = recommended_plan_from_snapshot(&request, &recommendation, timestamp(30)).unwrap();

    assert_eq!(
        plan.items()
            .iter()
            .map(|item| item.stable_name())
            .collect::<Vec<_>>(),
        recommendation
            .entries()
            .iter()
            .map(|entry| entry.identity().stable_name())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        plan.items()
            .iter()
            .map(|item| item.recommendation_score())
            .collect::<Vec<_>>(),
        recommendation
            .entries()
            .iter()
            .map(|entry| Some(entry.final_score()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        plan.unknown_active_skill_names(),
        recommendation.unknown_active_skill_names()
    );
}

fn validated_focus_request(
    stable_name: &str,
) -> zen_agent_app::ValidatedPreviewSkillDailyPlanRequest {
    validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: Some(stable_name.into()),
        prompt_preview: None,
        active_skill_names: vec!["skill.active".into()],
        limit: 5,
    })
    .unwrap()
}

fn validated_recommendation_request() -> zen_agent_app::ValidatedPreviewSkillDailyPlanRequest {
    validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("pdf".into()),
        active_skill_names: vec!["skill.active".into()],
        limit: 5,
    })
    .unwrap()
}

fn catalog_fixture(entries: Vec<SkillCatalogEntrySnapshot>) -> SkillCatalogProjection {
    build_skill_catalog_projection(
        SkillCatalogScopeSnapshot::new("workspace", vec![], "ready"),
        entries,
        timestamp(10),
    )
}

fn catalog_entry(
    stable_name: &str,
    display_name: &str,
    availability_input: SkillAvailabilityEvaluationInput,
) -> SkillCatalogEntrySnapshot {
    build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentityInput {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace-skills".to_owned(),
            relative_package_path: Some(format!("skills/{stable_name}")),
            stable_name: stable_name.to_owned(),
        },
        display_name: display_name.to_owned(),
        description: "PDF helper for daily planning.".to_owned(),
        category: "documents".to_owned(),
        tags: vec!["pdf".to_owned()],
        format: SkillPackageFormat::DirectorySkillPackage,
        runtime_state: "enabled".to_owned(),
        scan_verdict: SkillPackageScanVerdict::Allow,
        is_attachable: true,
        diagnostics: SkillCatalogDiagnosticsSummaryInput {
            posture: "ok".to_owned(),
            highest_severity: None,
            reason_codes: vec![],
            issue_count: 0,
            source_categories: vec![],
        },
        readiness: SkillCatalogReadinessSummaryInput {
            posture: "ready".to_owned(),
            missing_requirement_kinds: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
        },
        effectiveness: SkillCatalogEffectivenessSummaryInput {
            feedback: Some(
                SkillEffectivenessFeedbackSnapshot::new(SkillEffectivenessSnapshotInput {
                    stable_skill_name: stable_name.to_owned(),
                    lifecycle_version_id: None,
                    generated_at: OffsetDateTime::UNIX_EPOCH,
                    recommended_count: 0,
                    selected_count: 0,
                    attached_count: 0,
                    skipped_reason_histogram: Vec::new(),
                    succeeded_outcome_count: 0,
                    failed_outcome_count: 0,
                    helpful_count: 1,
                    unhelpful_count: 0,
                    needs_review_count: 0,
                    posture: SkillEffectivenessPosture::InsufficientData,
                    reason_codes: Vec::new(),
                    next_action: SkillActionReasonCode::GatherEffectivenessEvidence,
                    latest_positive_evidence: Vec::new(),
                    latest_negative_evidence: Vec::new(),
                })
                .unwrap(),
            ),
            posture: "measured".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![],
        },
        lifecycle: SkillCatalogLifecycleSummaryInput {
            has_registry_entry: true,
            has_active_version: true,
            rollback_available: false,
            readiness_posture: "ready".to_owned(),
        },
        availability_input,
        shadowed_sources: vec![],
        package_version: None,
        manifest_sha256: None,
        stages: Vec::new(),
        exclusive_group: None,
        human_summary: format!("{display_name} is ready."),
    })
    .unwrap()
}

fn timestamp(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).unwrap()
}

#[tokio::test]
async fn plan_focus_reads_catalog_once_without_recommendation() -> Result<()> {
    let catalog = CountingSkillCatalog::with_packages(vec![package(
        "skill.pdf",
        "Read PDF files.",
        "documents",
        vec!["pdf"],
    )]);
    let app = runtime_with_catalog(catalog.clone()).await?;

    let plan = app
        .extensions()
        .preview_skill_daily_plan(focus_request("skill.pdf"))
        .await?;

    assert_eq!(plan.items()[0].stable_name(), "skill.pdf");
    assert_eq!(catalog.projection_candidate_count(), 1);
    Ok(())
}

#[tokio::test]
async fn plan_recommendation_delegates_once_and_preserves_service_order() -> Result<()> {
    let catalog = CountingSkillCatalog::with_packages(vec![
        package(
            "skill.pdf-z",
            "Summarize PDF documents.",
            "documents",
            vec!["pdf", "summarize"],
        ),
        package(
            "skill.pdf-a",
            "Read PDF invoices.",
            "documents",
            vec!["pdf", "invoice"],
        ),
    ]);
    let app = runtime_with_catalog(catalog.clone()).await?;

    let plan = app
        .extensions()
        .preview_skill_daily_plan(recommendation_request("pdf"))
        .await?;

    assert_eq!(plan.items().len(), 2);
    assert_eq!(catalog.projection_candidate_count(), 1);
    assert_eq!(
        plan.items()
            .iter()
            .map(|item| item.stable_name())
            .collect::<Vec<_>>(),
        vec!["skill.pdf-a", "skill.pdf-z"]
    );
    assert_eq!(plan.items()[0].recommendation_score(), Some(20));
    Ok(())
}

#[tokio::test]
async fn plan_validation_errors_downcast_without_catalog_scan() -> Result<()> {
    let catalog = CountingSkillCatalog::with_packages(vec![package(
        "skill.pdf",
        "Read PDF files.",
        "documents",
        vec!["pdf"],
    )]);
    let app = runtime_with_catalog(catalog.clone()).await?;

    let error = app
        .extensions()
        .preview_skill_daily_plan(PreviewSkillDailyPlanRequest {
            workspace_id: "workspace".into(),
            focus_skill_name: Some("skill.pdf".into()),
            prompt_preview: Some("pdf".into()),
            active_skill_names: vec![],
            limit: 5,
        })
        .await
        .expect_err("both modes must be rejected");

    assert!(matches!(
        error.downcast_ref::<SkillDailyPlanError>(),
        Some(SkillDailyPlanError::Validation(_))
    ));
    assert_eq!(catalog.projection_candidate_count(), 0);
    Ok(())
}

#[tokio::test]
async fn plan_focus_missing_skill_downcasts_to_typed_not_found() -> Result<()> {
    let catalog = CountingSkillCatalog::with_packages(vec![]);
    let app = runtime_with_catalog(catalog).await?;

    let error = app
        .extensions()
        .preview_skill_daily_plan(focus_request("skill.missing"))
        .await
        .expect_err("missing focus target must be typed");

    assert_eq!(
        error.downcast_ref::<SkillDailyPlanError>(),
        Some(&SkillDailyPlanError::SkillNotFound {
            stable_name: "skill.missing".into()
        })
    );
    Ok(())
}

fn focus_request(stable_name: &str) -> PreviewSkillDailyPlanRequest {
    PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: Some(stable_name.into()),
        prompt_preview: None,
        active_skill_names: vec![],
        limit: 5,
    }
}

fn recommendation_request(prompt_preview: &str) -> PreviewSkillDailyPlanRequest {
    PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some(prompt_preview.into()),
        active_skill_names: vec![],
        limit: 5,
    }
}

async fn runtime_with_catalog(catalog: CountingSkillCatalog) -> Result<zen_agent_app::ZenAgentApp> {
    RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await
}

#[tokio::test]
async fn effective_turn_reuses_one_snapshot_for_one_and_eight_skills() -> Result<()> {
    for count in [1, 8] {
        let packages: Vec<_> = (0..count)
            .map(|index| {
                package(
                    &format!("skill.counting.{index}"),
                    "Small safe context",
                    "test",
                    vec![],
                )
            })
            .collect();
        let catalog = CountingSkillCatalog::with_packages(packages);
        let app = runtime_with_catalog(catalog.clone()).await?;
        let session = app.session().start_session().await?;
        for index in 0..count {
            app.attach_session_skill_direct_for_test(
                zen_agent_app::AttachSessionSkillDirectRequest {
                    session_id: session.session_id.clone(),
                    skill_name: format!("skill.counting.{index}"),
                    expected_revision: index as u64,
                    operator_source: zen_agent_app::SessionSkillOperatorSource::Api,
                },
            )
            .await?;
        }
        catalog
            .inner
            .projection_candidate_count
            .store(0, Ordering::SeqCst);
        app.session()
            .submit_prompt(session.session_id.clone(), "Summarize briefly.".to_owned())
            .await?;
        assert_eq!(
            catalog.projection_candidate_count(),
            1,
            "a turn with {count} skills loads one evaluation snapshot"
        );
        let events = app
            .session_event_watch_runner()
            .list_runtime_events_after_bounded(session.session_id, 0, 128)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == "SkillContextAttached")
                .count(),
            count
        );
    }
    Ok(())
}

fn package(
    name: &str,
    description: &str,
    category: &str,
    tags: Vec<&str>,
) -> SkillPackageDescriptor {
    SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: name.to_owned(),
            description: description.to_owned(),
            version: "1.0.0".to_owned(),
            category: category.to_owned(),
            tags: tags.into_iter().map(str::to_owned).collect(),
        },
        source: SkillPackageSource {
            kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some(format!("skills/{name}")),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness::default(),
        context_blocks: vec![SkillContextBlock::new(name, description)],
        linked_files: vec![],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Allow,
            reasons: vec![],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    }
}

#[derive(Debug, Clone)]
struct CountingSkillCatalog {
    inner: Arc<CountingSkillCatalogInner>,
}

#[derive(Debug)]
struct CountingSkillCatalogInner {
    packages: RwLock<Vec<SkillPackageDescriptor>>,
    projection_candidate_count: AtomicUsize,
    list_skill_packages_count: AtomicUsize,
    source_revision_count: AtomicUsize,
}

impl CountingSkillCatalog {
    fn with_packages(packages: Vec<SkillPackageDescriptor>) -> Self {
        Self {
            inner: Arc::new(CountingSkillCatalogInner {
                packages: RwLock::new(packages),
                projection_candidate_count: AtomicUsize::new(0),
                list_skill_packages_count: AtomicUsize::new(0),
                source_revision_count: AtomicUsize::new(0),
            }),
        }
    }

    fn projection_candidate_count(&self) -> usize {
        self.inner.projection_candidate_count.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ExtensionCatalogPort for CountingSkillCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_gateway(&self, _: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(None)
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(Vec::new())
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_skill(&self, _: &str) -> Result<Option<SkillDescriptor>> {
        Ok(None)
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        self.inner
            .list_skill_packages_count
            .fetch_add(1, Ordering::SeqCst);
        Ok(self.inner.packages.read().expect("packages lock").clone())
    }

    async fn list_skill_package_projection_candidates(
        &self,
    ) -> Result<Vec<SkillPackageDescriptor>> {
        self.inner
            .projection_candidate_count
            .fetch_add(1, Ordering::SeqCst);
        Ok(self.inner.packages.read().expect("packages lock").clone())
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<SkillPackageCatalogSourceRevision>> {
        self.inner
            .source_revision_count
            .fetch_add(1, Ordering::SeqCst);
        Ok(vec![SkillPackageCatalogSourceRevision {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            source_fingerprint: "rev-1".to_owned(),
        }])
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .inner
            .packages
            .read()
            .expect("packages lock")
            .iter()
            .find(|package| package.metadata.name == skill_name)
            .cloned())
    }

    async fn list_skill_authoring_diagnostics(&self) -> Result<Vec<SkillAuthoringDiagnostics>> {
        Ok(Vec::new())
    }

    async fn view_skill_package_file(
        &self,
        _: &str,
        _: &str,
        _: u64,
    ) -> Result<Option<SkillPackageFileViewDescriptor>> {
        Ok(None)
    }

    async fn export_skill_package(
        &self,
        _: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        Err(anyhow!(
            "export is not supported by daily plan test catalog"
        ))
    }
}
