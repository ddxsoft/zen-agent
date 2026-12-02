use std::collections::BTreeSet;

use anyhow::Result;
use sqlx::Row;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord, SessionSkillAttachedBy, SessionSkillAttachment, SessionSkillIdentityValue,
    SessionSkillName, SessionSkillReasonCode, SessionSkillSourceKind, SessionSkillState,
    SkillAttachmentBudgetPosture, SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity,
    SkillAttachmentProposal, SkillAttachmentProposalId, SkillAttachmentProposalStatus,
    SkillAttachmentResolutionSource,
};
use zen_agent_ports::{
    CleanupSessionSkillProposalsRequest, CompareAndSwapSessionSkillStateOutcome,
    CompareAndSwapSessionSkillStateRequest, ConfirmSessionSkillAttachmentOutcome,
    ConfirmSessionSkillAttachmentRequest, InsertPendingSkillProposalOutcome,
    InsertPendingSkillProposalRequest, ResolveSkillProposalOutcome, ResolveSkillProposalRequest,
    RuntimeEventStorePort, SessionSkillConfirmationStorePort, SessionSkillMetricsQuery,
    SessionSkillOperationsStorePort, SessionSkillStateStorePort, SessionStorePort,
    SkillAttachmentProposalStorePort,
};

#[tokio::test]
async fn additive_schema_preserves_existing_sessions() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-schema");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened.get_session(&session.session_id).await?.is_some());

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    for table in [
        "skill_attachment_proposals",
        "session_skill_states",
        "session_skill_attachments",
    ] {
        let count = sqlx::query(
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = ?1",
        )
        .bind(table)
        .fetch_one(&pool)
        .await?
        .get::<i64, _>("count");
        assert_eq!(count, 1, "missing table {table}");
    }

    let all_columns = all_column_names(&pool).await?;
    for forbidden in [
        "prompt_text",
        "transcript",
        "skill_body",
        "absolute_path",
        "credential_value",
        "command_body",
    ] {
        assert!(!all_columns.contains(forbidden));
    }
    Ok(())
}

#[tokio::test]
async fn proposal_insert_reuses_exact_binding_and_supersedes_only_same_skill() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-proposal");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let first = proposal(session.session_id.clone(), "docs", "sha256:aaaa", now)?;

    let created = store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: first.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    assert!(matches!(
        created,
        InsertPendingSkillProposalOutcome::Created(_)
    ));

    let exact_retry = proposal(
        session.session_id.clone(),
        "docs",
        "sha256:aaaa",
        now + Duration::seconds(1),
    )?;
    let reused = store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: exact_retry,
            expected_pending_ids: BTreeSet::from([first.proposal_id.clone()]),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let InsertPendingSkillProposalOutcome::Reused(reused) = reused else {
        panic!("exact binding must be reused");
    };
    assert_eq!(reused.proposal_id, first.proposal_id);
    assert_eq!(reused.expires_at, first.expires_at);

    let other = proposal(session.session_id.clone(), "other", "sha256:other", now)?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: other.clone(),
            expected_pending_ids: BTreeSet::from([first.proposal_id.clone()]),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;

    let changed = proposal(session.session_id.clone(), "docs", "sha256:bbbb", now)?;
    let changed_outcome = store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: changed.clone(),
            expected_pending_ids: BTreeSet::from([
                first.proposal_id.clone(),
                other.proposal_id.clone(),
            ]),
            supersede_pending_ids: BTreeSet::from([first.proposal_id.clone()]),
        })
        .await?;
    assert!(matches!(
        changed_outcome,
        InsertPendingSkillProposalOutcome::Created(_)
    ));

    let pending = store.list_pending_proposals(&session.session_id).await?;
    assert_eq!(pending.len(), 2);
    assert!(pending
        .iter()
        .any(|item| item.proposal_id == other.proposal_id));
    assert!(pending
        .iter()
        .any(|item| item.proposal_id == changed.proposal_id));
    assert_eq!(
        store
            .get_proposal(&session.session_id, &first.proposal_id)
            .await?
            .expect("superseded proposal")
            .status
            .as_str(),
        "superseded"
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_exact_proposal_insert_creates_one_row() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-proposal-concurrent");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let left = proposal(session.session_id.clone(), "docs", "sha256:aaaa", now)?;
    let right = proposal(session.session_id.clone(), "docs", "sha256:aaaa", now)?;
    let left_store = store.clone();
    let right_store = store.clone();
    let (left_result, right_result) = tokio::join!(
        left_store.insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: left,
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        }),
        right_store.insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: right,
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
    );
    let outcomes = [left_result?, right_result?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, InsertPendingSkillProposalOutcome::Created(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, InsertPendingSkillProposalOutcome::Reused(_)))
            .count(),
        1
    );
    assert_eq!(
        store
            .list_pending_proposals(&session.session_id)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn proposal_resolution_is_revision_checked_and_idempotent() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-proposal-resolution");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let pending = proposal(session.session_id.clone(), "docs", "sha256:aaaa", now)?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: pending.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let rejected = pending.transition(
        zen_agent_domain::SkillAttachmentProposalStatus::Rejected,
        now + Duration::seconds(1),
        zen_agent_domain::SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalRejected],
    )?;
    let request = ResolveSkillProposalRequest {
        proposal_id: pending.proposal_id.clone(),
        session_id: session.session_id,
        expected_status: zen_agent_domain::SkillAttachmentProposalStatus::Pending,
        replacement: rejected.clone(),
    };
    assert_eq!(
        store.resolve_proposal(request.clone()).await?,
        ResolveSkillProposalOutcome::Resolved(rejected.clone())
    );
    assert_eq!(
        store.resolve_proposal(request).await?,
        ResolveSkillProposalOutcome::Idempotent(rejected)
    );
    Ok(())
}

#[tokio::test]
async fn atomic_confirmation_applies_replaces_and_is_idempotent() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("atomic-confirm")).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let pending = proposal(session.session_id.clone(), "docs", "sha256:a", now)?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: pending.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let accepted = pending.transition(
        SkillAttachmentProposalStatus::Accepted,
        now + Duration::seconds(1),
        SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalAccepted],
    )?;
    let attached = attachment(
        "docs",
        "sha256:a",
        now + Duration::seconds(1),
        Some(pending.proposal_id.clone()),
    )?;
    let replacement = state(
        session.session_id.clone(),
        1,
        vec![attached.clone()],
        now + Duration::seconds(1),
    )?;
    let request = ConfirmSessionSkillAttachmentRequest {
        session_id: session.session_id.clone(),
        proposal_id: pending.proposal_id.clone(),
        expected_proposal_status: SkillAttachmentProposalStatus::Pending,
        accepted_proposal: accepted.clone(),
        expected_state_revision: 0,
        attachment: attached.clone(),
        replacement_state: replacement.clone(),
    };

    assert_eq!(
        store
            .confirm_session_skill_attachment(request.clone())
            .await?,
        ConfirmSessionSkillAttachmentOutcome::Applied {
            proposal: accepted.clone(),
            state: replacement.clone(),
        }
    );
    assert_eq!(
        store.confirm_session_skill_attachment(request).await?,
        ConfirmSessionSkillAttachmentOutcome::Idempotent {
            proposal: accepted,
            state: replacement,
        }
    );

    let replacement_pending = proposal(
        session.session_id.clone(),
        "docs",
        "sha256:b",
        now + Duration::seconds(2),
    )?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: replacement_pending.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let replacement_accepted = replacement_pending.transition(
        SkillAttachmentProposalStatus::Accepted,
        now + Duration::seconds(3),
        SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalAccepted],
    )?;
    let replacement_attachment = attachment(
        "docs",
        "sha256:b",
        now + Duration::seconds(3),
        Some(replacement_pending.proposal_id.clone()),
    )?;
    let replacement_state = state(
        session.session_id.clone(),
        2,
        vec![replacement_attachment.clone()],
        now + Duration::seconds(3),
    )?;
    assert!(matches!(
        store
            .confirm_session_skill_attachment(ConfirmSessionSkillAttachmentRequest {
                session_id: session.session_id,
                proposal_id: replacement_pending.proposal_id,
                expected_proposal_status: SkillAttachmentProposalStatus::Pending,
                accepted_proposal: replacement_accepted,
                expected_state_revision: 1,
                attachment: replacement_attachment,
                replacement_state,
            })
            .await?,
        ConfirmSessionSkillAttachmentOutcome::Applied { state, .. } if state.revision == 2
    ));
    Ok(())
}

#[tokio::test]
async fn atomic_confirmation_conflicts_leave_both_records_unchanged() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("atomic-conflict")).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let pending = proposal(session.session_id.clone(), "docs", "sha256:a", now)?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: pending.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let accepted = pending.transition(
        SkillAttachmentProposalStatus::Accepted,
        now + Duration::seconds(1),
        SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalAccepted],
    )?;
    let attached = attachment(
        "docs",
        "sha256:a",
        now + Duration::seconds(1),
        Some(pending.proposal_id.clone()),
    )?;
    let replacement = state(
        session.session_id.clone(),
        2,
        vec![attached.clone()],
        now + Duration::seconds(1),
    )?;
    let outcome = store
        .confirm_session_skill_attachment(ConfirmSessionSkillAttachmentRequest {
            session_id: session.session_id.clone(),
            proposal_id: pending.proposal_id.clone(),
            expected_proposal_status: SkillAttachmentProposalStatus::Pending,
            accepted_proposal: accepted,
            expected_state_revision: 1,
            attachment: attached,
            replacement_state: replacement,
        })
        .await?;
    assert!(matches!(
        outcome,
        ConfirmSessionSkillAttachmentOutcome::StateConflict { current: None }
    ));
    assert_eq!(
        store
            .get_proposal(&session.session_id, &pending.proposal_id)
            .await?
            .expect("pending proposal")
            .status,
        SkillAttachmentProposalStatus::Pending
    );
    assert!(store
        .get_session_skill_state(&session.session_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn session_state_cas_restarts_and_rejects_stale_revision() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-cas");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    assert!(store
        .get_session_skill_state(&session.session_id)
        .await?
        .is_none());

    let revision_one = state(
        session.session_id.clone(),
        1,
        vec![attachment("docs", "sha256:aaaa", now, None)?],
        now,
    )?;
    let applied = store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: revision_one.clone(),
        })
        .await?;
    assert_eq!(
        applied,
        CompareAndSwapSessionSkillStateOutcome::Applied(revision_one.clone())
    );

    let stale = store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: revision_one.clone(),
        })
        .await?;
    assert_eq!(
        stale,
        CompareAndSwapSessionSkillStateOutcome::Conflict {
            current: Some(revision_one.clone())
        }
    );

    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_session_skill_state(&session.session_id)
            .await?,
        Some(revision_one)
    );
    Ok(())
}

#[tokio::test]
async fn persisted_proposals_and_attachments_retain_pre_validation_skill_names() -> Result<()> {
    const LEGACY_NAME: &str = "docs.";
    const LEGACY_DIGEST: &str =
        "sha256:4b08a3161b63a2c7bc8d69d57c7b6628fd77eff0cefb44f82efb42d838530462";

    let db_url = temp_sqlite_database_url("legacy-session-skill-name");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let proposal = proposal(session.session_id.clone(), "docs", "sha256:aaaa", now)?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: proposal.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let replacement = state(
        session.session_id.clone(),
        1,
        vec![attachment("docs", "sha256:aaaa", now, None)?],
        now,
    )?;
    store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement,
        })
        .await?;
    drop(store);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let mut old_identity = serde_json::to_value(&proposal.skill_identity)?;
    old_identity["stable_skill_name"] = serde_json::Value::from(LEGACY_NAME);
    let old_identity = old_identity.to_string();
    for table in ["skill_attachment_proposals", "session_skill_attachments"] {
        let updated = sqlx::query(&format!(
            "UPDATE {table} SET stable_skill_name = ?1, content_identity_json = ?2, content_identity_digest = ?3"
        ))
        .bind(LEGACY_NAME)
        .bind(&old_identity)
        .bind(LEGACY_DIGEST)
        .execute(&pool)
        .await?;
        assert_eq!(updated.rows_affected(), 1);
    }
    pool.close().await;

    assert!(SessionSkillName::new(LEGACY_NAME).is_err());
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pending = reopened.list_pending_proposals(&session.session_id).await?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].proposal_id, proposal.proposal_id);
    assert_eq!(
        pending[0].skill_identity.stable_skill_name.as_str(),
        LEGACY_NAME
    );
    assert_eq!(pending[0].skill_identity.binding_digest(), LEGACY_DIGEST);
    let restored = reopened
        .get_session_skill_state(&session.session_id)
        .await?
        .expect("persisted skill state");
    assert_eq!(restored.revision, 1);
    assert_eq!(restored.active_attachments.len(), 1);
    let identity = &restored.active_attachments[0].skill_identity;
    assert_eq!(identity.stable_skill_name.as_str(), LEGACY_NAME);
    assert_eq!(identity.binding_digest(), LEGACY_DIGEST);
    Ok(())
}

#[tokio::test]
async fn concurrent_session_state_cas_has_one_winner() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-concurrent");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let revision_one = state(session.session_id.clone(), 1, Vec::new(), now)?;
    store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: revision_one,
        })
        .await?;

    let left = state(
        session.session_id.clone(),
        2,
        vec![attachment("left", "sha256:left", now, None)?],
        now,
    )?;
    let right = state(
        session.session_id.clone(),
        2,
        vec![attachment("right", "sha256:right", now, None)?],
        now,
    )?;
    let left_store = store.clone();
    let right_store = store.clone();
    let session_id = session.session_id.clone();
    let (left_result, right_result) = tokio::join!(
        left_store.compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session_id.clone(),
            expected_revision: 1,
            replacement: left,
        }),
        right_store.compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id,
            expected_revision: 1,
            replacement: right,
        })
    );
    let outcomes = [left_result?, right_result?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, CompareAndSwapSessionSkillStateOutcome::Applied(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                CompareAndSwapSessionSkillStateOutcome::Conflict { .. }
            ))
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn failed_attachment_write_rolls_back_parent_and_children() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-rollback");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let revision_one = state(
        session.session_id.clone(),
        1,
        vec![attachment("safe", "sha256:safe", now, None)?],
        now,
    )?;
    store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: revision_one.clone(),
        })
        .await?;

    let other_session = create_session(&store).await?;
    let other_proposal = proposal(
        other_session.session_id.clone(),
        "other-session",
        "sha256:other-session",
        now,
    )?;
    store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal: other_proposal.clone(),
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    let invalid = state(
        session.session_id.clone(),
        2,
        vec![attachment(
            "invalid",
            "sha256:invalid",
            now,
            Some(other_proposal.proposal_id),
        )?],
        now,
    )?;
    assert!(store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 1,
            replacement: invalid,
        })
        .await
        .is_err());
    assert_eq!(
        store.get_session_skill_state(&session.session_id).await?,
        Some(revision_one)
    );
    Ok(())
}

#[tokio::test]
async fn malformed_persisted_identity_fails_closed() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-malformed");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: state(session.session_id.clone(), 1, Vec::new(), now)?,
        })
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        r#"
        INSERT INTO session_skill_attachments (
            session_id, stable_skill_name, content_identity_json, content_identity_digest,
            proposal_id, attached_by, attached_at
        ) VALUES (?1, 'broken', '{not-json', 'sha256:broken', NULL, 'operator_api', ?2)
        "#,
    )
    .bind(session.session_id.0.to_string())
    .bind(now.format(&time::format_description::well_known::Rfc3339)?)
    .execute(&pool)
    .await?;

    assert!(store
        .get_session_skill_state(&session.session_id)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn unknown_persisted_identity_version_fails_closed() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-unknown-version");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: state(session.session_id.clone(), 1, Vec::new(), now)?,
        })
        .await?;

    let mut unknown = identity("future", "sha256:future")?;
    unknown.identity_version = 3;
    let digest = unknown.binding_digest();
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        r#"
        INSERT INTO session_skill_attachments (
            session_id, stable_skill_name, content_identity_json, content_identity_digest,
            proposal_id, attached_by, attached_at
        ) VALUES (?1, 'future', ?2, ?3, NULL, 'operator_api', ?4)
        "#,
    )
    .bind(session.session_id.0.to_string())
    .bind(serde_json::to_string(&unknown)?)
    .bind(digest)
    .bind(now.format(&time::format_description::well_known::Rfc3339)?)
    .execute(&pool)
    .await?;

    assert!(store
        .get_session_skill_state(&session.session_id)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn session_skill_atomic_failure_leaves_proposal_pending_and_state_unchanged() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-atomic-failure");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let pending = proposal(session.session_id.clone(), "atomic", "sha256:atomic", now)?;
    insert_proposal(&store, pending.clone()).await?;
    let accepted = pending.clone().transition(
        SkillAttachmentProposalStatus::Accepted,
        now,
        SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalAccepted],
    )?;
    let attached = attachment(
        "atomic",
        "sha256:atomic",
        now,
        Some(pending.proposal_id.clone()),
    )?;
    let replacement = state(session.session_id.clone(), 1, vec![attached.clone()], now)?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("CREATE TRIGGER abort_session_skill_attachment BEFORE INSERT ON session_skill_attachments BEGIN SELECT RAISE(ABORT, 'test atomic failure'); END")
        .execute(&pool).await?;

    assert!(store
        .confirm_session_skill_attachment(ConfirmSessionSkillAttachmentRequest {
            session_id: session.session_id.clone(),
            proposal_id: pending.proposal_id.clone(),
            expected_proposal_status: SkillAttachmentProposalStatus::Pending,
            accepted_proposal: accepted,
            expected_state_revision: 0,
            attachment: attached,
            replacement_state: replacement,
        })
        .await
        .is_err());
    assert_eq!(
        store
            .get_proposal(&session.session_id, &pending.proposal_id)
            .await?
            .expect("proposal")
            .status,
        SkillAttachmentProposalStatus::Pending
    );
    assert_eq!(
        store.get_session_skill_state(&session.session_id).await?,
        None
    );
    Ok(())
}

#[tokio::test]
async fn session_skill_parent_cascade_removes_all_owned_rows() -> Result<()> {
    let db_url = temp_sqlite_database_url("session-skill-parent-cascade");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let pending = proposal(session.session_id.clone(), "cascade", "sha256:cascade", now)?;
    insert_proposal(&store, pending.clone()).await?;
    let accepted = pending.clone().transition(
        SkillAttachmentProposalStatus::Accepted,
        now,
        SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalAccepted],
    )?;
    let attached = attachment(
        "cascade",
        "sha256:cascade",
        now,
        Some(pending.proposal_id.clone()),
    )?;
    let replacement = state(session.session_id.clone(), 1, vec![attached.clone()], now)?;
    store
        .confirm_session_skill_attachment(ConfirmSessionSkillAttachmentRequest {
            session_id: session.session_id.clone(),
            proposal_id: pending.proposal_id,
            expected_proposal_status: SkillAttachmentProposalStatus::Pending,
            accepted_proposal: accepted,
            expected_state_revision: 0,
            attachment: attached,
            replacement_state: replacement,
        })
        .await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("DELETE FROM sessions WHERE session_id = ?1")
        .bind(session.session_id.0.to_string())
        .execute(&pool)
        .await?;
    let counts = store.inspect_session_skill_store(now).await?;
    assert_eq!(
        (
            counts.proposal_count,
            counts.session_state_count,
            counts.active_attachment_count
        ),
        (0, 0, 0)
    );
    Ok(())
}

#[tokio::test]
async fn session_skill_operations_inspect_and_cleanup_are_bounded_and_state_safe() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("session-skill-operations"))
            .await?;
    let now = OffsetDateTime::now_utc();

    let expired_session = create_session(&store).await?;
    let expired_pending = proposal(
        expired_session.session_id.clone(),
        "expired-pending",
        "sha256:expired",
        now - Duration::minutes(10),
    )?;
    insert_proposal(&store, expired_pending.clone()).await?;

    let pending_session = create_session(&store).await?;
    let live_pending = proposal(
        pending_session.session_id.clone(),
        "live-pending",
        "sha256:live",
        now,
    )?;
    insert_proposal(&store, live_pending.clone()).await?;

    let accepted_session = create_session(&store).await?;
    let accepted_pending = proposal(
        accepted_session.session_id.clone(),
        "attached",
        "sha256:attached",
        now - Duration::days(10),
    )?;
    insert_proposal(&store, accepted_pending.clone()).await?;
    let accepted = accepted_pending.transition(
        SkillAttachmentProposalStatus::Accepted,
        now - Duration::days(9),
        SkillAttachmentResolutionSource::OperatorApi,
        vec![SessionSkillReasonCode::ProposalAccepted],
    )?;
    let active_attachment = attachment(
        "attached",
        "sha256:attached",
        now - Duration::days(9),
        Some(accepted_pending.proposal_id.clone()),
    )?;
    let active_state = state(
        accepted_session.session_id.clone(),
        1,
        vec![active_attachment],
        now - Duration::days(9),
    )?;
    store
        .confirm_session_skill_attachment(ConfirmSessionSkillAttachmentRequest {
            session_id: accepted_session.session_id.clone(),
            proposal_id: accepted_pending.proposal_id.clone(),
            expected_proposal_status: SkillAttachmentProposalStatus::Pending,
            accepted_proposal: accepted,
            expected_state_revision: 0,
            attachment: active_state.active_attachments[0].clone(),
            replacement_state: active_state.clone(),
        })
        .await?;

    for (name, status, source, reason) in [
        (
            "rejected-old",
            SkillAttachmentProposalStatus::Rejected,
            SkillAttachmentResolutionSource::OperatorApi,
            SessionSkillReasonCode::ProposalRejected,
        ),
        (
            "stale-old",
            SkillAttachmentProposalStatus::Stale,
            SkillAttachmentResolutionSource::ServiceRevalidation,
            SessionSkillReasonCode::ProposalStale,
        ),
        (
            "superseded-old",
            SkillAttachmentProposalStatus::Superseded,
            SkillAttachmentResolutionSource::ServiceSupersede,
            SessionSkillReasonCode::ProposalSuperseded,
        ),
        (
            "accepted-old",
            SkillAttachmentProposalStatus::Accepted,
            SkillAttachmentResolutionSource::OperatorApi,
            SessionSkillReasonCode::ProposalAccepted,
        ),
    ] {
        let session = create_session(&store).await?;
        let pending = proposal(
            session.session_id.clone(),
            name,
            &format!("sha256:{name}"),
            now - Duration::days(10),
        )?;
        insert_proposal(&store, pending.clone()).await?;
        let terminal = pending.transition(status, now - Duration::days(9), source, vec![reason])?;
        assert!(matches!(
            store
                .resolve_proposal(ResolveSkillProposalRequest {
                    proposal_id: pending.proposal_id,
                    session_id: session.session_id,
                    expected_status: SkillAttachmentProposalStatus::Pending,
                    replacement: terminal,
                })
                .await?,
            ResolveSkillProposalOutcome::Resolved(_)
        ));
    }

    let before = store.inspect_session_skill_store(now).await?;
    assert_eq!(before.proposal_count, 7);
    assert_eq!(before.pending_count, 2);
    assert_eq!(before.expired_pending_count, 1);
    assert_eq!(before.accepted_count, 2);
    assert_eq!(before.session_state_count, 1);
    assert_eq!(before.active_attachment_count, 1);

    let outcome = store
        .cleanup_session_skill_proposals(CleanupSessionSkillProposalsRequest::new(
            now,
            now - Duration::days(7),
            100,
        )?)
        .await?;
    assert_eq!(outcome.expired.len(), 1);
    assert_eq!(outcome.expired[0].proposal_id, expired_pending.proposal_id);
    assert_eq!(
        outcome.expired[0].status,
        SkillAttachmentProposalStatus::Expired
    );
    assert_eq!(outcome.deleted_terminal_count, 4);
    assert_eq!(outcome.skipped_referenced_count, 1);
    assert!(!outcome.has_more);
    assert_eq!(
        store
            .get_session_skill_state(&accepted_session.session_id)
            .await?,
        Some(active_state)
    );

    let repeat = store
        .cleanup_session_skill_proposals(CleanupSessionSkillProposalsRequest::new(
            now,
            now - Duration::days(7),
            100,
        )?)
        .await?;
    assert!(repeat.expired.is_empty());
    assert_eq!(repeat.deleted_terminal_count, 0);
    assert_eq!(repeat.skipped_referenced_count, 1);
    Ok(())
}

#[tokio::test]
async fn session_skill_operations_metrics_use_a_fixed_bounded_allowlist() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("session-skill-metrics"))
            .await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    for (sequence_no, event_kind, payload_json) in [
        (
            1,
            RuntimeEventKind::UserPromptSubmitted,
            r#"{"raw_prompt":"SENTINEL_PRIVATE_PROMPT"}"#.to_owned(),
        ),
        (
            2,
            RuntimeEventKind::SkillRecommendationViewed,
            r#"{"reason_codes":["skill.discovery.viewed"]}"#.to_owned(),
        ),
        (
            3,
            RuntimeEventKind::SkillPreviewed,
            r#"{"reason_codes":["skill.preview.ready"],"preview_output_bytes":17}"#.to_owned(),
        ),
        (
            4,
            RuntimeEventKind::SessionSkillAttached,
            r#"{"source":"operator_api","reason_code":"skill.session.attached"}"#.to_owned(),
        ),
    ] {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no,
                event_kind,
                payload_json,
                recorded_at: now,
            })
            .await?;
    }

    let rollup = store
        .load_session_skill_metrics(SessionSkillMetricsQuery {
            window_started_at: now - Duration::hours(24),
            generated_at: now,
            event_limit: 2,
        })
        .await?;
    assert_eq!(rollup.inspected_event_count, 2);
    assert!(rollup.truncated);
    assert_eq!(rollup.previewed_count, 1);
    assert_eq!(rollup.direct_attach_count, 1);
    assert_eq!(rollup.preview_output_bytes, 17);
    assert!(!format!("{rollup:?}").contains("SENTINEL_PRIVATE_PROMPT"));
    Ok(())
}

#[tokio::test]
async fn session_skill_operations_cleanup_reports_partial_batches() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "session-skill-cleanup-partial",
    ))
    .await?;
    let now = OffsetDateTime::now_utc();
    for index in 0..3 {
        let session = create_session(&store).await?;
        insert_proposal(
            &store,
            proposal(
                session.session_id,
                &format!("expired-{index}"),
                &format!("sha256:expired-{index}"),
                now - Duration::minutes(10),
            )?,
        )
        .await?;
    }

    let first = store
        .cleanup_session_skill_proposals(CleanupSessionSkillProposalsRequest::new(
            now,
            now - Duration::days(7),
            2,
        )?)
        .await?;
    assert_eq!(first.expired.len(), 2);
    assert_eq!(first.deleted_terminal_count, 0);
    assert!(first.has_more);

    let second = store
        .cleanup_session_skill_proposals(CleanupSessionSkillProposalsRequest::new(
            now,
            now - Duration::days(7),
            2,
        )?)
        .await?;
    assert_eq!(second.expired.len(), 1);
    assert!(!second.has_more);
    Ok(())
}

async fn create_session(store: &SqliteRuntimeStateStore) -> Result<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    let root = std::env::current_dir()?;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "workspace-a".to_owned(),
            authorization_root: root.clone(),
            working_directory: root,
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await
}

async fn insert_proposal(
    store: &SqliteRuntimeStateStore,
    proposal: SkillAttachmentProposal,
) -> Result<()> {
    let outcome = store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal,
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    assert!(matches!(
        outcome,
        InsertPendingSkillProposalOutcome::Created(_)
    ));
    Ok(())
}

fn proposal(
    session_id: SessionId,
    name: &str,
    hash: &str,
    now: OffsetDateTime,
) -> Result<SkillAttachmentProposal> {
    SkillAttachmentProposal::pending(
        SkillAttachmentProposalId(Uuid::new_v4()),
        session_id,
        identity(name, hash)?,
        SessionSkillIdentityValue::new("sha256:decision")?,
        SkillAttachmentBudgetProjection {
            estimated_context_bytes: 1_024,
            estimated_context_tokens: 256,
            context_limit_tokens: Some(4_096),
            posture: SkillAttachmentBudgetPosture::Fits,
        },
        vec![SessionSkillReasonCode::ProposalPending],
        now,
        now + Duration::minutes(5),
    )
}

fn identity(name: &str, hash: &str) -> Result<SkillAttachmentContentIdentity> {
    Ok(SkillAttachmentContentIdentity {
        identity_version: 1,
        stable_skill_name: SessionSkillName::new(name)?,
        source_kind: SessionSkillSourceKind::Workspace,
        source_root_identity: SessionSkillIdentityValue::new("workspace-root")?,
        package_version: Some(SessionSkillIdentityValue::new("1.0.0")?),
        lifecycle_version_id: None,
        content_hash: SessionSkillIdentityValue::new(hash)?,
        catalog_scope_fingerprint: SessionSkillIdentityValue::new("sha256:catalog")?,
    })
}

fn attachment(
    name: &str,
    hash: &str,
    attached_at: OffsetDateTime,
    proposal_id: Option<SkillAttachmentProposalId>,
) -> Result<SessionSkillAttachment> {
    Ok(SessionSkillAttachment {
        skill_identity: identity(name, hash)?,
        proposal_id,
        attached_by: SessionSkillAttachedBy::OperatorApi,
        attached_at,
    })
}

fn state(
    session_id: SessionId,
    revision: u64,
    attachments: Vec<SessionSkillAttachment>,
    updated_at: OffsetDateTime,
) -> Result<SessionSkillState> {
    SessionSkillState::try_from_parts(session_id, revision, attachments, updated_at)
}

async fn all_column_names(pool: &sqlx::SqlitePool) -> Result<String> {
    let tables = [
        "skill_attachment_proposals",
        "session_skill_states",
        "session_skill_attachments",
    ];
    let mut names = Vec::new();
    for table in tables {
        let query = format!("PRAGMA table_info({table})");
        for row in sqlx::query(&query).fetch_all(pool).await? {
            names.push(row.get::<String, _>("name"));
        }
    }
    Ok(names.join(" "))
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
