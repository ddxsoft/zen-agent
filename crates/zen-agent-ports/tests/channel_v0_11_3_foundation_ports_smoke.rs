use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelDeliveryQuotaChargeId, ChannelId, ChannelPairingChallengeId, ChannelPairingState,
    ChannelTraceId, DeliveryAttemptId,
};
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, ChannelPairingAttemptRequest, ChannelPairingStorePort,
    ChannelTraceQuery, ChannelTraceStorePort, RecordChannelDeliveryQuotaChargeRequest,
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
    let _assert_ports = assert_ports;
}
