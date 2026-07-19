use agent_client_protocol::schema::v1::{SessionUpdate, ToolCallStatus, ToolKind};
use zen_agent_acp::{
    map::tool_calls::{
        map_projection_action, ToolFailureReason, ToolProjectionStatus,
        TOOL_FAILURE_REASON_META_KEY,
    },
    tool_projection::ProjectionAction,
};

fn mapped(action: ProjectionAction) -> SessionUpdate {
    map_projection_action(action)
        .unwrap()
        .expect("physical update")
}

#[test]
fn initial_update_uses_other_pending_and_omits_sensitive_fields() {
    let SessionUpdate::ToolCall(call) = mapped(ProjectionAction::EmitInitial {
        tool_call_id: "call-1".into(),
        title: "shell".into(),
    }) else {
        panic!("expected tool call");
    };

    assert_eq!(&*call.tool_call_id.0, "call-1");
    assert_eq!(call.title, "shell");
    assert_eq!(call.kind, ToolKind::Other);
    assert_eq!(call.status, ToolCallStatus::Pending);
    assert!(call.content.is_empty());
    assert!(call.locations.is_empty());
    assert_eq!(call.raw_input, None);
    assert_eq!(call.raw_output, None);
    assert_eq!(call.meta, None);
}

#[test]
fn nonterminal_status_updates_only_set_status() {
    for (status, expected) in [
        (ToolProjectionStatus::Pending, ToolCallStatus::Pending),
        (ToolProjectionStatus::InProgress, ToolCallStatus::InProgress),
    ] {
        let SessionUpdate::ToolCallUpdate(update) = mapped(ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status,
            failure_reason: None,
            output_summary: None,
        }) else {
            panic!("expected tool call update");
        };

        assert_eq!(&*update.tool_call_id.0, "call-1");
        assert_eq!(update.fields.status, Some(expected));
        assert_eq!(update.fields.kind, None);
        assert_eq!(update.fields.title, None);
        assert_eq!(update.fields.content, None);
        assert_eq!(update.fields.locations, None);
        assert_eq!(update.fields.raw_input, None);
        assert_eq!(update.fields.raw_output, None);
        assert_eq!(update.meta, None);
    }
}

#[test]
fn completed_update_has_one_text_content_and_no_failure_meta() {
    let value = serde_json::to_value(mapped(ProjectionAction::EmitStatus {
        tool_call_id: "call-1".into(),
        status: ToolProjectionStatus::Completed,
        failure_reason: None,
        output_summary: Some("done".into()),
    }))
    .unwrap();

    assert_eq!(value["sessionUpdate"], "tool_call_update");
    assert_eq!(value["toolCallId"], "call-1");
    assert_eq!(value["status"], "completed");
    assert_eq!(value["content"].as_array().unwrap().len(), 1);
    assert_eq!(value["content"][0]["type"], "content");
    assert_eq!(value["content"][0]["content"]["type"], "text");
    assert_eq!(value["content"][0]["content"]["text"], "done");
    assert!(value.get("_meta").is_none());
    assert!(value.get("title").is_none());
    assert!(value.get("kind").is_none());
    assert!(value.get("locations").is_none());
    assert!(value.get("rawInput").is_none());
    assert!(value.get("rawOutput").is_none());
}

#[test]
fn failed_updates_use_the_fixed_failure_reason_metadata() {
    for (reason, expected) in [
        (ToolFailureReason::Denied, "denied"),
        (ToolFailureReason::Failed, "failed"),
        (ToolFailureReason::Cancelled, "cancelled"),
        (ToolFailureReason::UnknownOutcome, "unknown_outcome"),
    ] {
        let value = serde_json::to_value(mapped(ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(reason),
            output_summary: Some("safe summary".into()),
        }))
        .unwrap();

        assert_eq!(value["sessionUpdate"], "tool_call_update");
        assert_eq!(value["status"], "failed");
        assert_eq!(value["content"].as_array().unwrap().len(), 1);
        assert_eq!(value["content"][0]["content"]["text"], "safe summary");
        let meta = value["_meta"].as_object().unwrap();
        assert_eq!(meta.len(), 1);
        assert_eq!(meta[TOOL_FAILURE_REASON_META_KEY], expected);
    }
}

#[test]
fn official_wire_discriminators_and_default_omissions_are_stable() {
    let value = serde_json::to_value(mapped(ProjectionAction::EmitInitial {
        tool_call_id: "call-1".into(),
        title: "shell".into(),
    }))
    .unwrap();

    assert_eq!(value["sessionUpdate"], "tool_call");
    assert_eq!(value["toolCallId"], "call-1");
    assert_eq!(value["title"], "shell");
    assert!(value.get("kind").is_none());
    assert!(value.get("status").is_none());
    assert!(value.get("content").is_none());
    assert!(value.get("locations").is_none());
    assert!(value.get("rawInput").is_none());
    assert!(value.get("rawOutput").is_none());
    assert!(value.get("_meta").is_none());
}

#[test]
fn duplicate_action_produces_no_update() {
    assert_eq!(
        map_projection_action(ProjectionAction::IgnoreDuplicate).unwrap(),
        None
    );
}

#[test]
fn inconsistent_status_shapes_fail_closed() {
    let invalid = [
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Pending,
            failure_reason: Some(ToolFailureReason::Failed),
            output_summary: None,
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Pending,
            failure_reason: None,
            output_summary: Some("unexpected".into()),
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::InProgress,
            failure_reason: Some(ToolFailureReason::Failed),
            output_summary: None,
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::InProgress,
            failure_reason: None,
            output_summary: Some("unexpected".into()),
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Completed,
            failure_reason: None,
            output_summary: None,
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Completed,
            failure_reason: Some(ToolFailureReason::Failed),
            output_summary: Some("done".into()),
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(ToolFailureReason::Failed),
            output_summary: None,
        },
        ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Failed,
            failure_reason: None,
            output_summary: Some("failed".into()),
        },
    ];

    for action in invalid {
        assert_eq!(
            map_projection_action(action).unwrap_err().public_code(),
            "acp.tool_projection.invalid_transition"
        );
    }
}
