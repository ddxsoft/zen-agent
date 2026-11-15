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
