use anyhow::Result;
use std::sync::Arc;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::team_auth::TeamAuthService;
use zen_agent_domain::{ExecutionOrigin, OrgRole, TeamUser, UserId};
use zen_agent_ports::{TeamIdentityStorePort, TeamLoginStorePort};

async fn setup() -> Result<(
    tempfile::TempDir,
    Arc<SqliteRuntimeStateStore>,
    TeamUser,
    TeamUser,
)> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("app_pairing.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let admin = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Admin".into(),
            org_role: OrgRole::Admin,
            enabled: true,
        })
        .await?;
    let member = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    Ok((dir, store, admin, member))
}

#[tokio::test]
async fn issue_and_redeem_pairing_code_for_web_and_mobile() -> Result<()> {
    let (_dir, store, admin, member) = setup().await?;
    let auth = TeamAuthService::new(store.clone(), store.clone(), None).await?;
    assert!(!auth.has_oauth_provider());

    // Mobile pairing code
    let issued = auth
        .issue_pairing_code(
            member.user_id,
            Some(admin.user_id),
            Some("mobile"),
            "Member Phone",
            None,
        )
        .await?;
    assert!(issued.pairing_code.starts_with("zen_pair_"));
    assert_eq!(issued.pairing_code.len(), "zen_pair_".len() + 32);
    assert_eq!(issued.expires_in, 600);
    assert_eq!(issued.allowed_device_kind.as_deref(), Some("mobile"));

    // Reject malformed codes and invalid device_kind
    assert!(auth
        .redeem_pairing_code("not-a-code", "mobile", "Phone")
        .await
        .is_err());
    assert!(auth
        .redeem_pairing_code(&issued.pairing_code, "tablet", "iPad")
        .await
        .is_err());
    assert!(auth
        .redeem_pairing_code(&issued.pairing_code, "web", "Browser")
        .await
        .is_err());

    // Uppercase hex manual entry is accepted and normalized
    let upper = format!("zen_pair_{}", issued.pairing_code[9..].to_ascii_uppercase());
    let redeemed = auth
        .redeem_pairing_code(&upper, "mobile", "Member iPhone")
        .await?;
    assert_eq!(redeemed.user_id, member.user_id);
    assert_eq!(redeemed.pairing_id, issued.pairing_id);
    assert!(redeemed.token.starts_with("zen_"));
    assert_eq!(redeemed.expires_in, 30 * 86400);

    // Minted token works with standard authenticate()
    let actor = auth
        .authenticate(&redeemed.token, ExecutionOrigin::RemoteHttp)
        .await?;
    assert_eq!(actor.user_id(), member.user_id);

    // Replay rejected
    assert!(auth
        .redeem_pairing_code(&issued.pairing_code, "mobile", "Replay")
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn ttl_and_label_validation_enforced() -> Result<()> {
    let (_dir, store, admin, member) = setup().await?;
    let auth = TeamAuthService::new(store.clone(), store.clone(), None).await?;

    for bad_ttl in [0, 59, 3601, 99999] {
        assert!(auth
            .issue_pairing_code(
                member.user_id,
                Some(admin.user_id),
                None,
                "ok",
                Some(bad_ttl),
            )
            .await
            .is_err());
    }
    assert!(auth
        .issue_pairing_code(
            member.user_id,
            Some(admin.user_id),
            Some("unknown"),
            "ok",
            Some(600),
        )
        .await
        .is_err());
    assert!(auth
        .issue_pairing_code(
            member.user_id,
            Some(admin.user_id),
            None,
            "bad\nlabel",
            Some(600),
        )
        .await
        .is_err());
    assert!(auth
        .issue_pairing_code(
            member.user_id,
            Some(admin.user_id),
            None,
            &"x".repeat(129),
            Some(600),
        )
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn for_pairing_admin_preserves_in_flight_login_requests_and_revokes_codes() -> Result<()> {
    let (_dir, store, _admin, member) = setup().await?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let inserted = store
        .insert_login(
            &zen_agent_ports::TeamLoginRequest {
                device_hash: "d".repeat(64),
                user_code_hash: "c".repeat(64),
                expires_at: now + 300,
                device_kind: "cli".into(),
                label: "pending-cli".into(),
            },
            now,
        )
        .await?;
    assert!(inserted);

    // Side-effect-free constructor must NOT clear pending login requests
    let admin_auth = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let summary = store.login_request_summary(&"c".repeat(64), now).await?;
    assert!(
        summary.is_some(),
        "for_pairing_admin must not invalidate in-flight team_login_requests"
    );

    let issued = admin_auth
        .issue_pairing_code(member.user_id, None, None, "Bootstrap", Some(300))
        .await?;
    let listed = admin_auth.list_pairing_codes(member.user_id, 10).await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].pairing_id, issued.pairing_id);

    assert!(
        admin_auth
            .revoke_pairing_code(&issued.pairing_id, None)
            .await?
    );
    assert!(admin_auth
        .redeem_pairing_code(&issued.pairing_code, "web", "Bootstrap")
        .await
        .is_err());
    Ok(())
}
