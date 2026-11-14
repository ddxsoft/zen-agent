use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use time::format_description::well_known::Rfc3339;
use zen_agent_domain::{ApprovalScope, FeishuChannelConfig};
use zen_agent_ports::{
    ApprovalCardDelivery, ApprovalCardSend, ApprovalCardUpdate, ImApprovalCardPort,
};

use super::feishu::{
    FeishuHttpClientPort, FeishuHttpRequest, FeishuOutboundSecretResolverPort,
    FeishuOutboundTransport,
};

/// Uses the same scoped profile, secret resolver and bounded HTTP client as text delivery.
pub struct FeishuApprovalCardTransport<R, H> {
    transport: FeishuOutboundTransport<R, H>,
    config: FeishuChannelConfig,
}

impl<R, H> FeishuApprovalCardTransport<R, H> {
    pub fn new(config: FeishuChannelConfig, transport: FeishuOutboundTransport<R, H>) -> Self {
        Self { transport, config }
    }
}

fn card(elements: Vec<Value>, title: &str) -> Value {
    json!({"schema":"2.0", "config":{"update_multi":true},
        "header":{"title":{"tag":"plain_text","content":title}},
        "body":{"elements":elements}})
}

fn pending_card(send: &ApprovalCardSend) -> Result<Value> {
    zen_agent_domain::RedactedApprovalSummary::new(
        &send.summary.safe_action,
        &send.summary.argument_shape_json,
        &send.summary.mount_summary_json,
        &send.summary.network_summary_json,
        &send.summary.resource_summary_json,
        &send.summary.environment_names_json,
    )?;
    ensure!(
        send.legal_scopes.contains(&ApprovalScope::Once)
            && send
                .legal_scopes
                .iter()
                .all(|scope| matches!(scope, ApprovalScope::Once | ApprovalScope::Session)),
        "approval.card.scope_unavailable"
    );
    let summary =
        json!({"request_id":send.request_id.to_string(), "action":send.summary.safe_action,
        "arguments":serde_json::from_str::<Value>(&send.summary.argument_shape_json)?,
        "mounts":serde_json::from_str::<Value>(&send.summary.mount_summary_json)?,
        "network":serde_json::from_str::<Value>(&send.summary.network_summary_json)?,
        "resources":serde_json::from_str::<Value>(&send.summary.resource_summary_json)?,
        "environment_names":serde_json::from_str::<Value>(&send.summary.environment_names_json)?,
        "expires_at":send.expires_at.format(&Rfc3339)?})
        .to_string()
        .replace('`', "\\u0060")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    let mut elements =
        vec![json!({"tag":"markdown", "content":format!("```json\n{summary}\n```")})];
    for scope in &send.legal_scopes {
        let (value, label) = match scope {
            ApprovalScope::Once => ("once", "批准本次"),
            ApprovalScope::Session => ("session", "批准此 Session 的固定配置"),
            _ => unreachable!(),
        };
        elements.push(button(send, "approve", value, label)?);
    }
    elements.push(button(send, "reject", "once", "拒绝")?);
    Ok(card(elements, "Zen Agent 审批"))
}

fn button(send: &ApprovalCardSend, decision: &str, scope: &str, label: &str) -> Result<Value> {
    Ok(
        json!({"tag":"button", "text":{"tag":"plain_text","content":label},
        "type":if decision == "approve" {"primary"} else {"default"},
        "behaviors":[{"type":"callback", "value":{
            "zen":"approval_decision_v1", "request_id":send.request_id.to_string(),
            "decision":decision, "scope":scope, "expected_updated_at":send.expected_updated_at.format(&Rfc3339)?,
            "card_nonce":send.card_nonce,
        }}]}),
    )
}

#[async_trait]
impl<R, H> ImApprovalCardPort for FeishuApprovalCardTransport<R, H>
where
    R: FeishuOutboundSecretResolverPort,
    H: FeishuHttpClientPort,
{
    async fn send_card(&self, send: ApprovalCardSend) -> Result<ApprovalCardDelivery> {
        ensure!(
            self.config.outbound_text_enabled
                && send.recipient.provider == "feishu"
                && self.config.app_id.as_deref() == Some(send.recipient.app_id.as_str())
                && self.config.tenant_key.as_deref() == Some(send.recipient.tenant_key.as_str()),
            "approval.card.send_failed"
        );
        let content = pending_card(&send)?.to_string();
        ensure!(content.len() <= 30_000, "approval.card.send_failed");
        let token = self
            .transport
            .resolve_tenant_token(&self.config, 1500)
            .await
            .map_err(|_| anyhow!("approval.card.send_failed"))?;
        let response = self.transport.http.request_json(FeishuHttpRequest {
            method:"POST".into(), path:"/open-apis/im/v1/messages?receive_id_type=open_id".into(),
            authorization:Some(format!("Bearer {token}")),
            json_body:json!({"receive_id":send.recipient.open_id, "msg_type":"interactive", "content":content}),
            timeout_ms:1500,
        }).await.map_err(|_| anyhow!("approval.card.send_uncertain"))?;
        // Once submitted, malformed/failed responses are conservatively uncertain:
        // persist the correlation for review instead of sending another card.
        let body: Value = serde_json::from_str(&response.body)
            .map_err(|_| anyhow!("approval.card.send_uncertain"))?;
        ensure!(
            (200..300).contains(&response.status) && body["code"].as_i64() == Some(0),
            "approval.card.send_uncertain"
        );
        let id = body
            .pointer("/data/message_id")
            .and_then(Value::as_str)
            .filter(|id| valid_message_id(id))
            .ok_or_else(|| anyhow!("approval.card.send_uncertain"))?;
        Ok(ApprovalCardDelivery {
            provider_message_id: id.into(),
        })
    }

    async fn update_card(&self, update: ApprovalCardUpdate) -> Result<ApprovalCardDelivery> {
        ensure!(
            update.provider == "feishu" && valid_message_id(&update.provider_message_id),
            "approval.card.update_failed"
        );
        let token = self
            .transport
            .resolve_tenant_token(&self.config, 1500)
            .await
            .map_err(|_| anyhow!("approval.card.update_failed"))?;
        let content = card(
            vec![
                json!({"tag":"markdown", "content":format!("审批 {}：{}", update.request_id, update.terminal_state)}),
            ],
            "Zen Agent 审批状态",
        );
        let response = self
            .transport
            .http
            .request_json(FeishuHttpRequest {
                method: "PATCH".into(),
                path: format!("/open-apis/im/v1/messages/{}", update.provider_message_id),
                authorization: Some(format!("Bearer {token}")),
                json_body: json!({"content":content.to_string()}),
                timeout_ms: 1500,
            })
            .await
            .map_err(|_| anyhow!("approval.card.update_failed"))?;
        let body: Value = serde_json::from_str(&response.body)
            .map_err(|_| anyhow!("approval.card.update_failed"))?;
        ensure!(
            (200..300).contains(&response.status) && body["code"].as_i64() == Some(0),
            "approval.card.update_failed"
        );
        Ok(ApprovalCardDelivery {
            provider_message_id: update.provider_message_id,
        })
    }
}

fn valid_message_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::super::feishu::{
        FeishuHttpResponse, ScriptedFeishuHttpClient, StaticFeishuOutboundSecretResolver,
    };
    use super::*;
    use zen_agent_domain::*;

    #[tokio::test]
    async fn approval_cards_use_json2_callback_buttons_and_same_app_patch() -> Result<()> {
        let now = time::OffsetDateTime::now_utc();
        let config = FeishuChannelConfig {
            app_id: Some("cli_cards".into()),
            tenant_key: Some("tenant_cards".into()),
            config_id: FeishuChannelConfigId(uuid::Uuid::new_v4()),
            adapter_id: "feishu.default".into(),
            tenant_key_summary: "tenant:***test".into(),
            app_id_summary: "app:***test".into(),
            app_secret_ref: "env:CARD_APP_SECRET".into(),
            verification_token_ref: "env:CARD_TOKEN".into(),
            encrypt_key_ref: Some("env:CARD_KEY".into()),
            encrypted_callback_enabled: true,
            bot_user_id_summary: "bot:***test".into(),
            base_url_host_summary: "open.feishu.cn".into(),
            callback_public_url_summary: "https://example.com/callback".into(),
            event_mode: FeishuCallbackEventMode::CallbackHttp,
            enabled_event_types: vec!["card.action.trigger".into()],
            allowed_chat_types: vec!["p2p".into()],
            outbound_text_enabled: true,
            network_egress_policy_ref: None,
            trust_policy_ref: None,
            readiness_state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::ConfigReady,
            created_at: now,
            updated_at: now,
        };
        let token_response = r#"{"code":0,"tenant_access_token":"fixture-access-token"}"#;
        let http = ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(200, token_response))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_card_wire"}}"#,
            ))
            .push_response(FeishuHttpResponse::json(200, token_response))
            .push_response(FeishuHttpResponse::json(200, r#"{"code":0}"#));
        let transport = FeishuApprovalCardTransport::new(
            config,
            FeishuOutboundTransport::new(
                StaticFeishuOutboundSecretResolver::new()
                    .with_app_secret("env:CARD_APP_SECRET", "fixture-app-secret"),
                http.clone(),
            ),
        );
        let request_id = ScopedApprovalRequestId::parse(&uuid::Uuid::new_v4().to_string())?;
        let user_id = UserId(uuid::Uuid::new_v4());
        let delivery = transport
            .send_card(ApprovalCardSend {
                request_id: request_id.clone(),
                approver_user_id: user_id,
                recipient: zen_agent_ports::ImCardRecipient {
                    provider: "feishu".into(),
                    app_id: "cli_cards".into(),
                    tenant_key: "tenant_cards".into(),
                    open_id: "ou_exact_recipient".into(),
                },
                summary: RedactedApprovalSummary::new(
                    "native.shell.run",
                    r#"{"execution_plan_digest":"digest","label":"<at id=all>`"}"#,
                    "[]",
                    r#"{"mode":"none"}"#,
                    "{}",
                    "[]",
                )?,
                legal_scopes: std::collections::BTreeSet::from([
                    ApprovalScope::Once,
                    ApprovalScope::Session,
                ]),
                expires_at: now + time::Duration::minutes(10),
                expected_updated_at: now,
                card_nonce: uuid::Uuid::new_v4().to_string(),
            })
            .await?;
        assert_eq!(delivery.provider_message_id, "om_card_wire");
        transport
            .update_card(ApprovalCardUpdate {
                request_id: request_id.clone(),
                approver_user_id: user_id,
                provider: "feishu".into(),
                provider_message_id: delivery.provider_message_id,
                terminal_state: "consumed".into(),
                expected_updated_at: now + time::Duration::seconds(1),
            })
            .await?;
        let calls = http.calls();
        assert_eq!(calls[0].json_body["app_id"], "cli_cards");
        assert_eq!(calls[2].json_body["app_id"], "cli_cards");
        assert_eq!(calls[1].method, "POST");
        assert_eq!(
            calls[1].path,
            "/open-apis/im/v1/messages?receive_id_type=open_id"
        );
        assert_eq!(calls[1].json_body["receive_id"], "ou_exact_recipient");
        assert_eq!(calls[1].json_body["msg_type"], "interactive");
        let pending: Value = serde_json::from_str(calls[1].json_body["content"].as_str().unwrap())?;
        assert_eq!(pending["schema"], "2.0");
        assert_eq!(pending["config"]["update_multi"], true);
        assert!(!pending["body"]["elements"][0]["content"]
            .as_str()
            .unwrap()
            .contains("<at"));
        let buttons = pending["body"]["elements"].as_array().unwrap();
        assert_eq!(buttons[1]["behaviors"][0]["value"]["scope"], "once");
        assert_eq!(buttons[2]["behaviors"][0]["value"]["scope"], "session");
        assert_eq!(buttons[1]["behaviors"][0]["type"], "callback");
        assert_eq!(
            buttons[1]["behaviors"][0]["value"]["request_id"],
            request_id.to_string()
        );
        assert!(!calls[1].json_body["content"]
            .as_str()
            .unwrap()
            .contains("fixture-app-secret"));
        assert_eq!(calls[3].method, "PATCH");
        assert_eq!(calls[3].path, "/open-apis/im/v1/messages/om_card_wire");
        assert_eq!(calls[1].authorization, calls[3].authorization);
        let terminal: Value =
            serde_json::from_str(calls[3].json_body["content"].as_str().unwrap())?;
        assert_eq!(terminal["schema"], "2.0");
        assert_eq!(terminal["config"]["update_multi"], true);
        assert!(!terminal.to_string().contains("behaviors"));
        Ok(())
    }
}
