mod anthropic_compatible_chat_model;
mod openai_compatible_chat_model;
mod stub_chat_model;

pub use anthropic_compatible_chat_model::AnthropicCompatibleChatModel;
pub use openai_compatible_chat_model::OpenAiCompatibleChatModel;
pub use stub_chat_model::StubChatModel;

fn http_client(timeout: std::time::Duration) -> anyhow::Result<reqwest::Client> {
    use anyhow::Context;

    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .context("failed to build reqwest client")
}
