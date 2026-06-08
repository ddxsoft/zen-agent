use std::sync::Arc;

use zen_agent_ports::{ChannelStorePort, GatewayBindingStorePort};

#[derive(Clone)]
pub(crate) struct ChannelServiceDeps {
    pub gateway_bindings: Arc<dyn GatewayBindingStorePort>,
    pub channels: Arc<dyn ChannelStorePort>,
}

#[derive(Clone)]
pub(crate) struct ChannelService {
    deps: ChannelServiceDeps,
}

impl ChannelService {
    pub(crate) fn new(deps: ChannelServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "channel"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (&self.deps.gateway_bindings, &self.deps.channels);
        2
    }
}
