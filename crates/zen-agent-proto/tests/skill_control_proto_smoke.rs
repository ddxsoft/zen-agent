use zen_agent_proto::control::{
    GetSkillUsageRequest, ListSkillCatalogRequest, SkillActionCapabilities, SkillDailyPlanQuery,
    SkillReasonDescriptor, SkillReasonSeverity, SkillSourceKind,
};

#[test]
fn skill_control_proto_exposes_typed_capabilities_workspace_id_and_enums() {
    let request = GetSkillUsageRequest {
        session_id: None,
        workspace_id: Some("ws-team-a".to_owned()),
        page_size: 20,
        page_token: None,
        refresh: true,
        daily_plan: None,
    };
    assert_eq!(request.workspace_id.as_deref(), Some("ws-team-a"));

    let catalog_req = ListSkillCatalogRequest {
        refresh: false,
        workspace_id: Some("ws-team-a".to_owned()),
    };
    assert_eq!(catalog_req.workspace_id.as_deref(), Some("ws-team-a"));

    let caps = SkillActionCapabilities {
        can_use: true,
        can_confirm: false,
        can_remove: false,
        can_inspect: true,
        primary_action: zen_agent_proto::control::SkillUsageAction::Use as i32,
        blocked_summary_code: None,
    };
    assert!(caps.can_use);

    let reason = SkillReasonDescriptor {
        code: "skill.future.custom_reason".to_owned(),
        severity: SkillReasonSeverity::Warning as i32,
        safe_message: "custom warning".to_owned(),
    };
    assert_eq!(reason.severity, SkillReasonSeverity::Warning as i32);
    assert_eq!(SkillSourceKind::Workspace as i32, 1);
}

#[test]
fn skill_usage_supports_workspace_daily_plan_wire_fields() {
    use prost::Message;

    let request = GetSkillUsageRequest {
        workspace_id: Some("default".into()),
        daily_plan: Some(SkillDailyPlanQuery {
            focus_skill_name: Some("skill.example".into()),
            limit: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        GetSkillUsageRequest::decode(request.encode_to_vec().as_slice()).unwrap(),
        request
    );
}

#[test]
fn skill_rpc_fields_use_declared_enums() {
    use zen_agent_proto::control::*;

    let package = SkillPackageSummary::default();
    assert_eq!(package.runtime_state(), SkillRuntimeStateKind::Unspecified);
    assert_eq!(package.scan_verdict(), SkillScanVerdictKind::Unspecified);
    assert_eq!(
        SkillCatalogEntryIdentity::default().source_kind(),
        SkillSourceKind::Unspecified
    );
    assert_eq!(
        SkillEffectivenessFeedbackSnapshot::default().posture(),
        SkillEffectivenessPostureKind::Unspecified
    );
    assert_eq!(
        ResolveSkillAttachmentProposalRequest::default().decision(),
        SkillProposalDecisionKind::Unspecified
    );
    assert_eq!(
        RecordExplicitSkillFeedbackRequest::default().choice(),
        SkillFeedbackPolarityKind::Unspecified
    );
    assert_eq!(
        SkillActionCapabilities::default().primary_action(),
        SkillUsageAction::Unspecified
    );
    let observed = SkillCatalogEffectivenessSummary {
        posture: SkillEffectivenessPostureKind::Observed as i32,
        usage_count: 1,
        ..Default::default()
    };
    assert_eq!(observed.posture().code(), "observed");
    assert_eq!(
        SkillEffectivenessPostureKind::from_code("observed"),
        Some(SkillEffectivenessPostureKind::Observed)
    );
}
