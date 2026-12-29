use anyhow::Result;
use std::sync::Arc;
use tempfile::TempDir;
use time::OffsetDateTime;
use zen_agent_adapters::{
    FeishuCallbackVerifier, SqliteRuntimeStateStore, StaticFeishuCallbackSecretResolver,
};
use zen_agent_app::{
    ChannelBindingReviewRequest, ChannelIngressRequest, FeishuCallbackIngressRequest,
    RuntimeBuilder, ZenAgentApp,
};
use zen_agent_core::FeishuProfileConfig;
use zen_agent_domain::{ExternalIdentity, OrgRole, TeamUser, UserId};
use zen_agent_ports::{
    ChannelStorePort, FeishuCallbackHeaders, SessionStorePort, TaskStorePort, TeamIdentityStorePort,
};

fn profile() -> FeishuProfileConfig {
    serde_json::from_value(serde_json::json!({
        "app_id":"cli_app", "tenant_key":"tenant-a", "app_secret_ref":"env:T22_APP_SECRET",
        "verification_token_ref":"env:T22_VERIFICATION", "callback_public_url":"https://example.test/webhook/feishu"
    })).unwrap()
}
async fn fixture() -> Result<(
    TempDir,
    SqliteRuntimeStateStore,
    ZenAgentApp,
    TeamUser,
    TeamUser,
)> {
    let dir = TempDir::new()?;
    let database_url =
        format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.path().join("state.db"),
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    let a = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let b = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "B".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let identities = zen_agent_app::team_iam::TeamIdentityService::new(Arc::new(store.clone()));
    for (user, open_id) in [(&a, "ou_a"), (&b, "ou_b")] {
        store.create_user(user).await?;
        identities
            .link_registered(
                &user.user_id,
                &ExternalIdentity::feishu("cli_app", "tenant-a", open_id)?,
            )
            .await?;
    }
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(dir.path().join("workspace"))
        .with_session_workspace(Arc::new(zen_agent_app::workspace::WorkspaceService::new(
            Arc::new(store.clone()),
            dir.path().join("workspace"),
        )?))
        .with_team_feishu(profile())
        .with_team_risk_policy_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/policies/team-risk-policy.toml"))
        .build()
        .await?;
    Ok((dir, store, app, a, b))
}
fn request(sender: &str, message: &str) -> FeishuCallbackIngressRequest {
    let now = OffsetDateTime::now_utc();
    FeishuCallbackIngressRequest {
        adapter_id:"feishu.default".into(),
        raw_body:serde_json::to_vec(&serde_json::json!({
            "schema":"2.0", "header":{"event_id":format!("ev_{message}"),"event_type":"im.message.receive_v1", "token":"fixture-token", "app_id":"cli_app", "tenant_key":"tenant-a"},
            "event":{"sender":{"sender_id":{"open_id":sender}},"message":{"message_id":message,"chat_id":"oc_group","chat_type":"group", "message_type":"text","create_time":(now.unix_timestamp()*1000).to_string(),"content":"{\"text\":\"hello\"}"}}
        })).unwrap(),
        headers:FeishuCallbackHeaders::default(),received_at:now,
    }
}
fn verifier() -> FeishuCallbackVerifier<StaticFeishuCallbackSecretResolver> {
    FeishuCallbackVerifier::new(
        StaticFeishuCallbackSecretResolver::new()
            .with_secret("env:T22_VERIFICATION", "fixture-token"),
    )
}

#[tokio::test]
async fn same_group_members_get_private_owned_sessions_without_oauth_or_pairing() -> Result<()> {
    let (_dir, store, app, a, b) = fixture().await?;
    let verifier = verifier();
    for (sender, message) in [("ou_a", "m_a"), ("ou_b", "m_b"), ("ou_a", "m_a2")] {
        assert!(
            app.channel()
                .submit_feishu_callback_ingress(request(sender, message), &verifier)
                .await?
                .accepted
        );
    }
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .unwrap();
    assert!(
        store
            .get_identity_binding(&channel.channel_id, "ou_a")
            .await?
            .is_none(),
        "no second member source"
    );
    let bindings = store
        .list_thread_bindings(Some(&channel.channel_id))
        .await?;
    assert_eq!(bindings.len(), 2);
    for user in [&a, &b] {
        let key =
            serde_json::to_string(&("feishu.default", "oc_group", user.user_id.0.to_string()))?;
        let binding = bindings
            .iter()
            .find(|binding| binding.external_thread_id == key)
            .unwrap();
        let session = store.get_session(&binding.session_id).await?.unwrap();
        assert_eq!(session.owner_id, user.user_id);
        assert_eq!(
            store.list_session_tasks(&session.session_id).await?.len(),
            if user.user_id == a.user_id { 2 } else { 1 }
        );
    }
    assert_ne!(bindings[0].session_id, bindings[1].session_id);
    // Even a corrupted private route cannot make B select A's session.
    let a_binding = bindings
        .iter()
        .find(|binding| {
            binding
                .external_thread_id
                .contains(&a.user_id.0.to_string())
        })
        .unwrap();
    let mut b_binding = bindings
        .iter()
        .find(|binding| {
            binding
                .external_thread_id
                .contains(&b.user_id.0.to_string())
        })
        .unwrap()
        .clone();
    b_binding.session_id = a_binding.session_id.clone();
    store.upsert_thread_binding(b_binding).await?;
    let error = app
        .channel()
        .submit_feishu_callback_ingress(request("ou_b", "m_poisoned_route"), &verifier)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("team.channel.session_not_found"));
    Ok(())
}

#[tokio::test]
async fn concurrent_first_callbacks_and_retries_keep_one_route_and_one_execution_per_message(
) -> Result<()> {
    let (_dir, store, app, _a, _b) = fixture().await?;
    let verifier = verifier();
    let channel = app.channel();
    let first = request("ou_a", "m_first");
    let (one, two) = tokio::join!(
        channel.submit_feishu_callback_ingress(first.clone(), &verifier),
        channel.submit_feishu_callback_ingress(first, &verifier)
    );
    let (one, two) = (one?, two?);
    assert_ne!(one.accepted, two.accepted);
    assert_ne!(one.duplicate, two.duplicate);
    let (one, two) = tokio::join!(
        channel.submit_feishu_callback_ingress(request("ou_a", "m_second"), &verifier),
        channel.submit_feishu_callback_ingress(request("ou_a", "m_third"), &verifier)
    );
    assert!(one?.accepted && two?.accepted);
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .unwrap();
    let bindings = store
        .list_thread_bindings(Some(&channel.channel_id))
        .await?;
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        store
            .list_session_tasks(&bindings[0].session_id)
            .await?
            .len(),
        3
    );
    Ok(())
}

#[tokio::test]
async fn unregistered_disabled_wrong_scope_and_unverified_ingress_cannot_use_old_bindings(
) -> Result<()> {
    let (_dir, store, app, a, _b) = fixture().await?;
    let verifier = verifier();
    // A historical active identity/thread must not grant team membership.
    let actor = zen_agent_domain::ActorContext::from_verified(
        &a,
        zen_agent_domain::ExecutionOrigin::Channel,
    );
    let session = zen_agent_app::workspace::WorkspaceService::new(
        Arc::new(store.clone()),
        _dir.path().join("workspace"),
    )?
    .create_session(&actor, None, None)
    .await?;
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .unwrap();
    let mut legacy = zen_agent_domain::ChannelIdentityBinding::new(
        uuid::Uuid::new_v4(),
        channel.channel_id.clone(),
        "ou_unknown",
        session.workspace_id.clone(),
        OffsetDateTime::now_utc(),
    );
    legacy.state = zen_agent_domain::ChannelIdentityBindingState::Active;
    store.upsert_identity_binding(legacy).await?;
    store
        .upsert_thread_binding(zen_agent_domain::ChannelThreadBinding::new(
            uuid::Uuid::new_v4(),
            channel.channel_id,
            "oc_group",
            session.session_id,
            session.workspace_id,
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let error = app
        .channel()
        .submit_feishu_callback_ingress(request("ou_unknown", "unknown"), &verifier)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("team.identity.unregistered"));
    store.set_user_enabled(&a.user_id, false).await?;
    let error = app
        .channel()
        .submit_feishu_callback_ingress(request("ou_a", "disabled"), &verifier)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("team.user.disabled"));
    store.set_user_enabled(&a.user_id, true).await?;
    for (field, value) in [("app_id", "cli_other"), ("tenant_key", "tenant-b")] {
        let mut incoming = request("ou_a", field);
        let mut body: serde_json::Value = serde_json::from_slice(&incoming.raw_body)?;
        body["header"][field] = value.into();
        incoming.raw_body = serde_json::to_vec(&body)?;
        assert!(
            !app.channel()
                .submit_feishu_callback_ingress(incoming, &verifier)
                .await?
                .accepted
        );
    }
    assert!(app
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".into(),
            external_user_id: "ou_unknown".into(),
            external_thread_id: "oc_group".into(),
            workspace_id: "default".into(),
            session_id: None,
            reason: "old pairing".into(),
            operator_id: "legacy".into(),
        })
        .await
        .is_err());
    assert!(app
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".into(),
            external_message_id: "spoofed".into(),
            external_thread_id: "oc_group".into(),
            external_user_id: "ou_a".into(),
            text: "hello".into(),
            attachments_json: "[]".into(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await
        .is_err());
    assert!(store.list_tasks().await?.is_empty());
    Ok(())
}
