use zen_agent_app::{
    CheckSkillPackageRequest, CreateSkillPackageRequest, DryRunSkillPackageRequest,
    SkillAuthoringValidationError, validate_check_skill_package_request,
    validate_create_skill_package_request, validate_dry_run_skill_package_request,
};

fn create_request() -> CreateSkillPackageRequest {
    CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "rust-review".into(),
        description: "Review Rust APIs safely.".into(),
        category: Some("Engineering".into()),
        tags: vec!["Rust".into(), "api-review".into()],
    }
}

#[test]
fn create_request_normalizes_category_and_tags_deterministically() {
    let mut input = create_request();
    input.description = "  Review Rust APIs safely.  ".into();
    input.category = Some("  Engineering  ".into());
    input.tags = vec!["Rust".into(), "api-review".into(), "rust".into()];
    let request = validate_create_skill_package_request(input).unwrap();
    assert_eq!(request.workspace_id(), "workspace-1");
    assert_eq!(request.name(), "rust-review");
    assert_eq!(request.description(), "Review Rust APIs safely.");
    assert_eq!(request.category(), Some("engineering"));
    assert_eq!(request.tags(), ["api-review", "rust"]);
}

#[test]
fn authoring_requests_reject_unsafe_names_and_prompt_bounds() {
    for name in [
        "RustReview",
        "../escape",
        "a/b",
        "a\\b",
        ".",
        "con",
        "-bad",
        "bad-",
        "bad--name",
    ] {
        assert_eq!(
            validate_check_skill_package_request(CheckSkillPackageRequest {
                workspace_id: "workspace-1".into(),
                name: name.into()
            })
            .unwrap_err(),
            SkillAuthoringValidationError::InvalidName
        );
    }
    assert_eq!(
        validate_dry_run_skill_package_request(DryRunSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "rust-review".into(),
            fixture_prompt: " ".into()
        })
        .unwrap_err(),
        SkillAuthoringValidationError::EmptyPrompt
    );
    assert_eq!(
        validate_dry_run_skill_package_request(DryRunSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "rust-review".into(),
            fixture_prompt: "界".repeat(1366)
        })
        .unwrap_err(),
        SkillAuthoringValidationError::PromptTooLarge {
            actual_bytes: 4098,
            maximum_bytes: 4096
        }
    );
}

#[test]
fn create_request_enforces_workspace_metadata_and_tag_bounds() {
    let mut input = create_request();
    input.workspace_id = " ".into();
    assert_eq!(
        validate_create_skill_package_request(input).unwrap_err(),
        SkillAuthoringValidationError::EmptyWorkspace
    );
    let mut input = create_request();
    input.description = " ".into();
    assert_eq!(
        validate_create_skill_package_request(input).unwrap_err(),
        SkillAuthoringValidationError::InvalidDescription
    );
    let mut input = create_request();
    input.description = "x".repeat(513);
    assert_eq!(
        validate_create_skill_package_request(input).unwrap_err(),
        SkillAuthoringValidationError::InvalidDescription
    );
    let mut input = create_request();
    input.category = Some("x".repeat(65));
    assert_eq!(
        validate_create_skill_package_request(input).unwrap_err(),
        SkillAuthoringValidationError::InvalidCategory
    );
    let mut input = create_request();
    input.tags = (0..17).map(|n| format!("tag-{n}")).collect();
    assert_eq!(
        validate_create_skill_package_request(input).unwrap_err(),
        SkillAuthoringValidationError::TooManyTags {
            actual: 17,
            maximum: 16
        }
    );
    for tag in [" ".to_owned(), "x".repeat(33)] {
        let mut input = create_request();
        input.tags = vec![tag];
        assert_eq!(
            validate_create_skill_package_request(input).unwrap_err(),
            SkillAuthoringValidationError::InvalidTag
        );
    }
}

#[test]
fn validation_error_survives_anyhow_boundary_without_raw_input() {
    let error = validate_check_skill_package_request(CheckSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "../secret".into(),
    })
    .unwrap_err();
    let error = anyhow::Error::new(error);
    assert!(matches!(
        error.downcast_ref::<SkillAuthoringValidationError>(),
        Some(SkillAuthoringValidationError::InvalidName)
    ));
    assert!(!error.to_string().contains("secret"));
}

use zen_agent_app::{
    SkillAuthoringIssueInput, SkillAuthoringRequirementInput, SkillAuthoringSnapshotSafetyError,
    build_skill_authoring_check_snapshot, build_skill_authoring_dry_run_snapshot,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAuthoringBudgetPosture, SkillAuthoringIssueCode,
    SkillAuthoringPosture, SkillAuthoringRequirementKind, SkillAuthoringSeverity,
    SkillAuthoringSimulationPosture, SkillAuthoringSourceKind, SkillReasonCode,
};

fn issue(
    severity: SkillAuthoringSeverity,
    code: SkillAuthoringIssueCode,
    path: Option<&str>,
) -> SkillAuthoringIssueInput {
    SkillAuthoringIssueInput {
        severity,
        code,
        source_kind: SkillAuthoringSourceKind::LinkedFile,
        relative_source_path: path.map(str::to_owned),
        line: None,
        column: None,
        message: "authoring issue".into(),
        next_action: SkillActionReasonCode::FixAuthoringIssues,
    }
}

#[test]
fn snapshot_orders_issues_and_derives_posture_and_counts() {
    let snapshot = build_skill_authoring_check_snapshot(
        "workspace-1".into(),
        "rust-review".into(),
        "sha256:abc".into(),
        vec![
            issue(
                SkillAuthoringSeverity::Info,
                SkillAuthoringIssueCode::ScriptPresent,
                Some("z.txt"),
            ),
            issue(
                SkillAuthoringSeverity::Error,
                SkillAuthoringIssueCode::MetadataMissing,
                Some("SKILL.md"),
            ),
            issue(
                SkillAuthoringSeverity::Warning,
                SkillAuthoringIssueCode::LinkedFileUnsafe,
                Some("a.txt"),
            ),
        ],
        SkillActionReasonCode::FixAuthoringIssues,
    )
    .unwrap();
    assert_eq!(snapshot.posture(), &SkillAuthoringPosture::Blocked);
    assert_eq!(
        (
            snapshot.counts().errors(),
            snapshot.counts().warnings(),
            snapshot.counts().infos()
        ),
        (1, 1, 1)
    );
    assert_eq!(
        snapshot.issues()[0].severity(),
        &SkillAuthoringSeverity::Error
    );
    assert_eq!(
        snapshot.issues()[1].severity(),
        &SkillAuthoringSeverity::Warning
    );
}

#[test]
fn snapshot_rejects_paths_secrets_and_unsafe_unknown_codes() {
    for path in [
        "C:/secret.txt",
        "/secret.txt",
        "../secret.txt",
        "a\\secret.txt",
    ] {
        let x = issue(
            SkillAuthoringSeverity::Error,
            SkillAuthoringIssueCode::MetadataMissing,
            Some(path),
        );
        assert!(matches!(
            build_skill_authoring_check_snapshot(
                "workspace-1".into(),
                "rust-review".into(),
                "sha256:abc".into(),
                vec![x],
                SkillActionReasonCode::FixAuthoringIssues
            ),
            Err(SkillAuthoringSnapshotSafetyError { .. })
        ));
    }
    let mut x = issue(
        SkillAuthoringSeverity::Error,
        SkillAuthoringIssueCode::MetadataMissing,
        Some("SKILL.md"),
    );
    x.message = "api_key=sk-secret-value".into();
    assert!(
        build_skill_authoring_check_snapshot(
            "workspace-1".into(),
            "rust-review".into(),
            "sha256:abc".into(),
            vec![x],
            SkillActionReasonCode::FixAuthoringIssues
        )
        .is_err()
    );
    let x = issue(
        SkillAuthoringSeverity::Error,
        SkillAuthoringIssueCode::Unknown("bad/value".into()),
        Some("SKILL.md"),
    );
    assert!(
        build_skill_authoring_check_snapshot(
            "workspace-1".into(),
            "rust-review".into(),
            "sha256:abc".into(),
            vec![x],
            SkillActionReasonCode::FixAuthoringIssues
        )
        .is_err()
    );
}

#[test]
fn dry_run_snapshot_bounds_preview_and_fixes_side_effect_marker() {
    let check = build_skill_authoring_check_snapshot(
        "workspace-1".into(),
        "rust-review".into(),
        "sha256:abc".into(),
        vec![],
        SkillActionReasonCode::DryRunSkillPackage,
    )
    .unwrap();
    let snapshot = build_skill_authoring_dry_run_snapshot(
        check,
        SkillAuthoringSimulationPosture::Attachable,
        vec![],
        vec![],
        "界".repeat(500),
        "sha256:def".into(),
        1500,
        375,
        16 * 1024,
        SkillAuthoringBudgetPosture::WithinLimit,
        vec![SkillAuthoringRequirementInput {
            kind: SkillAuthoringRequirementKind::Tool,
            name: "native.echo".into(),
            available: true,
        }],
        vec![],
    )
    .unwrap();
    assert_eq!(
        snapshot.side_effects(),
        &SkillReasonCode::AuthoringSideEffectsNone
    );
    assert!(snapshot.rendered_preview().len() <= 1024);
    assert_eq!(
        snapshot.requirements()[0].kind(),
        &SkillAuthoringRequirementKind::Tool
    );
    assert_eq!(snapshot.requirements()[0].name(), "native.echo");
}

#[test]
fn dry_run_snapshot_rejects_secret_like_and_absolute_path_preview_text() {
    for preview in [
        "api_key=sk-secret-value",
        "see C:\\workspace\\secret.txt",
        "/workspace/secret.txt",
    ] {
        let check = build_skill_authoring_check_snapshot(
            "workspace-1".into(),
            "rust-review".into(),
            "sha256:abc".into(),
            vec![],
            SkillActionReasonCode::DryRunSkillPackage,
        )
        .unwrap();
        assert_eq!(
            build_skill_authoring_dry_run_snapshot(
                check,
                SkillAuthoringSimulationPosture::Attachable,
                vec![],
                vec![],
                preview.into(),
                "sha256:def".into(),
                128,
                32,
                16 * 1024,
                SkillAuthoringBudgetPosture::WithinLimit,
                vec![],
                vec![],
            )
            .unwrap_err(),
            SkillAuthoringSnapshotSafetyError {
                field: "rendered_preview"
            }
        );
    }
}
