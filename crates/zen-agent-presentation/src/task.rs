use zen_agent_client::snapshots::TaskSnapshot;

use crate::{
    block_id_from_parts, redact_operator_text, semantic_digest_of_redacted_fields, BlockMeta,
    CollapsePosture, PresentationBlock, PresentationDocument, PresentationField,
    ProjectionSession, ProjectionWarning, Sensitivity, TaskStatusBlock,
    PRESENTATION_SCHEMA_VERSION,
};

pub fn project_tasks(
    snapshots: &[TaskSnapshot],
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut warnings = Vec::new();
    let blocks = snapshots
        .iter()
        .enumerate()
        .map(|(index, snapshot)| {
            let (input_text, restricted) = redact_operator_text(&snapshot.input_text);
            if restricted {
                warnings.push(ProjectionWarning::RestrictedOmitted {
                    block_kind: "task",
                });
            }
            let fields = vec![
                field("session_id", &snapshot.session_id),
                field("workspace_id", &snapshot.workspace_id),
                field("input_text", input_text),
                field("task_event_count", snapshot.task_event_count.to_string()),
                field("last_event_type", &snapshot.last_event_type),
                field(
                    "latest_approval_request_id",
                    &snapshot.latest_approval_request_id,
                ),
                field(
                    "latest_approval_request_state",
                    &snapshot.latest_approval_request_state,
                ),
                field(
                    "latest_background_job_id",
                    &snapshot.latest_background_job_id,
                ),
                field(
                    "latest_background_job_state",
                    &snapshot.latest_background_job_state,
                ),
            ];
            let index_text = index.to_string();
            let identity = if snapshot.task_id.trim().is_empty() {
                warnings.push(ProjectionWarning::MissingField {
                    block_kind: "task",
                    field: "task_id",
                });
                index_text.as_str()
            } else {
                snapshot.task_id.as_str()
            };
            let block_id = block_id_from_parts(&["task", identity]);
            let mut digest_fields = vec![snapshot.task_id.as_str(), snapshot.lifecycle_state.as_str()];
            for field in &fields {
                digest_fields.push(field.key);
                digest_fields.push(field.value.as_str());
            }
            let digest = semantic_digest_of_redacted_fields(&digest_fields);
            let update = session.observe_snapshot_block(&block_id, &digest);
            PresentationBlock::TaskStatus(TaskStatusBlock {
                meta: BlockMeta {
                    id: update.block_id,
                    revision: update.revision,
                    stream_key: None,
                    sequence_no: None,
                    occurred_at: None,
                    sensitivity: if restricted {
                        Sensitivity::RestrictedOmitted
                    } else {
                        Sensitivity::OperatorSafe
                    },
                    collapse: CollapsePosture::Expanded,
                },
                task_id: snapshot.task_id.clone(),
                state: snapshot.lifecycle_state.clone(),
                fields,
            })
        })
        .collect();

    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks,
        warnings,
    }
}

fn field(key: &'static str, value: impl Into<String>) -> PresentationField {
    PresentationField {
        key,
        value: value.into(),
    }
}
