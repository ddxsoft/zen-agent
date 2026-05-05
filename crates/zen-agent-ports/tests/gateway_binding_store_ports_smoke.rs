use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::GatewaySessionBindingRecord;
use zen_agent_ports::GatewayBindingStorePort;

#[tokio::test]
async fn gateway_binding_store_round_trips_binding_by_gateway_and_thread() -> Result<()> {
    let store = FakeGatewayBindingStore::default();
    let binding =
        GatewaySessionBindingRecord::test_binding("gateway.loopback", "thread-1", "session-1");

    store.upsert_binding(binding).await?;
    let fetched = store
        .get_binding("gateway.loopback", "thread-1")
        .await?
        .expect("binding should exist");

    assert_eq!(fetched.session_id, "session-1");
    Ok(())
}

#[derive(Default, Clone)]
struct FakeGatewayBindingStore {
    bindings: Arc<Mutex<Vec<GatewaySessionBindingRecord>>>,
}

#[async_trait]
impl GatewayBindingStorePort for FakeGatewayBindingStore {
    async fn get_binding(
        &self,
        gateway_name: &str,
        external_thread_id: &str,
    ) -> Result<Option<GatewaySessionBindingRecord>> {
        Ok(self
            .bindings
            .lock()
            .expect("bindings")
            .iter()
            .find(|binding| {
                binding.gateway_name == gateway_name
                    && binding.external_thread_id == external_thread_id
            })
            .cloned())
    }

    async fn upsert_binding(
        &self,
        binding: GatewaySessionBindingRecord,
    ) -> Result<GatewaySessionBindingRecord> {
        let mut bindings = self.bindings.lock().expect("bindings");
        if let Some(existing) = bindings.iter_mut().find(|existing| {
            existing.gateway_name == binding.gateway_name
                && existing.external_thread_id == binding.external_thread_id
        }) {
            *existing = binding.clone();
        } else {
            bindings.push(binding.clone());
        }
        Ok(binding)
    }
}
