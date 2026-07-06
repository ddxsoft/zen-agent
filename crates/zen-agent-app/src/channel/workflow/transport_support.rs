use anyhow::{anyhow, Result};
use zen_agent_adapters::{EmailChannelAdapter, FeishuChannelAdapter};
use zen_agent_domain::ChannelKind;
use zen_agent_ports::{ChannelAdapterPort, ChannelTransportPort};

#[allow(dead_code)]
pub(crate) fn build_channel_adapter(
    adapter_id: &str,
    kind: &ChannelKind,
) -> Box<dyn ChannelAdapterPort + Send + Sync> {
    match kind {
        ChannelKind::Feishu => Box::new(FeishuChannelAdapter::new(adapter_id)),
        ChannelKind::Email => Box::new(EmailChannelAdapter::new(adapter_id)),
    }
}

pub(crate) fn build_channel_transport(
    adapter_id: &str,
    kind: &ChannelKind,
) -> Result<Box<dyn ChannelTransportPort + Send + Sync>> {
    match kind {
        ChannelKind::Email => Ok(Box::new(EmailChannelAdapter::new(adapter_id))),
        ChannelKind::Feishu => Err(anyhow!(
            "transport pilot not enabled for channel: {adapter_id}"
        )),
    }
}
