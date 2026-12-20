use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_app::{
    build_skill_catalog_entry_snapshot, build_skill_preview_snapshot,
    evaluate_skill_package_attachment, project_skill_preview_budget,
    project_skill_preview_tool_json, PreviewSkillForSessionRequest, SkillAttachmentPolicy,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogEffectivenessSummaryInput,
    SkillCatalogEntryIdentityInput, SkillCatalogEntrySnapshot, SkillCatalogEntrySnapshotInput,
    SkillCatalogLifecycleSummaryInput, SkillCatalogReadinessSummaryInput, SkillPreviewBuildInput,
    SkillPreviewPosture, SkillRuntimeEnvironmentSnapshot, MAX_SKILL_PREVIEW_INTENT_BYTES,
    MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES,
};
use zen_agent_domain::{
    SkillAttachmentBudgetPosture, SkillAttachmentBudgetProjection,
    SkillAvailabilityEvaluationInput, SkillContextBlock, SkillLinkedFileDescriptor,
    SkillLinkedFileKind, SkillLinkedFileScanState, SkillPackageConditionSummary,
    SkillPackageDescriptor, SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness,
    SkillPackageScanReport, SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind,
};

#[test]
fn skill_preview_request_validation_is_bounded_and_session_owned() -> Result<()> {
    let request = PreviewSkillForSessionRequest {
        session_id: uuid::Uuid::new_v4().to_string(),
        skill_name: " Skill.Safe-Execution ".to_owned(),
        intent_summary: Some(" inspect safety posture ".to_owned()),
    };

    let validated = request.validate()?;
    assert_eq!(validated.skill_name().as_str(), "skill.safe-execution");
    assert_eq!(validated.intent_summary(), Some("inspect safety posture"));

    let oversized = PreviewSkillForSessionRequest {
        session_id: uuid::Uuid::new_v4().to_string(),
        skill_name: "skill.safe-execution".to_owned(),
        intent_summary: Some("x".repeat(MAX_SKILL_PREVIEW_INTENT_BYTES + 1)),
    };
    assert!(oversized.validate().is_err());
    Ok(())
}

#[test]
fn skill_preview_trims_trailing_yaml_fold_newlines_in_description() -> Result<()> {
    // YAML `description: >` fold blocks keep a trailing clip newline; preview must not
    // reject that as an unsafe projection when attaching via --skill / session attach.
    let session_id = uuid::Uuid::new_v4().to_string();
    let mut pkg = package(SkillPackageScanVerdict::Allow, true, false, "fold-nl");
    pkg.metadata.name = "tech-briefing-lite".to_owned();
    pkg.metadata.description = concat!(
        "Lightweight daily tech briefing from Hacker News Top. Use when the user asks for ",
        "a simple tech briefing / \u{79d1}\u{6280}\u{7b80}\u{62a5} / HN digest. Fetches HN via one stdlib ",
        "Python script, then writes a Chinese Markdown briefing.\n"
    )
    .to_owned();
    pkg.metadata.category = "content".to_owned();
    pkg.metadata.tags = vec![
        "briefing".to_owned(),
        "hacker-news".to_owned(),
        "lite".to_owned(),
    ];
    pkg.linked_files = vec![
        SkillLinkedFileDescriptor {
            relative_path: "scripts/fetch_hn.py".to_owned(),
            kind: SkillLinkedFileKind::Script,
            size_bytes: 64,
            content_digest: sha256("fetch"),
            scan_state: SkillLinkedFileScanState::Warn,
            reasons: vec!["script file present".to_owned()],
        },
        SkillLinkedFileDescriptor {
            relative_path: "output/.gitkeep".to_owned(),
            kind: SkillLinkedFileKind::Other,
            size_bytes: 0,
            content_digest: sha256(""),
            scan_state: SkillLinkedFileScanState::Allow,
            reasons: vec![],
        },
    ];
    pkg.scan = SkillPackageScanReport {
        verdict: SkillPackageScanVerdict::Warn,
        reasons: vec!["script file present: scripts/fetch_hn.py".to_owned()],
    };
    let snapshot = preview(&session_id, pkg)?;
    assert_eq!(snapshot.posture(), &SkillPreviewPosture::Warn);
    assert!(
        !snapshot.metadata().description().ends_with('\n'),
        "preview description must drop YAML fold clip newline"
    );
    assert!(
        snapshot
            .metadata()
            .description()
            .contains("Hacker News Top"),
        "description preserved after trim"
    );
    Ok(())
}

#[test]
fn skill_preview_projects_only_bounded_metadata_and_opaque_identity() -> Result<()> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let package = package(SkillPackageScanVerdict::Allow, true, false, "reference-v1");
    let snapshot = preview(&session_id, package.clone())?;

    assert_eq!(snapshot.posture(), &SkillPreviewPosture::Ready);
    assert_eq!(
        snapshot.reason_codes()[0].as_str(),
        "skill.preview.content_withheld"
    );
    assert!(snapshot
        .reason_codes()
        .iter()
        .any(|reason| reason.as_str() == "skill.preview.ready"));
    assert!(snapshot.proposal().is_none());
    assert!(snapshot.linked_files().iter().all(|file| {
        !file.relative_path().contains(':') && file.content_digest().starts_with("sha256:")
    }));
    assert_eq!(
        snapshot.linked_files()[0].relative_path(),
        "references/guide.md"
    );

    let json = project_skill_preview_tool_json(&snapshot)?;
    assert!(json.len() <= MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES);
    for sentinel in [
        "SKILL_BODY_SENTINEL_017_M2",
        "REFERENCE_CONTENT_SENTINEL_017_M2",
        "SCRIPT_COMMAND_SENTINEL_017_M2",
        "CREDENTIAL_VALUE_SENTINEL_017_M2",
        "ABSOLUTE_PATH_SENTINEL_017_M2",
    ] {
        assert!(!json.contains(sentinel), "preview leaked {sentinel}");
    }

    let mut changed = package;
    changed.linked_files[0].content_digest = sha256("reference-v2");
    let changed_snapshot = preview(&session_id, changed)?;
    assert_ne!(
        snapshot.content_identity().content_hash(),
        changed_snapshot.content_identity().content_hash()
    );
    assert_ne!(
        snapshot.content_identity().attachment_decision_digest(),
        changed_snapshot
            .content_identity()
            .attachment_decision_digest()
    );
    Ok(())
}

#[test]
fn skill_preview_maps_warn_setup_blocked_and_budget_postures() -> Result<()> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let warned = preview(
        &session_id,
        package(SkillPackageScanVerdict::Warn, true, false, "warn"),
    )?;
    assert_eq!(warned.posture(), &SkillPreviewPosture::Warn);

    let setup = preview(
        &session_id,
        package(SkillPackageScanVerdict::Allow, true, true, "setup"),
    )?;
    assert_eq!(setup.posture(), &SkillPreviewPosture::SetupRequired);

    let blocked = preview(
        &session_id,
        package(SkillPackageScanVerdict::Block, false, false, "blocked"),
    )?;
    assert_eq!(blocked.posture(), &SkillPreviewPosture::Blocked);

    let mut over_budget = package(SkillPackageScanVerdict::Allow, true, false, "budget");
    over_budget.context_blocks[0].content = "x".repeat(20 * 1024);
    let budget = preview(&session_id, over_budget)?;
    assert_eq!(budget.posture(), &SkillPreviewPosture::BudgetBlocked);
    assert_eq!(
        budget.budget().posture,
        SkillAttachmentBudgetPosture::Blocked
    );
    Ok(())
}

#[test]
fn preview_binding_ignores_unrelated_catalog_revision() -> Result<()> {
    let snapshot = preview(
        &uuid::Uuid::new_v4().to_string(),
        package(SkillPackageScanVerdict::Allow, true, false, "body"),
    )?;
    let first = snapshot.content_identity().proposal_identity()?;
    let mut second = first.clone();
    second.catalog_scope_fingerprint =
        zen_agent_domain::SessionSkillIdentityValue::new(sha256("unrelated edit"))?;
    assert_eq!(first.binding_digest(), second.binding_digest());
    Ok(())
}

#[test]
fn preview_content_identity_covers_metadata_and_conditions() -> Result<()> {
    let session = uuid::Uuid::new_v4().to_string();
    let original = package(SkillPackageScanVerdict::Allow, true, false, "body");
    let first = preview(&session, original.clone())?;
    let mut changed = original.clone();
    changed.metadata.description.push_str(" changed");
    assert_ne!(
        first.content_identity().content_hash(),
        preview(&session, changed)?
            .content_identity()
            .content_hash()
    );
    let mut changed = original;
    changed
        .conditions
        .fallback_for_tools
        .push("new-tool".to_owned());
    assert_ne!(
        first.content_identity().content_hash(),
        preview(&session, changed)?
            .content_identity()
            .content_hash()
    );
    Ok(())
}

#[test]
fn preview_v2_separates_package_content_from_scan_observation() -> Result<()> {
    let session = uuid::Uuid::new_v4().to_string();
    let allowed = preview(
        &session,
        package(SkillPackageScanVerdict::Allow, true, false, "body"),
    )?;
    let warned = preview(
        &session,
        package(SkillPackageScanVerdict::Warn, true, false, "body"),
    )?;

    assert_eq!(
        allowed.content_identity().content_hash(),
        warned.content_identity().content_hash()
    );
    assert_ne!(
        allowed.content_identity().attachment_decision_digest(),
        warned.content_identity().attachment_decision_digest()
    );
    Ok(())
}

#[test]
fn skill_preview_decision_digest_excludes_budget_projection() -> Result<()> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let package = package(SkillPackageScanVerdict::Allow, true, false, "same-content");
    let first = preview_with_budget(
        &session_id,
        package.clone(),
        SkillAttachmentBudgetProjection {
            estimated_context_bytes: 100,
            estimated_context_tokens: 25,
            context_limit_tokens: Some(4_096),
            posture: SkillAttachmentBudgetPosture::Fits,
        },
    )?;
    let second = preview_with_budget(
        &session_id,
        package,
        SkillAttachmentBudgetProjection {
            estimated_context_bytes: 100,
            estimated_context_tokens: 25,
            context_limit_tokens: Some(32),
            posture: SkillAttachmentBudgetPosture::Blocked,
        },
    )?;
    assert_eq!(
        first.content_identity().attachment_decision_digest(),
        second.content_identity().attachment_decision_digest()
    );
    Ok(())
}

fn preview(
    session_id: &str,
    package: SkillPackageDescriptor,
) -> Result<zen_agent_app::SkillPreviewSnapshot> {
    let budget_projection = project_skill_preview_budget(&package);
    preview_with_budget(session_id, package, budget_projection)
}

#[test]
fn preview_v1_healthy_identity_matches_fixed_golden_and_unknown_version_fails() -> Result<()> {
    let package = package(SkillPackageScanVerdict::Allow, true, false, "reference-v1");
    let session = uuid::Uuid::nil().to_string();
    let preview = preview_with_identity(
        &session,
        package.clone(),
        project_skill_preview_budget(&package),
        1,
    )?;
    assert_eq!(
        preview.content_identity().source_root_identity(),
        "sha256:cb5e758eb6fa77eeddb4dbac5dc8c7b934dc070846d6b7556ce6a3e80693bfbc"
    );
    assert_eq!(
        preview.content_identity().content_hash(),
        "sha256:56f713d0f55ef2a83d8d38c052749d1575aa9073b18eb0a9590ab3b6edaa98e2"
    );
    assert!(preview_with_identity(
        &session,
        package.clone(),
        project_skill_preview_budget(&package),
        99
    )
    .is_err());
    Ok(())
}

fn preview_with_budget(
    session_id: &str,
    package: SkillPackageDescriptor,
    budget_projection: SkillAttachmentBudgetProjection,
) -> Result<zen_agent_app::SkillPreviewSnapshot> {
    preview_with_identity(session_id, package, budget_projection, 2)
}

fn preview_with_identity(
    session_id: &str,
    package: SkillPackageDescriptor,
    budget_projection: SkillAttachmentBudgetProjection,
    identity_version: u32,
) -> Result<zen_agent_app::SkillPreviewSnapshot> {
    let request = PreviewSkillForSessionRequest {
        session_id: session_id.to_owned(),
        skill_name: package.metadata.name.clone(),
        intent_summary: Some("inspect package posture".to_owned()),
    }
    .validate()?;
    let catalog_entry = entry(&package)?;
    let environment = SkillRuntimeEnvironmentSnapshot {
        platform: "windows".to_owned(),
        available_tools: vec![],
        available_toolsets: vec![],
        configured_environment_variables: vec![],
        configured_config_keys: vec![],
    };
    let decision = evaluate_skill_package_attachment(
        package.clone(),
        &environment,
        &SkillAttachmentPolicy::default(),
    );
    Ok(build_skill_preview_snapshot(SkillPreviewBuildInput {
        identity_version,
        source_root_identity: sha256("source-root"),
        request,
        catalog_scope_fingerprint: sha256("scope"),
        catalog_generated_at: OffsetDateTime::UNIX_EPOCH,
        catalog_entry,
        package,
        lifecycle_version_id: None,
        attachment_decision: decision,
        budget_projection,
        executable_source: None,
        match_reason_codes: vec![],
    })?)
}

fn entry(package: &SkillPackageDescriptor) -> Result<SkillCatalogEntrySnapshot> {
    let setup_required = !package.readiness.required_environment_variables.is_empty();
    Ok(
        build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
            identity: SkillCatalogEntryIdentityInput {
                source_kind: package.source.kind.clone(),
                root_label: package.source.root_label.clone(),
                relative_package_path: package.source.relative_package_path.clone(),
                stable_name: package.metadata.name.clone(),
            },
            display_name: package.metadata.name.clone(),
            description: package.metadata.description.clone(),
            category: package.metadata.category.clone(),
            tags: package.metadata.tags.clone(),
            format: package.format.clone(),
            runtime_state: "enabled".to_owned(),
            scan_verdict: package.scan.verdict.clone(),
            is_attachable: package.is_attachable,
            diagnostics: SkillCatalogDiagnosticsSummaryInput {
                posture: "clean".to_owned(),
                highest_severity: None,
                reason_codes: vec![],
                issue_count: 0,
                source_categories: vec![],
            },
            readiness: SkillCatalogReadinessSummaryInput {
                posture: if setup_required {
                    "setup_required"
                } else {
                    "ready"
                }
                .to_owned(),
                missing_requirement_kinds: if setup_required {
                    vec!["environment".to_owned()]
                } else {
                    vec![]
                },
                missing_requirement_names: package.readiness.required_environment_variables.clone(),
                reason_codes: vec![],
            },
            effectiveness: SkillCatalogEffectivenessSummaryInput {
                feedback: None,
                posture: "insufficient_data".to_owned(),
                usage_count: 0,
                success_count: 0,
                failure_count: 0,
                reason_codes: vec![],
            },
            lifecycle: SkillCatalogLifecycleSummaryInput {
                has_registry_entry: false,
                has_active_version: false,
                rollback_available: false,
                readiness_posture: "not_managed".to_owned(),
            },
            availability_input: SkillAvailabilityEvaluationInput {
                scan_blocked: package.scan.verdict == SkillPackageScanVerdict::Block,
                scan_warning: package.scan.verdict == SkillPackageScanVerdict::Warn,
                setup_required,
                ..SkillAvailabilityEvaluationInput::default()
            },
            shadowed_sources: vec![],
            package_version: None,
            manifest_sha256: None,
            stages: Vec::new(),
            exclusive_group: None,
            human_summary: "Structured metadata only.".to_owned(),
        })
        .unwrap_or_else(|error| panic!("preview catalog fixture rejected field {}", error.field())),
    )
}

fn package(
    verdict: SkillPackageScanVerdict,
    is_attachable: bool,
    setup_required: bool,
    linked_content: &str,
) -> SkillPackageDescriptor {
    SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: "skill.safe-execution".to_owned(),
            description: "Inspect a package without activating it.".to_owned(),
            version: "1.0.0".to_owned(),
            category: "safety".to_owned(),
            tags: vec!["safe".to_owned()],
        },
        source: SkillPackageSource {
            kind: SkillPackageSourceKind::Workspace,
            root_label: "ABSOLUTE_PATH_SENTINEL_017_M2".to_owned(),
            relative_package_path: Some("skills/safe-execution".to_owned()),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness {
            required_environment_variables: if setup_required {
                vec!["SAFE_MODE".to_owned()]
            } else {
                vec![]
            },
            required_config_keys: vec![],
            required_references: vec![],
        },
        context_blocks: vec![SkillContextBlock::new(
            "Safe execution",
            concat!(
                "SKILL_BODY_SENTINEL_017_M2\n",
                "SCRIPT_COMMAND_SENTINEL_017_M2\n",
                "CREDENTIAL_VALUE_SENTINEL_017_M2"
            ),
        )],
        linked_files: vec![SkillLinkedFileDescriptor {
            relative_path: "references/guide.md".to_owned(),
            kind: SkillLinkedFileKind::Reference,
            size_bytes: linked_content.len() as u64,
            content_digest: sha256(linked_content),
            scan_state: match verdict {
                SkillPackageScanVerdict::Allow => SkillLinkedFileScanState::Allow,
                SkillPackageScanVerdict::Warn => SkillLinkedFileScanState::Warn,
                SkillPackageScanVerdict::Block => SkillLinkedFileScanState::Block,
            },
            reasons: vec!["REFERENCE_CONTENT_SENTINEL_017_M2".to_owned()],
        }],
        scan: SkillPackageScanReport {
            verdict,
            reasons: vec!["REFERENCE_CONTENT_SENTINEL_017_M2".to_owned()],
        },
        is_attachable,
        may_be_runtime_owner: false,
    }
}

fn sha256(value: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(value.as_bytes()))
}

#[tokio::test]
async fn non_default_workspace_session_can_preview_skills_without_scope_mismatch() -> Result<()> {
    use zen_agent_domain::{SessionId, SessionLifecycleState, SessionRecord};
    use zen_agent_ports::SessionStorePort;

    let temp_dir = std::env::temp_dir().join(format!(
        "zen-agent-w2-t1-custom-ws-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_dir)?;
    let db_path = temp_dir.join("runtime.db");
    let db_url = format!("sqlite://{}", db_path.display());
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&db_url).await?;

    let session_id = SessionId(uuid::Uuid::new_v4());
    let now = time::OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "ws-custom".to_owned(),
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            authorization_root: temp_dir.clone(),
            working_directory: temp_dir.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app_with_chat_model(zen_agent_adapters::StubChatModel)
        .await?;
    let preview = app
        .preview_skill_for_session_for_test(PreviewSkillForSessionRequest {
            session_id: session_id.0.to_string(),
            skill_name: "skill.safe-execution".to_owned(),
            intent_summary: None,
        })
        .await?;
    assert_eq!(
        preview.content_identity().stable_skill_name(),
        "skill.safe-execution"
    );
    assert_eq!(preview.posture().as_str(), "ready");
    let _ = std::fs::remove_dir_all(&temp_dir);
    Ok(())
}
