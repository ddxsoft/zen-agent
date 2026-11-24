use anyhow::Result;
use std::sync::Arc;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{OrgRole, TeamUser, UserId};
use zen_agent_ports::{
    NewTeamPairingCode, TeamApiToken, TeamIdentityStorePort, TeamLoginStorePort,
};

async fn setup_store() -> Result<(tempfile::TempDir, String, Arc<SqliteRuntimeStateStore>)> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("pairing.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    Ok((dir, url, store))
}

async fn create_user(
    store: &SqliteRuntimeStateStore,
    name: &str,
    role: OrgRole,
) -> Result<TeamUser> {
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: name.into(),
        org_role: role,
        enabled: true,
    };
    store.create_user(&user).await
}

fn hash_str(s: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

#[tokio::test]
async fn pairing_code_redeems_once_and_mints_valid_token() -> Result<()> {
    let (_dir, _url, store) = setup_store().await?;
    let user = create_user(&store, "Alice", OrgRole::Member).await?;
    let now = 1_700_000_000_i64;
    let code_hash = hash_str("zen_pair_0123456789abcdef0123456789abcdef");

    store
        .insert_pairing_code(
            &NewTeamPairingCode {
                pairing_id: uuid::Uuid::new_v4().to_string(),
                code_hash: code_hash.clone(),
                user_id: user.user_id,
                issued_by: None,
                allowed_device_kind: Some("mobile".into()),
                label: "Alice Phone".into(),
                expires_at: now + 600,
                created_at: now,
            },
            5,
            now,
        )
        .await?;

    let token_hash = hash_str("zen_token_first");
    let redeemed = store
        .redeem_pairing_code(
            &code_hash,
            "mobile",
            "Alice iPhone 16",
            &TeamApiToken {
                token_hash: token_hash.clone(),
                expires_at: now + 30 * 86400,
            },
            now + 10,
        )
        .await?;
    let redeemed = redeemed.expect("first redeem must succeed");
    assert_eq!(redeemed.user_id, user.user_id);

    // Minted token authenticates the user
    assert_eq!(
        store.token_user(&token_hash, now + 20).await?,
        Some(user.user_id)
    );

    // Second redeem must fail (single-use)
    let second_hash = hash_str("zen_token_second");
    let replay = store
        .redeem_pairing_code(
            &code_hash,
            "mobile",
            "Replay",
            &TeamApiToken {
                token_hash: second_hash.clone(),
                expires_at: now + 30 * 86400,
            },
            now + 20,
        )
        .await?;
    assert!(replay.is_none(), "replayed pairing code must be rejected");
    assert_eq!(store.token_user(&second_hash, now + 25).await?, None);
    Ok(())
}

#[tokio::test]
async fn pairing_code_concurrent_redeem_issues_only_one_token() -> Result<()> {
    let (_dir, _url, store) = setup_store().await?;
    let user = create_user(&store, "Bob", OrgRole::Member).await?;
    let now = 1_700_000_000_i64;
    let code_hash = hash_str("zen_pair_fedcba9876543210fedcba9876543210");

    store
        .insert_pairing_code(
            &NewTeamPairingCode {
                pairing_id: uuid::Uuid::new_v4().to_string(),
                code_hash: code_hash.clone(),
                user_id: user.user_id,
                issued_by: None,
                allowed_device_kind: None,
                label: "Laptop".into(),
                expires_at: now + 600,
                created_at: now,
            },
            5,
            now,
        )
        .await?;

    let t1 = TeamApiToken {
        token_hash: hash_str("zen_concurrent_1"),
        expires_at: now + 30 * 86400,
    };
    let t2 = TeamApiToken {
        token_hash: hash_str("zen_concurrent_2"),
        expires_at: now + 30 * 86400,
    };
    let (r1, r2) = tokio::join!(
        store.redeem_pairing_code(&code_hash, "web", "W1", &t1, now + 5),
        store.redeem_pairing_code(&code_hash, "web", "W2", &t2, now + 5),
    );
    let successes = [r1?, r2?].into_iter().filter(|x| x.is_some()).count();
    assert_eq!(successes, 1, "exactly one concurrent redeem may succeed");
    Ok(())
}

#[tokio::test]
async fn pairing_code_enforces_expiry_device_kind_revocation_and_max_active_limit() -> Result<()> {
    let (_dir, _url, store) = setup_store().await?;
    let admin = create_user(&store, "Admin", OrgRole::Admin).await?;
    let member = create_user(&store, "Carol", OrgRole::Member).await?;
    let now = 1_700_000_000_i64;

    let mut ids = Vec::new();
    let mut hashes = Vec::new();
    for i in 0..5 {
        let id = uuid::Uuid::new_v4().to_string();
        let h = hash_str(&format!("code-{i}"));
        store
            .insert_pairing_code(
                &NewTeamPairingCode {
                    pairing_id: id.clone(),
                    code_hash: h.clone(),
                    user_id: member.user_id,
                    issued_by: Some(admin.user_id),
                    allowed_device_kind: if i == 0 { Some("mobile".into()) } else { None },
                    label: format!("dev-{i}"),
                    expires_at: now + 600,
                    created_at: now + i,
                },
                5,
                now + i,
            )
            .await?;
        ids.push(id);
        hashes.push(h);
    }

    // 6th active code rejected
    let overflow = store
        .insert_pairing_code(
            &NewTeamPairingCode {
                pairing_id: uuid::Uuid::new_v4().to_string(),
                code_hash: hash_str("code-overflow"),
                user_id: member.user_id,
                issued_by: Some(admin.user_id),
                allowed_device_kind: None,
                label: "overflow".into(),
                expires_at: now + 600,
                created_at: now + 10,
            },
            5,
            now + 10,
        )
        .await
        .expect_err("6th active code must fail");
    assert!(overflow.to_string().contains("team.pairing.limit_reached"));

    // Wrong device_kind rejected without consuming code 0
    let wrong_kind = store
        .redeem_pairing_code(
            &hashes[0],
            "web",
            "wrong",
            &TeamApiToken {
                token_hash: hash_str("tok-wrong-kind"),
                expires_at: now + 86400,
            },
            now + 20,
        )
        .await?;
    assert!(wrong_kind.is_none());

    // Expired rejected
    let expired = store
        .redeem_pairing_code(
            &hashes[0],
            "mobile",
            "late",
            &TeamApiToken {
                token_hash: hash_str("tok-late"),
                expires_at: now + 86400,
            },
            now + 601,
        )
        .await?;
    assert!(expired.is_none());

    // Revoked rejected
    assert!(
        store
            .revoke_pairing_code(&ids[1], Some(admin.user_id), now + 25)
            .await?
    );
    assert!(
        !store
            .revoke_pairing_code(&ids[1], Some(admin.user_id), now + 26)
            .await?
    );
    let revoked = store
        .redeem_pairing_code(
            &hashes[1],
            "web",
            "revoked",
            &TeamApiToken {
                token_hash: hash_str("tok-revoked"),
                expires_at: now + 86400,
            },
            now + 30,
        )
        .await?;
    assert!(revoked.is_none());

    let listed = store.list_pairing_codes(&member.user_id, 10).await?;
    assert_eq!(listed.len(), 5);
    assert!(listed
        .iter()
        .find(|p| p.pairing_id == ids[1])
        .unwrap()
        .revoked_at
        .is_some());
    Ok(())
}

#[tokio::test]
async fn disabling_user_revokes_active_pairing_codes_permanently() -> Result<()> {
    let (_dir, _url, store) = setup_store().await?;
    let member = create_user(&store, "Dave", OrgRole::Member).await?;
    let now = 1_700_000_000_i64;
    let code_hash = hash_str("code-before-disable");

    store
        .insert_pairing_code(
            &NewTeamPairingCode {
                pairing_id: uuid::Uuid::new_v4().to_string(),
                code_hash: code_hash.clone(),
                user_id: member.user_id,
                issued_by: None,
                allowed_device_kind: None,
                label: "Dave web".into(),
                expires_at: now + 600,
                created_at: now,
            },
            5,
            now,
        )
        .await?;

    // Disable user -> trigger revokes pending pairing code
    store.set_user_enabled(&member.user_id, false).await?;
    // Re-enable user -> old pairing code must stay revoked and never revive
    store.set_user_enabled(&member.user_id, true).await?;

    let redeemed = store
        .redeem_pairing_code(
            &code_hash,
            "web",
            "Dave web",
            &TeamApiToken {
                token_hash: hash_str("tok-after-reenable"),
                expires_at: now + 86400,
            },
            now + 10,
        )
        .await?;
    assert!(
        redeemed.is_none(),
        "pairing code issued before disable must not revive after re-enable"
    );
    Ok(())
}

#[tokio::test]
async fn pairing_lifecycle_appends_redacted_audit_events() -> Result<()> {
    let (_dir, url, store) = setup_store().await?;
    let admin = create_user(&store, "Admin", OrgRole::Admin).await?;
    let member = create_user(&store, "Eve", OrgRole::Member).await?;
    let now = 1_700_000_000_i64;
    let raw_code = "zen_pair_aaaa1111bbbb2222cccc3333dddd4444";
    let code_hash = hash_str(raw_code);
    let p1 = uuid::Uuid::new_v4().to_string();
    let p2 = uuid::Uuid::new_v4().to_string();

    store
        .insert_pairing_code(
            &NewTeamPairingCode {
                pairing_id: p1.clone(),
                code_hash: code_hash.clone(),
                user_id: member.user_id,
                issued_by: Some(admin.user_id),
                allowed_device_kind: None,
                label: "p1".into(),
                expires_at: now + 600,
                created_at: now,
            },
            5,
            now,
        )
        .await?;
    store
        .insert_pairing_code(
            &NewTeamPairingCode {
                pairing_id: p2.clone(),
                code_hash: hash_str("zen_pair_9999"),
                user_id: member.user_id,
                issued_by: Some(admin.user_id),
                allowed_device_kind: None,
                label: "p2".into(),
                expires_at: now + 600,
                created_at: now + 1,
            },
            5,
            now + 1,
        )
        .await?;

    store
        .redeem_pairing_code(
            &code_hash,
            "mobile",
            "Eve Phone",
            &TeamApiToken {
                token_hash: hash_str("zen_secret_token_never_logged"),
                expires_at: now + 86400,
            },
            now + 5,
        )
        .await?
        .expect("redeem p1");
    store
        .revoke_pairing_code(&p2, Some(admin.user_id), now + 6)
        .await?;

    let pool = sqlx::SqlitePool::connect(&url).await?;
    let reasons: Vec<String> =
        sqlx::query_scalar("SELECT reason_code FROM team_audit_events ORDER BY rowid ASC")
            .fetch_all(&pool)
            .await?;
    assert!(reasons.iter().any(|r| r == "team.pairing.issued"));
    assert!(reasons.iter().any(|r| r == "team.pairing.redeemed"));
    assert!(reasons.iter().any(|r| r == "team.pairing.revoked"));

    let raw_leaks: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_audit_events WHERE COALESCE(call_digest,'') LIKE ? OR COALESCE(dedup_key,'') LIKE ?",
    )
    .bind(format!("%{raw_code}%"))
    .bind("%zen_secret_token%")
    .fetch_one(&pool)
    .await?;
    assert_eq!(raw_leaks, 0);
    Ok(())
}
