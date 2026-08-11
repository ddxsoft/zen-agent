use zen_agent_client::RuntimeToolCompletionSnapshot;
use zen_agent_presentation::{
    project_runtime_tool_completion, PresentationBlock, ProjectionSession, ProjectionWarning,
    Sensitivity, TOOL_RESULT_MAX_BYTES,
};

fn completion(output_text: String) -> RuntimeToolCompletionSnapshot {
    RuntimeToolCompletionSnapshot {
        tool_call_id: "tool-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.fs.read".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_text,
    }
}

#[test]
fn tool_result_projection_is_utf8_safe_bounded_and_reports_original_bytes() {
    for size in [
        TOOL_RESULT_MAX_BYTES - 1,
        TOOL_RESULT_MAX_BYTES,
        TOOL_RESULT_MAX_BYTES + 1,
    ] {
        let source = "界".repeat(size / "界".len()) + &"x".repeat(size % "界".len());
        assert_eq!(source.len(), size);
        let mut session = ProjectionSession::new(format!("m3-bound-{size}"));
        let document = project_runtime_tool_completion(&completion(source), &mut session);
        let PresentationBlock::ToolResult(block) = &document.blocks[0] else {
            panic!("expected ToolResultBlock");
        };

        assert!(block.text.len() <= TOOL_RESULT_MAX_BYTES);
        assert!(std::str::from_utf8(block.text.as_bytes()).is_ok());
        assert_eq!(block.original_bytes, size);
        assert_eq!(block.truncated, size > TOOL_RESULT_MAX_BYTES);
        assert_eq!(
            document.warnings.iter().any(|warning| matches!(
                warning,
                ProjectionWarning::Truncated {
                    block_kind: "tool_result",
                    original_bytes
                } if *original_bytes == size
            )),
            size > TOOL_RESULT_MAX_BYTES
        );
    }
}

#[test]
fn tool_result_projection_redacts_secret_and_control_payloads_before_rendering() {
    let raw = concat!(
        "M3_RAW_TOOL_SECRET api_key=M3_API_SECRET ",
        "Bearer M3_BEARER_SECRET \u{001b}[31m\u{0000}"
    );
    let mut session = ProjectionSession::new("m3-restricted");
    let document = project_runtime_tool_completion(&completion(raw.to_owned()), &mut session);
    let debug = format!("{document:?}");

    for forbidden in [
        "M3_RAW_TOOL_SECRET",
        "M3_API_SECRET",
        "M3_BEARER_SECRET",
        "\u{001b}",
        "\u{0000}",
    ] {
        assert!(!debug.contains(forbidden), "leaked {forbidden:?}");
    }
    let PresentationBlock::ToolResult(block) = &document.blocks[0] else {
        panic!("expected ToolResultBlock");
    };
    assert_eq!(block.meta.sensitivity, Sensitivity::RestrictedOmitted);
    assert!(document.warnings.iter().any(|warning| matches!(
        warning,
        ProjectionWarning::RestrictedOmitted {
            block_kind: "tool_result"
        }
    )));
}

#[test]
fn completed_tool_projection_ignores_identity_fields_for_visible_result_text() {
    let snapshot = RuntimeToolCompletionSnapshot {
        tool_call_id: "tool-secret-id".to_owned(),
        task_id: "task-secret-id".to_owned(),
        tool_name: "native.fs.read".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_text: "allowlisted result".to_owned(),
    };
    let mut session = ProjectionSession::new("m3-visible-result");
    let document = project_runtime_tool_completion(&snapshot, &mut session);
    let PresentationBlock::ToolResult(block) = &document.blocks[0] else {
        panic!("expected ToolResultBlock");
    };

    assert_eq!(block.text, "allowlisted result");
    assert!(!block.text.contains("tool-secret-id"));
    assert!(!block.text.contains("task-secret-id"));
}
