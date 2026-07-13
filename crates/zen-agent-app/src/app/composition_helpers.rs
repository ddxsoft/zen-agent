use super::{MemoryFailureCategory, SessionPromptContext, TaskLifecycleState};

pub(crate) fn nonnegative_sequence_no(sequence_no: i64) -> Option<u64> {
    u64::try_from(sequence_no).ok()
}

pub(crate) fn build_recovery_note(
    prompt_context: &SessionPromptContext,
    memory_recall_state: &str,
    memory_recall_count: usize,
    memory_recall_note: &str,
    memory_recall_error: Option<MemoryFailureCategory>,
) -> String {
    let mut note = match prompt_context.through_sequence_no {
        Some(through_sequence_no) => format!(
            "projection={} through={} memory_recall={}",
            prompt_context.projection_source, through_sequence_no, memory_recall_state
        ),
        None => format!(
            "projection={} memory_recall={}",
            prompt_context.projection_source, memory_recall_state
        ),
    };
    if let Some(layer) = prompt_context.checkpoint_layer.as_deref() {
        note.push_str(" checkpoint=");
        note.push_str(layer);
        if let Some((first, last)) = prompt_context.checkpoint_source_range {
            note.push_str(" source_range=");
            note.push_str(&first.to_string());
            note.push_str("..");
            note.push_str(&last.to_string());
        }
    }
    note.push_str(" memory_recall_count=");
    note.push_str(&memory_recall_count.to_string());
    note.push_str(" memory_recall_note=");
    note.push_str(memory_recall_note);
    if let Some(error_category) = memory_recall_error {
        note.push_str(" memory_recall_error=");
        note.push_str(error_category.as_str());
    }
    note
}

pub(crate) fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}
