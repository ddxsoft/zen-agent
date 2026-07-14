use zen_agent_app::{
    ChannelIngressResult, GatewaySubmitPromptResult, IngressField, IngressKind,
    SubmitIngressResult, SubmitIngressValidationError,
};

#[test]
fn ingress_kind_accepts_only_the_two_stable_values() {
    assert_eq!(IngressKind::try_from("gateway"), Ok(IngressKind::Gateway));
    assert_eq!(IngressKind::try_from("channel"), Ok(IngressKind::Channel));
    assert_eq!(IngressKind::Gateway.as_str(), "gateway");
    assert_eq!(IngressKind::Channel.as_str(), "channel");

    for invalid in ["", " gateway", "gateway ", "CHANNEL", "other"] {
        assert_eq!(
            IngressKind::try_from(invalid),
            Err(SubmitIngressValidationError::UnsupportedIngressKind)
        );
    }
}

#[test]
fn validation_errors_are_stable_and_do_not_echo_input() {
    assert_eq!(
        SubmitIngressValidationError::MissingRequiredField(IngressField::ExternalThreadId)
            .to_string(),
        "submit ingress field external_thread_id is required"
    );
    assert_eq!(
        SubmitIngressValidationError::ForbiddenField(IngressField::AttachmentsJson).to_string(),
        "submit ingress field attachments_json is forbidden for this ingress kind"
    );
    assert!(!SubmitIngressValidationError::UnsupportedIngressKind
        .to_string()
        .contains("provider-secret"));
}

#[test]
fn unified_result_preserves_the_route_specific_gateway_result() {
    let result = SubmitIngressResult::Gateway(GatewaySubmitPromptResult {
        session_id: "session-1".into(),
        task_id: "task-1".into(),
        task_lifecycle_state: "RUNNING".into(),
        created_session: true,
        applied_skills: vec!["review".into()],
    });

    let SubmitIngressResult::Gateway(gateway) = result else {
        panic!("expected gateway result arm");
    };
    assert_eq!(gateway.applied_skills, ["review"]);
}

#[test]
fn unified_result_preserves_the_route_specific_channel_result() {
    let result = SubmitIngressResult::Channel(ChannelIngressResult {
        channel_trace_id: Some("trace-1".into()),
        session_id: "session-1".into(),
        task_id: "task-1".into(),
        task_lifecycle_state: "RUNNING".into(),
        created_session: false,
        duplicate_ingress: true,
        binding_state: "ACTIVE".into(),
        binding_decision_id: Some("decision-1".into()),
        ingress_diagnostic_id: Some("diagnostic-1".into()),
        duplicate_reason: Some("MESSAGE_ALREADY_ACCEPTED".into()),
        command_kind: None,
        command_outcome: None,
        response_queue_failed: false,
    });

    let SubmitIngressResult::Channel(channel) = result else {
        panic!("expected channel result arm");
    };
    assert_eq!(channel.channel_trace_id.as_deref(), Some("trace-1"));
    assert_eq!(channel.binding_state, "ACTIVE");
    assert!(channel.duplicate_ingress);
}
