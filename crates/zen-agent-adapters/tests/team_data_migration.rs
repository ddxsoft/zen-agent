use anyhow::Result;
use sha2::{Digest, Sha256};
use zen_agent_adapters::{scan_team_data, SqliteRuntimeStateStore, TeamDataScanSources};
use zen_agent_domain::{
    mobile_access::{OwnedSession, OwnerKey},
    OrgRole, TeamUser, UserId,
};
use zen_agent_ports::TeamIdentityStorePort;

#[tokio::test]
async fn scan_preserves_source_and_reports_ambiguous_owners() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let core = temp.path().join("runtime.db");
    let access = temp.path().join("access.db");
    let root = temp.path().join("files");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("retained.bin"), b"original file")?;
    let runtime_url = format!("sqlite://{}?mode=rwc", core.display());
    let store = SqliteRuntimeStateStore::connect(&runtime_url).await?;
    let pool = sqlx::SqlitePool::connect(&runtime_url).await?;
    let mut ids = Vec::new();
    for name in ["A", "B"] {
        let id = UserId(uuid::Uuid::new_v4());
        store
            .create_user(&TeamUser {
                user_id: id,
                display_name: name.into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        ids.push(id);
    }
    let _access_store =
        zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(&access).await?;
    let access_pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", access.display())).await?;
    let owners = [
        OwnerKey::new("issuer", "same-subject", "one")?,
        OwnerKey::new("issuer", "same-subject", "two")?,
        OwnerKey::new("issuer", "conflict", "one")?,
    ];
    for (index, owner) in owners.iter().enumerate() {
        let session = OwnedSession {
            session_id: uuid::Uuid::new_v4().to_string(),
            owner: owner.clone(),
            title: None,
            created_at: time::OffsetDateTime::now_utc(),
        };
        sqlx::query("INSERT INTO session_owners(owner,session_id,body) VALUES(?,?,?)")
            .bind(format!("{:x}", Sha256::digest(serde_json::to_vec(owner)?)))
            .bind(&session.session_id)
            .bind(serde_json::to_string(&session)?)
            .execute(&access_pool)
            .await?;
        if index != 1 {
            let tuple = [owner.issuer(), owner.subject(), owner.instance_id()];
            sqlx::query("INSERT INTO team_user_identities(provider,external_user_id,user_id,created_at) VALUES('legacy_owner',?,?,datetime('now'))")
                .bind(serde_json::to_string(&tuple)?).bind(ids[0].0.to_string()).execute(&pool).await?;
            if index == 2 {
                // Different whitespace cannot make the same complete tuple uniquely owned.
                sqlx::query("INSERT INTO team_user_identities(provider,external_user_id,user_id,created_at) VALUES('legacy_owner',?,?,datetime('now'))")
                    .bind(serde_json::to_string_pretty(&tuple)?).bind(ids[1].0.to_string()).execute(&pool).await?;
            }
        }
    }
    let before_core = std::fs::read(&core)?;
    let before_access = std::fs::read(&access)?;
    let sources = TeamDataScanSources {
        runtime_database: core.clone(),
        access_database: Some(access.clone()),
        file_roots: vec![root.clone()],
    };
    let report = scan_team_data(&sources).await?;
    assert_eq!(report.owners.len(), 3);
    for (owner, expected) in owners.iter().zip(["proven", "unknown", "conflict"]) {
        let proof = report.owners.iter().find(|p| p.owner == *owner).unwrap();
        assert_eq!(proof.classification, expected);
        if expected == "proven" {
            assert_eq!(proof.target_users, vec![ids[0].0.to_string()]);
        }
    }
    assert_eq!(std::fs::read(&core)?, before_core);
    assert_eq!(std::fs::read(&access)?, before_access);
    assert_eq!(std::fs::read(root.join("retained.bin"))?, b"original file");
    assert_eq!(report.file_roots[0].files[0].bytes, 13);
    assert_eq!(
        report.file_roots[0].files[0].sha256,
        format!("{:x}", Sha256::digest(b"original file"))
    );
    assert!(report
        .databases
        .iter()
        .flat_map(|d| &d.tables)
        .any(|t| t.name == "outputs" && t.rows == Some(0)));
    let output = temp.path().join("report.json");
    report.write_new(&output)?;
    assert!(report.write_new(&output).is_err());
    let saved = std::fs::read(&output)?;
    assert!(serde_json::from_slice::<serde_json::Value>(&saved)?["databases"].is_array());
    let missing = TeamDataScanSources {
        runtime_database: temp.path().join("missing.db"),
        ..sources
    };
    assert!(scan_team_data(&missing).await.is_err());
    assert!(!missing.runtime_database.exists());
    Ok(())
}

#[tokio::test]
async fn claim_requires_target_confirmation_and_keeps_unknown_hidden() -> Result<()> {
    use zen_agent_adapters::{TeamDataMapping, TeamDataMappingItem};
    use zen_agent_domain::{ActorContext, ExecutionOrigin, SessionId};
    use zen_agent_ports::SessionStorePort;
    let temp = tempfile::tempdir()?;
    let core = temp.path().join("runtime");
    let access = temp.path().join("access.db");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &core,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let url = format!("sqlite://{}", core.join("runtime-v0200.sqlite3").display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let mut users = Vec::new();
    for role in [OrgRole::Admin, OrgRole::Member, OrgRole::Member] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "test".into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        users.push(user);
    }
    let actors = users
        .iter()
        .map(|u| ActorContext::from_verified(u, ExecutionOrigin::RemoteHttp))
        .collect::<Vec<_>>();
    let session = SessionId(uuid::Uuid::new_v4());
    sqlx::query("INSERT INTO sessions(session_id,owner_id,workspace_id,lifecycle_state,created_at,updated_at) VALUES(?,'00000000-0000-0000-0000-000000000000','legacy','IDLE',datetime('now'),datetime('now'))")
        .bind(session.0.to_string()).execute(&pool).await?;
    let _access_store =
        zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(&access).await?;
    let access_pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", access.display())).await?;
    let owner = OwnerKey::new("issuer", "unmapped", "instance")?;
    let old = OwnedSession {
        session_id: session.0.to_string(),
        owner: owner.clone(),
        title: Some("private title".into()),
        created_at: time::OffsetDateTime::now_utc(),
    };
    sqlx::query("INSERT INTO session_owners(owner,session_id,body) VALUES(?,?,?)")
        .bind(format!("{:x}", Sha256::digest(serde_json::to_vec(&owner)?)))
        .bind(&old.session_id)
        .bind(serde_json::to_string(&old)?)
        .execute(&access_pool)
        .await?;
    let sources = TeamDataScanSources {
        runtime_database: core.clone(),
        access_database: Some(access),
        file_roots: vec![],
    };
    let report = scan_team_data(&sources).await?;
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    let item = report
        .items
        .iter()
        .find(|i| i.table == "session_owners")
        .unwrap();
    let mut mapping = TeamDataMapping {
        items: vec![TeamDataMappingItem {
            source_item_id: item.source_item_id.clone(),
            target_user_id: users[1].user_id,
        }],
    };
    assert!(store
        .stage_team_data_proposals(&actors[1], &sources, &report, &mapping)
        .await
        .is_err());
    store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await?;
    let claims = store.data_claims(&actors[1], None, 50).await?;
    assert_eq!(claims.items.len(), 1);
    let claim = &claims.items[0];
    assert_eq!(claim.item_count, 2);
    assert!(!claim.confirmed);
    let serialized = serde_json::to_string(claim)?;
    assert!(
        !serialized.contains("private title")
            && !serialized.contains("unmapped")
            && !serialized.contains("runtime.db")
    );
    assert!(store
        .data_claims(&actors[0], None, 50)
        .await?
        .items
        .is_empty());
    assert!(store
        .data_claims(&actors[2], None, 50)
        .await?
        .items
        .is_empty());
    assert!(store
        .confirm_data_claim(&actors[0], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    assert!(store
        .confirm_data_claim(&actors[2], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    assert!(store
        .confirm_data_claim(&actors[1], &claim.claim_id, &"0".repeat(64))
        .await
        .is_err());
    assert!(store
        .get_session_for_owner(&users[1].user_id, &session)
        .await?
        .is_none());
    assert!(!SqliteRuntimeStateStore::inspect_team_open_gate(&core)
        .await?
        .data_ready());
    // Audit failure must roll back confirmation as well.
    sqlx::raw_sql("CREATE TRIGGER reject_claim_audit BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.data.confirm' BEGIN SELECT RAISE(ABORT,'test interruption'); END;").execute(&pool).await?;
    assert!(store
        .confirm_data_claim(&actors[1], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    assert!(!store.data_claims(&actors[1], None, 50).await?.items[0].confirmed);
    sqlx::query("DROP TRIGGER reject_claim_audit")
        .execute(&pool)
        .await?;
    store
        .confirm_data_claim(&actors[1], &claim.claim_id, &claim.source_sha256)
        .await?;
    assert!(store.data_claims(&actors[1], None, 50).await?.items[0].confirmed);
    // Same proposal is idempotent; changing the target invalidates the old confirmation.
    store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await?;
    assert!(store.data_claims(&actors[1], None, 50).await?.items[0].confirmed);
    mapping.items[0].target_user_id = users[2].user_id;
    store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await?;
    assert!(store
        .data_claims(&actors[1], None, 50)
        .await?
        .items
        .is_empty());
    assert!(store
        .confirm_data_claim(&actors[1], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    let replacement = store
        .data_claims(&actors[2], None, 50)
        .await?
        .items
        .remove(0);
    assert_ne!(replacement.claim_id, claim.claim_id);
    assert!(!replacement.confirmed);
    store.set_user_enabled(&users[2].user_id, false).await?;
    assert!(store
        .confirm_data_claim(
            &actors[2],
            &replacement.claim_id,
            &replacement.source_sha256
        )
        .await
        .is_err());
    store.set_user_enabled(&users[2].user_id, true).await?;
    sqlx::query("UPDATE team_data_migration_issues SET expires_at=0")
        .execute(&pool)
        .await?;
    assert!(store
        .confirm_data_claim(
            &actors[2],
            &replacement.claim_id,
            &replacement.source_sha256
        )
        .await
        .is_err());
    // A source mutation cannot be staged under an obsolete report.
    sqlx::query("UPDATE session_owners SET body=json_set(body,'$.title','changed')")
        .execute(&access_pool)
        .await?;
    assert!(store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await
        .is_err());
    assert!(store
        .get_session_for_owner(&users[2].user_id, &session)
        .await?
        .is_none());
    Ok(())
}
