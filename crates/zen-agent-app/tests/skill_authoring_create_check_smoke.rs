use anyhow::Result;
use zen_agent_app::{
    check_skill_package_fresh, render_skill_package_template, validate_check_skill_package_request,
    validate_create_skill_package_request, CheckSkillPackageRequest, CreateSkillPackageRequest,
    SkillAuthoringCheckError,
};

#[test]
fn create_template_is_deterministic_minimal_and_safe() -> Result<()> {
    let request = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
        description: "  Help with docs.  ".into(),
        category: Some("Writing".into()),
        tags: vec!["Docs".into(), "docs".into(), "Review".into()],
    })?;
    let first = render_skill_package_template(&request);
    let second = render_skill_package_template(&request);
    assert_eq!(first, second);
    let text = String::from_utf8(first)?;
    assert!(text.contains("name: docs-helper"));
    assert!(text.contains("version: 0.1.0"));
    for heading in ["# Purpose", "# When to use", "# Instructions", "# Examples"] {
        assert!(text.contains(heading));
    }

    let no_category = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "ops-helper".into(),
        description: "Help with ops.".into(),
        category: None,
        tags: vec![],
    })?;
    let no_category_text = String::from_utf8(render_skill_package_template(&no_category))?;
    assert!(no_category_text.contains("category: general"));

    for forbidden in [
        "EXECUTABLES.json",
        "mcp",
        "credential",
        "bootstrap",
        "script:",
    ] {
        assert!(!text
            .to_ascii_lowercase()
            .contains(&forbidden.to_ascii_lowercase()));
    }
    Ok(())
}
#[tokio::test]
async fn create_template_is_catalog_recognizable_after_writer_publication() -> Result<()> {
    use zen_agent_ports::{ExtensionCatalogPort, SkillPackageWriteRequest, SkillPackageWriterPort};

    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent/skills");
    let writer = zen_agent_adapters::FilesystemSkillPackageWriter::default();

    let request = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
        description: "Help with docs.".into(),
        category: Some("Writing".into()),
        tags: vec!["Docs".into(), "docs".into(), "Review".into()],
    })?;
    writer
        .create_new(SkillPackageWriteRequest {
            workspace_root: temp.path().to_path_buf(),
            name: request.name().to_owned(),
            skill_md: render_skill_package_template(&request),
        })
        .await?;

    let no_category = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "ops-helper".into(),
        description: "Help with ops.".into(),
        category: None,
        tags: vec![],
    })?;
    writer
        .create_new(SkillPackageWriteRequest {
            workspace_root: temp.path().to_path_buf(),
            name: no_category.name().to_owned(),
            skill_md: render_skill_package_template(&no_category),
        })
        .await?;

    let catalog =
        zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, temp.path().join("skills"));
    let package = catalog
        .get_skill_package("docs-helper")
        .await?
        .expect("docs-helper package");
    assert_eq!(package.metadata.name, "docs-helper");
    assert_eq!(package.metadata.version, "0.1.0");
    assert_eq!(package.metadata.category, "writing");
    assert_eq!(package.metadata.tags, vec!["docs", "review"]);
    assert_eq!(package.context_blocks.len(), 1);
    let section_count = ["# Purpose", "# When to use", "# Instructions", "# Examples"]
        .into_iter()
        .filter(|heading| package.context_blocks[0].content.contains(heading))
        .count();
    assert_eq!(section_count, 4);

    let ops = catalog
        .get_skill_package("ops-helper")
        .await?
        .expect("ops-helper package");
    assert_eq!(ops.metadata.category, "general");
    Ok(())
}
#[tokio::test]
async fn check_reads_catalog_on_every_request_and_never_uses_a_stale_snapshot() -> Result<()> {
    let catalog = std::sync::Arc::new(ScriptedCatalog::with_package(package("docs-helper")));
    let request = validate_check_skill_package_request(CheckSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
    })?;

    let first = check_skill_package_fresh(catalog.clone(), request.clone()).await?;
    let second = check_skill_package_fresh(catalog.clone(), request).await?;

    assert_ne!(first.catalog_fingerprint(), second.catalog_fingerprint());
    assert_eq!(
        catalog.calls(),
        vec![
            "revisions",
            "package:docs-helper",
            "diagnostics:docs-helper",
            "revisions",
            "package:docs-helper",
            "diagnostics:docs-helper",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn check_maps_metadata_linked_file_secret_script_and_readiness_issues_stably() -> Result<()> {
    let mut package = package("docs-helper");
    package.metadata.name = "docs-helper-renamed".to_owned();
    package.scan.verdict = zen_agent_domain::SkillPackageScanVerdict::Warn;
    package.scan.reasons = vec!["script file present: bin/run.ps1".to_owned()];
    package.linked_files = vec![zen_agent_domain::SkillLinkedFileDescriptor {
        relative_path: "references/unsafe.md".to_owned(),
        kind: zen_agent_domain::SkillLinkedFileKind::Reference,
        size_bytes: 12,
        scan_state: zen_agent_domain::SkillLinkedFileScanState::Block,
        reasons: vec!["prompt injection pattern".to_owned()],
    }];
    package.readiness.required_environment_variables = vec!["DOCS_TOKEN".to_owned()];
    package.readiness.required_config_keys = vec!["docs.endpoint".to_owned()];
    package.conditions.requires_tools = vec!["runtime.tool".to_owned()];
    package.is_attachable = false;
    let diagnostics = zen_agent_domain::SkillAuthoringDiagnostics::new(
        "docs-helper",
        "skills/docs-helper",
        vec![zen_agent_domain::SkillAuthoringDiagnosticIssue {
            severity: zen_agent_domain::SkillAuthoringDiagnosticSeverity::Error,
            reason_code:
                zen_agent_domain::SkillAuthoringDiagnosticReasonCode::ExecutableSecretValuePresent,
            source: Some("SKILL.md".to_owned()),
            message: "Manifest contains a secret-like value.".to_owned(),
            next_action: "fix".to_owned(),
        }],
    );
    let catalog =
        std::sync::Arc::new(ScriptedCatalog::with_package(package).with_diagnostics(diagnostics));
    let request = validate_check_skill_package_request(CheckSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
    })?;

    let snapshot = check_skill_package_fresh(catalog, request).await?;
    let codes = snapshot
        .issues()
        .iter()
        .map(|issue| issue.code().as_str().to_owned())
        .collect::<Vec<_>>();

    assert!(codes.contains(
        &zen_agent_domain::SkillAuthoringIssueCode::MetadataNameMismatch
            .as_str()
            .to_owned()
    ));
    assert!(codes.contains(
        &zen_agent_domain::SkillAuthoringIssueCode::LinkedFileUnsafe
            .as_str()
            .to_owned()
    ));
    assert!(codes.contains(
        &zen_agent_domain::SkillAuthoringIssueCode::ScriptPresent
            .as_str()
            .to_owned()
    ));
    assert!(codes.contains(
        &zen_agent_domain::SkillAuthoringIssueCode::SecretLikeContent
            .as_str()
            .to_owned()
    ));
    assert!(codes.contains(
        &zen_agent_domain::SkillAuthoringIssueCode::RequiredRuntimeMissing
            .as_str()
            .to_owned()
    ));
    assert!(!codes.contains(
        &zen_agent_domain::SkillAuthoringIssueCode::RequiredToolMissing
            .as_str()
            .to_owned()
    ));
    assert_eq!(snapshot.counts().errors(), 3);
    assert_eq!(snapshot.counts().warnings(), 3);
    Ok(())
}

#[tokio::test]
async fn check_reports_missing_skill_without_inventing_a_package() -> Result<()> {
    let catalog = std::sync::Arc::new(ScriptedCatalog::default());
    let request = validate_check_skill_package_request(CheckSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
    })?;

    let error = check_skill_package_fresh(catalog, request)
        .await
        .unwrap_err();

    assert_eq!(
        error,
        SkillAuthoringCheckError::NotFound {
            workspace_id: "workspace-1".to_owned(),
            stable_name: "docs-helper".to_owned(),
            next_action: zen_agent_domain::SkillActionReasonCode::CreateSkillPackage,
        }
    );
    Ok(())
}

#[tokio::test]
async fn check_redacts_absolute_paths_and_secret_like_messages() -> Result<()> {
    let diagnostics = zen_agent_domain::SkillAuthoringDiagnostics::new(
        "docs-helper",
        "skills/docs-helper",
        vec![zen_agent_domain::SkillAuthoringDiagnosticIssue {
            severity: zen_agent_domain::SkillAuthoringDiagnosticSeverity::Error,
            reason_code: zen_agent_domain::SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe,
            source: Some("C:\\workspace\\secret.txt".to_owned()),
            message: "api_key=sk-secret-value at C:\\workspace\\secret.txt".to_owned(),
            next_action: "fix".to_owned(),
        }],
    );
    let catalog = std::sync::Arc::new(
        ScriptedCatalog::with_package(package("docs-helper")).with_diagnostics(diagnostics),
    );
    let request = validate_check_skill_package_request(CheckSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
    })?;

    let snapshot = check_skill_package_fresh(catalog, request).await?;

    assert_eq!(snapshot.issues()[0].relative_source_path(), None);
    assert_eq!(
        snapshot.issues()[0].message(),
        "Catalog diagnostic redacted for safety."
    );
    Ok(())
}

#[derive(Default)]
struct ScriptedCatalog {
    package: std::sync::Mutex<Option<zen_agent_domain::SkillPackageDescriptor>>,
    diagnostics: std::sync::Mutex<Option<zen_agent_domain::SkillAuthoringDiagnostics>>,
    generation: std::sync::atomic::AtomicUsize,
    calls: std::sync::Mutex<Vec<String>>,
}

impl ScriptedCatalog {
    fn with_package(package: zen_agent_domain::SkillPackageDescriptor) -> Self {
        Self {
            package: std::sync::Mutex::new(Some(package)),
            ..Self::default()
        }
    }

    fn with_diagnostics(self, diagnostics: zen_agent_domain::SkillAuthoringDiagnostics) -> Self {
        *self.diagnostics.lock().unwrap() = Some(diagnostics);
        self
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn record(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }
}

#[async_trait::async_trait]
impl zen_agent_ports::ExtensionCatalogPort for ScriptedCatalog {
    async fn list_gateways(&self) -> Result<Vec<zen_agent_domain::GatewayDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_gateway(
        &self,
        _gateway_name: &str,
    ) -> Result<Option<zen_agent_domain::GatewayDescriptor>> {
        Ok(None)
    }

    async fn list_plugins(&self) -> Result<Vec<zen_agent_domain::PluginDescriptor>> {
        Ok(Vec::new())
    }

    async fn list_skills(&self) -> Result<Vec<zen_agent_domain::SkillDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_skill(
        &self,
        _skill_name: &str,
    ) -> Result<Option<zen_agent_domain::SkillDescriptor>> {
        Ok(None)
    }

    async fn list_skill_packages(&self) -> Result<Vec<zen_agent_domain::SkillPackageDescriptor>> {
        Ok(self.package.lock().unwrap().clone().into_iter().collect())
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<zen_agent_ports::SkillPackageCatalogSourceRevision>> {
        self.record("revisions");
        let generation = self
            .generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        Ok(vec![zen_agent_ports::SkillPackageCatalogSourceRevision {
            source_kind: zen_agent_domain::SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            source_fingerprint: format!("sha256:generation-{generation}"),
        }])
    }

    async fn get_skill_package(
        &self,
        skill_name: &str,
    ) -> Result<Option<zen_agent_domain::SkillPackageDescriptor>> {
        self.record(format!("package:{skill_name}"));
        Ok(self.package.lock().unwrap().clone())
    }

    async fn get_skill_authoring_diagnostics(
        &self,
        skill_name: &str,
    ) -> Result<Option<zen_agent_domain::SkillAuthoringDiagnostics>> {
        self.record(format!("diagnostics:{skill_name}"));
        Ok(self.diagnostics.lock().unwrap().clone())
    }

    async fn view_skill_package_file(
        &self,
        _skill_name: &str,
        _relative_path: &str,
        _max_bytes: u64,
    ) -> Result<Option<zen_agent_domain::SkillPackageFileViewDescriptor>> {
        Ok(None)
    }

    async fn export_skill_package(
        &self,
        _request: zen_agent_ports::SkillPackageExportRequest,
    ) -> Result<zen_agent_ports::SkillPackageExportDescriptor> {
        anyhow::bail!("scripted catalog is read-only")
    }
}

fn package(name: &str) -> zen_agent_domain::SkillPackageDescriptor {
    zen_agent_domain::SkillPackageDescriptor {
        metadata: zen_agent_domain::SkillPackageMetadata {
            name: name.to_owned(),
            description: "Package".to_owned(),
            version: "0.1.0".to_owned(),
            category: "general".to_owned(),
            tags: Vec::new(),
        },
        source: zen_agent_domain::SkillPackageSource {
            kind: zen_agent_domain::SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some(format!("skills/{name}")),
        },
        format: zen_agent_domain::SkillPackageFormat::DirectorySkillPackage,
        conditions: zen_agent_domain::SkillPackageConditionSummary::default(),
        readiness: zen_agent_domain::SkillPackageReadiness::default(),
        context_blocks: vec![zen_agent_domain::SkillContextBlock::new(name, "body")],
        linked_files: Vec::new(),
        scan: zen_agent_domain::SkillPackageScanReport {
            verdict: zen_agent_domain::SkillPackageScanVerdict::Allow,
            reasons: Vec::new(),
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    }
}
