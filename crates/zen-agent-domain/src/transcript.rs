use time::OffsetDateTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptItemRole {
    User,
    Assistant,
}

impl TranscriptItemRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptItem {
    pub sequence_no: i64,
    pub role: TranscriptItemRole,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: OffsetDateTime,
}
