use time::OffsetDateTime;
use zen_agent_domain::{TranscriptItem, TranscriptItemRole};

#[test]
fn transcript_item_role_exposes_wire_strings() {
    assert_eq!(TranscriptItemRole::User.as_str(), "user");
    assert_eq!(TranscriptItemRole::Assistant.as_str(), "assistant");
    assert_eq!(TranscriptItemRole::Tool.as_str(), "tool");
}

#[test]
fn transcript_item_holds_projected_message_fields() {
    let item = TranscriptItem {
        sequence_no: 2,
        role: TranscriptItemRole::User,
        text: "hello world".to_owned(),
        source_event_type: "UserPromptSubmitted".to_owned(),
        recorded_at: OffsetDateTime::UNIX_EPOCH,
    };

    assert_eq!(item.sequence_no, 2);
    assert_eq!(item.role.as_str(), "user");
    assert_eq!(item.text, "hello world");
    assert_eq!(item.source_event_type, "UserPromptSubmitted");
    assert_eq!(item.recorded_at, OffsetDateTime::UNIX_EPOCH);
}
