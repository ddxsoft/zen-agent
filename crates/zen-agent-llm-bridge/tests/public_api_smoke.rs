#[test]
fn bridge_public_api_exports_expected_modules() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<zen_agent_llm_bridge::TaiyiChatModel>();
}

use std::sync::Arc;

use async_trait::async_trait;
use taiyi_llm_core::{LlmDriver, LlmError, LlmRequest, LlmResponse};
use zen_agent_llm_bridge::model::{TaiyiChatModel, TaiyiChatModelMetadata};
use zen_agent_ports::ChatModelPort;

#[derive(Debug)]
struct MetadataOnlyDriver;

#[async_trait]
impl LlmDriver for MetadataOnlyDriver {
    async fn complete(&self, _req: LlmRequest) -> Result<LlmResponse, LlmError> {
        Err(LlmError::unsupported(
            "metadata test does not call complete",
        ))
    }
}

#[test]
fn taiyi_chat_model_can_advertise_validated_streaming_support() {
    let metadata =
        TaiyiChatModelMetadata::new("openai-compatible", "gpt-4o-mini").with_streaming(true, None);
    let model = TaiyiChatModel::from_driver(Arc::new(MetadataOnlyDriver), metadata);

    let capability = model.capability_metadata();
    assert!(model.supports_streaming());
    assert_eq!(capability.streaming_state, "supported");
    assert_eq!(capability.streaming_unsupported_reason, None);
}
