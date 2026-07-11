use zen_agent_app::{
    SkillAttachmentDecision, SkillAttachmentPolicy, SkillRuntimeEnvironmentSnapshot,
    evaluate_skill_package_attachment,
};
use zen_agent_domain::{
    SkillContextBlock, SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat,
    SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport, SkillPackageScanVerdict,
    SkillPackageSource, SkillPackageSourceKind,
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
