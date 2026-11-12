use anyhow::Result;
use std::sync::Arc;
use tempfile::TempDir;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::team_iam::TeamIdentityService;
use zen_agent_domain::{ExternalIdentity, OrgRole, TeamUser, UserId};
use zen_agent_ports::TeamIdentityStorePort;

async fn fixture() -> Result<(
    TempDir,
    Arc<SqliteRuntimeStateStore>,
    TeamIdentityService,
    TeamUser,
    TeamUser,
)> {
    let dir = TempDir::new()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(
            &format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/"),
        )
        .await?,
    );
    let a = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "Same name".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let b = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "Same name".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&a).await?;
    store.create_user(&b).await?;
    let service = TeamIdentityService::new(store.clone());
    Ok((dir, store, service, a, b))
}

#[tokio::test]
async fn resolves_only_registered_enabled_members_in_the_exact_feishu_scope() -> Result<()> {
    let (_dir, store, service, a, b) = fixture().await?;
    let identity = ExternalIdentity::feishu("cli_app", "tenant-a", "ou_member")?;
    assert_eq!(identity.provider(), "feishu");
    assert_eq!(
        identity.external_user_id(),
        r#"["cli_app","tenant-a","ou_member"]"#
    );
    assert_eq!(
        service
            .resolve_enabled(&identity)
            .await
            .unwrap_err()
            .to_string(),
        "team.identity.unregistered"
    );
    service.link_registered(&a.user_id, &identity).await?;
    service.link_registered(&a.user_id, &identity).await?;
    for _ in 0..2 {
        assert_eq!(service.resolve_enabled(&identity).await?, a);
    }
    for (app, tenant, open) in [
        ("cli_other", "tenant-a", "ou_member"),
        ("cli_app", "tenant-b", "ou_member"),
        ("cli_app", "tenant-a", "ou_other"),
    ] {
        let other = ExternalIdentity::feishu(app, tenant, open)?;
        assert_eq!(
            service
                .resolve_enabled(&other)
                .await
                .unwrap_err()
                .to_string(),
            "team.identity.unregistered"
        );
    }
    // Same display name and even an administrator role cannot claim A's identity.
    assert_eq!(
        service
            .link_registered(&b.user_id, &identity)
            .await
            .unwrap_err()
            .to_string(),
        "team.identity.already_linked"
    );
    assert_eq!(service.resolve_enabled(&identity).await?, a);
    let unknown = UserId(uuid::Uuid::new_v4());
    let fresh = ExternalIdentity::feishu("cli_app", "tenant-a", "ou_fresh")?;
    assert_eq!(
        service
            .link_registered(&unknown, &fresh)
            .await
            .unwrap_err()
            .to_string(),
        "team.user.not_found"
    );
    assert!(store
        .find_user_by_identity(fresh.provider(), fresh.external_user_id())
        .await?
        .is_none());
    store.set_user_enabled(&a.user_id, false).await?;
    assert_eq!(
        service
            .resolve_enabled(&identity)
            .await
            .unwrap_err()
            .to_string(),
        "team.user.disabled"
    );
    store.set_user_enabled(&a.user_id, true).await?;
    assert_eq!(service.resolve_enabled(&identity).await?, a);
    assert_eq!(
        store.list_users().await?.len(),
        2,
        "resolution must not create accounts"
    );
    let local = TeamUser {
        user_id: UserId::local_single_user(),
        display_name: "Local".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&local).await?;
    assert_eq!(
        service
            .link_registered(&local.user_id, &fresh)
            .await
            .unwrap_err()
            .to_string(),
        "team.user.reserved_local_identity"
    );
    // Even an existing raw store link must not authenticate the reserved local user.
    store
        .link_identity(&local.user_id, fresh.provider(), fresh.external_user_id())
        .await?;
    assert_eq!(
        service
            .resolve_enabled(&fresh)
            .await
            .unwrap_err()
            .to_string(),
        "team.user.reserved_local_identity"
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_registration_is_idempotent_for_one_user_and_never_reassigns() -> Result<()> {
    let (_dir, _store, service, a, b) = fixture().await?;
    let identity = ExternalIdentity::feishu("cli_app", "tenant-a", "ou_same")?;
    let (one, two) = tokio::join!(
        service.link_registered(&a.user_id, &identity),
        service.link_registered(&a.user_id, &identity)
    );
    one?;
    two?;
    let contested = ExternalIdentity::feishu("cli_app", "tenant-a", "ou_contested")?;
    let (one, two) = tokio::join!(
        service.link_registered(&a.user_id, &contested),
        service.link_registered(&b.user_id, &contested)
    );
    assert_ne!(one.is_ok(), two.is_ok());
    let winner = if one.is_ok() { a } else { b };
    assert_eq!(service.resolve_enabled(&contested).await?, winner);
    Ok(())
}

#[test]
fn feishu_identity_preserves_components_and_rejects_empty_or_oversized_input() -> Result<()> {
    let exact = "x".repeat(512);
    let oversized = "x".repeat(513);
    ExternalIdentity::feishu(&exact, &exact, &exact)?;
    for value in ["", " \t", oversized.as_str(), &"界".repeat(171)] {
        assert!(ExternalIdentity::feishu(value, "tenant", "ou_user").is_err());
        assert!(ExternalIdentity::feishu("cli_app", value, "ou_user").is_err());
        assert!(ExternalIdentity::feishu("cli_app", "tenant", value).is_err());
    }
    let one = ExternalIdentity::feishu("app:part", "tenant", "ou_user")?;
    let two = ExternalIdentity::feishu("app", "part:tenant", "ou_user")?;
    assert_ne!(
        one, two,
        "component separators must not merge distinct identities"
    );
    let escaped = ExternalIdentity::feishu("app\"", "tenant\\", "ou_user")?;
    let components: Vec<String> = serde_json::from_str(escaped.external_user_id())?;
    assert_eq!(components, ["app\"", "tenant\\", "ou_user"]);
    Ok(())
}
