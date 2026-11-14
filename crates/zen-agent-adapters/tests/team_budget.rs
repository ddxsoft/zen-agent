use anyhow::Result;
use sqlx::sqlite::SqlitePoolOptions;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    OrgRole, ReserveUserTokensCommand, ReserveUserTokensOutcome as Reserved,
    SettleUserTokensCommand, SettleUserTokensOutcome as Settled, TeamUser, UserId,
};
use zen_agent_ports::{BudgetLedgerPort, TeamIdentityStorePort};

fn reserve(user_id: UserId, id: &str, now: OffsetDateTime) -> ReserveUserTokensCommand {
    ReserveUserTokensCommand {
        user_id,
        attempt_id: id.into(),
        invocation_id: "call:1".into(),
        estimate_tokens: 40,
        max_output_tokens: 20,
        now,
    }
}

async fn user(store: &SqliteRuntimeStateStore) -> Result<UserId> {
    let user_id = UserId(uuid::Uuid::new_v4());
    store
        .create_user(&TeamUser {
            user_id,
            display_name: "member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    Ok(user_id)
}

#[tokio::test]
async fn daily_token_ledger_is_installed() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("budget.db").display()
    );
    let _store = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('team_user_daily_tokens','team_token_attempts')")
        .fetch_one(&pool).await?;
    assert_eq!(count, 2, "T3.2 daily token ledger must be installed");
    Ok(())
}

#[tokio::test]
async fn concurrent_token_reservations_do_not_exceed() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("concurrent.db").display()
    );
    let a = SqliteRuntimeStateStore::connect(&url).await?;
    let b = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let owner = user(&a).await?;
    sqlx::query("UPDATE team_users SET daily_token_quota=100 WHERE user_id=?")
        .bind(owner.0.to_string())
        .execute(&pool)
        .await?;
    let now = OffsetDateTime::now_utc();
    let (one, two) = tokio::join!(
        a.reserve_user_tokens(reserve(owner, "attempt:1", now)),
        b.reserve_user_tokens(reserve(owner, "attempt:2", now))
    );
    let results = [one?, two?];
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Reserved::Reserved { .. }))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Reserved::QuotaExceeded))
            .count(),
        1
    );
    let usage = a
        .user_daily_token_usage(&owner, &now.date().to_string())
        .await?;
    assert_eq!(usage.reserved_tokens, 60);
    // A real SQLite audit failure must roll the reservation and day counters back.
    sqlx::query("CREATE TRIGGER fail_token_audit BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.tokens.reserved' BEGIN SELECT RAISE(ABORT,'fixture'); END").execute(&pool).await?;
    sqlx::query("UPDATE team_users SET daily_token_quota=200 WHERE user_id=?")
        .bind(owner.0.to_string())
        .execute(&pool)
        .await?;
    assert!(a
        .reserve_user_tokens(reserve(owner, "attempt:rollback", now))
        .await
        .is_err());
    assert_eq!(
        a.user_daily_token_usage(&owner, &now.date().to_string())
            .await?
            .reserved_tokens,
        60
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_token_attempts WHERE attempt_id='attempt:rollback'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[tokio::test]
async fn settlement_restart_and_utc_day_boundary() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("settlement.db").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let owner = user(&store).await?;
    let before = OffsetDateTime::parse("2026-11-14T23:59:59Z", &Rfc3339)?;
    let after = OffsetDateTime::parse("2026-11-15T00:00:01Z", &Rfc3339)?;
    let cmd = reserve(owner, "attempt:midnight", before);
    assert!(matches!(
        store.reserve_user_tokens(cmd.clone()).await?,
        Reserved::Reserved { .. }
    ));
    assert_eq!(
        store.reserve_user_tokens(cmd.clone()).await?,
        Reserved::DuplicateAttempt
    );
    drop(store);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let settle = SettleUserTokensCommand {
        attempt_id: cmd.attempt_id.clone(),
        total_tokens: Some(90),
        input_tokens: Some(40),
        output_tokens: Some(50),
        now: after,
    };
    assert_eq!(
        store.settle_user_tokens(settle.clone()).await?,
        Settled::Settled
    );
    assert_eq!(
        store.settle_user_tokens(settle.clone()).await?,
        Settled::AlreadySettled
    );
    let previous = store.user_daily_token_usage(&owner, "2026-11-14").await?;
    assert_eq!((previous.reserved_tokens, previous.settled_tokens), (0, 90));
    assert_eq!(
        store
            .user_daily_token_usage(&owner, "2026-11-15")
            .await?
            .settled_tokens,
        0
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    // Shrinking the quota preserves actual usage and blocks subsequent admission.
    sqlx::query("UPDATE team_users SET daily_token_quota=80 WHERE user_id=?")
        .bind(owner.0.to_string())
        .execute(&pool)
        .await?;
    assert_eq!(
        store
            .reserve_user_tokens(reserve(owner, "attempt:over", before))
            .await?,
        Reserved::QuotaExceeded
    );
    let evidence: i64 =
        sqlx::query_scalar("SELECT total_tokens FROM team_token_attempts WHERE attempt_id=?")
            .bind(&cmd.attempt_id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(evidence, 90);
    let conflicting = SettleUserTokensCommand {
        total_tokens: Some(91),
        ..settle
    };
    assert!(store.settle_user_tokens(conflicting).await.is_err());
    // UTC rather than the caller's local calendar date owns the admission.
    let offset = OffsetDateTime::parse("2026-11-15T01:00:00+08:00", &Rfc3339)?;
    assert_eq!(
        store
            .reserve_user_tokens(reserve(owner, "attempt:offset", offset))
            .await?,
        Reserved::QuotaExceeded
    );
    Ok(())
}

#[tokio::test]
async fn unknown_usage_keeps_reservation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("unknown.db").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let owner = user(&store).await?;
    let now = OffsetDateTime::now_utc();
    let cmd = reserve(owner, &"a".repeat(256), now);
    store.reserve_user_tokens(cmd.clone()).await?;
    let unknown = SettleUserTokensCommand {
        attempt_id: cmd.attempt_id.clone(),
        total_tokens: Some(u64::MAX),
        input_tokens: None,
        output_tokens: None,
        now,
    };
    assert_eq!(
        store.settle_user_tokens(unknown.clone()).await?,
        Settled::NeedsReview
    );
    assert_eq!(
        store.settle_user_tokens(unknown.clone()).await?,
        Settled::NeedsReview
    );
    assert!(store
        .release_user_tokens(&cmd.attempt_id, "pre_send_failed")
        .await
        .is_err());
    assert_eq!(
        store
            .user_daily_token_usage(&owner, &now.date().to_string())
            .await?
            .reserved_tokens,
        60
    );
    let known = SettleUserTokensCommand {
        input_tokens: Some(30),
        output_tokens: Some(10),
        ..unknown
    };
    // Invalid total falls back to valid provider input + output evidence.
    assert_eq!(store.settle_user_tokens(known).await?, Settled::Settled);
    let usage = store
        .user_daily_token_usage(&owner, &now.date().to_string())
        .await?;
    assert_eq!((usage.reserved_tokens, usage.settled_tokens), (0, 40));
    let unsent = reserve(owner, "attempt:unsent", now);
    store.reserve_user_tokens(unsent.clone()).await?;
    store
        .release_user_tokens(&unsent.attempt_id, "pre_send_failed")
        .await?;
    let released = store
        .user_daily_token_usage(&owner, &now.date().to_string())
        .await?;
    assert_eq!((released.reserved_tokens, released.settled_tokens), (0, 40));
    store
        .release_user_tokens(&unsent.attempt_id, "pre_send_failed")
        .await?;
    assert_eq!(
        store.reserve_user_tokens(unsent).await?,
        Reserved::DuplicateAttempt
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    sqlx::query("UPDATE team_users SET enabled=0 WHERE user_id=?")
        .bind(owner.0.to_string())
        .execute(&pool)
        .await?;
    assert!(store
        .reserve_user_tokens(reserve(owner, "attempt:disabled", now))
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn usage_truth_survives_failed_settlement_and_recovers_without_replay() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc",temp.path().join("usage-recovery.db").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let owner = user(&store).await?;
    let before = OffsetDateTime::parse("2026-11-14T23:59:59Z",&Rfc3339)?;
    let after = OffsetDateTime::parse("2026-11-15T00:00:01Z",&Rfc3339)?;
    store.reserve_user_tokens(reserve(owner,"attempt:recover",before)).await?;
    store.reserve_user_tokens(reserve(owner,"attempt:z-later",before)).await?;
    store.reserve_user_tokens(reserve(owner,"attempt:unknown-restart",before)).await?;
    let pool = SqlitePoolOptions::new().max_connections(1).connect(&url).await?;
    sqlx::query("CREATE TRIGGER fail_usage_settlement BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.tokens.settled' BEGIN SELECT RAISE(ABORT,'fixture'); END")
        .execute(&pool).await?;
    assert!(store.settle_user_tokens(SettleUserTokensCommand {attempt_id:"attempt:recover".into(),
        total_tokens:Some(90),input_tokens:Some(40),output_tokens:Some(50),now:after}).await.is_err());
    let recorded: Option<i64> = sqlx::query_scalar("SELECT total_tokens FROM team_token_attempts WHERE attempt_id='attempt:recover'")
        .fetch_one(&pool).await?;
    assert_eq!(recorded,Some(90),"provider usage must survive a failed settlement audit");
    assert!(store.release_user_tokens("attempt:recover","pre_send_failed").await.is_err());
    assert_eq!(store.reserve_user_tokens(reserve(owner,"attempt:blocked",before)).await?,Reserved::QuotaExceeded);
    // A failed first row must not starve later evidence in one-row batches.
    assert!(store.settle_user_tokens(SettleUserTokensCommand {attempt_id:"attempt:z-later".into(),
        total_tokens:Some(10),input_tokens:None,output_tokens:None,now:after}).await.is_err());
    assert!(store.reconcile_team_token_usage(1).await.is_err());
    sqlx::query("DROP TRIGGER fail_usage_settlement").execute(&pool).await?;
    drop(store);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store.set_user_enabled(&owner,false).await?;
    // No execution or enabled-user admission is needed to account historical truth.
    let mut recovered = 0;
    for _ in 0..3 { recovered += store.reconcile_team_token_usage(1).await?; }
    assert_eq!(recovered,2);
    let previous = store.user_daily_token_usage(&owner,"2026-11-14").await?;
    assert_eq!((previous.reserved_tokens,previous.settled_tokens),(60,100));
    assert_eq!(store.user_daily_token_usage(&owner,"2026-11-15").await?.settled_tokens,0);
    assert_eq!(store.reconcile_team_token_usage(100).await?,0);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM team_audit_events WHERE reason_code='team.tokens.settled'")
        .fetch_one(&pool).await?;
    assert_eq!(events,2,"recovery settles each original attempt once");
    let unknown: String = sqlx::query_scalar("SELECT state FROM team_token_attempts WHERE attempt_id='attempt:unknown-restart'")
        .fetch_one(&pool).await?;
    assert_eq!(unknown,"NEEDS_REVIEW");
    Ok(())
}
