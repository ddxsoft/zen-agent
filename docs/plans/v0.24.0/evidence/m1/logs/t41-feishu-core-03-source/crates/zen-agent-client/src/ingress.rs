use crate::{
    ChannelIngressSubmitSnapshot, ClientError, GatewayPromptSnapshot, IngressKind,
    UnifiedIngressRequest, UnifiedIngressResult, UnifiedIngressSnapshot,
};
use zen_agent_proto::control::{
    channel_control_client::ChannelControlClient, submit_ingress_reply, SubmitIngressReply,
};

pub async fn submit_ingress(
    endpoint: String,
    request: UnifiedIngressRequest,
) -> Result<UnifiedIngressSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = ChannelControlClient::new(channel);
    submit_ingress_with_client(&mut client, request).await
}

pub async fn submit_ingress_with_client(
    client: &mut ChannelControlClient<crate::auth::AuthenticatedChannel>,
    request: UnifiedIngressRequest,
) -> Result<UnifiedIngressSnapshot, ClientError> {
    let reply = client
        .submit_ingress(to_proto_request(request))
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    decode_reply(reply)
}

/// Service-credential bridge transport. channeld authenticates with
/// `x-zen-channel-bridge`, so it must never consult or inject a user token.
pub async fn submit_ingress_with_service_client(
    client: &mut ChannelControlClient<tonic::transport::Channel>,
    request: UnifiedIngressRequest,
    metadata: tonic::metadata::MetadataMap,
) -> Result<UnifiedIngressSnapshot, ClientError> {
    let mut request = tonic::Request::new(to_proto_request(request));
    *request.metadata_mut() = metadata;
    let reply = client
        .submit_ingress(request)
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    decode_reply(reply)
}

fn to_proto_request(
    request: UnifiedIngressRequest,
) -> zen_agent_proto::control::SubmitIngressRequest {
    zen_agent_proto::control::SubmitIngressRequest {
        ingress_kind: request.ingress_kind.as_str().to_owned(),
        adapter_id: request.adapter_id,
        external_message_id: request.external_message_id,
        external_thread_id: request.external_thread_id,
        external_user_id: request.external_user_id,
        text: request.text,
        attachments_json: request.attachments_json,
        skill_names: request.skill_names,
    }
}

fn decode_reply(reply: SubmitIngressReply) -> Result<UnifiedIngressSnapshot, ClientError> {
    let ingress_kind = match reply.ingress_kind.as_str() {
        "gateway" => IngressKind::Gateway,
        "channel" => IngressKind::Channel,
        _ => return Err(contract_error("unknown submit ingress reply kind")),
    };
    let result = reply
        .result
        .ok_or_else(|| missing_field("submit ingress reply result missing"))?;
    let result = match (ingress_kind, result) {
        (IngressKind::Gateway, submit_ingress_reply::Result::GatewayResult(result)) => {
            UnifiedIngressResult::Gateway(GatewayPromptSnapshot {
                session_id: result.session_id,
                task_id: result.task_id,
                task_lifecycle_state: result.task_lifecycle_state,
                created_session: result.created_session,
                applied_skills: result.applied_skills,
            })
        }
        (IngressKind::Channel, submit_ingress_reply::Result::ChannelResult(result)) => {
            UnifiedIngressResult::Channel(ChannelIngressSubmitSnapshot {
                session_id: result.session_id,
                task_id: result.task_id,
                task_lifecycle_state: result.task_lifecycle_state,
                created_session: result.created_session,
                duplicate_ingress: result.duplicate_ingress,
                binding_state: result.binding_state,
                binding_decision_id: result.binding_decision_id,
                ingress_diagnostic_id: result.ingress_diagnostic_id,
                duplicate_reason: result.duplicate_reason,
            })
        }
        _ => return Err(contract_error("submit ingress reply kind/result mismatch")),
    };
    Ok(UnifiedIngressSnapshot {
        ingress_kind,
        adapter_id: reply.adapter_id,
        result,
    })
}

fn missing_field(message: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: message.to_owned(),
    }
}

fn contract_error(message: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "CONTRACT_ERROR".to_owned(),
        message: message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_proto::control::{SubmitChannelIngressReply, SubmitGatewayPromptReply};

    #[test]
    fn request_mapping_preserves_gateway_fields_and_absence() {
        let mapped = to_proto_request(UnifiedIngressRequest {
            ingress_kind: IngressKind::Gateway,
            adapter_id: "gateway.loopback".to_owned(),
            external_message_id: None,
            external_thread_id: "thread-1".to_owned(),
            external_user_id: None,
            text: "hello".to_owned(),
            attachments_json: None,
            skill_names: vec!["skill.safe-execution".to_owned()],
        });
        assert_eq!(mapped.ingress_kind, "gateway");
        assert_eq!(mapped.adapter_id, "gateway.loopback");
        assert_eq!(mapped.external_thread_id, "thread-1");
        assert_eq!(mapped.text, "hello");
        assert!(mapped.external_message_id.is_none());
        assert!(mapped.external_user_id.is_none());
        assert!(mapped.attachments_json.is_none());
        assert_eq!(mapped.skill_names, ["skill.safe-execution"]);
    }

    #[test]
    fn request_mapping_preserves_all_channel_fields() {
        let mapped = to_proto_request(UnifiedIngressRequest {
            ingress_kind: IngressKind::Channel,
            adapter_id: "email.default".to_owned(),
            external_message_id: Some("message-1".to_owned()),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: Some("user-1".to_owned()),
            text: "hello".to_owned(),
            attachments_json: Some("[{\"name\":\"a.txt\"}]".to_owned()),
            skill_names: vec!["skill.safe-execution".to_owned()],
        });
        assert_eq!(mapped.ingress_kind, "channel");
        assert_eq!(mapped.external_message_id.as_deref(), Some("message-1"));
        assert_eq!(mapped.external_user_id.as_deref(), Some("user-1"));
        assert!(mapped.attachments_json.unwrap().contains("a.txt"));
        assert_eq!(mapped.skill_names, ["skill.safe-execution"]);
    }

    #[test]
    fn reply_decoder_preserves_route_specific_fields() {
        let gateway = decode_reply(SubmitIngressReply {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            result: Some(submit_ingress_reply::Result::GatewayResult(
                SubmitGatewayPromptReply {
                    applied_skills: vec!["skill.safe-execution".to_owned()],
                    ..Default::default()
                },
            )),
        })
        .unwrap();
        let UnifiedIngressResult::Gateway(gateway) = gateway.result else {
            panic!("expected gateway result");
        };
        assert_eq!(gateway.applied_skills, ["skill.safe-execution"]);

        let channel = decode_reply(SubmitIngressReply {
            ingress_kind: "channel".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            result: Some(submit_ingress_reply::Result::ChannelResult(
                SubmitChannelIngressReply {
                    duplicate_ingress: true,
                    binding_state: "ACTIVE".to_owned(),
                    ingress_diagnostic_id: "diagnostic-1".to_owned(),
                    ..Default::default()
                },
            )),
        })
        .unwrap();
        let UnifiedIngressResult::Channel(channel) = channel.result else {
            panic!("expected channel result");
        };
        assert!(channel.duplicate_ingress);
        assert_eq!(channel.ingress_diagnostic_id, "diagnostic-1");
    }

    #[test]
    fn reply_decoder_rejects_missing_unknown_and_mismatched_envelopes() {
        let missing = decode_reply(SubmitIngressReply {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            result: None,
        })
        .unwrap_err();
        assert!(
            matches!(missing, ClientError::RpcFailed { ref code, .. } if code == "MISSING_FIELD")
        );

        let unknown = decode_reply(SubmitIngressReply {
            ingress_kind: "future".to_owned(),
            adapter_id: "future.default".to_owned(),
            result: None,
        })
        .unwrap_err();
        assert!(
            matches!(unknown, ClientError::RpcFailed { ref code, .. } if code == "CONTRACT_ERROR")
        );

        let mismatch = decode_reply(SubmitIngressReply {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            result: Some(submit_ingress_reply::Result::ChannelResult(
                SubmitChannelIngressReply::default(),
            )),
        })
        .unwrap_err();
        assert!(
            matches!(mismatch, ClientError::RpcFailed { ref code, .. } if code == "CONTRACT_ERROR")
        );
    }
}
