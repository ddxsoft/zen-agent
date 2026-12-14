use zen_agent_client::snapshots::{SessionTranscriptSnapshot, TranscriptItemSnapshot};
use zen_agent_presentation::{
    project_chat_event, project_chat_transcript, ChatEventInput, ChatEventPayload,
    PresentationBlock, ProjectionSession, ProjectionWarning, UNKNOWN_PAYLOAD_OMITTED_MARKER,
};

fn event(sequence_no: u64, payload: ChatEventPayload) -> ChatEventInput {
    ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: payload.event_type().to_owned(),
        recorded_at: "2026-08-08T00:00:00Z".to_owned(),
        payload,
    }
}

#[test]
fn conversation_field_name_discussion_remains_visible_in_transcript_and_deltas() {
    for text in [
        "How should password reset work?",
        "Explain the api_key configuration field.",
        "Discuss secret management best practices.",
    ] {
        let snapshot = SessionTranscriptSnapshot {
            session_id: "s".into(),
            items: vec![TranscriptItemSnapshot {
                sequence_no: 1,
                role: "user".into(),
                text: text.into(),
                source_event_type: "UserPromptSubmitted".into(),
                recorded_at: "now".into(),
            }],
            runtime_event_count: 1,
            last_event_type: "UserPromptSubmitted".into(),
        };
        let mut projection = ProjectionSession::new("s");
        let transcript = project_chat_transcript(&snapshot, &mut projection);
        assert!(
            matches!(&transcript.blocks[0],PresentationBlock::UserMessage(block) if block.text==text)
        );
        let delta = project_chat_event(
            &event(
                2,
                ChatEventPayload::AssistantDelta {
                    stream_id: "turn".into(),
                    accumulated_text: text.into(),
                },
            ),
            &mut projection,
        );
        assert!(
            matches!(&delta.blocks[0],PresentationBlock::AssistantMessage(block) if block.text==text)
        );
    }
}

#[test]
fn conversation_actual_credentials_stay_hidden_in_accumulated_deltas() {
    for text in [
        "api_key=real-key-value",
        r#"{"nested":{"password":"real-password-value"}}"#,
        "Authorization: Bearer real-bearer-value",
        "https://user:real-url-password@host/path",
        "https://real-url-token@host/path",
        "中文https://user:real-url-password@host/path",
        "中文password=real-password-value",
        "中文Bearer real-bearer-value",
        r#"{"password": {"value": "real-nested-value"}}"#,
    ] {
        let mut projection = ProjectionSession::new("s");
        for (index, end) in text
            .char_indices()
            .map(|(index, c)| index + c.len_utf8())
            .enumerate()
        {
            let delta = project_chat_event(
                &event(
                    index as u64 + 1,
                    ChatEventPayload::AssistantDelta {
                        stream_id: "turn".into(),
                        accumulated_text: text[..end].into(),
                    },
                ),
                &mut projection,
            );
            let rendered = format!("{delta:?}");
            assert!(
                !rendered.contains("real-"),
                "partial credential leaked: {text}: {rendered}"
            );
        }
        let transcript = SessionTranscriptSnapshot {
            session_id: "s".into(),
            items: vec![TranscriptItemSnapshot {
                sequence_no: 1,
                role: "assistant".into(),
                text: text.into(),
                source_event_type: "AssistantTurnCompleted".into(),
                recorded_at: "now".into(),
            }],
            runtime_event_count: 1,
            last_event_type: "AssistantTurnCompleted".into(),
        };
        assert!(!format!(
            "{:?}",
            project_chat_transcript(&transcript, &mut projection)
        )
        .contains("real-"));
        for payload in [
            ChatEventPayload::UserPrompt { text: text.into() },
            ChatEventPayload::TurnCompletedWithText {
                text: text.into(),
                stream_id: "completed".into(),
            },
        ] {
            assert!(!format!(
                "{:?}",
                project_chat_event(&event(100, payload), &mut projection)
            )
            .contains("real-"));
        }
    }
}

#[test]
fn transcript_projects_user_and_assistant_in_sequence_order() {
    let snapshot = SessionTranscriptSnapshot {
        session_id: "session-1".to_owned(),
        items: vec![
            TranscriptItemSnapshot {
                sequence_no: 2,
                role: "assistant".to_owned(),
                text: "answer".to_owned(),
                source_event_type: "AssistantTurnCompleted".to_owned(),
                recorded_at: "later".to_owned(),
            },
            TranscriptItemSnapshot {
                sequence_no: 1,
                role: "user".to_owned(),
                text: "question".to_owned(),
                source_event_type: "UserPromptSubmitted".to_owned(),
                recorded_at: "earlier".to_owned(),
            },
        ],
        runtime_event_count: 2,
        last_event_type: "AssistantTurnCompleted".to_owned(),
    };
    let mut session = ProjectionSession::new("session-1");

    let document = project_chat_transcript(&snapshot, &mut session);

    assert!(matches!(
        document.blocks[0],
        PresentationBlock::UserMessage(_)
    ));
    assert!(matches!(
        document.blocks[1],
        PresentationBlock::AssistantMessage(_)
    ));
}

#[test]
fn assistant_delta_deduplicates_stale_revisions_and_reestablishes_after_reset() {
    let mut session = ProjectionSession::new("session-1");
    let first = project_chat_event(
        &event(
            2,
            ChatEventPayload::AssistantDelta {
                stream_id: "turn-1".to_owned(),
                accumulated_text: "hello".to_owned(),
            },
        ),
        &mut session,
    );
    let duplicate = project_chat_event(
        &event(
            2,
            ChatEventPayload::AssistantDelta {
                stream_id: "turn-1".to_owned(),
                accumulated_text: "changed-at-same-revision".to_owned(),
            },
        ),
        &mut session,
    );
    let stale = project_chat_event(
        &event(
            1,
            ChatEventPayload::AssistantDelta {
                stream_id: "turn-1".to_owned(),
                accumulated_text: "stale".to_owned(),
            },
        ),
        &mut session,
    );
    session.reset();
    let replay = project_chat_event(
        &event(
            1,
            ChatEventPayload::AssistantDelta {
                stream_id: "turn-1".to_owned(),
                accumulated_text: "replayed".to_owned(),
            },
        ),
        &mut session,
    );

    assert_eq!(first.blocks.len(), 1);
    assert!(duplicate.blocks.is_empty());
    assert!(stale.blocks.is_empty());
    assert_eq!(replay.blocks.len(), 1);
}

#[test]
fn terminal_recovery_and_task_events_have_typed_blocks() {
    let mut session = ProjectionSession::new("session-1");
    for payload in [
        ChatEventPayload::TurnCompleted,
        ChatEventPayload::TurnInterrupted,
        ChatEventPayload::TurnFailed {
            category: "unavailable".to_owned(),
        },
        ChatEventPayload::ModelRetryScheduled,
        ChatEventPayload::ProviderClientRebuilt,
        ChatEventPayload::ModelFallbackSelected,
    ] {
        let document = project_chat_event(&event(3, payload), &mut session);
        assert_eq!(document.blocks.len(), 1);
    }
    let task = project_chat_event(
        &event(
            4,
            ChatEventPayload::TaskStateChanged {
                task_id: "task-1".to_owned(),
                from_state: "RUNNING".to_owned(),
                to_state: "COMPLETED".to_owned(),
                reason: String::new(),
            },
        ),
        &mut session,
    );
    assert!(matches!(task.blocks[0], PresentationBlock::TaskStatus(_)));
}

#[test]
fn approval_and_tool_events_preserve_semantics_without_tool_result_text() {
    let mut session = ProjectionSession::new("session-1");
    let approval = project_chat_event(
        &event(
            5,
            ChatEventPayload::Approval {
                request_id: "approval-1".to_owned(),
                state: "PENDING".to_owned(),
                summary: "run cargo test".to_owned(),
            },
        ),
        &mut session,
    );
    let tool = project_chat_event(
        &event(
            6,
            ChatEventPayload::ToolCall {
                tool_call_id: "call-1".to_owned(),
                tool_name: "shell_command".to_owned(),
                state: "COMPLETED".to_owned(),
                outcome: "ok".to_owned(),
            },
        ),
        &mut session,
    );

    assert!(matches!(approval.blocks[0], PresentationBlock::Approval(_)));
    assert!(matches!(tool.blocks[0], PresentationBlock::ToolCall(_)));
    assert!(!format!("{tool:?}").contains("output_json"));
}

#[test]
fn unknown_malformed_and_missing_fields_never_echo_raw_input() {
    let mut session = ProjectionSession::new("session-1");
    let sentinel = "ZEN_NONSECRET_PAYLOAD_SENTINEL_v0_18_0";
    for payload in [
        ChatEventPayload::Unknown {
            event_type: "FutureEvent".to_owned(),
        },
        ChatEventPayload::Malformed {
            event_type: "AssistantDelta".to_owned(),
        },
        ChatEventPayload::MissingField {
            event_type: "TaskStateChanged".to_owned(),
            field: "to_state",
        },
    ] {
        let document = project_chat_event(&event(7, payload), &mut session);
        let rendered = format!("{document:?}");
        assert!(rendered.contains(UNKNOWN_PAYLOAD_OMITTED_MARKER));
        assert!(!rendered.contains(sentinel));
        assert!(document.warnings.iter().any(|warning| matches!(
            warning,
            ProjectionWarning::UnknownEventType { .. }
                | ProjectionWarning::MalformedPayload { .. }
                | ProjectionWarning::MissingField { .. }
        )));
    }
}

#[test]
fn program_run_progress_projects_notice_with_program_elapsed_and_secret_redaction() {
    let snapshot = zen_agent_client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 11,
        event_type: "program.run.progress".to_owned(),
        payload_json: serde_json::json!({
            "run_id": "run_11",
            "program_id": "anim",
            "elapsed_ms": 1200,
            "line_redacted": "rendering frame 12/24"
        })
        .to_string(),
        recorded_at: "2026-12-14T00:00:00Z".to_owned(),
        requested_after_sequence_no: 10,
        latest_sequence_no: 11,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };
    let input = zen_agent_presentation::classify_runtime_event_for_safe_line(&snapshot)
        .expect("program.run.progress should classify cleanly");
    let mut session = ProjectionSession::new("session-1");
    let document = project_chat_event(&input, &mut session);
    assert_eq!(document.blocks.len(), 1);
    match &document.blocks[0] {
        PresentationBlock::Notice(notice) => {
            assert_eq!(notice.code, "[anim 1200ms] rendering frame 12/24");
            assert_eq!(
                notice.meta.sensitivity,
                zen_agent_presentation::Sensitivity::OperatorSafe
            );
        }
        other => panic!("expected Notice block, got: {other:?}"),
    }

    let secret = "sk-live-secret-progress-token-9999";
    let unsafe_snapshot = zen_agent_client::RuntimeEventSnapshot {
        sequence_no: 12,
        payload_json: serde_json::json!({
            "run_id": "run_12",
            "program_id": "anim",
            "elapsed_ms": 1500,
            "line_redacted": format!("token={secret} retrying\nnext-line")
        })
        .to_string(),
        ..snapshot
    };
    let unsafe_input = zen_agent_presentation::classify_runtime_event_for_safe_line(&unsafe_snapshot)
        .expect("program.run.progress with secret should still project safely");
    let unsafe_doc = project_chat_event(&unsafe_input, &mut session);
    let rendered = format!("{unsafe_doc:?}");
    assert!(!rendered.contains(secret));
    match &unsafe_doc.blocks[0] {
        PresentationBlock::Notice(notice) => {
            assert!(notice.code.starts_with("[anim 1500ms] "));
            assert!(!notice.code.contains('\n'));
            assert_eq!(
                notice.meta.sensitivity,
                zen_agent_presentation::Sensitivity::RestrictedOmitted
            );
        }
        other => panic!("expected Notice block, got: {other:?}"),
    }
    assert!(unsafe_doc
        .warnings
        .iter()
        .any(|w| matches!(w, ProjectionWarning::RestrictedOmitted { .. })));
}
