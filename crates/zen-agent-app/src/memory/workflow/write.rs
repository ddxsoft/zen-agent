use zen_agent_domain::MemoryRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoryWriteAdmission {
    pub record: MemoryRecord,
    pub sanitization_state: String,
    pub redacted: bool,
    pub redaction_marker: String,
}

pub(crate) fn admit_memory_record_write(mut record: MemoryRecord) -> MemoryWriteAdmission {
    let title = sanitize_memory_write_text(&record.title);
    let content = sanitize_memory_write_text(&record.content);
    let redacted = title != record.title || content != record.content;
    record.title = title;
    record.content = content;

    MemoryWriteAdmission {
        record,
        sanitization_state: if redacted { "redacted" } else { "clean" }.to_owned(),
        redacted,
        redaction_marker: if redacted {
            "memory_write:redacted:v1".to_owned()
        } else {
            "memory_write:clean:v1".to_owned()
        },
    }
}

pub(crate) fn sanitize_memory_write_text(value: &str) -> String {
    crate::session::workflow::prompt_sanitization::sanitize_prompt_text(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;
    use zen_agent_domain::{MemoryRecord, MemoryScope};

    #[test]
    fn admit_memory_write_redacts_secret_like_values_without_changing_identity_or_scope() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let record = MemoryRecord::new_user(
            "api_key=raw-title".to_owned(),
            "Use token=raw-token sk-live-m3-secret secret=raw-secret".to_owned(),
            now,
        );
        let original_id = record.memory_id.clone();

        let admitted = admit_memory_record_write(record);

        assert_eq!(admitted.record.memory_id, original_id);
        assert_eq!(admitted.record.scope, MemoryScope::User);
        assert!(admitted.record.title.contains("api_key=[REDACTED]"));
        assert!(admitted.record.content.contains("token=[REDACTED]"));
        assert!(admitted.record.content.contains("[REDACTED]"));
        assert!(!admitted.record.content.contains("sk-live-m3-secret"));
        assert_eq!(admitted.sanitization_state, "redacted");
        assert!(admitted.redacted);
    }

    #[test]
    fn sanitize_memory_write_text_keeps_plain_text_unchanged() {
        let sanitized = sanitize_memory_write_text("Prefer concise implementation plans.");
        assert_eq!(sanitized, "Prefer concise implementation plans.");
    }
}
