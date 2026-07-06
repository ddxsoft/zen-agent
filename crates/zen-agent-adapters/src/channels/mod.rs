mod email;
mod feishu;
mod feishu_callback;

pub use email::EmailChannelAdapter;
pub use feishu::{
    BoundedFeishuHttpClient, EnvFeishuOutboundSecretResolver, FeishuChannelAdapter,
    FeishuHttpFailure, FeishuHttpResponse, FeishuOutboundSecretResolverPort,
    FeishuOutboundTransport, ScriptedFeishuHttpClient, StaticFeishuOutboundSecretResolver,
};
pub use feishu_callback::{
    FeishuCallbackSecretResolverPort, FeishuCallbackVerifier, StaticFeishuCallbackSecretResolver,
};
