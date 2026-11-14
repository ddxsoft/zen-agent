//! Canonical team identity resolution. Authentication remains an ingress duty.
use anyhow::{anyhow, ensure, Result};
use std::sync::Arc;
use zen_agent_domain::{ExternalIdentity, TeamUser, UserId};
use zen_agent_ports::TeamIdentityStorePort;

pub struct TeamIdentityService {
    store: Arc<dyn TeamIdentityStorePort>,
}

impl TeamIdentityService {
    pub fn new(store: Arc<dyn TeamIdentityStorePort>) -> Self {
        Self { store }
    }

    /// Call only with an identity obtained from a verified provider/event.
    /// Always query the current member record; do not cache enablement or roles.
    pub async fn resolve_enabled(&self, identity: &ExternalIdentity) -> Result<TeamUser> {
        let user = self
            .store
            .find_user_by_identity(identity.provider(), identity.external_user_id())
            .await?
            .ok_or_else(|| anyhow!("team.identity.unregistered"))?;
        ensure!(user.enabled, "team.user.disabled");
        ensure!(
            user.user_id != UserId::local_single_user(),
            "team.user.reserved_local_identity"
        );
        Ok(user)
    }

    /// Host-only/admin registration; the caller must authorize administration.
    /// Does not create users, enable members, or reassign existing identities.
    pub async fn link_registered(
        &self,
        user_id: &UserId,
        identity: &ExternalIdentity,
    ) -> Result<()> {
        ensure!(
            *user_id != UserId::local_single_user(),
            "team.user.reserved_local_identity"
        );
        ensure!(
            self.store.get_user(user_id).await?.is_some(),
            "team.user.not_found"
        );
        match self
            .store
            .link_identity(user_id, identity.provider(), identity.external_user_id())
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => {
                // The unique INSERT arbitrates concurrent registrations. An
                // existing link to this same user is a successful idempotent retry.
                let linked = self
                    .store
                    .find_user_by_identity(identity.provider(), identity.external_user_id())
                    .await?;
                if linked.is_some_and(|user| user.user_id == *user_id) {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }
}

/// Project the operator profile once at startup. Summaries never serve as IDs.
pub(crate) async fn configure_feishu_channel(
    store: &zen_agent_adapters::SqliteRuntimeStateStore,
    profile: &zen_agent_core::FeishuProfileConfig,
) -> Result<()> {
    use zen_agent_domain::*;
    use zen_agent_ports::ChannelStorePort;
    profile.validate()?;
    let now = time::OffsetDateTime::now_utc();
    let existing = store
        .get_feishu_channel_config_by_adapter_id("feishu.default")
        .await?;
    store
        .upsert_feishu_channel_config(FeishuChannelConfig {
            app_id: Some(profile.app_id.clone()),
            tenant_key: Some(profile.tenant_key.clone()),
            config_id: existing
                .as_ref()
                .map(|config| config.config_id.clone())
                .unwrap_or_else(|| FeishuChannelConfigId(uuid::Uuid::new_v4())),
            adapter_id: "feishu.default".into(),
            tenant_key_summary: "tenant:***profile".into(),
            app_id_summary: "app:***profile".into(),
            app_secret_ref: profile.app_secret_ref.clone(),
            verification_token_ref: profile.verification_token_ref.clone(),
            encrypt_key_ref: profile.encrypt_key_ref.clone(),
            encrypted_callback_enabled: profile.encrypt_key_ref.is_some(),
            bot_user_id_summary: "bot:***profile".into(),
            base_url_host_summary: "open.feishu.cn".into(),
            callback_public_url_summary: profile.callback_public_url.clone(),
            event_mode: FeishuCallbackEventMode::CallbackHttp,
            enabled_event_types: vec!["im.message.receive_v1".into(), "card.action.trigger".into()],
            allowed_chat_types: vec!["p2p".into(), "group".into()],
            outbound_text_enabled: true,
            network_egress_policy_ref: None,
            trust_policy_ref: None,
            readiness_state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::ConfigReady,
            created_at: existing.map(|config| config.created_at).unwrap_or(now),
            updated_at: now,
        })
        .await?;
    let channel = match store.get_channel_by_adapter_id("feishu.default").await? {
        Some(channel) => channel,
        None => {
            store
                .upsert_channel(Channel::new(
                    ChannelId(uuid::Uuid::new_v4()),
                    ChannelKind::Feishu,
                    "feishu.default",
                    ChannelRiskClass::TeamCollaboration,
                    vec![
                        ChannelCapability::InboundText,
                        ChannelCapability::OutboundText,
                    ],
                    now,
                ))
                .await?
        }
    };
    store.set_channel_enabled(&channel.channel_id, true).await?;
    Ok(())
}
