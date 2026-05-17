use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceLifecycleState,
    MemoryEvidenceProvenance, MemoryEvidenceReviewState, MemoryEvidenceSourceKind,
    MemoryFailureCategory, MemoryRecord, MemoryRuntimeState, MemoryScope, SessionId, TaskId,
};

#[test]
fn memory_runtime_contract_exposes_stable_state_and_failure_names() {
    assert_eq!(MemoryRuntimeState::Ok.as_str(), "OK");
    assert_eq!(MemoryRuntimeState::Skipped.as_str(), "SKIPPED");
    assert_eq!(MemoryRuntimeState::Degraded.as_str(), "DEGRADED");
    assert_eq!(MemoryRuntimeState::Failed.as_str(), "FAILED");

    assert_eq!(MemoryFailureCategory::Store.as_str(), "store");
    assert_eq!(MemoryFailureCategory::Io.as_str(), "io");
    assert_eq!(MemoryFailureCategory::Validation.as_str(), "validation");
    assert_eq!(MemoryFailureCategory::Unknown.as_str(), "unknown");
}

#[test]
fn session_memory_requires_session_link_and_scope_order_is_stable() {
    assert_eq!(MemoryScope::User.as_str(), "USER");
    assert_eq!(MemoryScope::Workspace.as_str(), "WORKSPACE");
    assert_eq!(MemoryScope::Session.as_str(), "SESSION");
}

#[test]
fn session_memory_can_reference_source_task_without_becoming_task_scope() {
    let record = make_session_memory_with_task();
    assert_eq!(record.scope.as_str(), "SESSION");
    assert!(record.session_id.is_some());
    assert!(record.source_task_id.is_some());
}

#[test]
fn user_memory_is_workspace_agnostic_in_p4_m1() {
    let record = make_user_memory();
    assert_eq!(record.scope.as_str(), "USER");
    assert!(record.workspace_id.is_none());
    assert!(record.session_id.is_none());
}

#[test]
fn invalid_scope_link_combinations_are_rejected() {
    let mut record = make_user_memory();
    record.workspace_id = Some("default".to_owned());
    assert!(record.validate().is_err());
}

#[test]
fn memory_evidence_validates_provenance_lifecycle_and_content_address_inputs() {
    let provenance = make_tool_projection_provenance();
    let chunk_id = MemoryEvidenceChunkId::from_content_address(
        "normalized content",
        provenance.source_kind.as_str(),
        &provenance.source_identity,
        0,
        &provenance.normalization_version,
    );
    let chunk = MemoryEvidenceChunk::new(
        chunk_id.clone(),
        "default",
        "normalized content",
        0,
        82,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        provenance,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid chunk");

    assert_eq!(chunk.chunk_id, chunk_id);
    assert_eq!(chunk.lifecycle_state.as_str(), "ADMITTED");
    assert_eq!(chunk.review_state.as_str(), "ACCEPTED");
}

#[test]
fn same_content_from_different_source_identity_does_not_collide() {
    let first = MemoryEvidenceChunkId::from_content_address(
        "same normalized text",
        "RUNTIME_EVENT",
        "runtime:event-1",
        0,
        "v0.5.3-m3-norm-v1",
    );
    let second = MemoryEvidenceChunkId::from_content_address(
        "same normalized text",
        "RUNTIME_EVENT",
        "runtime:event-2",
        0,
        "v0.5.3-m3-norm-v1",
    );
    assert_ne!(first, second);
}

#[test]
fn empty_normalized_content_is_rejected_for_memory_evidence() {
    let error = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "",
        0,
        82,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        make_tool_projection_provenance(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect_err("empty content should fail");

    assert!(error.to_string().contains("normalized_content"));
}

#[test]
fn empty_source_identity_is_rejected_for_memory_evidence() {
    let mut provenance = make_tool_projection_provenance();
    provenance.source_identity.clear();
    let error = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "normalized content",
        0,
        82,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        provenance,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect_err("empty source identity should fail");

    assert!(error.to_string().contains("source_identity"));
}

#[test]
fn score_above_100_is_rejected_for_memory_evidence() {
    let error = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "normalized content",
        0,
        101,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        make_tool_projection_provenance(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect_err("score above 100 should fail");

    assert!(error.to_string().contains("score"));
}

#[test]
fn buffered_and_sealed_memory_evidence_state_names_are_stable() {
    assert_eq!(MemoryEvidenceLifecycleState::Buffered.as_str(), "BUFFERED");
    assert_eq!(MemoryEvidenceLifecycleState::Sealed.as_str(), "SEALED");
}

#[test]
fn dropped_memory_evidence_is_valid_but_not_prompt_eligible() {
    let chunk = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "normalized content",
        0,
        20,
        MemoryEvidenceLifecycleState::Dropped,
        MemoryEvidenceReviewState::Accepted,
        make_tool_projection_provenance(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("dropped chunk remains valid");

    assert!(!chunk.is_prompt_eligible());
}

fn make_user_memory() -> MemoryRecord {
    MemoryRecord::new_user(
        "user-name".to_owned(),
        "The user is ddxso.".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn make_session_memory_with_task() -> MemoryRecord {
    MemoryRecord::new_session(
        "default".to_owned(),
        SessionId(Uuid::nil()),
        Some(TaskId(Uuid::from_u128(1))),
        "current-focus".to_owned(),
        "Current milestone is p4-m1.".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn make_tool_projection_provenance() -> MemoryEvidenceProvenance {
    MemoryEvidenceProvenance {
        source_kind: MemoryEvidenceSourceKind::ToolOutputProjection,
        source_identity: "tool-output:call-1".to_owned(),
        source_session_id: Some(SessionId(Uuid::from_u128(1))),
        source_task_id: Some(TaskId(Uuid::from_u128(2))),
        source_goal_id: Some("33333333-3333-3333-3333-333333333333".to_owned()),
        source_tool_call_id: Some("call-1".to_owned()),
        source_channel_id: None,
        source_runtime_event_id: Some("event-1".to_owned()),
        captured_at: OffsetDateTime::UNIX_EPOCH,
        normalization_version: "v0.5.3-m3-norm-v1".to_owned(),
    }
}
