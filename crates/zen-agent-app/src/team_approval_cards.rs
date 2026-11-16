//! IM delivery correlation; scoped approval authority remains the only decision ledger.
use anyhow::{anyhow, ensure, Result};
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::*;
use zen_agent_ports::*;

pub(crate) struct TeamApprovalCards {
    store: Arc<dyn TeamApprovalCardRuntimeStorePort>,
    authority: Arc<dyn ApprovalAuthorityStorePort>,
    transport: Arc<dyn ImApprovalCardPort>,
    config: FeishuChannelConfig,
    maintenance: tokio::sync::Mutex<bool>,
}

pub(crate) struct PreparedCardDecision {
    pub event: FeishuCallbackNormalizedCardAction,
    pub receipt: FeishuCallbackReceipt,
    pub actor: ActorContext,
    pub scope: ApprovalScope,
}

impl TeamApprovalCards {
    pub(crate) fn new(
        store: Arc<dyn TeamApprovalCardRuntimeStorePort>,
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        transport: Arc<dyn ImApprovalCardPort>,
        config: FeishuChannelConfig,
    ) -> Self {
        Self {
            store,
            authority,
            transport,
            config,
            maintenance: tokio::sync::Mutex::new(false),
        }
    }

    pub(crate) async fn maintain(&self, now: OffsetDateTime) -> Result<()> {
        let mut initialized = self.maintenance.lock().await;
        if !*initialized {
            self.store.recover_uncertain_approval_cards().await?;
            *initialized = true;
        }
        for (request_id, user_id) in self.store.approval_card_candidates(8, now).await? {
            let Some(request) = self.authority.get_scoped_request(&request_id).await? else {
                continue;
            };
            let Some(user) = self.store.get_user(&user_id).await?.filter(|u| u.enabled) else {
                continue;
            };
            let actor = ActorContext::from_verified(&user, ExecutionOrigin::Channel);
            if self
                .authority
                .authorize_approval_decision(&request_id, Some(&actor), ApprovalDecision::Approve)
                .await
                .is_err()
            {
                continue;
            }
            let card = ApprovalCardRecord {
                request_id: request_id.clone(),
                approver_user_id: user_id,
                provider: "feishu".into(),
                card_nonce: uuid::Uuid::new_v4().to_string(),
                request_updated_at: request.updated_at,
                provider_message_id: None,
                delivered_updated_at: None,
                delivery_status: "PENDING".into(),
                last_error_code: None,
                updated_at: now,
            };
            if !self.store.reserve_approval_card(&card).await? {
                continue;
            }
            let recipients: Vec<_> = self
                .store
                .list_provider_identities(&user_id)
                .await?
                .into_iter()
                .filter(|i| i.provider == "feishu")
                .filter_map(|i| {
                    serde_json::from_str::<(String, String, String)>(&i.external_user_id).ok()
                })
                .filter(|(app, tenant, _)| {
                    Some(app) == self.config.app_id.as_ref()
                        && Some(tenant) == self.config.tenant_key.as_ref()
                })
                .collect();
            if recipients.len() != 1 {
                self.store
                    .save_approval_card_delivery(
                        &card,
                        None,
                        None,
                        "FAILED",
                        Some(if recipients.is_empty() {
                            "approval.card.identity_missing"
                        } else {
                            "approval.card.identity_ambiguous"
                        }),
                        now,
                    )
                    .await?;
                continue;
            }
            let (app_id, tenant_key, open_id) =
                recipients.into_iter().next().expect("one recipient");
            let send = ApprovalCardSend {
                request_id,
                approver_user_id: user_id,
                recipient: ImCardRecipient {
                    provider: "feishu".into(),
                    app_id,
                    tenant_key,
                    open_id,
                },
                summary: request.summary.execution_summary.clone(),
                legal_scopes: request.legal_scopes.clone(),
                expires_at: request.expires_at,
                expected_updated_at: request.updated_at,
                card_nonce: card.card_nonce.clone(),
            };
            match self.transport.send_card(send).await {
                Ok(sent) => {
                    self.store
                        .save_approval_card_delivery(
                            &card,
                            Some(&sent.provider_message_id),
                            Some(request.updated_at),
                            "SENT",
                            None,
                            now,
                        )
                        .await?
                }
                Err(error) => {
                    let definite = error.to_string() == "approval.card.send_failed";
                    self.store
                        .save_approval_card_delivery(
                            &card,
                            None,
                            None,
                            if definite { "FAILED" } else { "NEEDS_REVIEW" },
                            Some(if definite {
                                "approval.card.send_failed"
                            } else {
                                "approval.card.send_uncertain"
                            }),
                            now,
                        )
                        .await?;
                }
            }
        }
        for card in self.store.approval_cards_needing_update(8).await? {
            let Some(request) = self.authority.get_scoped_request(&card.request_id).await? else {
                continue;
            };
            let update = ApprovalCardUpdate {
                request_id: card.request_id.clone(),
                approver_user_id: card.approver_user_id,
                provider: card.provider.clone(),
                provider_message_id: card.provider_message_id.clone().expect("known message"),
                terminal_state: serde_json::to_value(request.state)?
                    .as_str()
                    .ok_or_else(|| anyhow!("approval.card.state_invalid"))?
                    .to_owned(),
                expected_updated_at: request.updated_at,
            };
            match self.transport.update_card(update).await {
                Ok(_) => {
                    self.store
                        .save_approval_card_delivery(
                            &card,
                            None,
                            Some(request.updated_at),
                            "SENT",
                            None,
                            now,
                        )
                        .await?
                }
                Err(_) => {
                    self.store
                        .save_approval_card_delivery(
                            &card,
                            None,
                            None,
                            "FAILED",
                            Some("approval.card.update_failed"),
                            now,
                        )
                        .await?
                }
            }
        }
        Ok(())
    }

    /// Read-only preflight. Receipt is persisted only after observing a committed decision.
    pub(crate) async fn prepare(
        &self,
        event: FeishuCallbackNormalizedCardAction,
        receipt: FeishuCallbackReceipt,
        now: OffsetDateTime,
    ) -> Result<Option<PreparedCardDecision>> {
        event.validate()?;
        ensure!(
            receipt.adapter_id == self.config.adapter_id
                && Some(&event.app_id) == self.config.app_id.as_ref()
                && Some(&event.tenant_key) == self.config.tenant_key.as_ref(),
            "approval.card.scope_mismatch"
        );
        let identity =
            ExternalIdentity::feishu(&event.app_id, &event.tenant_key, &event.operator_open_id)?;
        let identities: Arc<dyn TeamIdentityStorePort> = self.store.clone();
        let user = crate::team_iam::TeamIdentityService::new(identities)
            .resolve_enabled(&identity)
            .await?;
        let card = self
            .store
            .get_approval_card(&event.action.request_id, &user.user_id)
            .await?
            .ok_or_else(|| anyhow!("approval.card.recipient_mismatch"))?;
        ensure!(
            card.provider_message_id.as_deref() == Some(&event.open_message_id)
                && card.card_nonce == event.action.card_nonce
                && card.request_updated_at == event.action.expected_updated_at,
            "approval.card.binding_mismatch"
        );
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::Channel);
        let decision = if event.action.decision == "approve" {
            ApprovalDecision::Approve
        } else {
            ApprovalDecision::Deny
        };
        self.authority
            .authorize_approval_decision(&card.request_id, Some(&actor), decision)
            .await?;
        let request = self
            .authority
            .get_scoped_request(&card.request_id)
            .await?
            .ok_or_else(|| anyhow!("approval.request.not_found"))?;
        if request.state != ApprovalRequestLifecycle::Pending {
            self.record_receipt(receipt).await?;
            return Ok(None);
        }
        ensure!(
            request.updated_at == event.action.expected_updated_at && request.expires_at > now,
            "approval.card.stale"
        );
        let scope = match event.action.scope.as_str() {
            "once" => ApprovalScope::Once,
            "session" => ApprovalScope::Session,
            _ => anyhow::bail!("approval.card.scope_invalid"),
        };
        ensure!(
            request.legal_scopes.contains(&scope),
            "approval.card.scope_invalid"
        );
        // A receipt cannot suppress an undecided request after interruption.
        Ok(Some(PreparedCardDecision {
            event,
            receipt,
            actor,
            scope,
        }))
    }

    pub(crate) async fn record_if_decided(
        &self,
        request: &ScopedApprovalRequestId,
        receipt: FeishuCallbackReceipt,
    ) -> Result<()> {
        if self
            .authority
            .get_scoped_request(request)
            .await?
            .is_some_and(|r| r.state != ApprovalRequestLifecycle::Pending)
        {
            self.record_receipt(receipt).await?;
        }
        Ok(())
    }

    async fn record_receipt(&self, receipt: FeishuCallbackReceipt) -> Result<()> {
        let adapter = receipt.adapter_id.clone();
        let key = receipt.event_id_dedupe_key.clone();
        if let Err(error) = self.store.record_feishu_callback_receipt(receipt).await {
            if self
                .store
                .get_feishu_callback_receipt_by_event_dedupe_key(&adapter, &key)
                .await?
                .is_none()
            {
                return Err(error);
            }
        }
        Ok(())
    }
}

pub(crate) fn toast(
    accepted: bool,
    duplicate: bool,
    content: &str,
) -> crate::channel::api::FeishuCallbackIngressResult {
    crate::channel::api::FeishuCallbackIngressResult {
        http_status_hint: 200, response_json: serde_json::json!({"toast":{"type":if accepted {"info"} else {"error"},"content":content}}).to_string(),
        accepted, duplicate, reason_code: None, ingress_diagnostic_id: None, binding_state: None,
    }
}
