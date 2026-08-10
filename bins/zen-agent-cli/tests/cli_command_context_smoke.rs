use zen_agent_cli::dispatch::{ColorMode, CommandContext, OutputMode};

#[tokio::test]
async fn m1_command_context_uses_typed_defaults_without_a_live_service() {
    let context = CommandContext::from_endpoint("http://127.0.0.1:1")
        .expect("context construction must be lazy");
    assert_eq!(context.client.endpoint(), "http://127.0.0.1:1");
    assert_eq!(context.output, OutputMode::Human);
    assert_eq!(context.color, ColorMode::Auto);
    assert!(!context.cancellation.is_cancelled());
}

#[test]
fn output_and_color_types_freeze_the_m2_variant_surface() {
    let output_modes = [
        OutputMode::Human,
        OutputMode::Plain,
        OutputMode::Json,
        OutputMode::Jsonl,
        OutputMode::Quiet,
    ];
    let color_modes = [ColorMode::Auto, ColorMode::Always, ColorMode::Never];
    assert_eq!(output_modes.len(), 5);
    assert_eq!(color_modes.len(), 3);
}
