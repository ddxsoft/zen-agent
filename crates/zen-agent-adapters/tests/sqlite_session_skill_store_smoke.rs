use std::collections::BTreeSet;

use anyhow::Result;
use sqlx::Row;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SessionId, SessionLifecycleState, SessionRecord, SessionSkillAttachedBy,
    SessionSkillAttachment, SessionSkillIdentityValue, SessionSkillName, SessionSkillReasonCode,
    SessionSkillSourceKind, SessionSkillState, SkillAttachmentBudgetPosture,
    SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity, SkillAttachmentProposal,
    SkillAttachmentProposalId, SkillAttachmentProposalStatus, SkillAttachmentResolutionSource,
};
use zen_agent_ports::{
    CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    ConfirmSessionSkillAttachmentOutcome, ConfirmSessionSkillAttachmentRequest,
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillConfirmationStorePort,
    SessionSkillStateStorePort, SessionStorePort, SkillAttachmentProposalStorePort,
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

async fn create_session(store: &SqliteRuntimeStateStore) -> Result<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    let root = std::env::current_dir()?;
    store
        .create_session(SessionRecord {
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
