use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::SessionId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionContextProjectionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContextProjectionRecord {
    pub projection_id: SessionContextProjectionId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub through_sequence_no: i64,
    pub compressed_transcript: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl SessionContextProjectionRecord {
    pub fn validate(&self) -> Result<()> {
        if self.through_sequence_no < 1 {
            return Err(anyhow!(
                "session context projection through_sequence_no must be >= 1"
            ));
        }

        Ok(())
    }
}
