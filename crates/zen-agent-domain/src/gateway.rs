use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GatewayBindingId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewaySessionBindingRecord {
    pub binding_id: GatewayBindingId,
    pub gateway_name: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub workspace_id: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl GatewaySessionBindingRecord {
    pub fn new(
        binding_id: Uuid,
        gateway_name: impl Into<String>,
        external_thread_id: impl Into<String>,
        session_id: impl Into<String>,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            binding_id: GatewayBindingId(binding_id),
            gateway_name: gateway_name.into(),
            external_thread_id: external_thread_id.into(),
            session_id: session_id.into(),
            workspace_id: workspace_id.into(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn test_binding(
        gateway_name: impl Into<String>,
        external_thread_id: impl Into<String>,
        session_id: impl Into<String>,
    ) -> Self {
        Self::new(
            Uuid::new_v4(),
            gateway_name,
            external_thread_id,
            session_id,
            "default",
            OffsetDateTime::now_utc(),
        )
    }
}
