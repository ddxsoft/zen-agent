use zen_agent_app::{
    build_skill_authoring_check_snapshot, build_skill_authoring_dry_run_snapshot,
    evaluate_skill_package_attachment, project_skill_authoring_render,
    render_available_skill_index, render_skill_context, SkillAttachmentDecision,
    SkillAttachmentPolicy, SkillAuthoringBlockSummaryInput, SkillAuthoringRequirementInput,
    SkillAuthoringWouldRequireInput, SkillIndexEntry, SkillRuntimeEnvironmentSnapshot,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAuthoringBudgetPosture, SkillAuthoringRequirementKind,
    SkillAuthoringSimulationPosture, SkillAuthoringWouldRequireKind, SkillContextBlock,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat, SkillPackageMetadata,
    SkillPackageReadiness, SkillPackageScanReport, SkillPackageScanVerdict, SkillPackageSource,
    SkillPackageSourceKind, SkillReasonCode,
};

fn environment() -> SkillRuntimeEnvironmentSnapshot {
    SkillRuntimeEnvironmentSnapshot {
        platform: "windows".to_owned(),
        available_tools: vec!["native.echo".to_owned()],
        available_toolsets: vec!["native".to_owned()],
        configured_environment_variables: vec![],
        configured_config_keys: vec![],
    }
}

fn package(name: &str) -> SkillPackageDescriptor {
    SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: name.to_owned(),
            description: "Test package.".to_owned(),
            version: "1.0.0".to_owned(),
            category: "test".to_owned(),
            tags: vec![],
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
        context_blocks: vec![SkillContextBlock::new(name, "Use the test skill.")],
        linked_files: vec![],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Allow,
            reasons: vec![],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    }
}

fn skip_reason(package: SkillPackageDescriptor) -> String {
    match evaluate_skill_package_attachment(
        package,
        &environment(),
        &SkillAttachmentPolicy::default(),
    ) {
        SkillAttachmentDecision::Skip(skipped) => skipped.reason_code,
        SkillAttachmentDecision::Attach(_) => panic!("expected package to be skipped"),
    }
}

#[test]
fn shared_attachment_evaluator_attaches_the_same_blocks_as_production() {
    let package = package("skill.allowed");
    let expected_blocks = package.context_blocks.clone();

    match evaluate_skill_package_attachment(
        package,
        &environment(),
        &SkillAttachmentPolicy::default(),
    ) {
        SkillAttachmentDecision::Attach(attachment) => {
            assert_eq!(attachment.skill_name, "skill.allowed");
            assert_eq!(attachment.blocks, expected_blocks);
            assert_eq!(attachment.source, "filesystem");
            assert_eq!(attachment.version.as_deref(), Some("1.0.0"));
            assert_eq!(
                attachment.provenance.as_deref(),
                Some("skills/skill.allowed")
            );
        }
        SkillAttachmentDecision::Skip(skipped) => panic!("unexpected skip: {skipped:?}"),
    }
}

#[test]
fn shared_attachment_evaluator_preserves_blocked_setup_and_missing_tool_precedence() {
    let mut blocked = package("skill.precedence.blocked");
    blocked.scan.verdict = SkillPackageScanVerdict::Block;
    blocked.readiness.required_environment_variables = vec!["MISSING_ENV".to_owned()];
    blocked.conditions.requires_tools = vec!["missing.tool".to_owned()];
    assert_eq!(skip_reason(blocked), "blocked_scan");

    let mut setup = package("skill.precedence.setup");
    setup.readiness.required_environment_variables = vec!["MISSING_ENV".to_owned()];
    assert_eq!(skip_reason(setup), "setup_needed");

    let mut missing_tool = package("skill.precedence.tool");
    missing_tool.conditions.requires_tools = vec!["missing.tool".to_owned()];
    assert_eq!(skip_reason(missing_tool), "missing_required_tool");
}

#[test]
fn shared_attachment_evaluator_preserves_fallback_and_platform_decisions() {
    let mut fallback = package("skill.fallback");
    fallback.conditions.fallback_for_toolsets = vec!["native".to_owned()];
    assert_eq!(skip_reason(fallback), "fallback_toolset_available");

    let mut platform = package("skill.platform");
    platform.conditions.platforms = vec!["linux".to_owned()];
    assert_eq!(skip_reason(platform), "platform_mismatch");
}

fn clean_check() -> zen_agent_app::SkillAuthoringCheckSnapshot {
    build_skill_authoring_check_snapshot(
        "workspace-1".into(),
        "skill-allowed".into(),
        "sha256:abc".into(),
        vec![],
        SkillActionReasonCode::DryRunSkillPackage,
    )
    .unwrap()
}

#[test]
fn shared_renderer_matches_production_skill_block_and_index_text() {
    let blocks = vec![SkillContextBlock::new("Review", "Inspect the API.")];
    assert_eq!(
        render_skill_context(&blocks),
        "\n\nLoaded skill blocks:\n- Review: Inspect the API.\n"
    );
    let index = vec![SkillIndexEntry {
        name: "rust-review".into(),
        description: "Review Rust APIs safely.".into(),
        source: "workspace".into(),
        category: "engineering".into(),
        scan_verdict: "Allow".into(),
        readiness_state: "ready".into(),
        is_attachable: true,
    }];
    assert_eq!(
        render_available_skill_index(&index),
        "\n\nAvailable local skills:\n- rust-review [source=workspace category=engineering scan=Allow readiness=ready attachable=true]: Review Rust APIs safely.\n"
    );
}

#[test]
fn dry_run_render_projection_reports_bytes_tokens_digest_and_budget_posture() {
    let projection = project_skill_authoring_render(
        &[SkillContextBlock::new("Review", "Inspect the API.")],
        &[],
    );
    assert_eq!(
        projection.estimated_bytes as usize,
        projection.rendered.len()
    );
    assert_eq!(
        projection.estimated_tokens,
        projection.estimated_bytes.div_ceil(4)
    );
    assert_eq!(projection.limit_bytes, 16 * 1024);
    assert!(projection.digest.starts_with("sha256:"));
    assert_eq!(
        projection.budget_posture,
        SkillAuthoringBudgetPosture::WithinLimit
    );
    let over = project_skill_authoring_render(
        &[SkillContextBlock::new("Large", "x".repeat(16 * 1024))],
        &[],
    );
    assert_eq!(
        over.budget_posture,
        SkillAuthoringBudgetPosture::ExceedsLimit
    );

    let cjk = project_skill_authoring_render(
        &[SkillContextBlock::new(
            "中文技能",
            "整理每日会议纪要并输出重点行动项。".repeat(20),
        )],
        &[],
    );
    assert!(
        cjk.estimated_tokens >= 320,
        "CJK token estimation must not underestimate by 4-6x: got {}",
        cjk.estimated_tokens
    );
}

#[test]
fn dry_run_snapshot_sorts_blocks_requirements_and_would_require_evidence() {
    let snapshot = build_skill_authoring_dry_run_snapshot(
        clean_check(),
        SkillAuthoringSimulationPosture::SetupNeeded,
        vec![SkillReasonCode::SetupRequired],
        vec![
            SkillAuthoringBlockSummaryInput {
                title: "Skipped".into(),
                estimated_bytes: 7,
                included: false,
                reason: Some(SkillReasonCode::RequiredToolMissing),
            },
            SkillAuthoringBlockSummaryInput {
                title: "Included".into(),
                estimated_bytes: 8,
                included: true,
                reason: None,
            },
        ],
        "preview".into(),
        "sha256:def".into(),
        7,
        2,
        16 * 1024,
        SkillAuthoringBudgetPosture::WithinLimit,
        vec![
            SkillAuthoringRequirementInput {
                kind: SkillAuthoringRequirementKind::Toolset,
                name: "browser".into(),
                available: false,
            },
            SkillAuthoringRequirementInput {
                kind: SkillAuthoringRequirementKind::Tool,
                name: "native.echo".into(),
                available: true,
            },
        ],
        vec![SkillAuthoringWouldRequireInput {
            kind: SkillAuthoringWouldRequireKind::Readiness,
            reason: SkillReasonCode::SetupRequired,
        }],
    )
    .unwrap();
    assert_eq!(snapshot.blocks()[0].title(), "Included");
    assert_eq!(snapshot.requirements()[0].name(), "native.echo");
    assert_eq!(snapshot.would_require().len(), 1);
    assert_eq!(
        snapshot.simulation_posture(),
        &SkillAuthoringSimulationPosture::SetupNeeded
    );
}

#[test]
fn dry_run_snapshot_bounds_preview_and_rejects_secret_or_absolute_path_content() {
    let build = |preview: String| {
        build_skill_authoring_dry_run_snapshot(
            clean_check(),
            SkillAuthoringSimulationPosture::Attachable,
            vec![],
            vec![],
            preview,
            "sha256:def".into(),
            2048,
            512,
            16 * 1024,
            SkillAuthoringBudgetPosture::WithinLimit,
            vec![],
            vec![],
        )
    };
    let bounded = build(format!("{}界", "a".repeat(1022))).unwrap();
    assert!(bounded.rendered_preview().len() <= 1024);
    assert!(build("api_key=secret".into()).is_err());
    assert!(build("C:\\workspace\\secret.txt".into()).is_err());
}

#[derive(Default)]
struct DryRunCatalog {
    calls: std::sync::Mutex<Vec<String>>,
}
#[async_trait::async_trait]
impl zen_agent_ports::ExtensionCatalogPort for DryRunCatalog {
    async fn list_gateways(&self) -> anyhow::Result<Vec<zen_agent_domain::GatewayDescriptor>> {
        Ok(vec![])
    }
    async fn get_gateway(
        &self,
        _: &str,
    ) -> anyhow::Result<Option<zen_agent_domain::GatewayDescriptor>> {
        Ok(None)
    }
    async fn list_plugins(&self) -> anyhow::Result<Vec<zen_agent_domain::PluginDescriptor>> {
        Ok(vec![])
    }
    async fn list_skills(&self) -> anyhow::Result<Vec<zen_agent_domain::SkillDescriptor>> {
        Ok(vec![])
    }
    async fn get_skill(
        &self,
        _: &str,
    ) -> anyhow::Result<Option<zen_agent_domain::SkillDescriptor>> {
        Ok(None)
    }
    async fn list_skill_packages(&self) -> anyhow::Result<Vec<SkillPackageDescriptor>> {
        Ok(vec![package("skill-allowed")])
    }
    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_ports::SkillPackageCatalogSourceRevision>> {
        self.calls.lock().unwrap().push("revisions".into());
        Ok(vec![zen_agent_ports::SkillPackageCatalogSourceRevision {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".into(),
            source_fingerprint: "sha256:abc".into(),
        }])
    }
    async fn get_skill_package(
        &self,
        name: &str,
    ) -> anyhow::Result<Option<SkillPackageDescriptor>> {
        self.calls.lock().unwrap().push(format!("package:{name}"));
        Ok(Some(package(name)))
    }
    async fn get_skill_authoring_diagnostics(
        &self,
        name: &str,
    ) -> anyhow::Result<Option<zen_agent_domain::SkillAuthoringDiagnostics>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("diagnostics:{name}"));
        Ok(None)
    }
    async fn view_skill_package_file(
        &self,
        _: &str,
        _: &str,
        _: u64,
    ) -> anyhow::Result<Option<zen_agent_domain::SkillPackageFileViewDescriptor>> {
        Ok(None)
    }
    async fn export_skill_package(
        &self,
        _: zen_agent_ports::SkillPackageExportRequest,
    ) -> anyhow::Result<zen_agent_ports::SkillPackageExportDescriptor> {
        anyhow::bail!("read only")
    }
}
#[derive(Default)]
struct DryRunTools {
    calls: std::sync::atomic::AtomicUsize,
}
#[async_trait::async_trait]
impl zen_agent_ports::ToolRegistryPort for DryRunTools {
    async fn list_tools(
        &self,
        _: zen_agent_ports::ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(vec![])
    }
    async fn get_tool(&self, _: &str) -> anyhow::Result<Option<zen_agent_domain::ToolSpec>> {
        Ok(None)
    }
}

#[tokio::test]
async fn dry_run_uses_one_fresh_truth_read_and_never_calls_writer() {
    let catalog = std::sync::Arc::new(DryRunCatalog::default());
    let tools = std::sync::Arc::new(DryRunTools::default());
    let request = zen_agent_app::validate_dry_run_skill_package_request(
        zen_agent_app::DryRunSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "skill-allowed".into(),
            fixture_prompt: "fixture only".into(),
        },
    )
    .unwrap();
    let snapshot =
        zen_agent_app::dry_run_skill_package_fresh(catalog.clone(), tools.clone(), request)
            .await
            .unwrap();
    assert_eq!(
        snapshot.simulation_posture(),
        &SkillAuthoringSimulationPosture::Attachable
    );
    assert_eq!(
        catalog.calls.lock().unwrap().as_slice(),
        [
            "revisions",
            "package:skill-allowed",
            "diagnostics:skill-allowed"
        ]
    );
    assert_eq!(tools.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!snapshot.rendered_preview().contains("fixture only"));

    let matching_request = zen_agent_app::validate_dry_run_skill_package_request(
        zen_agent_app::DryRunSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "skill-allowed".into(),
            fixture_prompt: "run the test package".into(),
        },
    )
    .unwrap();
    let matching_snapshot = zen_agent_app::dry_run_skill_package_fresh(
        catalog.clone(),
        tools.clone(),
        matching_request,
    )
    .await
    .unwrap();
    assert_ne!(
        snapshot.rendered_digest(),
        matching_snapshot.rendered_digest()
    );
    assert!(matching_snapshot
        .attachment_reasons()
        .iter()
        .any(|r| r.as_str() == "skill.authoring.fixture_prompt_matched"));
    assert!(snapshot
        .attachment_reasons()
        .iter()
        .any(|r| r.as_str() == "skill.authoring.fixture_prompt_unmatched"));
}
