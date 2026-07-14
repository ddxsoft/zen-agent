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

use zen_agent_app::{
    validate_submit_ingress_request, SubmitIngressRequest, ValidatedSubmitIngressRequest,
};

fn gateway_request() -> SubmitIngressRequest {
    SubmitIngressRequest {
        ingress_kind: "gateway".into(),
        adapter_id: "gateway.loopback".into(),
        external_message_id: None,
        external_thread_id: "thread-1".into(),
        external_user_id: None,
        text: "  keep gateway text verbatim  ".into(),
        attachments_json: None,
        skill_names: vec!["review".into()],
    }
}

fn channel_request() -> SubmitIngressRequest {
    SubmitIngressRequest {
        ingress_kind: "channel".into(),
        adapter_id: "feishu.default".into(),
        external_message_id: Some("message-1".into()),
        external_thread_id: "thread-1".into(),
        external_user_id: Some("user-1".into()),
        text: "  keep channel text verbatim  ".into(),
        attachments_json: Some("[]".into()),
        skill_names: vec!["review".into()],
    }
}

#[test]
fn valid_gateway_request_preserves_values_and_selects_only_gateway() {
    let validated = validate_submit_ingress_request(gateway_request()).unwrap();
    let ValidatedSubmitIngressRequest::Gateway(gateway) = validated else {
        panic!("expected gateway route");
    };
    assert_eq!(gateway.gateway_name, "gateway.loopback");
    assert_eq!(gateway.external_thread_id, "thread-1");
    assert_eq!(gateway.prompt_text, "  keep gateway text verbatim  ");
    assert_eq!(gateway.skill_names, ["review"]);
}

#[test]
fn valid_channel_request_preserves_values_and_selects_only_channel() {
    let validated = validate_submit_ingress_request(channel_request()).unwrap();
    let ValidatedSubmitIngressRequest::Channel(channel) = validated else {
        panic!("expected channel route");
    };
    assert_eq!(channel.adapter_id, "feishu.default");
    assert_eq!(channel.external_message_id, "message-1");
    assert_eq!(channel.external_thread_id, "thread-1");
    assert_eq!(channel.external_user_id, "user-1");
    assert_eq!(channel.text, "  keep channel text verbatim  ");
    assert_eq!(channel.attachments_json, "[]");
    assert_eq!(channel.skill_names, ["review"]);
    assert_eq!(channel.cursor, None);
    assert_eq!(channel.received_at, None);
}

#[test]
fn common_required_fields_reject_blank_values() {
    for (field, mutate) in [
        (
            IngressField::AdapterId,
            (|request: &mut SubmitIngressRequest| request.adapter_id = " ".into())
                as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::ExternalThreadId,
            (|request: &mut SubmitIngressRequest| request.external_thread_id = " ".into())
                as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::Text,
            (|request: &mut SubmitIngressRequest| request.text = " ".into())
                as fn(&mut SubmitIngressRequest),
        ),
    ] {
        for mut request in [gateway_request(), channel_request()] {
            mutate(&mut request);
            assert_eq!(
                validate_submit_ingress_request(request),
                Err(SubmitIngressValidationError::MissingRequiredField(field))
            );
        }
    }
}

#[test]
fn gateway_rejects_channel_only_fields_before_dispatch() {
    for (field, mutate) in [
        (
            IngressField::ExternalMessageId,
            (|request: &mut SubmitIngressRequest| {
                request.external_message_id = Some("message-1".into())
            }) as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::ExternalUserId,
            (|request: &mut SubmitIngressRequest| request.external_user_id = Some("user-1".into()))
                as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::AttachmentsJson,
            (|request: &mut SubmitIngressRequest| request.attachments_json = Some("[]".into()))
                as fn(&mut SubmitIngressRequest),
        ),
    ] {
        let mut request = gateway_request();
        mutate(&mut request);
        assert_eq!(
            validate_submit_ingress_request(request),
            Err(SubmitIngressValidationError::ForbiddenField(field))
        );
    }
}

#[test]
fn channel_requires_non_blank_message_and_user_ids() {
    for (field, mutate) in [
        (
            IngressField::ExternalMessageId,
            (|request: &mut SubmitIngressRequest| request.external_message_id = None)
                as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::ExternalMessageId,
            (|request: &mut SubmitIngressRequest| request.external_message_id = Some(" ".into()))
                as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::ExternalUserId,
            (|request: &mut SubmitIngressRequest| request.external_user_id = None)
                as fn(&mut SubmitIngressRequest),
        ),
        (
            IngressField::ExternalUserId,
            (|request: &mut SubmitIngressRequest| request.external_user_id = Some(" ".into()))
                as fn(&mut SubmitIngressRequest),
        ),
    ] {
        let mut request = channel_request();
        mutate(&mut request);
        assert_eq!(
            validate_submit_ingress_request(request),
            Err(SubmitIngressValidationError::MissingRequiredField(field))
        );
    }
}

#[test]
fn absent_channel_attachments_use_the_existing_empty_string_representation() {
    let mut request = channel_request();
    request.attachments_json = None;
    let ValidatedSubmitIngressRequest::Channel(channel) =
        validate_submit_ingress_request(request).unwrap()
    else {
        panic!("expected channel route");
    };
    assert_eq!(channel.attachments_json, "");
}

#[derive(Default)]
struct FakeRouteCalls {
    gateway: usize,
    channel: usize,
}

impl FakeRouteCalls {
    fn dispatch(&mut self, request: ValidatedSubmitIngressRequest) {
        match request {
            ValidatedSubmitIngressRequest::Gateway(_) => self.gateway += 1,
            ValidatedSubmitIngressRequest::Channel(_) => self.channel += 1,
        }
    }
}

#[test]
fn valid_requests_dispatch_to_exactly_one_fake_delegate() {
    let mut calls = FakeRouteCalls::default();
    calls.dispatch(validate_submit_ingress_request(gateway_request()).unwrap());
    assert_eq!((calls.gateway, calls.channel), (1, 0));

    let mut calls = FakeRouteCalls::default();
    calls.dispatch(validate_submit_ingress_request(channel_request()).unwrap());
    assert_eq!((calls.gateway, calls.channel), (0, 1));
}

#[test]
fn invalid_request_never_reaches_a_fake_delegate() {
    let mut request = channel_request();
    request.external_user_id = None;
    let mut calls = FakeRouteCalls::default();
    if let Ok(validated) = validate_submit_ingress_request(request) {
        calls.dispatch(validated);
    }
    assert_eq!((calls.gateway, calls.channel), (0, 0));
}

#[test]
fn m1_module_has_no_runtime_store_transport_or_async_dependencies() {
    let source = include_str!("../src/channel/ingress_facade.rs");
    for forbidden in [
        "anyhow",
        "async fn",
        ".await",
        "tokio",
        "zen_agent_adapters",
        "zen_agent_ports",
        "ChannelRuntimeBoundary",
        "ChannelAppService",
    ] {
        assert!(
            !source.contains(forbidden),
            "M1 unified ingress contract must not contain {forbidden}"
        );
    }
}
