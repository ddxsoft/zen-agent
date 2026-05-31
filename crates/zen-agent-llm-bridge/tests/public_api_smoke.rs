#[test]
fn bridge_public_api_exports_expected_modules() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<zen_agent_llm_bridge::TaiyiChatModel>();
}
