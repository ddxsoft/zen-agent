use std::str::FromStr;
use std::time::Duration;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use zen_agent_adapters::{SqliteApprovalAuthorityStore, SqliteRuntimeStateStore};
use zen_agent_domain::{ApprovalTtlPolicy, RedactedApprovalSummary};

async fn authority_pool(database_url: &str) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(30));
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?)
}

fn policy() -> ApprovalTtlPolicy {
    ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap()
}

#[tokio::test]
async fn schema_is_separate_fenced_and_uses_exact_tables_and_pragmas() -> Result<()> {
    let legacy_dir = tempfile::tempdir()?;
    let legacy_url = format!("sqlite://{}", legacy_dir.path().join("legacy.db").display());
    let _legacy = SqliteRuntimeStateStore::connect(&legacy_url).await?;
    let legacy_pool = authority_pool(&legacy_url).await?;
    let absent: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='approval_authority_metadata_v1'",
    )
    .fetch_one(&legacy_pool)
    .await?;
    assert_eq!(absent, 0, "legacy connect must not install v0.20 authority");

    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("authority.db").display());
    let pool = authority_pool(&url).await?;
    let _store =
        SqliteApprovalAuthorityStore::from_verified_pool_for_test(pool.clone(), policy()).await?;

    let table_rows = sqlx::query(
        "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE '%_v1' ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    let tables = table_rows
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect::<Vec<_>>();
    assert_eq!(
        tables,
        vec![
            "approval_audit_events_v1",
            "approval_authority_metadata_v1",
            "approval_grants_v1",
            "audit_breaker_incidents_v1",
            "effect_audit_breaker_v1",
            "execution_audit_events_v1",
            "execution_intents_v1",
            "legacy_remembered_approval_audit_v1",
            "scoped_approval_requests_v1",
        ]
    );
    for (table, expected) in [
        (
            "approval_authority_metadata_v1",
            "singleton schema_revision runtime_epoch migration_state upgraded_at",
        ),
        (
            "scoped_approval_requests_v1",
            "request_id requested_execution_id task_id session_id turn_id tool_call_id origin operator_routing_identity tool_name tool_descriptor_digest risk_classes_json reason_codes_json redacted_summary_json backend_kind execution_plan_digest candidate_grant_scope_digest candidate_grant_scope_json requested_scope legal_scopes_json effective_scope policy_revision lifecycle_state expires_at decision_actor decision_note created_at updated_at",
        ),
        (
            "approval_grants_v1",
            "grant_id source_request_id grant_scope_digest canonical_scope_json grant_state use_count expires_at revoked_at revocation_actor revocation_note created_at updated_at",
        ),
        (
            "approval_audit_events_v1",
            "audit_event_id request_id sequence_no event_kind redacted_payload_json recorded_at",
        ),
        (
            "execution_intents_v1",
            "execution_id request_id grant_id execution_plan_digest grant_scope_digest lifecycle_state state_revision lease_nonce owner_token_secret prepared_evidence_bytes prepared_evidence_digest activation_attempted_at final_reason_code created_at updated_at",
        ),
        (
            "execution_audit_events_v1",
            "audit_event_id execution_id sequence_no event_kind redacted_payload_json recorded_at",
        ),
        (
            "effect_audit_breaker_v1",
            "singleton breaker_state epoch reason_code updated_at",
        ),
        (
            "audit_breaker_incidents_v1",
            "incident_id execution_id attempted_terminal_state reason_code incident_state created_at resolved_at resolution_actor resolution_note",
        ),
        (
            "legacy_remembered_approval_audit_v1",
            "legacy_record_id profile_id source_identity_digest source_decision migration_state source_created_at migrated_at",
        ),
    ] {
        let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&pool)
            .await?;
        let actual = rows
            .iter()
            .map(|row| row.get::<String, _>("name"))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected.split_whitespace().collect::<Vec<_>>(), "{table}");
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await?
            .to_ascii_lowercase(),
        "wal"
    );

    let indexes = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master WHERE type='index' AND (name LIKE 'ix_%' OR name LIKE 'ux_%') ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    for expected in [
        "ix_approval_grants_v1_active_digest_expiry",
        "ix_audit_breaker_incidents_v1_unresolved",
        "ix_execution_intents_v1_recovery",
        "ix_scoped_approval_requests_v1_state_expiry",
        "ux_scoped_approval_requests_v1_call",
    ] {
        assert!(
            indexes.iter().any(|name| name == expected),
            "missing {expected}"
        );
    }
    Ok(())
}

async fn insert_request(pool: &SqlitePool, request_id: &str) -> Result<()> {
    let summary = RedactedApprovalSummary::new("read workspace", "{}", "{}", "{}", "{}", "[]")?;
    sqlx::query(
        r#"INSERT INTO scoped_approval_requests_v1(
            request_id, requested_execution_id, task_id, session_id, turn_id, tool_call_id,
            origin, operator_routing_identity, tool_name, tool_descriptor_digest,
            risk_classes_json, reason_codes_json, redacted_summary_json, backend_kind,
            execution_plan_digest, candidate_grant_scope_digest, candidate_grant_scope_json,
            requested_scope, legal_scopes_json, effective_scope, policy_revision,
            lifecycle_state, expires_at, decision_actor, decision_note, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?, NULL, ?, ?, ?, NULL, NULL, ?, ?)"#,
    )
    .bind(request_id)
    .bind("550e8400-e29b-41d4-a716-446655440010")
    .bind("550e8400-e29b-41d4-a716-446655440011")
    .bind("550e8400-e29b-41d4-a716-446655440012")
    .bind("turn-1")
    .bind("call-1")
    .bind("LOCAL_INTERACTIVE")
    .bind("local-user")
    .bind("workspace.read")
    .bind(format!("sha256:{}", "a".repeat(64)))
    .bind(r#"["read"]"#)
    .bind(r#"["approval.required"]"#)
    .bind(serde_json::to_string(&summary)?)
    .bind("BROKERED_IN_PROCESS")
    .bind(format!("sha256:{}", "b".repeat(64)))
    .bind("ONCE")
    .bind(r#"["once"]"#)
    .bind("policy-v1")
    .bind("PENDING")
    .bind("1970-01-01T00:10:00Z")
    .bind("1970-01-01T00:00:00Z")
    .bind("1970-01-01T00:00:00Z")
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
async fn schema_digest_and_prepared_pair_checks_fail_closed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("checks.db").display());
    let pool = authority_pool(&url).await?;
    let _store =
        SqliteApprovalAuthorityStore::from_verified_pool_for_test(pool.clone(), policy()).await?;

    let bad_digest = sqlx::query(
        "INSERT INTO legacy_remembered_approval_audit_v1(legacy_record_id, source_identity_digest, source_decision, migration_state, source_created_at, migrated_at) VALUES ('legacy-1', 'sha256:abc', 'APPROVED', 'LEGACY_INACTIVE', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z')",
    )
    .execute(&pool)
    .await;
    assert!(bad_digest.is_err());

    insert_request(&pool, "550e8400-e29b-41d4-a716-446655440001").await?;
    let mismatched_prepared = sqlx::query(
        r#"INSERT INTO execution_intents_v1(
            execution_id, request_id, execution_plan_digest, lifecycle_state, state_revision,
            lease_nonce, owner_token_secret, prepared_evidence_bytes, prepared_evidence_digest,
            created_at, updated_at
        ) VALUES (?, ?, ?, 'INTENT', 1, ?, ?, X'7B7D', NULL, ?, ?)"#,
    )
    .bind("550e8400-e29b-41d4-a716-446655440020")
    .bind("550e8400-e29b-41d4-a716-446655440001")
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind("0123456789abcdef0123456789abcdef")
    .bind("abcdef0123456789abcdef0123456789")
    .bind("1970-01-01T00:00:00Z")
    .bind("1970-01-01T00:00:00Z")
    .execute(&pool)
    .await;
    assert!(mismatched_prepared.is_err());

    let digest_mismatch = sqlx::query(
        r#"INSERT INTO execution_intents_v1(
            execution_id, request_id, execution_plan_digest, lifecycle_state, state_revision,
            lease_nonce, owner_token_secret, prepared_evidence_bytes, prepared_evidence_digest,
            created_at, updated_at
        ) VALUES (?, ?, ?, 'PREPARED', 1, ?, ?, X'7B7D', ?, ?, ?)"#,
    )
    .bind("550e8400-e29b-41d4-a716-446655440021")
    .bind("550e8400-e29b-41d4-a716-446655440001")
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind("0123456789abcdef0123456789abcdef")
    .bind("abcdef0123456789abcdef0123456789")
    .bind(format!("sha256:{}", "d".repeat(64)))
    .bind("1970-01-01T00:00:00Z")
    .bind("1970-01-01T00:00:00Z")
    .execute(&pool)
    .await;
    assert!(digest_mismatch.is_ok());
    let store =
        SqliteApprovalAuthorityStore::from_verified_pool_for_test(pool.clone(), policy()).await?;
    assert!(store
        .load_execution_intent_row_for_test("550e8400-e29b-41d4-a716-446655440021")
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn schema_row_mapper_rejects_noncanonical_uuid_unknown_enum_and_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("mapper.db").display());
    let pool = authority_pool(&url).await?;
    let store =
        SqliteApprovalAuthorityStore::from_verified_pool_for_test(pool.clone(), policy()).await?;
    assert_eq!(store.local_audit_health_for_test(), 0);
    let request_id = "550E8400-E29B-41D4-A716-446655440001";
    insert_request(&pool, request_id).await?;
    assert!(store
        .load_scoped_request_row_for_test(request_id)
        .await
        .is_err());

    sqlx::query("PRAGMA ignore_check_constraints=ON")
        .execute(&pool)
        .await?;
    sqlx::query("UPDATE scoped_approval_requests_v1 SET request_id=?, origin='ALIEN'")
        .bind("550e8400-e29b-41d4-a716-446655440001")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA ignore_check_constraints=OFF")
        .execute(&pool)
        .await?;
    assert!(store
        .load_scoped_request_row_for_test("550e8400-e29b-41d4-a716-446655440001")
        .await
        .is_err());

    sqlx::query(
        "UPDATE scoped_approval_requests_v1 SET origin='LOCAL_INTERACTIVE', created_at='yesterday'",
    )
    .execute(&pool)
    .await?;
    assert!(store
        .load_scoped_request_row_for_test("550e8400-e29b-41d4-a716-446655440001")
        .await
        .is_err());

    sqlx::query("UPDATE scoped_approval_requests_v1 SET created_at='1970-01-01T00:00:00Z', risk_classes_json='[bad'")
        .execute(&pool)
        .await?;
    assert!(store
        .load_scoped_request_row_for_test("550e8400-e29b-41d4-a716-446655440001")
        .await
        .is_err());
    Ok(())
}
