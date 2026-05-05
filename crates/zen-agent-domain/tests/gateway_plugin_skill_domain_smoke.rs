use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExtensionAccessMode, GatewayDescriptor, GatewaySessionBindingRecord, PluginDescriptor,
    SkillContextBlock, SkillDescriptor,
};

#[test]
fn gateway_plugin_skill_descriptors_freeze_service_owned_contract() {
    let gateway = GatewayDescriptor::session_prompt_ingress(
        "gateway.loopback",
        "Loopback gateway ingress through control-plane RPC.",
    );
    let plugin = PluginDescriptor::control_plane_consumer(
        "plugin.control-plane-observer",
        vec!["GetSession".to_owned(), "WatchSessionEvents".to_owned()],
    );
    let skill = SkillDescriptor::static_context(
        "skill.safe-execution",
        "Keep tool usage aligned with personal runtime policy.",
        vec![SkillContextBlock::new(
            "policy",
            "Respect approval and budget boundaries.",
        )],
    );

    assert_eq!(gateway.access_mode, ExtensionAccessMode::GatewayIngress);
    assert_eq!(plugin.access_mode, ExtensionAccessMode::ControlPlaneGrpc);
    assert_eq!(skill.access_mode, ExtensionAccessMode::PromptContext);
    assert!(!gateway.may_be_runtime_owner);
    assert!(!plugin.may_be_runtime_owner);
    assert!(!skill.may_be_runtime_owner);
}

#[test]
fn gateway_session_binding_tracks_external_thread_to_session_contract() {
    let now = OffsetDateTime::now_utc();
    let binding = GatewaySessionBindingRecord::new(
        Uuid::nil(),
        "gateway.loopback",
        "thread-1",
        "session-1",
        "default",
        now,
    );

    assert_eq!(binding.gateway_name, "gateway.loopback");
    assert_eq!(binding.external_thread_id, "thread-1");
    assert_eq!(binding.session_id, "session-1");
    assert_eq!(binding.workspace_id, "default");
}
