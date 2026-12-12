//! Feature-gated access to the real transport for loopback protocol tests.
use super::{transport::Transport, ValidatedWebConfig};
use anyhow::Result;
use serde_json::Value;
use std::sync::{atomic::Ordering, Arc};
use time::OffsetDateTime;
use zen_agent_ports::CredentialPoolPort;

pub struct TavilyTransportProbe {
    inner: Transport,
}
impl TavilyTransportProbe {
    pub fn new(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        endpoint: &str,
    ) -> Result<Self> {
        Ok(Self {
            inner: Transport::for_fixture(config, credentials, endpoint)?,
        })
    }
    pub async fn post(&self, path: &str, body: Value, deadline: OffsetDateTime) -> Result<Value> {
        self.inner.post_bounded(path, body, deadline, None).await
    }
    pub fn retained_response_bytes(&self) -> usize {
        self.inner.retained.load(Ordering::SeqCst)
    }
}
