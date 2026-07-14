use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelBindingDecisionId, ChannelDeliveryGovernancePolicy, ChannelDeliveryPurpose,
    ChannelDeliveryQuotaChargeId, ChannelId, ChannelPairingChallengeId, ChannelPairingState,
    ChannelThreadBindingId, ChannelTraceId, ChannelTraceRecord, DeliveryAttemptId,
};
use zen_agent_ports::{
    ChannelControlDeliveryEnqueueRequest, ChannelDeliveryAdmissionRequest,
    ChannelDeliveryGovernanceStatePort, ChannelPairingAttemptRequest,
    ChannelPairingCompletionRequest, ChannelPairingDeliveryEnqueueRequest, ChannelPairingStorePort,
    ChannelTraceProjectionRecord, ChannelTraceQuery, ChannelTraceStorePort,
    RecordChannelDeliveryQuotaChargeRequest,
};

fn assert_ports(
    _pairing: &dyn ChannelPairingStorePort,
    _trace: &dyn ChannelTraceStorePort,
    _governance: &dyn ChannelDeliveryGovernanceStatePort,
) {
}

#[test]
fn v0_11_3_foundation_request_shapes_are_stable() {
    let now = OffsetDateTime::now_utc();
    let _query = ChannelTraceQuery {
        channel_id: None,
        limit: 20,
    };
    assert_eq!(_query.bounded_limit(), 20);
    assert_eq!(
        ChannelTraceQuery {
            channel_id: None,
            limit: 0,
        }
        .bounded_limit(),
        1
    );
    assert_eq!(
        ChannelTraceQuery {
            channel_id: None,
            limit: 101,
        }
        .bounded_limit(),
        100
    );
    let _attempt = ChannelPairingAttemptRequest {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        candidate_code_digest: "hmac-sha256:candidate".to_owned(),
        requested_terminal_state: ChannelPairingState::Approved,
        now,
    };
    let _completion = ChannelPairingCompletionRequest {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        channel_id: ChannelId(Uuid::new_v4()),
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        external_user_id: "user-a".to_owned(),
        external_thread_id: "thread-a".to_owned(),
        candidate_code_digest: "hmac-sha256:candidate".to_owned(),
        requested_terminal_state: ChannelPairingState::Approved,
        binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
        reason: "pairing approved".to_owned(),
        operator_id: "pairing:self-service".to_owned(),
        now,
    };
    _completion.validate().expect("completion request");
    let _enqueue = ChannelPairingDeliveryEnqueueRequest {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: ChannelId(Uuid::new_v4()),
        thread_binding_id: ChannelThreadBindingId(Uuid::new_v4()),
        delivery_purpose: ChannelDeliveryPurpose::PairingChallenge,
        template_key: "channel_pairing_challenge_v1".to_owned(),
        now,
    };
    _enqueue.validate().expect("enqueue request");
    let _control_enqueue = ChannelControlDeliveryEnqueueRequest {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: ChannelId(Uuid::new_v4()),
        thread_binding_id: ChannelThreadBindingId(Uuid::new_v4()),
        body_text: "#zen status: binding=ACTIVE session=IDLE task=NONE".to_owned(),
        now,
    };
    let _charge = RecordChannelDeliveryQuotaChargeRequest {
        quota_charge_id: ChannelDeliveryQuotaChargeId(Uuid::new_v4()),
        delivery_attempt_id: DeliveryAttemptId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        channel_id: ChannelId(Uuid::new_v4()),
        message_count: 1,
        body_bytes: 32,
        created_at: now,
    };
    let _trace_id = ChannelTraceId(Uuid::new_v4());
    let _projection = ChannelTraceProjectionRecord {
        trace: ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: ChannelId(Uuid::new_v4()),
            external_message_id: "message-1".to_owned(),
            created_at: now,
            updated_at: now,
        },
        adapter_id: "email.local".to_owned(),
        channel_kind: "EMAIL".to_owned(),
        ingress_disposition: Some("ACCEPTED".to_owned()),
        binding_decision_kind: None,
        binding_reason_summary: None,
        session_id_summary: Some("session:***1234".to_owned()),
        task_id_summary: Some("task:***5678".to_owned()),
        command_outcome: None,
        pairing_outcome: None,
        egress_event_id: None,
        delivery_attempt_id: None,
        delivery_state: None,
        governance_reason_code: None,
        provider_message_id_summary: None,
        adapter_payload_hash: None,
        ingress_recorded_at: Some(now),
        binding_decided_at: None,
        egress_created_at: None,
        delivery_updated_at: None,
    };
    let _assert_ports = assert_ports;
}
#[test]
fn governance_admission_request_shape_is_stable() {
    let now = OffsetDateTime::now_utc();
    let request = ChannelDeliveryAdmissionRequest {
        delivery_attempt_id: DeliveryAttemptId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        channel_id: ChannelId(Uuid::new_v4()),
        body_bytes: 42,
        now,
        policy: ChannelDeliveryGovernancePolicy {
            enforcement_enabled: true,
            rate_window_seconds: 60,
            rate_max_messages: 10,
            rate_max_body_bytes: 1_024,
            quota_window_seconds: 3_600,
            quota_max_messages: 100,
            quota_max_body_bytes: 10_240,
        },
    };
    assert_eq!(request.body_bytes, 42);
    assert!(request.policy.validate().is_ok());
}

#[test]
fn control_delivery_request_shape_is_stable() {
    let request = ChannelControlDeliveryEnqueueRequest {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: ChannelId(Uuid::new_v4()),
        thread_binding_id: ChannelThreadBindingId(Uuid::new_v4()),
        body_text: "#zen status: binding=ACTIVE session=IDLE task=NONE".to_owned(),
        now: OffsetDateTime::now_utc(),
    };
    assert!(request.body_text.starts_with("#zen status:"));
}
