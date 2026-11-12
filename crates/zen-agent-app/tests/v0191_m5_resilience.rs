use anyhow::Result;

#[tokio::test]
async fn concurrent_writers_converge_to_the_greatest_legal_frontier() -> Result<()> {
    resilience_fixture::assert_concurrent_writers().await
}

#[tokio::test]
async fn restart_restores_exact_projection_and_checkpoint_linkage() -> Result<()> {
    resilience_fixture::assert_restart_recovery().await
}

#[tokio::test]
async fn interrupted_catch_up_defers_after_only_a_contiguous_safe_prefix() -> Result<()> {
    resilience_fixture::assert_interrupted_catch_up().await
}

#[test]
fn malformed_projection_payload_is_quarantined_without_guessing() -> Result<()> {
    resilience_fixture::assert_malformed_quarantine()
}

#[tokio::test]
async fn stale_or_untrusted_frontier_attempt_does_not_mutate_runtime_truth() -> Result<()> {
    resilience_fixture::assert_failed_attempt_preserves_truth().await
}

mod resilience_fixture {
    use anyhow::Result;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_app::{
        decode_replay_projection_for_test, ReplayProjectionDecodeStatus, ReplayWindowLoadRequest,
        ReplayWindowLoader, StoreReplayWindowLoader,
    };
    use zen_agent_domain::{
        CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
        CompressionLayer, ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadSnapshot,
        ReplayLoadState, ReplayLoadTarget, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
        SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
        SessionLifecycleState, SessionRecord, SourceSequenceRange,
    };
    use zen_agent_ports::{
        ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome,
        RuntimeEventStorePort, SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope,
        SessionProjectionRowToken, SessionStorePort,
    };

    pub async fn assert_concurrent_writers() -> Result<()> {
        let (store, _) = seeded_store("concurrent").await?;
        let left_command = command(
            ExpectedFrontier::Absent {
                session_id: session_id(),
                workspace_id: workspace_id(),
            },
            1,
            4,
            10,
        );
        let right_command = command(
            ExpectedFrontier::Absent {
                session_id: session_id(),
                workspace_id: workspace_id(),
            },
            1,
            6,
            20,
        );
        let left_store = store.clone();
        let right_store = store.clone();
        let (left, right) = tokio::join!(
            left_store.compare_and_advance_session_frontier(left_command),
            right_store.compare_and_advance_session_frontier(right_command),
        );
        let outcomes = [left?, right?];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, FrontierCommitOutcome::Advanced { .. }))
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, FrontierCommitOutcome::Conflict { .. }))
                .count(),
            1
        );

        let winner = store
            .get_latest_session_projection_row_envelope(&session_id())
            .await?
            .expect("winner projection");
        if winner.token.through_sequence_no < 6 {
            let retry = command(ExpectedFrontier::from(winner.token), 5, 6, 30);
            assert!(matches!(
                store.compare_and_advance_session_frontier(retry).await?,
                FrontierCommitOutcome::Advanced {
                    through_sequence_no: 6,
                    ..
                }
            ));
        }
        let final_frontier = store
            .get_latest_session_projection_row_envelope(&session_id())
            .await?
            .expect("final projection")
            .token
            .through_sequence_no;
        assert_eq!(final_frontier, 6);
        Ok(())
    }

    pub async fn assert_restart_recovery() -> Result<()> {
        let (store, database_url) = seeded_store("restart").await?;
        let initial = command(
            ExpectedFrontier::Absent {
                session_id: session_id(),
                workspace_id: workspace_id(),
            },
            1,
            8,
            40,
        );
        store
            .compare_and_advance_session_frontier(initial.clone())
            .await?;
        drop(store);

        let reopened = SqliteRuntimeStateStore::connect(&database_url).await?;
        let projection = reopened
            .get_latest_session_projection_row_envelope(&session_id())
            .await?
            .expect("projection after restart");
        let checkpoint = reopened
            .get_frontier_checkpoint_by_projection_id(&initial.candidate_projection.projection_id)
            .await?
            .expect("checkpoint after restart");
        assert_eq!(projection.token.through_sequence_no, 8);
        let expected_projection_id = initial.candidate_projection.projection_id.0.to_string();
        assert_eq!(
            checkpoint.evidence.source_projection_id.as_deref(),
            Some(expected_projection_id.as_str())
        );
        assert_eq!(checkpoint.evidence.source_sequence_end, 8);
        Ok(())
    }

    pub async fn assert_interrupted_catch_up() -> Result<()> {
        let (store, _) = seeded_store("interrupted").await?;
        for sequence_no in 1..=4 {
            store.append_event(event(sequence_no)).await?;
        }
        let loader = StoreReplayWindowLoader::new(&store);
        let snapshot = ReplayLoadSnapshot::new(
            None,
            ReplayLoadTarget::Through(4),
            ReplayLoadBudget::new(2, 2, 1_024, 256)?,
        )?;
        let mut invocation = ReplayInvocationLoadContext::new(snapshot);
        let output = loader
            .load_window(
                &mut invocation,
                ReplayWindowLoadRequest::new(session_id(), None, 2),
            )
            .await?;
        assert_eq!(output.state, ReplayLoadState::Deferred);
        assert_eq!(output.loaded_range, Some(SourceSequenceRange::new(1, 2)?));
        assert_eq!(
            output
                .durable_events
                .iter()
                .map(|event| event.sequence_no)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(invocation.ledger().consumed_events(), 2);
        Ok(())
    }

    pub fn assert_malformed_quarantine() -> Result<()> {
        let decoded = decode_replay_projection_for_test(Some(SessionProjectionRowEnvelope {
            token: SessionProjectionRowToken {
                session_id: session_id(),
                workspace_id: workspace_id(),
                projection_id: SessionContextProjectionId(Uuid::from_u128(90)),
                through_sequence_no: 4,
            },
            source_first_sequence_no: 1,
            source_last_sequence_no: 4,
            source_event_count: 4,
            compression_reason: "deterministic_frontier_v1".to_owned(),
            payload_encoding: SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
            encoded_payload: "{malformed".to_owned(),
            created_at: fixed_time(4),
            updated_at: fixed_time(4),
        }))?;
        assert!(matches!(
            decoded,
            ReplayProjectionDecodeStatus::Quarantined {
                reason_code: "projection_payload_decode_failed",
                ..
            }
        ));
        Ok(())
    }

    pub async fn assert_failed_attempt_preserves_truth() -> Result<()> {
        let (store, _) = seeded_store("truth").await?;
        for sequence_no in 1..=4 {
            store.append_event(event(sequence_no)).await?;
        }
        let initial = command(
            ExpectedFrontier::Absent {
                session_id: session_id(),
                workspace_id: workspace_id(),
            },
            1,
            4,
            100,
        );
        store
            .compare_and_advance_session_frontier(initial.clone())
            .await?;
        let before = store.list_session_events(&session_id()).await?;
        assert!(matches!(
            store.compare_and_advance_session_frontier(initial).await?,
            FrontierCommitOutcome::Conflict { .. }
        ));
        let untrusted = command(
            ExpectedFrontier::Present {
                session_id: session_id(),
                workspace_id: workspace_id(),
                projection_id: SessionContextProjectionId(Uuid::from_u128(999_999)),
                through_sequence_no: 4,
            },
            5,
            8,
            110,
        );
        assert!(matches!(
            store
                .compare_and_advance_session_frontier(untrusted)
                .await?,
            FrontierCommitOutcome::Conflict { .. }
        ));
        let after = store.list_session_events(&session_id()).await?;
        assert_eq!(after, before);
        assert_eq!(
            store
                .get_latest_session_projection_row_envelope(&session_id())
                .await?
                .expect("winner preserved")
                .token
                .through_sequence_no,
            4
        );
        Ok(())
    }

    async fn seeded_store(name: &str) -> Result<(SqliteRuntimeStateStore, String)> {
        let database_url = temp_database_url(name);
        let store = SqliteRuntimeStateStore::connect(&database_url).await?;
        store
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: session_id(),
                workspace_id: workspace_id(),
                authorization_root: std::env::temp_dir(),
                working_directory: std::env::temp_dir(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: OffsetDateTime::UNIX_EPOCH,
                updated_at: OffsetDateTime::UNIX_EPOCH,
            })
            .await?;
        Ok((store, database_url))
    }

    fn command(
        expected: ExpectedFrontier,
        delta_start: i64,
        frontier: i64,
        identity: u128,
    ) -> FrontierCommitCommand {
        let projection_id = SessionContextProjectionId(Uuid::from_u128(identity));
        FrontierCommitCommand {
            expected,
            candidate_projection: SessionContextProjectionRecord {
                projection_id: projection_id.clone(),
                session_id: session_id(),
                workspace_id: workspace_id(),
                through_sequence_no: frontier,
                source_first_sequence_no: 1,
                source_last_sequence_no: frontier,
                source_event_count: frontier as usize,
                compression_reason: "deterministic_frontier_v1".to_owned(),
                compressed_transcript: format!("{{\"frontier\":{frontier}}}"),
                created_at: fixed_time(frontier),
                updated_at: fixed_time(frontier),
            },
            candidate_checkpoint: CompactionCheckpointRecord {
                evidence: CompactionCheckpointEvidence {
                    checkpoint_id: CompactionCheckpointId(Uuid::from_u128(identity + 1_000)),
                    session_id: session_id(),
                    layer: CompressionLayer::PromptReplay,
                    trigger_reason: "deterministic_frontier_v1".to_owned(),
                    source_sequence_start: delta_start,
                    source_sequence_end: frontier,
                    input_bytes: 100,
                    output_bytes: 50,
                    input_units: 25,
                    output_units: 10,
                    retention_policy: "frontier_summary_v1".to_owned(),
                    dropped_policy: "folded_contiguous_prefix".to_owned(),
                    created_at: fixed_time(frontier),
                    source_projection_id: Some(projection_id.0.to_string()),
                    retry_attempt_id: None,
                },
            },
        }
    }

    fn event(sequence_no: i64) -> RuntimeEventRecord {
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::from_u128(10_000 + sequence_no as u128)),
            session_id: session_id(),
            sequence_no,
            event_kind: RuntimeEventKind::AssistantDelta,
            payload_json: format!("{{\"sequence\":{sequence_no}}}"),
            recorded_at: fixed_time(sequence_no),
        }
    }

    fn session_id() -> SessionId {
        SessionId(Uuid::from_u128(1))
    }

    fn workspace_id() -> String {
        "workspace-m5".to_owned()
    }

    fn fixed_time(ordinal: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(ordinal)
    }

    fn temp_database_url(name: &str) -> String {
        let path = std::env::temp_dir().join(format!(
            "zen-agent-m5-resilience-{name}-{}.sqlite3",
            Uuid::new_v4()
        ));
        format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
    }
}
