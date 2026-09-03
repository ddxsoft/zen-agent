use std::time::Duration;

use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, SemanticRenderOutput, SemanticRouteIdentity};
use zen_agent_ports::{
    ModelAttemptContext, ModelRouteDescriptor, SemanticRenderPortOutcome, SemanticRenderPortResult,
    SemanticRendererPort,
};

struct Stub;

#[async_trait]
impl SemanticRendererPort for Stub {
    fn route(&self) -> ModelRouteDescriptor {
        ModelRouteDescriptor {
            route_id: "primary".into(),
            provider: "provider".into(),
            model: "model".into(),
            supports_tools: false,
            supports_streaming: false,
            max_context_units: Some(4096),
            request_timeout: Duration::from_secs(3),
            stream_idle_timeout: Duration::from_secs(3),
        }
    }

    async fn render(
        &self,
        _request: ChatCompletionRequest,
        _expected_route: &SemanticRouteIdentity,
        _attempt: &ModelAttemptContext,
    ) -> anyhow::Result<SemanticRenderPortResult> {
        Ok(SemanticRenderPortResult {
            outcome: SemanticRenderPortOutcome::Output(SemanticRenderOutput {
                schema_revision: 1,
                summary: "safe".into(),
            }),
            usage: None,
            latency_micros: 1,
        })
    }
}

#[test]
fn semantic_renderer_surface_is_narrow_and_authority_free() {
    fn assert_port<T: SemanticRendererPort>() {}
    assert_port::<Stub>();
    let source = include_str!("../src/semantic_renderer.rs");
    for forbidden in [
        "ContextProjectionStore",
        "FrontierCommit",
        "checkpoint",
        "compare_and_advance",
    ] {
        assert!(
            !source.contains(forbidden),
            "renderer port gained {forbidden} authority"
        );
    }
}
