pub(crate) fn sanitize_prompt_text(value: &str) -> String {
    crate::memory::workflow::redaction::redact_memory_text(value)
}

pub(crate) fn sanitize_diagnostic_note(value: &str) -> String {
    sanitize_prompt_text(value)
}

pub fn sanitize_context_diagnostic_note_for_test(value: &str) -> String {
    sanitize_diagnostic_note(value)
}
