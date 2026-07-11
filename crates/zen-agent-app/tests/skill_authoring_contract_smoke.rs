use zen_agent_app::{
    validate_check_skill_package_request, validate_create_skill_package_request,
    validate_dry_run_skill_package_request, CheckSkillPackageRequest, CreateSkillPackageRequest,
    DryRunSkillPackageRequest, SkillAuthoringValidationError,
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
