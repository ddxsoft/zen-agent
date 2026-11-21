#[tokio::test]
async fn runtime_architecture_registers_all_v0825_services() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_zen_agent_app().await?;

    assert_eq!(
        service.runtime_service_names_for_test(),
        vec![
            "session",
            "session_skill_state",
            "turn",
            "task",
            "tool",
            "prompt_execution",
            "memory",
            "knowledge",
            "prompt_context",
            "learning",
            "channel",
            "stewardship",
            "autonomy",
            "extensions",
            "readiness",
            "diagnostics",
        ]
    );
    Ok(())
}

#[test]
fn v0134_skill_effectiveness_application_boundary_is_narrow_and_privacy_safe() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let learning = fs::read_to_string(root.join("learning/skill_effectiveness.rs")).unwrap();
    let extensions = fs::read_to_string(root.join("app/services/extensions.rs")).unwrap();
    let service = fs::read_to_string(root.join("app/services/learning.rs")).unwrap();
    let composition = app_source("app/composition.rs");

    assert!(learning.contains("SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY: usize = 128"));
    assert_eq!(
        learning
            .matches("pub enum ExplicitSkillFeedbackChoice")
            .count(),
        1
    );
    for forbidden in [
        "prompt",
        "transcript",
        "assistant response",
        "tool input",
        "tool output",
        "free-text",
        "serde_json::Value",
        "record_signal",
        "ingest_event",
    ] {
        assert!(
            !learning.contains(forbidden),
            "M3 learning retains forbidden field: {forbidden}"
        );
    }
    assert!(extensions.contains("record_recommendation"));
    assert!(service.contains("record_selection"));
    assert!(composition.contains("record_attachment_decision"));
    assert!(!composition.contains("record_signal"));
}

#[test]
fn v0134_terminal_attribution_is_single_skill_and_automatic_hooks_are_best_effort() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let learning = fs::read_to_string(root.join("learning/skill_effectiveness.rs")).unwrap();
    let service = fs::read_to_string(root.join("app/services/learning.rs")).unwrap();
    let extensions = fs::read_to_string(root.join("app/services/extensions.rs")).unwrap();

    assert!(learning.contains("attribute_skill_terminal_outcome"));
    assert!(learning.contains("AmbiguousMultipleSkills"));
    assert!(service.contains("RuntimeEventKind::SkillContextAttached"));
    assert!(service.contains("record_terminal_outcome"));
    for owner in [
        "record_recommendation",
        "record_selection",
        "record_terminal_outcome",
    ] {
        assert!(extensions.contains(owner) || service.contains(owner));
    }
    assert!(!extensions.contains("adjust_recommendation"));
}

#[tokio::test]
async fn runtime_coordinator_registers_migrated_session_commands() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_zen_agent_app().await?;
    let snapshot = service.runtime_architecture_snapshot_for_test();

    assert!(snapshot.coordinator_initialized);
    assert_eq!(snapshot.business_command_count, 9);
    Ok(())
}

#[test]
fn new_runtime_services_do_not_depend_on_legacy_runtime_or_full_container() {
    let service_files = [
        "app/services/session.rs",
        "app/services/turn.rs",
        "app/services/task.rs",
        "app/services/tool.rs",
        "app/services/approved_tool_continuation.rs",
        "app/services/model_assistant_completion.rs",
        "app/services/model_call_start.rs",
        "app/services/model_chat_request.rs",
        "app/services/model_completion_retry.rs",
        "app/services/model_loop_context.rs",
        "app/services/model_loop_control.rs",
        "app/services/model_tool_call.rs",
        "app/services/model_turn_loop.rs",
        "app/services/memory.rs",
        "app/services/prompt_context.rs",
        "app/services/learning.rs",
        "app/services/channel.rs",
        "app/services/stewardship.rs",
        "app/services/autonomy.rs",
        "app/services/extensions.rs",
        "app/services/readiness.rs",
        "app/services/diagnostics.rs",
    ];

    for file in service_files {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not depend on compatibility runtime"
        );
        assert!(
            !source.contains("RuntimeDependencyHandles"),
            "{file} must receive only minimal deps"
        );
        assert!(
            !source.contains("RuntimeCoordinator"),
            "{file} must not depend on coordinator"
        );
        assert!(
            !source.contains("RuntimeServices"),
            "{file} must not depend on full service graph"
        );
    }
}

#[test]
fn coordinator_does_not_import_external_store_ports() {
    let source = app_source("app/coordinator.rs");
    assert!(!source.contains("zen_agent_ports"));
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("_store"));
}

#[test]
fn coordinator_does_not_import_store_ports() {
    let source = app_source("app/coordinator.rs");
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("zen_agent_ports"));
}

#[test]
fn session_runtime_m3_domain_bodies_are_forwarders() {
    if legacy_facade_deleted() {
        let source = runtime_impl_source();
        for forbidden in [
            "memory_store.",
            "learning_intent_store.",
            "gateway_binding_store.",
            "channel_store.",
            "stewardship_store.",
            "autonomy_store.",
            "skill_package_state_store.",
            "mcp_operator_store.",
            "remote_registry_evidence_store.",
            "remote_registry_review_store.",
        ] {
            assert!(
                !source.contains(forbidden),
                "bounded runtime services must forward through owner boundaries; found direct store access: {forbidden}"
            );
        }
        return;
    }
    let source = runtime_impl_source();
    let impl_marker = "impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>\r\n    SessionRuntimeAppService";
    let mut impl_sections = source.split(impl_marker).collect::<Vec<_>>();
    if impl_sections.len() < 3 {
        impl_sections = source
            .split(
                "impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>\n    SessionRuntimeAppService",
            )
            .collect::<Vec<_>>();
    }
    let runtime_bodies = impl_sections
        .get(2..)
        .filter(|sections| !sections.is_empty())
        .map(|sections| sections.join(impl_marker))
        .or_else(|| {
            source
                .split("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ExtensionsRuntimeFacade")
                .nth(1)
                .map(str::to_owned)
        })
        .expect("SessionRuntimeAppService public method impl bodies");
    let runtime_bodies = runtime_bodies.as_str();

    for forbidden in [
        "memory_store.",
        "learning_intent_store.",
        "gateway_binding_store.",
        "channel_store.",
        "stewardship_store.",
        "autonomy_store.",
        "skill_package_state_store.",
        "mcp_operator_store.",
        "remote_registry_evidence_store.",
        "remote_registry_review_store.",
    ] {
        assert!(
            !runtime_bodies.contains(forbidden),
            "session_runtime.rs M3 public/helper bodies must forward through bounded services or coordinator; found direct store access: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_is_small_compatibility_facade_after_m4() {
    if legacy_facade_deleted() {
        assert!(legacy_facade_deleted());
        return;
    }
    let source = app_source("session_runtime.rs");
    let line_count = source.lines().count();

    assert!(
        line_count <= 500,
        "session_runtime.rs should be a small M4 compatibility facade with <= 500 lines, found {line_count}"
    );
    assert!(
        source.contains("pub struct SessionRuntimeAppService"),
        "compatibility facade should keep SessionRuntimeAppService as the public entrypoint"
    );
    assert!(
        source.contains("RuntimeArchitecture"),
        "compatibility facade should delegate through RuntimeArchitecture"
    );
}

#[test]
fn session_runtime_contains_no_business_implementation_after_m4() {
    if legacy_facade_deleted() {
        return;
    }
    let source = app_source("session_runtime.rs");
    let forbidden_tokens = [
        "append_event(",
        "append_runtime_event(",
        "RuntimeEventRecord {",
        "TaskEventRecord {",
        "ChatCompletionRequest",
        "execute_model",
        "execute_prepared_submit_for_session",
        "execute_model_turn_loop",
        "execute_model_completion_with_reactive_retry",
        "build_prompt_context_snapshot_from_parts",
        "build_prompt_context_snapshot",
        "apply_optional_llm_compaction_to_prompt_context",
        "record_submit_evidence",
        "record_submit_skill_context",
        "build_experience_record_from_terminal_task",
        "derive_profile_fact_update",
        "derive_skill_candidate_update",
        "serde_json::json!",
        "PromptExecutionWorkflow::",
        ".create_memory(",
        ".create_task(",
        ".upsert_",
        ".record_",
        ".list_session_events(",
        "execute_model_requested_tool_call",
    ];

    for token in forbidden_tokens {
        assert!(
            !source.contains(token),
            "session_runtime.rs M4 compatibility facade still contains business implementation token: {token}"
        );
    }
}

#[test]
fn session_runtime_domain_impls_staging_file_removed_after_slice_4_4f() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/session_runtime_domain_impls.rs");
    assert!(
        !path.exists(),
        "session_runtime_domain_impls.rs must be removed after Slice 4.4f"
    );
}

#[test]
fn m4_has_no_session_runtime_staging_impl_files_after_closure() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "session_runtime_support.rs",
        "session_runtime_delegates.rs",
        "session_runtime_adapter_impls.rs",
        "session_runtime_helpers.rs",
        "session_runtime_hot_path.rs",
    ] {
        assert!(
            !root.join(file).exists(),
            "{file} is a temporary M4 staging file; move its code to true owner modules before closure"
        );
    }
}

#[test]
fn m4_compat_layer_contains_no_business_implementation_after_closure() {
    if legacy_facade_deleted() {
        return;
    }
    let source = app_source("session_runtime.rs");
    let forbidden_tokens = [
        "append_event(",
        "append_runtime_event(",
        "RuntimeEventRecord {",
        "TaskEventRecord {",
        "ChatCompletionRequest",
        "execute_model",
        "execute_prepared_submit_for_session",
        "execute_model_turn_loop",
        "execute_model_completion_with_reactive_retry",
        "build_prompt_context_snapshot_from_parts",
        "build_prompt_context_snapshot",
        "apply_optional_llm_compaction_to_prompt_context",
        "record_submit_evidence",
        "record_submit_skill_context",
        "build_experience_record_from_terminal_task",
        "derive_profile_fact_update",
        "derive_skill_candidate_update",
        "serde_json::json!",
        "PromptExecutionWorkflow::",
        ".create_memory(",
        ".create_task(",
        ".upsert_",
        ".record_",
        ".list_session_events(",
        "execute_model_requested_tool_call",
    ];

    assert!(
        !source.contains("include!(\"session_runtime_"),
        "post-closure compatibility facade must use real modules, not staging include files"
    );

    for token in forbidden_tokens {
        assert!(
            !source.contains(token),
            "session_runtime.rs post-closure compatibility facade still contains business implementation token: {token}"
        );
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let allowed_facade_impls = [
        "session_runtime.rs",
        "session_runtime_facade_accessors.rs",
        "session_runtime_facade_delegates.rs",
        "session_runtime_facade_support.rs",
    ];
    for entry in fs::read_dir(&root).expect("src should be readable") {
        let path = entry.expect("src entry should be readable").path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
            continue;
        }

        let source = fs::read_to_string(&path).expect("src source should be readable");
        if !source.contains("SessionRuntimeAppService") {
            continue;
        }

        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("src file should have utf-8 name");
        if file_name == "lib.rs" {
            assert!(
                !source.contains("impl SessionRuntimeAppService"),
                "lib.rs may construct/re-export SessionRuntimeAppService but must not implement it"
            );
            continue;
        }
        assert!(
            allowed_facade_impls.contains(&file_name),
            "{file_name} must not define or depend on SessionRuntimeAppService after closure"
        );
        assert!(
            source.contains("compatibility facade")
                || source.contains("Compatibility facade")
                || source.contains("legacy `SessionRuntimeAppService` entrypoint"),
            "{file_name} may mention SessionRuntimeAppService only as documented compatibility facade code"
        );
    }
}

#[test]
fn session_runtime_adapter_staging_no_longer_owns_capture_support() {
    let adapter = app_source("session_runtime_adapter_impls.rs");
    let session_owner = app_source("app/services/session.rs");

    assert!(
        !adapter.contains("pub async fn submit_prompt_and_capture_messages"),
        "public capture compatibility methods must move out of adapter staging"
    );
    assert!(
        !adapter.contains("self.chat_model.captured_messages()")
            && !adapter.contains("self.chat_model.captured_requests()"),
        "adapter staging must not read captured chat model state directly"
    );
    assert!(
        session_owner.contains("CapturedMessagesPort")
            && session_owner.contains("submit_prompt_and_capture_messages"),
        "session owner must expose capture support backed by CapturedMessagesPort"
    );
}

#[test]
fn session_app_facade_uses_runtime_architecture_as_runtime_port() {
    let adapter = runtime_accessor_source();
    let session_service = app_source("session/service.rs");
    let composition = app_source("app/composition.rs");

    assert!(
        !adapter.contains("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionAppRuntimePort"),
        "SessionAppRuntimePort must not be implemented for the compatibility facade"
    );
    assert!(
        adapter.contains("pub fn session(&self) -> SessionAppService")
            && adapter.contains("SessionAppService::new(")
            && adapter.contains(compat_runtime_ref_token()),
        "runtime accessor must construct a SessionAppService backed by RuntimeArchitecture"
    );
    assert!(
        session_service.contains("runtime: &'a dyn SessionAppRuntimeBoundary")
            && session_service.contains("executor: &'a dyn PromptSubmitExecutor")
            && !session_service.contains("RuntimeArchitecture")
            && !session_service.contains("pub trait SessionAppRuntimePort"),
        "SessionAppService must own the runtime adapter boundary instead of a facade runtime port"
    );
    assert!(
        !composition.contains("impl SessionAppRuntimeBoundary for RuntimeArchitecture"),
        "RuntimeArchitecture session boundary impls must move out of the composition root"
    );
    let session_boundary = app_source("app/boundaries/session.rs");
    assert!(
        session_boundary.contains("impl SessionAppRuntimeBoundary for RuntimeArchitecture"),
        "RuntimeArchitecture must adapt the bounded session app runtime boundary from app/boundaries/session.rs"
    );
}

#[test]
fn stewardship_app_service_uses_runtime_architecture_boundary() {
    let adapter = runtime_accessor_source();
    let stewardship_service = app_source("stewardship/service.rs");
    let composition = app_source("app/composition.rs");

    assert!(
        !adapter.contains("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> StewardshipRuntimeFacade"),
        "StewardshipRuntimeFacade must not be implemented for the compatibility facade"
    );
    assert!(
        adapter.contains("pub fn stewardship(&self) -> StewardshipAppService<'_>"),
        "runtime accessor must expose the bounded app service"
    );
    let stewardship_accessor = adapter
        .split("pub fn stewardship(&self) -> StewardshipAppService<'_>")
        .nth(1)
        .and_then(|tail| tail.split("pub fn extensions(&self)").next())
        .expect("runtime stewardship accessor body");
    assert!(
        stewardship_accessor
            .matches(compat_runtime_ref_token())
            .count()
            >= 3
            && !stewardship_accessor.contains(", self,")
            && !stewardship_accessor.contains(", self)"),
        "runtime stewardship accessor must route runtime and handoffs through RuntimeArchitecture"
    );
    assert!(
        stewardship_service.contains("runtime: &'a dyn StewardshipRuntimeBoundary")
            && !stewardship_service.contains("SessionRuntimeAppService"),
        "StewardshipAppService must depend on a bounded runtime boundary, not the compatibility facade"
    );
    assert!(
        !composition.contains("impl StewardshipRuntimeBoundary for RuntimeArchitecture"),
        "RuntimeArchitecture stewardship boundary impls must move out of the composition root"
    );
    let stewardship_boundary = app_source("app/boundaries/stewardship.rs");
    let stewardship_handoff = app_source("app/boundaries/stewardship_handoff.rs");
    assert!(
        stewardship_boundary.contains("impl StewardshipRuntimeBoundary for RuntimeArchitecture"),
        "RuntimeArchitecture must adapt the bounded stewardship app runtime boundary from app/boundaries/stewardship.rs"
    );
    assert!(
        !adapter.contains("DraftFollowUpResumeHandoff\r\n    for SessionRuntimeAppService")
            && !adapter.contains("DraftFollowUpResumeHandoff\n    for SessionRuntimeAppService")
            && !adapter.contains("ScheduledAutomationHandoff\r\n    for SessionRuntimeAppService")
            && !adapter.contains("ScheduledAutomationHandoff\n    for SessionRuntimeAppService"),
        "stewardship handoff traits must not be implemented by the compatibility facade"
    );
    assert!(
        stewardship_handoff.contains("impl DraftFollowUpResumeHandoff for RuntimeArchitecture")
            && stewardship_handoff
                .contains("impl ScheduledAutomationHandoff for RuntimeArchitecture"),
        "RuntimeArchitecture must own stewardship handoff adapters from app/boundaries/stewardship_handoff.rs"
    );
}

#[test]
fn extensions_app_service_uses_runtime_architecture_boundary() {
    let adapter = runtime_accessor_source();
    let extensions_service = app_source("extensions/service.rs");
    let composition = app_source("app/composition.rs");

    assert!(
        !adapter.contains("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ExtensionsRuntimeFacade"),
        "ExtensionsRuntimeFacade must not be implemented for the compatibility facade"
    );
    assert!(
        adapter.contains("pub fn extensions(&self) -> ExtensionsAppService<'_>")
            && adapter.contains(&format!(
                "ExtensionsAppService::new({})",
                compat_runtime_ref_token()
            )),
        "runtime extensions accessor must construct the app service from RuntimeArchitecture"
    );
    assert!(
        extensions_service.contains("runtime: &'a dyn ExtensionsRuntimeBoundary")
            && !extensions_service.contains("SessionRuntimeAppService"),
        "ExtensionsAppService must depend on a bounded runtime boundary, not the compatibility facade"
    );
    assert!(
        !composition.contains("impl ExtensionsRuntimeBoundary for RuntimeArchitecture"),
        "RuntimeArchitecture extensions boundary impls must move out of the composition root"
    );
    let extensions_boundary = app_source("app/boundaries/extensions.rs");
    assert!(
        extensions_boundary.contains("impl ExtensionsRuntimeBoundary for RuntimeArchitecture"),
        "RuntimeArchitecture must adapt the bounded extensions app runtime boundary from app/boundaries/extensions.rs"
    );
}

#[test]
fn channel_app_service_uses_runtime_architecture_boundary() {
    let adapter = runtime_accessor_source();
    let channel_service = app_source("channel/service.rs");
    let composition = app_source("app/composition.rs");

    assert!(
        !adapter.contains("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ChannelRuntimeFacade"),
        "ChannelRuntimeFacade must not be implemented for the compatibility facade"
    );
    let channel_accessor = adapter
        .split("pub fn channel(&self) -> ChannelAppService<'_>")
        .nth(1)
        .and_then(|tail| tail.split("pub fn stewardship(&self)").next())
        .expect("runtime channel accessor body");
    assert!(
        channel_accessor.contains("ChannelAppService::new(")
            && channel_accessor.matches(compat_runtime_ref_token()).count() >= 2
            && !channel_accessor.contains(", self)"),
        "runtime channel accessor must construct the app service with RuntimeArchitecture as both runtime and prompt-submit handoff"
    );
    assert!(
        !adapter.contains("ChannelIngressPromptSubmitRunner\r\n    for SessionRuntimeAppService")
            && !adapter
                .contains("ChannelIngressPromptSubmitRunner\n    for SessionRuntimeAppService"),
        "ChannelIngressPromptSubmitRunner must not be implemented by the compatibility facade"
    );
    assert!(
        channel_service.contains("runtime: &'a dyn ChannelRuntimeBoundary")
            && channel_service
                .contains("prompt_submit_runner: &'a dyn ChannelIngressPromptSubmitRunner")
            && !channel_service.contains("SessionRuntimeAppService"),
        "ChannelAppService must depend on bounded runtime/handoff traits, not the compatibility facade"
    );
    assert!(
        !composition.contains("impl ChannelRuntimeBoundary for RuntimeArchitecture")
            && !composition
                .contains("impl ChannelIngressPromptSubmitRunner for RuntimeArchitecture"),
        "RuntimeArchitecture channel boundary impls must move out of the composition root"
    );
    let channel_boundary = app_source("app/boundaries/channel.rs");
    assert!(
        channel_boundary.contains("impl ChannelRuntimeBoundary for RuntimeArchitecture")
            && channel_boundary
                .contains("impl ChannelIngressPromptSubmitRunner for RuntimeArchitecture"),
        "RuntimeArchitecture must adapt channel runtime and prompt-submit handoff from app/boundaries/channel.rs"
    );
    let prompt_submit_boundary_impl = channel_boundary
        .split("impl ChannelIngressPromptSubmitRunner for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("\n}").next())
        .expect("ChannelIngressPromptSubmitRunner RuntimeArchitecture impl body");
    assert!(
        prompt_submit_boundary_impl.contains("channel_service()")
            && prompt_submit_boundary_impl
                .contains("execute_channel_ingress_prompt_submit(self, prepared)"),
        "ChannelIngressPromptSubmitRunner boundary impl must be a thin delegate to the channel owner service"
    );
    for forbidden in [
        "resolve_skill_attachments",
        "execute_prepared_submit_for_session",
        "fire_channel_message_watch_triggers",
        "ChannelIngressResult {",
    ] {
        assert!(
            !prompt_submit_boundary_impl.contains(forbidden),
            "ChannelIngressPromptSubmitRunner boundary impl must not own prompt-submit workflow body token {forbidden}"
        );
    }
}

#[test]
fn memory_app_service_does_not_carry_facade_generics() {
    let adapter = runtime_accessor_source();
    let app_runtime = app_source("app/runtime.rs");
    let memory_service = app_source("memory/service.rs");

    assert!(
        adapter.contains("pub fn memory(&self) -> MemoryAppService<'_>"),
        "runtime memory accessor must expose a bounded MemoryAppService"
    );
    assert!(
        app_runtime.contains("pub fn memory(&self) -> MemoryAppService<'_>"),
        "ZenAgentApp::memory must expose a bounded MemoryAppService"
    );
    assert!(
        memory_service.contains("pub struct MemoryAppService<'a>")
            && !memory_service.contains("PhantomData")
            && !memory_service.contains("MemoryAppService<'a, S"),
        "MemoryAppService must not carry facade generics or phantom ownership"
    );
}

#[test]
fn autonomy_app_service_does_not_carry_facade_generics() {
    let adapter = runtime_accessor_source();
    let app_runtime = app_source("app/runtime.rs");
    let autonomy_service = app_source("autonomy/service.rs");

    assert!(
        adapter.contains("pub fn autonomy(&self) -> AutonomyAppService<'_>"),
        "runtime autonomy accessor must expose a bounded AutonomyAppService"
    );
    assert!(
        app_runtime.contains("pub fn autonomy(&self) -> AutonomyAppService<'_>"),
        "ZenAgentApp::autonomy must expose a bounded AutonomyAppService"
    );
    assert!(
        autonomy_service.contains("pub struct AutonomyAppService<'a>")
            && !autonomy_service.contains("PhantomData")
            && !autonomy_service.contains("AutonomyAppService<'a, S"),
        "AutonomyAppService must not carry facade generics or phantom ownership"
    );
}

#[test]
fn learning_app_service_does_not_carry_facade_generics() {
    let adapter = runtime_accessor_source();
    let app_runtime = app_source("app/runtime.rs");
    let learning_service = app_source("learning/service.rs");

    assert!(
        adapter.contains("pub fn learning(&self) -> LearningAppService<'_>"),
        "runtime learning accessor must expose a bounded LearningAppService"
    );
    assert!(
        app_runtime.contains("pub fn learning(&self) -> LearningAppService<'_>"),
        "ZenAgentApp::learning must expose a bounded LearningAppService"
    );
    assert!(
        learning_service.contains("pub struct LearningAppService<'a>")
            && !learning_service.contains("PhantomData")
            && !learning_service.contains("LearningAppService<'a, S"),
        "LearningAppService must not carry facade generics or phantom ownership"
    );
}

#[test]
fn task_app_service_carries_only_task_store_boundary() {
    let adapter = runtime_accessor_source();
    let app_runtime = app_source("app/runtime.rs");
    let task_service = app_source("task/service.rs");

    if legacy_facade_deleted() {
        assert!(
            app_runtime.contains(
                "pub fn task(&self) -> TaskAppService<'_, dyn TaskGraphRuntimeStore + '_>"
            ),
            "ZenAgentApp::task must expose only the task-store bounded app service"
        );
    } else {
        assert!(
            adapter.contains("pub fn task(&self) -> TaskAppService<'_, T>"),
            "SessionRuntimeAppService::task must expose only the task-store bounded app service"
        );
        assert!(
            app_runtime
                .contains("pub fn task(&self) -> TaskAppService<'_, dyn TaskStorePort + '_>"),
            "ZenAgentApp::task must expose only the task-store bounded app service"
        );
    }
    assert!(
        task_service.contains("pub struct TaskAppService<'a, T: ?Sized>")
            && task_service.contains("task_store: &'a T")
            && !task_service.contains("TaskAppService<'a, S")
            && !task_service.contains("PhantomData"),
        "TaskAppService must retain only the task-store boundary, not full facade generics"
    );
    if !legacy_facade_deleted() {
        let task_accessor = adapter
            .split("pub fn task(&self) -> TaskAppService<'_, T>")
            .nth(1)
            .and_then(|tail| tail.split("pub fn memory(&self)").next())
            .expect("SessionRuntimeAppService::task body");
        assert!(
            task_accessor.matches(compat_runtime_ref_token()).count() >= 3
                && !task_accessor.contains(", self,"),
            "SessionRuntimeAppService::task must route runtime and approval handoffs through RuntimeArchitecture"
        );
    } else {
        let task_accessor = adapter
            .split("pub fn task(&self) -> TaskAppService<'_, dyn TaskGraphRuntimeStore + '_>")
            .nth(1)
            .and_then(|tail| tail.split("pub fn memory(&self)").next())
            .expect("ZenAgentApp::task body");
        assert!(
            task_accessor.matches(compat_runtime_ref_token()).count() >= 3
                && !task_accessor.contains(", self,"),
            "ZenAgentApp::task must route runtime and approval handoffs through RuntimeArchitecture"
        );
    }
    assert!(
        !adapter.contains("ApprovedToolContinuationRunner\r\n    for SessionRuntimeAppService")
            && !adapter
                .contains("ApprovedToolContinuationRunner\n    for SessionRuntimeAppService")
            && !adapter.contains("TaskTerminalObserver\r\n    for SessionRuntimeAppService")
            && !adapter.contains("TaskTerminalObserver\n    for SessionRuntimeAppService"),
        "task approval handoff traits must not be implemented by the compatibility facade"
    );
    let task_boundary = app_source("app/boundaries/task.rs");
    assert!(
        task_boundary.contains("impl TaskAppRuntimePort for RuntimeArchitecture")
            && task_boundary
                .contains("impl ApprovedToolContinuationRunner for RuntimeArchitecture")
            && task_boundary.contains("impl TaskTerminalObserver for RuntimeArchitecture"),
        "RuntimeArchitecture must adapt task runtime and approval handoffs from app/boundaries/task.rs"
    );
}

#[test]
fn diagnostics_reader_glue_does_not_live_on_session_facade() {
    let adapter = runtime_accessor_source();
    let delegates = runtime_delegate_source();
    let composition = app_source("app/composition.rs");

    assert!(
        !adapter.contains("AggregatedDiagnosticsReader\r\n    for SessionRuntimeAppService")
            && !adapter.contains("AggregatedDiagnosticsReader\n    for SessionRuntimeAppService")
            && !adapter.contains("SessionDiagnosticsReader\r\n    for SessionRuntimeAppService")
            && !adapter.contains("SessionDiagnosticsReader\n    for SessionRuntimeAppService"),
        "diagnostics reader traits must not be implemented by the compatibility facade"
    );
    if legacy_facade_deleted() {
        assert!(
            delegates.contains(".inspect_aggregated_diagnostics(self.runtime, request)"),
            "public aggregated diagnostics must pass RuntimeArchitecture as the diagnostics reader"
        );
    } else {
        assert!(
            delegates.contains(
                ".inspect_aggregated_diagnostics(self.runtime_architecture_ref(), request)"
            ),
            "public aggregated diagnostics must pass RuntimeArchitecture as the diagnostics reader"
        );
    }
    assert!(
        !composition.contains("impl AggregatedDiagnosticsReader for RuntimeArchitecture")
            && !composition.contains("impl SessionDiagnosticsReader for RuntimeArchitecture"),
        "RuntimeArchitecture diagnostics reader bridge impls must move out of the composition root"
    );
    let session_boundary = app_source("app/boundaries/session.rs");
    let diagnostics_boundary = app_source("app/boundaries/diagnostics.rs");
    assert!(
        !session_boundary.contains("impl AggregatedDiagnosticsReader for RuntimeArchitecture")
            && !session_boundary.contains("impl SessionDiagnosticsReader for RuntimeArchitecture"),
        "session boundary must not own diagnostics reader bridge implementations"
    );
    assert!(
        diagnostics_boundary.contains("impl AggregatedDiagnosticsReader for RuntimeArchitecture")
            && diagnostics_boundary
                .contains("impl SessionDiagnosticsReader for RuntimeArchitecture"),
        "RuntimeArchitecture must own diagnostics reader bridge implementations from app/boundaries/diagnostics.rs"
    );
    let runtime_aggregated_reader_impl = diagnostics_boundary
        .split("impl AggregatedDiagnosticsReader for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("RuntimeArchitecture AggregatedDiagnosticsReader impl body");
    assert!(
        runtime_aggregated_reader_impl
            .contains("RuntimeArchitecture::inspect_aggregated_diagnostics(")
            && runtime_aggregated_reader_impl.contains("AggregatedDiagnosticsRequest")
            && runtime_aggregated_reader_impl.contains("session_id: Some(session_id)"),
        "RuntimeArchitecture aggregated diagnostics reader must delegate session scope through DiagnosticsService"
    );
    assert!(
        !runtime_aggregated_reader_impl
            .contains("session aggregated diagnostics are owned by DiagnosticsService"),
        "RuntimeArchitecture aggregated diagnostics reader must not return a placeholder error"
    );
}

#[test]
fn composition_root_does_not_own_long_runtime_workflows_after_m4() {
    let src_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let root_file = src_root.join("app/composition.rs");
    let root_lines = fs::read_to_string(&root_file).unwrap().lines().count();
    assert!(
        root_lines < 2_000,
        "app/composition.rs must stay < 2,000 lines after S1-T3 split; got {root_lines} lines"
    );

    let sub_dir = src_root.join("app/composition");
    let sub_files: Vec<_> = fs::read_dir(&sub_dir)
        .expect("app/composition directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("rs"))
        .collect();
    assert!(
        sub_files.len() >= 6,
        "expected >= 6 split submodules under app/composition/"
    );
    for path in sub_files {
        let lines = fs::read_to_string(&path).unwrap().lines().count();
        assert!(
            lines < 2_000,
            "{} must stay < 2,000 lines; got {lines}",
            path.display()
        );
    }

    let composition = app_source("app/composition.rs");
    for (forbidden, max_count) in [
        ("RuntimeEventRecord {", 6),
        ("TaskEventRecord {", 0),
        ("serde_json::json!", 7),
        ("AggregatedDiagnosticsSnapshot {", 0),
        ("PromptExecutionWorkflow::", 24),
    ] {
        let count = composition.matches(forbidden).count();
        assert!(
            count <= max_count,
            "app/composition.rs must not grow workflow/snapshot/event assembly token {forbidden}; got {count}, max {max_count}"
        );
    }

    assert_eq!(
        composition.matches("ChannelIngressResult {").count(),
        0,
        "app/composition.rs may only keep the temporary channel ingress result assembly until Slice 4.2c"
    );
}

#[test]
fn runtime_architecture_boundary_impls_live_in_boundary_modules_after_m4() {
    let src_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let boundaries_root = src_root.join("app").join("boundaries");
    assert!(
        boundaries_root.join("mod.rs").exists(),
        "RuntimeArchitecture boundary adapters must move under app/boundaries before more M4 staging is migrated"
    );

    let app_mod = app_source("app/mod.rs");
    let composition = app_source("app/composition.rs");
    assert!(
        !app_mod.contains("pub(crate) mod boundaries;"),
        "boundaries must be a composition child module, not a top-level app module"
    );
    assert!(
        composition.contains("pub(crate) mod boundaries;"),
        "composition.rs must declare app/boundaries as a child module for private field access"
    );

    let boundaries_mod = app_source("app/boundaries/mod.rs");
    for module in [
        "channel",
        "session",
        "stewardship",
        "extensions",
        "task",
        "model",
        "tool",
        "diagnostics",
    ] {
        assert!(
            boundaries_mod.contains(&format!("pub(crate) mod {module};")),
            "app/boundaries/mod.rs must expose {module} boundary adapters"
        );
    }
    assert!(
        !composition.contains("impl TaskAppRuntimePort for RuntimeArchitecture")
            && !composition.contains("impl PromptSubmitExecutor for RuntimeArchitecture")
            && !composition.contains("impl ModelChatRequestRuntimePort for RuntimeArchitecture")
            && !composition.contains("impl ModelToolCallRuntimePort for RuntimeArchitecture"),
        "hot-path RuntimeArchitecture boundary impls must move out of the composition root"
    );
}

#[test]
fn m4_dependency_direction_does_not_point_back_to_facade() {
    let services_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("app")
        .join("services");

    for entry in fs::read_dir(&services_root).expect("app services directory should be readable") {
        let path = entry.expect("app service entry should be readable").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }

        let source = fs::read_to_string(&path).expect("app service source should be readable");
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{} must not depend on the compatibility facade",
            path.display()
        );
    }

    for relative in [
        "session_runtime_support.rs",
        "session_runtime_delegates.rs",
        "session_runtime_adapter_impls.rs",
        "session_runtime_helpers.rs",
        "session_runtime_hot_path.rs",
        "memory/service.rs",
        "learning/service.rs",
        "channel/service.rs",
        "stewardship/service.rs",
        "autonomy/service.rs",
        "extensions/service.rs",
        "readiness/service.rs",
        "session/service.rs",
        "task/service.rs",
    ] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(relative);
        if !path.exists() {
            continue;
        }

        let source = fs::read_to_string(&path).expect("app source should be readable");
        if source.contains("SessionRuntimeAppService") {
            assert!(
                source.contains("compatibility facade") || source.contains("Compatibility facade"),
                "{relative} may reference SessionRuntimeAppService only when explicitly documented as a public compatibility facade"
            );
            assert!(
                !source.contains(".runtime") && !source.contains("SessionRuntimeAppService::"),
                "{relative} must not call back into the full compatibility runtime"
            );
        }
    }

    let coordinator = app_source("app/coordinator.rs");
    for token in ["StorePort", "zen_agent_ports", "_store"] {
        assert!(
            !coordinator.contains(token),
            "app/coordinator.rs must not depend on store port token: {token}"
        );
    }

    let prompt_execution = app_source("app/services/prompt_execution.rs");
    for token in ["StorePort", "zen_agent_ports"] {
        assert!(
            !prompt_execution.contains(token),
            "app/services/prompt_execution.rs must not depend on store port token: {token}"
        );
    }
}

#[test]
fn compatibility_facade_documents_no_new_business_logic() {
    if legacy_facade_deleted() {
        return;
    }
    let source = app_source("session_runtime.rs");
    let header = source.lines().take(60).collect::<Vec<_>>().join("\n");

    assert!(
        header.contains("compatibility facade"),
        "session_runtime.rs module header should document that it is a compatibility facade"
    );
    assert!(
        header.contains("Do not add business logic"),
        "session_runtime.rs module header should explicitly say: Do not add business logic"
    );
    assert!(
        header.contains("RuntimeArchitecture")
            || header.contains("bounded app services")
            || header.contains("bounded application services"),
        "session_runtime.rs module header should point new behavior to RuntimeArchitecture or bounded app services"
    );
}

#[test]
fn core_services_do_not_reference_compatibility_runtime() {
    for file in [
        "app/services/session.rs",
        "app/services/turn.rs",
        "app/services/task.rs",
        "app/services/tool.rs",
    ] {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not depend on compatibility runtime"
        );
        assert!(
            !source.contains("RuntimeArchitecture"),
            "{file} must not depend on runtime architecture"
        );
        assert!(
            !source.contains("RuntimeServices"),
            "{file} must not depend on full service graph"
        );
    }
}

#[test]
fn legacy_domain_services_do_not_retain_full_runtime_after_m2() {
    for file in ["session/service.rs", "task/service.rs"] {
        let source = app_source(file);
        for forbidden in [
            "SessionRuntimeAppService",
            "RuntimeArchitecture",
            "RuntimeCoordinator",
            "RuntimeServices",
            "RuntimeDependencyHandles",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} must not retain full runtime dependency: {forbidden}"
            );
        }
    }
}

#[test]
fn core_runtime_contracts_are_declared_as_object_safe_trait_boundaries() {
    let source = app_source("app/contracts.rs");
    for contract in [
        "trait RuntimeEventJournal: Send + Sync",
        "trait SessionRuntimeReader: Send + Sync",
        "trait TaskCommands: Send + Sync",
        "trait ApprovalCommands: Send + Sync",
        "trait ModelTurnGateway: Send + Sync",
        "trait ToolRuntime: Send + Sync",
        "trait PromptContextSources: Send + Sync",
        "trait RuntimeSideEffects: Send + Sync",
        "trait CoreRuntimeObservers: Send + Sync",
    ] {
        assert!(source.contains(contract), "missing contract: {contract}");
    }
    assert!(!source.contains("SessionRuntimeAppService"));
    assert!(!source.contains("RuntimeDependencyHandles"));
}

#[test]
fn broad_task_runtime_contract_is_removed_after_m2() {
    let contracts = app_source("app/contracts.rs");
    assert!(
        !contracts.contains("trait TaskRuntime"),
        "TaskRuntime was a broad compatibility contract; TaskCommands should be the only app task command boundary after M2"
    );

    let task_service = app_source("app/services/task.rs");
    assert!(
        !task_service.contains("TaskRuntime,")
            && !task_service.contains("impl TaskRuntime")
            && !task_service.contains("dyn TaskRuntime"),
        "TaskService should not implement or import the removed broad TaskRuntime contract"
    );

    let tool_service = app_source("app/services/tool.rs");
    assert!(
        !tool_service.contains("TaskRuntime,")
            && !tool_service.contains("impl TaskRuntime")
            && !tool_service.contains("dyn TaskRuntime"),
        "ToolService must not depend on the broad TaskRuntime contract"
    );
}

#[test]
fn runtime_side_effects_declares_required_phase_methods() {
    let contracts = app_source("app/contracts.rs");
    let runtime_side_effects = contracts
        .split("trait RuntimeSideEffects: Send + Sync")
        .nth(1)
        .and_then(|tail| tail.split("trait CoreRuntimeObservers").next())
        .expect("RuntimeSideEffects trait body");

    for required in [
        "async fn on_user_prompt_submitted(&self)",
        "async fn on_compaction_checkpoint(&self)",
        "async fn on_pre_tool_use(&self)",
        "async fn on_post_tool_use(&self)",
        "async fn on_assistant_turn_completed(&self)",
        "async fn on_prompt_completed(&self)",
    ] {
        assert!(
            runtime_side_effects.contains(required),
            "RuntimeSideEffects must declare required phase method: {required}"
        );
    }
}

#[test]
fn prompt_submit_executor_is_send_safe_for_service_entrypoints() {
    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("trait PromptSubmitExecutor: ModelCallStartRuntimePort + Sync")
            || contracts.contains("trait PromptSubmitExecutor: ModelCallStartRuntimePort + Sync"),
        "PromptSubmitExecutor futures must be Send because service gRPC/HTTP entrypoints run inside Send tasks"
    );
    assert!(
        !contracts.contains("#[async_trait(?Send)]\npub(crate) trait PromptSubmitExecutor")
            && !contracts
                .contains("#[async_trait(?Send)]\r\npub(crate) trait PromptSubmitExecutor"),
        "PromptSubmitExecutor must not use ?Send"
    );
}

#[test]
fn session_runtime_direct_core_store_access_is_limited_to_runtime_architecture_wiring() {
    let runtime = legacy_compat_runtime_source();
    let direct_core_store_accesses = runtime
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            [
                "session_store.",
                "task_store.",
                "task_event_store.",
                "tool_call_store.",
                "approval_request_store.",
                "background_job_store.",
            ]
            .iter()
            .any(|needle| trimmed.contains(needle))
            .then(|| trimmed.to_owned())
        })
        .collect::<Vec<_>>();

    assert_eq!(
        direct_core_store_accesses,
        Vec::<String>::new(),
        "session_runtime direct core store access must move out of the compatibility facade"
    );

    let runtime_builder = app_source("app/runtime_builder.rs");
    for expected in [
        "sessions: Arc::new(session_store.clone()),",
        "tasks: Arc::new(task_store.clone()),",
        "task_events: Arc::new(task_event_store.clone()),",
        "tool_calls: Arc::new(tool_call_store.clone()),",
        "approvals: Arc::new(approval_request_store.clone()),",
        "background_jobs: Arc::new(background_job_store.clone()),",
    ] {
        assert!(
            runtime_builder.contains(expected),
            "RuntimeBuilder architecture wiring must retain core store dependency: {expected}"
        );
    }
}

#[test]
fn session_runtime_tool_call_listing_uses_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn list_task_tool_calls")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn get_tool_output_projection").next())
        .expect("list task tool calls body");

    assert!(
        runtime_body_uses_architecture(body) && body.contains(".list_task_tool_calls(task_id)"),
        "SessionRuntimeAppService::list_task_tool_calls should delegate through RuntimeArchitecture"
    );
    assert!(
        !body.contains("tool_call_store") && !body.contains("build_tool_call_snapshot"),
        "SessionRuntimeAppService::list_task_tool_calls must not read tool calls or build snapshots directly"
    );
}

#[test]
fn session_runtime_get_session_uses_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn get_session(&self, session_id: String)")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn get_readiness").next())
        .expect("get session body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".get_session(session_id)")
            && body.contains(".await"),
        "SessionRuntimeAppService::get_session should delegate through RuntimeArchitecture"
    );
    for forbidden in [
        "session_store",
        "runtime_event_store",
        "task_store",
        "approval_request_store",
        "background_job_store",
        "build_session_snapshot",
    ] {
        assert!(
            !body.contains(forbidden),
            "SessionRuntimeAppService::get_session must not build session snapshots directly: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_get_readiness_delegates_to_readiness_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn get_readiness(&self, request: ReadinessRequest)")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn create_stewardship_goal").next())
        .expect("get readiness body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".get_readiness(")
            && body.contains("request")
            && body.contains(".await"),
        "SessionRuntimeAppService::get_readiness must delegate through RuntimeArchitecture/ReadinessService"
    );
    for forbidden in [
        "build_readiness_snapshot",
        "build_basic_readiness_snapshot",
        "build_provider_readiness_check",
        "build_tool_readiness_check",
        "build_policy_sandbox_budget_readiness_check",
        "get_session_record",
        "session_store",
    ] {
        assert!(
            !body.contains(forbidden),
            "SessionRuntimeAppService::get_readiness must not inline readiness workflow: {forbidden}"
        );
    }
    assert!(
        !body.contains("SessionRuntimeReadinessReader")
            && !body.contains("ReadinessReaderGraph")
            && !body.contains("session: &reader"),
        "SessionRuntimeAppService::get_readiness must not build readiness reader graph"
    );
}

#[test]
fn session_runtime_follow_up_session_lookup_uses_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn create_follow_up(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn create_schedule_intent").next())
        .expect("create follow up body");

    assert!(
        runtime_body_uses_architecture(body) && body.contains("create_follow_up(request)"),
        "SessionRuntimeAppService::create_follow_up should delegate validation to StewardshipService"
    );
    assert!(
        !body.contains("session_store")
            && !body.contains("stewardship_store")
            && !body.contains("get_session_record"),
        "SessionRuntimeAppService::create_follow_up must not read session/stewardship stores directly"
    );
}

#[test]
fn session_runtime_schedule_intent_writes_use_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    for (method, next_method) in [
        ("create_schedule_intent", "list_schedule_intents"),
        ("activate_schedule_intent", "set_workspace_autonomy_level"),
    ] {
        let body = runtime
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(&format!("pub async fn {next_method}")).next())
            .unwrap_or_else(|| panic!("{method} body"));

        assert!(
            runtime_body_uses_architecture(body) && body.contains(&format!(".{method}(request)")),
            "SessionRuntimeAppService::{method} should delegate to StewardshipService"
        );
        assert!(
            !body.contains("stewardship_store")
                && !body.contains("session_store")
                && !body.contains("gateway_binding_store")
                && !body.contains("autonomy_store"),
            "SessionRuntimeAppService::{method} must not access cross-domain stores directly"
        );
    }
}

#[test]
fn scheduled_automation_uses_stewardship_service_and_narrow_handoff() {
    if legacy_facade_deleted() {
        return;
    }
    let workflow = app_source("stewardship/workflow/schedules.rs");
    assert!(
        workflow.contains("trait ScheduledAutomationHandoff"),
        "scheduled automation workflow must declare a narrow side-effect handoff"
    );
    assert!(
        !workflow.contains("SessionRuntimeAppService"),
        "scheduled automation workflow must not depend on the compatibility runtime"
    );

    let service = app_source("app/services/stewardship.rs");
    let service_body = service
        .split("pub(crate) async fn execute_scheduled_automation_runs(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn record_goal_memory_link_idempotent")
                .next()
        })
        .expect("StewardshipService execute scheduled automation body");
    assert!(
        service_body.contains("execute_due_scheduled_automation_runs")
            && !service_body.contains("upsert_scheduled_automation_run"),
        "StewardshipService must use the fenced workflow without a second persistence path"
    );

    let runtime = runtime_impl_source();
    let runtime_body = runtime
        .split("pub async fn execute_scheduled_automation_runs(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn list_scheduled_automation_runs_for_goal")
                .next()
        })
        .expect("runtime execute scheduled automation body");
    assert!(
        runtime_body_uses_architecture(runtime_body)
            && runtime_body.contains("execute_scheduled_automation_runs")
            && runtime_body.contains("request"),
        "compatibility runtime must hand scheduled automation to RuntimeArchitecture"
    );
    assert!(
        !runtime_body.contains("execute_due_scheduled_automation_runs"),
        "compatibility runtime must not own scheduled automation workflow"
    );

    let coordinator = app_source("app/coordinator.rs");
    assert!(
        coordinator.contains("async fn execute_scheduled_automation_runs")
            && coordinator.contains(".stewardship")
            && coordinator.contains(".execute_scheduled_automation_runs(handoff, request)"),
        "RuntimeCoordinator must represent the scheduled automation handoff"
    );
}

#[test]
fn scoped_scheduled_actions_handoff_uses_runtime_architecture() {
    let handoff = app_source("app/boundaries/stewardship_handoff.rs");
    let impl_body = handoff
        .split("impl ScheduledAutomationHandoff for RuntimeArchitecture")
        .nth(1)
        .expect("ScheduledAutomationHandoff impl body");
    for method in [
        "execute_scoped_scheduled_channel_send",
        "execute_scoped_scheduled_tool_execution",
    ] {
        assert!(
            impl_body.contains(&format!("RuntimeArchitecture::{method}")),
            "ScheduledAutomationHandoff::{method} must delegate to RuntimeArchitecture"
        );
    }

    let composition = app_source("app/composition.rs");
    for method in [
        "execute_scoped_scheduled_channel_send",
        "execute_scoped_scheduled_tool_execution",
    ] {
        assert!(
            composition.contains(&format!("async fn {method}")),
            "RuntimeArchitecture must expose {method}"
        );
    }
}

#[test]
fn scheduled_automation_approval_handoff_uses_runtime_architecture() {
    let handoff = app_source("app/boundaries/stewardship_handoff.rs");
    let impl_body = handoff
        .split("impl ScheduledAutomationHandoff for RuntimeArchitecture")
        .nth(1)
        .expect("ScheduledAutomationHandoff impl body");
    assert!(
        impl_body.contains("RuntimeArchitecture::create_scheduled_automation_approval_request"),
        "ScheduledAutomationHandoff::create_scheduled_automation_approval_request must delegate to RuntimeArchitecture"
    );

    let composition = app_source("app/composition.rs");
    let body = method_body(&composition, "create_scheduled_automation_approval_request");
    assert!(
        body.contains(".create_task(") && body.contains(".admit_scheduled_confirmation("),
        "RuntimeArchitecture must create the task and admit its scoped scheduled approval"
    );
}

#[test]
fn session_runtime_does_not_keep_legacy_scheduled_automation_helpers() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    for legacy_helper in [
        "pub(crate) async fn create_scheduled_automation_approval_request",
        "pub(crate) async fn execute_scoped_scheduled_channel_send",
        "pub(crate) async fn execute_scoped_scheduled_tool_execution",
    ] {
        assert!(
            !runtime.contains(legacy_helper),
            "SessionRuntimeAppService must not keep legacy scheduled automation helper: {legacy_helper}"
        );
    }
}

#[test]
fn follow_up_resume_is_owned_by_stewardship_service() {
    if legacy_facade_deleted() {
        return;
    }
    let service = app_source("app/services/stewardship.rs");
    for method in ["manual_resume_follow_up", "draft_resume_follow_up"] {
        assert!(
            service.contains(&format!("pub(crate) async fn {method}")),
            "StewardshipService must own {method}"
        );
    }
    let draft_body = service
        .split("pub(crate) async fn draft_resume_follow_up(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn execute_scheduled_automation_runs")
                .next()
        })
        .expect("StewardshipService draft resume body");
    assert!(
        draft_body.contains("get_follow_up")
            && draft_body.contains("get_goal")
            && draft_body.contains("execute_draft_resume"),
        "StewardshipService must validate stewardship state before the draft handoff"
    );

    let runtime = runtime_impl_source();
    for (method, next_method) in [
        (
            "manual_resume_follow_up",
            "pub async fn draft_resume_follow_up",
        ),
        (
            "draft_resume_follow_up",
            "pub async fn list_ready_follow_ups",
        ),
    ] {
        let body = runtime
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("{method} body"));
        assert!(
            runtime_body_uses_architecture(body),
            "compatibility runtime must delegate {method} to RuntimeArchitecture"
        );
        assert!(
            !body.contains("stewardship_store"),
            "compatibility runtime must not read stewardship state in {method}"
        );
    }
}

#[test]
fn trigger_evaluation_is_owned_by_stewardship_service() {
    let service = app_source("app/services/stewardship.rs");
    for method in [
        "evaluate_follow_up_triggers",
        "fire_channel_message_watch_triggers",
        "fire_task_outcome_watch_triggers",
        "fire_non_time_watch_triggers",
    ] {
        assert!(
            service.contains(&format!("fn {method}")) || service.contains(&format!("fn {method}(")),
            "StewardshipService must own {method}"
        );
    }

    let runtime = runtime_impl_source();
    let eval_body = runtime
        .split("pub async fn evaluate_follow_up_triggers(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn execute_scheduled_automation_runs")
                .next()
        })
        .expect("runtime evaluate body");
    assert!(
        runtime_body_uses_architecture(eval_body)
            && eval_body.contains("evaluate_follow_up_triggers(now, limit)"),
        "compatibility runtime must delegate evaluate_follow_up_triggers"
    );
    assert!(
        !eval_body.contains("stewardship_store"),
        "compatibility runtime must not read stewardship state while evaluating triggers"
    );
}

#[test]
fn session_runtime_autonomy_methods_delegate_to_autonomy_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    for (method, next_method) in [
        (
            "set_workspace_autonomy_level",
            "pub async fn get_workspace_autonomy_level",
        ),
        (
            "get_workspace_autonomy_level",
            "pub async fn grant_delegation_scope",
        ),
        (
            "grant_delegation_scope",
            "pub async fn revoke_delegation_scope",
        ),
        (
            "revoke_delegation_scope",
            "pub async fn list_delegation_scopes",
        ),
        ("list_delegation_scopes", "pub async fn decide_autonomy"),
        ("decide_autonomy", "pub async fn list_autonomy_audit_events"),
        (
            "list_autonomy_audit_events",
            "pub async fn list_follow_ups_for_goal",
        ),
    ] {
        let body = runtime
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("{method} body"));
        assert!(
            runtime_body_uses_architecture(body),
            "SessionRuntimeAppService::{method} must delegate to RuntimeArchitecture/AutonomyService"
        );
        for forbidden in [
            "autonomy_store",
            "policy_evaluator",
            "AutonomyAuditEvent::new",
            "DelegationScope::new",
            "AutonomyDecision::",
        ] {
            assert!(
                !body.contains(forbidden),
                "SessionRuntimeAppService::{method} must not inline autonomy implementation: {forbidden}"
            );
        }
    }

    let composition = app_source("app/composition.rs");
    for method in [
        "set_workspace_autonomy_level",
        "get_workspace_autonomy_level",
        "grant_delegation_scope",
        "revoke_delegation_scope",
        "list_delegation_scopes",
        "decide_autonomy",
        "list_autonomy_audit_events",
    ] {
        assert!(
            composition.contains(&format!("async fn {method}")),
            "RuntimeArchitecture must expose autonomy method: {method}"
        );
    }
}

#[test]
fn session_runtime_goal_task_link_delegates_to_stewardship_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn link_task_to_goal_memory(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn link_experience_to_goal_memory")
                .next()
        })
        .expect("link task to goal memory body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".link_task_to_goal_memory(goal_id, task_id, source_description)"),
        "SessionRuntimeAppService::link_task_to_goal_memory should delegate to StewardshipService via RuntimeArchitecture"
    );
    assert!(
        !body.contains("task_store") && !body.contains(".get_task("),
        "SessionRuntimeAppService::link_task_to_goal_memory must not verify tasks inline"
    );
}

#[test]
fn session_runtime_gateway_prompt_session_lookup_uses_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn submit_gateway_prompt(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn ensure_builtin_channel_seeds")
                .next()
        })
        .expect("submit gateway prompt body");

    assert!(
        runtime_body_uses_architecture(body) && body.contains("submit_gateway_prompt"),
        "SessionRuntimeAppService::submit_gateway_prompt should delegate to RuntimeArchitecture/ChannelService"
    );
    for forbidden in [
        "gateway_binding_store",
        "extension_catalog",
        "resolve_skill_attachments",
        "submit_prompt_for_session",
    ] {
        assert!(
            !body.contains(forbidden),
            "SessionRuntimeAppService::submit_gateway_prompt must not own gateway prompt workflow: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_channel_ingress_session_lookup_uses_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn submit_channel_ingress(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn upsert_feishu_channel_config")
                .next()
        })
        .expect("submit channel ingress body");

    assert!(
        (body.contains("self.channel()") && body.contains("submit_channel_ingress"))
            || (runtime_body_uses_architecture(body) && body.contains("submit_channel_ingress")),
        "SessionRuntimeAppService::submit_channel_ingress should delegate to ChannelAppService or RuntimeArchitecture"
    );
    for forbidden in [
        "session_store",
        "gateway_binding_store",
        "get_session_record",
        "execute_channel_ingress_prompt_submit",
        "resolve_skill_attachments",
        "submit_prompt_for_session",
    ] {
        assert!(
            !body.contains(forbidden),
            "SessionRuntimeAppService::submit_channel_ingress must not own ingress prompt-submit workflow: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_domain_impls_does_not_own_channel_prompt_submit() {
    if legacy_facade_deleted() {
        return;
    }
    let delegates = app_source("session_runtime_delegates.rs");
    assert!(
        !delegates.contains("async fn execute_channel_ingress_prompt_submit("),
        "session_runtime_domain_impls must not own channel ingress prompt-submit execution"
    );
    let poll_body = delegates
        .split("pub async fn poll_channel_transport(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn submit_channel_ingress").next())
        .expect("poll channel transport body");
    assert!(
        poll_body.contains("self.channel()") && poll_body.contains("poll_channel_transport"),
        "SessionRuntimeAppService::poll_channel_transport should delegate prompt-submit loop to ChannelAppService"
    );
    assert!(
        !poll_body.contains("execute_channel_ingress_prompt_submit"),
        "SessionRuntimeAppService::poll_channel_transport must not inline prompt-submit execution"
    );
}

#[test]
fn channel_service_owns_submit_gateway_prompt() {
    let channel = app_source("app/services/channel.rs");
    assert!(
        channel.contains("pub(crate) async fn submit_gateway_prompt"),
        "ChannelService must own submit_gateway_prompt"
    );
    for required in [
        "get_gateway",
        "gateway_bindings",
        "GatewaySubmitPromptResult",
    ] {
        assert!(
            channel.contains(required),
            "ChannelService gateway prompt path must include {required}"
        );
    }
}

#[test]
fn session_runtime_domain_impls_does_not_own_stewardship_store_reads() {
    if legacy_facade_deleted() {
        return;
    }
    let delegates = app_source("session_runtime_delegates.rs");
    for forbidden in [
        "stewardship_store",
        "autonomy_store",
        "fn build_scheduled_automation_run(",
    ] {
        assert!(
            !delegates.contains(forbidden),
            "session_runtime_domain_impls must not own stewardship/autonomy store reads or scheduled automation builders: {forbidden}"
        );
    }
    let list_body = delegates
        .split("pub async fn list_scheduled_automation_runs_for_goal(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn manual_resume_follow_up").next())
        .expect("list scheduled automation runs body");
    assert!(
        runtime_body_uses_architecture(list_body)
            && list_body.contains("list_scheduled_automation_runs_for_goal"),
        "SessionRuntimeAppService::list_scheduled_automation_runs_for_goal should delegate to RuntimeArchitecture/StewardshipService"
    );
}

#[test]
fn stewardship_service_owns_list_scheduled_automation_runs_for_goal() {
    let service = app_source("app/services/stewardship.rs");
    assert!(
        service.contains("pub(crate) async fn list_scheduled_automation_runs_for_goal"),
        "StewardshipService must own list_scheduled_automation_runs_for_goal"
    );
    assert!(
        service.contains("build_scheduled_automation_run_snapshot"),
        "StewardshipService scheduled automation listing must map domain runs to snapshots"
    );
}

#[test]
fn session_runtime_domain_impls_does_not_own_watch_trigger_firing() {
    let delegates = app_source("session_runtime_delegates.rs");
    for forbidden in [
        "async fn fire_channel_message_watch_triggers(",
        "async fn fire_task_outcome_watch_triggers(",
    ] {
        assert!(
            !delegates.contains(forbidden),
            "session_runtime_domain_impls must not own watch trigger firing helpers: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_domain_impls_does_not_own_extension_catalog_reads() {
    let delegates = app_source("session_runtime_delegates.rs");
    for forbidden in [
        "extension_catalog",
        "skill_package_state_store",
        "async fn resolve_skill_attachments(",
        "resolve_skill_attachments_with_environment",
        "build_skill_runtime_environment_from_tools",
    ] {
        assert!(
            !delegates.contains(forbidden),
            "session_runtime_domain_impls must not own extension catalog / skill attachment reads: {forbidden}"
        );
    }
    let composition = app_source("app/composition.rs");
    let prompt_body = composition
        .split("async fn build_prompt_context_snapshot_from_parts")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn transition_task_and_record_runtime_event")
                .next()
        })
        .expect("build prompt context snapshot from parts body");
    assert!(
        prompt_body.contains("load_skill_index_entries"),
        "prompt context snapshot must still assemble skill index entries"
    );
    assert!(
        prompt_body.contains("extensions"),
        "prompt context snapshot must load skill index through RuntimeArchitecture/ExtensionService"
    );
}

#[test]
fn extension_service_owns_skill_index_loading() {
    let service = app_source("app/services/extensions.rs");
    assert!(
        service.contains("pub(crate) async fn load_skill_index_entries"),
        "ExtensionService must own load_skill_index_entries"
    );
}

#[test]
fn session_runtime_domain_impls_does_not_own_tool_replay_compaction_glue() {
    let delegates = app_source("session_runtime_delegates.rs");
    for forbidden in [
        "async fn compact_tool_output_for_replay(",
        "async fn build_replay_events_with_compacted_tool_outputs(",
        "async fn compact_executed_tool_outcome_for_replay(",
        "async fn execute_tool_prompt(",
        "tool_output_compactor",
    ] {
        assert!(
            !delegates.contains(forbidden),
            "session_runtime_domain_impls must not own tool replay compaction glue: {forbidden}"
        );
    }
    let composition = app_source("app/composition.rs");
    let prompt_body = composition
        .split("async fn build_prompt_context_snapshot_from_parts")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn transition_task_and_record_runtime_event")
                .next()
        })
        .expect("build prompt context snapshot from parts body");
    assert!(
        prompt_body.contains("build_replay_events_with_compacted_tool_outputs"),
        "prompt context snapshot must compact replay events through RuntimeArchitecture"
    );
}

#[test]
fn tool_service_owns_registry_conflict_listing() {
    let service = app_source("app/services/tool/catalog_resolver.rs");
    assert!(
        service.contains("pub(crate) async fn list_registry_conflicts"),
        "ToolService must own list_registry_conflicts"
    );
}

#[test]
fn session_runtime_model_tool_call_refreshes_task_events_through_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("async fn execute_model_requested_tool_call("),
        "SessionRuntimeAppService must not keep the model requested tool-call helper after RuntimeArchitecture owns the port"
    );
    let tool_boundary = runtime_tool_boundary_source();
    let body = tool_boundary
        .split("async fn execute_model_requested_tool_call(")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("execute model requested tool call body");

    assert!(
        body.contains("list_task_event_records")
            && body.contains("executed.task.task_id")
            && body.contains("task_id"),
        "RuntimeArchitecture model tool-call port should refresh raw task events through architecture task APIs"
    );
    assert!(
        !body.contains("task_event_store"),
        "execute_model_requested_tool_call must not read task events directly"
    );
}

#[test]
fn session_runtime_remember_session_memory_delegates_to_memory_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn remember_session_memory(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn list_memory_evidence_for_session")
                .next()
        })
        .expect("remember session memory body");

    assert!(
        runtime_body_uses_architecture(body)
            && body
                .contains(".remember_session_memory(session_id, source_task_id, title, content)")
            && body.contains(".await"),
        "SessionRuntimeAppService::remember_session_memory should delegate to MemoryService"
    );
    assert!(
        !body.contains("session_store")
            && !body.contains("get_session_record")
            && !body.contains("MemoryRecord::new_session")
            && !body.contains("create_memory"),
        "SessionRuntimeAppService::remember_session_memory must not inline memory implementation"
    );
}

#[test]
fn session_runtime_list_memory_evidence_for_session_delegates_to_memory_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn list_memory_evidence_for_session(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn list_memory_evidence_for_goal")
                .next()
        })
        .expect("list memory evidence for session body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".list_memory_evidence_for_session(session_id, limit)")
            && body.contains(".await"),
        "SessionRuntimeAppService::list_memory_evidence_for_session should delegate to MemoryService"
    );
    assert!(
        !body.contains("session_store")
            && !body.contains("get_session_record")
            && !body.contains("MemoryEvidenceQuery"),
        "SessionRuntimeAppService::list_memory_evidence_for_session must not inline memory evidence implementation"
    );
}

#[test]
fn session_runtime_ingest_memory_evidence_for_test_delegates_to_memory_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn ingest_memory_evidence_for_test(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn attempt_session_memory_write_for_test")
                .next()
        })
        .expect("ingest memory evidence for test body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".ingest_memory_evidence_for_test(session_id, goal_id, source_text)")
            && body.contains(".await"),
        "SessionRuntimeAppService::ingest_memory_evidence_for_test should delegate to MemoryService"
    );
    assert!(
        !body.contains("session_store")
            && !body.contains("get_session_record")
            && !body.contains("build_memory_evidence_ingest_batch")
            && !body.contains("get_memory_evidence_chunk"),
        "SessionRuntimeAppService::ingest_memory_evidence_for_test must not inline memory evidence ingest"
    );
}

#[test]
fn session_runtime_attempt_session_memory_write_delegates_to_memory_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn attempt_session_memory_write_for_test(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn get_session_budget_usage").next())
        .expect("attempt session memory write body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(
                ".attempt_session_memory_write_for_test(session_id, task_id, title, content)"
            )
            && body.contains(".await"),
        "attempt_session_memory_write_for_test should delegate to MemoryService"
    );
    assert!(
        !body.contains("session_store")
            && !body.contains("get_session_record")
            && !body.contains("RuntimeEventKind::ContextSignalEmitted")
            && !body.contains("memory_write_context_signal_emitted_payload"),
        "attempt_session_memory_write_for_test must not inline diagnostic event implementation"
    );
}

#[test]
fn session_runtime_session_budget_usage_uses_runtime_architecture() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn get_session_budget_usage(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn inspect_session").next())
        .expect("get session budget usage body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains("get_session_record")
            && body.contains("&session_id_value"),
        "get_session_budget_usage should verify sessions through RuntimeArchitecture"
    );
    assert!(
        !body.contains("session_store"),
        "get_session_budget_usage must not read sessions directly"
    );
}

#[test]
fn session_runtime_get_experience_record_delegates_to_learning_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn get_experience_record_for_task(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn list_experience_records_for_session")
                .next()
        })
        .expect("get experience record for task body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".get_experience_record_for_task(task_id)"),
        "SessionRuntimeAppService::get_experience_record_for_task should delegate to LearningService"
    );
    assert!(
        !body.contains("experience_record_store"),
        "SessionRuntimeAppService::get_experience_record_for_task must not read experiences directly"
    );
}

#[test]
fn session_runtime_route_learning_intent_delegates_to_learning_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let body = runtime
        .split("pub async fn route_learning_intent(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn list_profile_facts").next())
        .expect("route learning intent body");

    assert!(
        runtime_body_uses_architecture(body)
            && body.contains(".route_learning_intent(learning_intent_id, operator_id, route_note)"),
        "SessionRuntimeAppService::route_learning_intent should delegate to LearningService"
    );
    assert!(
        !body.contains("route_profile_learning_intent")
            && !body.contains("experience_record_store"),
        "SessionRuntimeAppService::route_learning_intent must not inline learning route orchestration"
    );
}

#[test]
fn session_runtime_domain_impls_does_not_own_terminal_learning_projection() {
    let delegates = app_source("session_runtime_delegates.rs");
    for forbidden in [
        "async fn project_terminal_experience_for_task",
        "async fn project_profile_for_experience",
        "async fn project_skill_candidate_for_experience",
        "async fn update_skill_effectiveness_for_terminal_task",
    ] {
        assert!(
            !delegates.contains(forbidden),
            "session_runtime_domain_impls must not own terminal learning projection: {forbidden}"
        );
    }
}

#[test]
fn learning_service_owns_terminal_task_projection() {
    let learning = app_source("app/services/learning.rs");
    for required in [
        "project_terminal_experience_for_task",
        "project_profile_for_experience",
        "project_skill_candidate_for_experience",
        "update_skill_effectiveness_for_terminal_task",
    ] {
        assert!(
            learning.contains(required),
            "LearningService must own terminal projection method: {required}"
        );
    }
}

#[test]
fn composition_does_not_inline_terminal_learning_projection() {
    let composition = app_source("app/composition.rs");
    for forbidden in [
        "async fn project_terminal_experience_for_task",
        "async fn project_profile_for_experience",
        "async fn project_skill_candidate_for_experience",
        "async fn update_skill_effectiveness_for_terminal_task",
    ] {
        assert!(
            !composition.contains(forbidden),
            "RuntimeArchitecture composition root must not own terminal learning projection: {forbidden}"
        );
    }
    assert!(
        composition.contains(".project_terminal_experience_for_task(")
            || composition.contains(".observe_terminal_task("),
        "RuntimeArchitecture must delegate terminal learning projection to LearningService"
    );
}

#[test]
fn session_runtime_inline_task_event_loader_uses_runtime_architecture() {
    let model_boundary = runtime_model_boundary_source();
    let body = model_boundary
        .split("async fn request_prompt_approval(")
        .nth(1)
        .and_then(|tail| tail.split("async fn prepare_model_prompt").next())
        .expect("request prompt approval body");

    assert!(
        body.contains("list_task_event_records") && body.contains("&input.executing_task.task_id"),
        "request_prompt_approval should load raw task events through RuntimeArchitecture"
    );
    assert!(
        !body.contains("task_event_store"),
        "request_prompt_approval must not read task events directly"
    );
}

#[test]
fn session_runtime_approved_tool_task_events_use_runtime_architecture() {
    let runtime = runtime_impl_source();
    let task_boundary = runtime_task_boundary_source();
    let body = task_boundary
        .split("async fn list_approved_tool_task_events(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn continue_approved_tool_model_loop")
                .next()
        })
        .expect("list approved tool task events body");

    assert!(
        body.contains("list_task_event_records") && body.contains("&task.task_id"),
        "RuntimeArchitecture list_approved_tool_task_events should load raw task events through its task service facade"
    );
    assert!(
        !runtime.contains("async fn list_approved_tool_task_events("),
        "compatibility facade must not own approved tool task-event loading"
    );
    assert!(
        !body.contains("task_event_store"),
        "list_approved_tool_task_events must not read task events directly"
    );
}

#[test]
fn session_runtime_prepare_submit_session_uses_runtime_architecture() {
    let model_boundary = runtime_model_boundary_source();
    let body = model_boundary
        .split("async fn prepare_submit_session(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn resolve_submit_skill_attachments")
                .next()
        })
        .expect("prepare submit session body");

    assert!(
        body.contains("self.session_service().get_record(&session_id)"),
        "RuntimeArchitecture prepare_submit_session should load sessions directly through SessionService"
    );
    assert!(
        !app_source("app/composition.rs").contains("async fn get_session_record("),
        "RuntimeArchitecture must not retain pass-through get_session_record wrapper"
    );
    assert!(
        !body.contains("session_store"),
        "prepare_submit_session must not read sessions directly"
    );
}

#[test]
fn turn_service_has_bounded_prompt_context_sources_dependency() {
    let turn_service = app_source("app/services/turn.rs");
    assert!(
        turn_service.contains("PromptContextSources"),
        "TurnService must depend on the bounded read-only prompt context source contract"
    );
    assert!(
        turn_service.contains("context_sources: Option<Arc<dyn PromptContextSources>>"),
        "TurnServiceDeps must carry prompt context sources as an object-safe boundary"
    );
    assert!(
        !turn_service.contains("SessionRuntimeAppService"),
        "TurnService must not read prompt context through compatibility runtime"
    );
    assert!(
        turn_service.contains("load_prompt_context"),
        "TurnService must expose a bounded prompt context loading entrypoint"
    );
    assert!(
        turn_service.contains(".load(input).await"),
        "TurnService must consume PromptContextSources instead of only wiring it"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("context_sources: Some("),
        "RuntimeServices must wire a prompt context source provider into TurnService"
    );
    assert!(
        composition.contains("async fn load_prompt_context"),
        "RuntimeArchitecture must expose an internal prompt context loading entrypoint"
    );
    assert!(
        composition.contains("self.services.turn.load_prompt_context(input).await"),
        "RuntimeArchitecture prompt context loading must delegate through TurnService"
    );
}

#[test]
fn prompt_context_service_owns_read_only_profile_memory_sources() {
    let source = app_source("app/services/prompt_context.rs");
    for source_port in [
        "MemoryStorePort",
        "MemoryEvidenceStorePort",
        "ProfileFactStorePort",
        "SkillRegistryStorePort",
    ] {
        assert!(
            source.contains(source_port),
            "PromptContextService must own read-only source port: {source_port}"
        );
    }
    assert!(
        source.contains("list_active_profile_facts_for_context"),
        "PromptContextService must load active profile facts for prompt context"
    );
    assert!(
        source.contains("impl PromptContextSources for PromptContextService"),
        "PromptContextService must implement the object-safe prompt context contract"
    );
}

#[test]
fn prompt_context_snapshot_uses_runtime_prompt_context_sources() {
    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("load_prompt_context"),
        "prompt context snapshot construction must load sources through RuntimeArchitecture"
    );
    assert!(
        composition.contains("prompt_context_sources.profile_facts"),
        "profile facts must come from PromptContextSources"
    );
    assert!(
        composition.contains("prompt_context_sources.skill_blocks"),
        "lifecycle skill blocks must come from PromptContextSources"
    );
    assert!(
        composition.contains("prompt_context_sources.memory_evidence"),
        "prompt memory evidence must come from PromptContextSources"
    );
    assert!(
        composition.contains("prompt_context_sources.memory_recall_state"),
        "memory recall state must come from PromptContextSources"
    );
    assert!(
        composition.contains("prompt_context_sources.memory_recall_citations"),
        "memory recall citations must come from PromptContextSources"
    );
    let prompt_snapshot_body = composition
        .split("async fn build_prompt_context_snapshot_from_parts")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn transition_task_and_record_runtime_event")
                .next()
        })
        .expect("prompt context snapshot body");
    assert!(
        !prompt_snapshot_body.contains("recall_memories_for_context"),
        "prompt snapshot construction must not call memory recall directly"
    );
}

#[test]
fn prompt_execution_workflow_module_exists_and_runtime_delegates_to_it() {
    let workflow = app_source("session/workflow/prompt_execution.rs");
    assert!(
        workflow.contains("PromptExecutionWorkflow"),
        "prompt execution workflow must expose a migration container"
    );

    let session_mod = app_source("session/mod.rs");
    assert!(
        session_mod.contains("pub mod prompt_execution"),
        "session workflow module must register prompt_execution"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("prompt_execution::")
            || composition.contains("PromptExecutionWorkflow::"),
        "RuntimeArchitecture must delegate prompt execution behavior to workflow module"
    );
    assert!(
        workflow.contains("channel_prompt_evidence_snapshot"),
        "prompt execution workflow must own channel prompt evidence snapshot construction"
    );
    assert!(
        workflow.contains("channel_prompt_evidence_recorded_payload"),
        "prompt execution workflow must own channel prompt evidence recorded payload construction"
    );
    assert!(
        workflow.contains("gateway_ingress_received_payload"),
        "prompt execution workflow must own gateway ingress payload construction"
    );
    assert!(
        workflow.contains("user_prompt_submitted_payload"),
        "prompt execution workflow must own user prompt submitted payload construction"
    );
    assert!(
        !workflow.contains("task_created_payload"),
        "prompt execution workflow must not own task-created payload construction after task planning migration"
    );
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("TaskCreatedPayload"),
        "TaskService must own prompt task-created payload construction"
    );
    assert!(
        workflow.contains("skill_context_skipped_payload"),
        "prompt execution workflow must own skill context skipped payload construction"
    );
    assert!(
        workflow.contains("skill_context_attached_payload"),
        "prompt execution workflow must own skill context attached payload construction"
    );
    assert!(
        workflow.contains("prompt_guard_verdict_recorded_payload"),
        "prompt execution workflow must own prompt guard verdict payload construction"
    );
    assert!(
        workflow.contains("model_call_started_payload"),
        "prompt execution workflow must own model call started payload construction"
    );
    assert!(
        workflow.contains("provider_error_classified_payload"),
        "prompt execution workflow must own provider error classified payload construction"
    );
    assert!(
        workflow.contains("model_call_completed_payload"),
        "prompt execution workflow must own model call completed payload construction"
    );
    assert!(
        workflow.contains("assistant_delta_payload"),
        "prompt execution workflow must own assistant delta payload construction"
    );
    assert!(
        workflow.contains("assistant_thinking_delta_payload"),
        "prompt execution workflow must own assistant thinking delta payload construction"
    );
    assert!(
        workflow.contains("provider_usage_recorded_payload"),
        "prompt execution workflow must own provider usage payload construction"
    );
    assert!(
        workflow.contains("provider_cost_estimated_payload"),
        "prompt execution workflow must own provider cost payload construction"
    );
    assert!(
        workflow.contains("assistant_turn_completed_payload"),
        "prompt execution workflow must own assistant turn completed payload construction"
    );
    assert!(
        workflow.contains("task_state_changed_payload"),
        "prompt execution workflow must own task state changed payload construction"
    );
    assert!(
        workflow.contains("approval_required_payload"),
        "prompt execution workflow must own approval required payload construction"
    );
    assert!(
        workflow.contains("context_signal_emitted_payload"),
        "prompt execution workflow must own hot-path context signal payload construction"
    );
    assert!(
        workflow.contains("memory_write_context_signal_emitted_payload"),
        "prompt execution workflow must own memory write context signal payload construction"
    );
    assert!(
        workflow.contains("draft_follow_up_resume_blocked_payload"),
        "prompt execution workflow must own draft follow-up blocked payload construction"
    );
    assert!(
        workflow.contains("draft_follow_up_resume_created_payload"),
        "prompt execution workflow must own draft follow-up created payload construction"
    );
    assert!(
        workflow.contains("draft_follow_up_resume_approval_escalated_payload"),
        "prompt execution workflow must own draft follow-up approval payload construction"
    );
    let composition = app_source("app/composition.rs");
    let prompt_execution = app_source("app/services/prompt_execution.rs");
    let submit_body = prompt_execution
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("self.execute_prepared_task_submit").next())
        .expect("submit prompt body");
    let evidence_body = composition
        .split("async fn record_submit_evidence")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_submit_user_prompt").next())
        .expect("submit evidence helper body");
    let user_prompt_body = composition
        .split("async fn record_submit_user_prompt")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_submit_skill_context").next())
        .expect("submit user prompt helper body");
    let skill_context_body = composition
        .split("async fn record_submit_skill_context")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn build_prompt_context_snapshot_from_loaded_context")
                .next()
        })
        .expect("submit skill context helper body");
    assert!(
        evidence_body.contains("PromptExecutionWorkflow::channel_prompt_evidence_snapshot"),
        "submit evidence helper must delegate channel evidence snapshot construction to workflow"
    );
    assert!(
        !evidence_body.contains("ChannelPromptEvidenceSnapshot {"),
        "submit evidence helper must not construct channel evidence snapshots inline"
    );
    assert!(
        evidence_body.contains("PromptExecutionWorkflow::channel_prompt_evidence_recorded_payload"),
        "submit evidence helper must delegate channel evidence recorded payload construction to workflow"
    );
    assert!(
        !evidence_body.contains("ChannelPromptEvidenceRecordedPayload {"),
        "submit evidence helper must not construct channel evidence recorded payloads inline"
    );
    assert!(
        evidence_body.contains("PromptExecutionWorkflow::gateway_ingress_received_payload"),
        "submit evidence helper must delegate gateway ingress payload construction to workflow"
    );
    assert!(
        !evidence_body.contains("GatewayIngressReceivedPayload {"),
        "submit evidence helper must not construct gateway ingress payloads inline"
    );
    assert!(
        user_prompt_body.contains("PromptExecutionWorkflow::user_prompt_with_memory_provenance"),
        "submit user prompt helper must delegate user prompt submitted payload construction to workflow"
    );
    assert!(
        !user_prompt_body.contains("UserPromptSubmittedPayload {"),
        "submit user prompt helper must not construct user prompt submitted payloads inline"
    );
    assert!(
        !submit_body.contains("PromptExecutionWorkflow::task_created_payload"),
        "submit flow must not own prompt task-created payload construction after task planning migration"
    );
    assert!(
        !submit_body.contains("TaskCreatedPayload {"),
        "submit flow must not construct prompt task created payloads inline"
    );
    assert!(
        skill_context_body.contains("PromptExecutionWorkflow::skill_context_skipped_payload"),
        "submit skill context helper must delegate skipped payload construction to workflow"
    );
    assert!(
        !skill_context_body.contains("SkillContextSkippedPayload {"),
        "submit skill context helper must not construct skipped payloads inline"
    );
    assert!(
        skill_context_body.contains("PromptExecutionWorkflow::skill_context_attached_payload"),
        "submit skill context helper must delegate attached payload construction to workflow"
    );
    assert!(
        !skill_context_body.contains("SkillContextAttachedPayload {"),
        "submit skill context helper must not construct attached payloads inline"
    );
    let guard_body = composition
        .split("async fn evaluate_prompt_guard_for_task")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_submit_evidence").next())
        .expect("prompt guard evaluation body");
    assert!(
        guard_body.contains("PromptExecutionWorkflow::prompt_guard_verdict_recorded_payload"),
        "prompt guard evaluation must delegate verdict payload construction to workflow"
    );
    assert!(
        !guard_body.contains("PromptGuardVerdictRecordedPayload {"),
        "prompt guard evaluation must not construct verdict payloads inline"
    );
    let engine = app_source("app/services/prompt_execution.rs");
    let engine_model_loop_body = engine
        .split("async fn execute_model_turn_loop")
        .nth(1)
        .and_then(|tail| tail.split("async fn prepare_inline_submit").next())
        .expect("engine model turn loop body");
    assert!(
        engine_model_loop_body.contains("ModelCallStartService::prepare_model_call_start"),
        "model turn loop must delegate model call started event recording to ModelCallStartService"
    );
    assert!(
        !engine_model_loop_body.contains("PromptExecutionWorkflow::model_call_started_payload")
            && !engine_model_loop_body.contains("ModelCallStartedPayload {"),
        "model turn loop must not construct model call started payloads inline"
    );
    let model_call_start_service = app_source("app/services/model_call_start.rs");
    let model_call_start_service_body = model_call_start_service
        .split("impl ModelCallStartService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelCallStartOrchestrator").next())
        .expect("model call start service body");
    assert!(
        model_call_start_service_body
            .contains("PromptExecutionWorkflow::model_call_started_payload"),
        "model call start service must delegate model call started payload construction to workflow"
    );
    assert!(
        model_call_start_service_body
            .contains("PromptExecutionWorkflow::provider_error_classified_payload"),
        "model call start service must delegate provider error payload construction to workflow"
    );
    assert!(
        !model_call_start_service_body.contains("ModelCallStartedPayload {")
            && !model_call_start_service_body.contains("ProviderErrorClassifiedPayload {"),
        "model call start service must not construct payloads inline"
    );
    let model_boundary = runtime_model_boundary_source();
    let prompt_submit_impl = model_boundary
        .split("impl PromptSubmitExecutor for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("PromptSubmitExecutor impl body");
    for forbidden in [
        "PromptExecutionWorkflow::model_call_started_payload",
        "PromptExecutionWorkflow::provider_error_classified_payload",
        "async fn record_model_call_started",
        "async fn handle_unsupported_model_tools",
        "async fn prepare_model_call_start",
        "async fn resolve_visible_tools",
    ] {
        assert!(
            !prompt_submit_impl.contains(forbidden),
            "PromptSubmitExecutor boundary must not own migrated model-call-start hooks: {forbidden}"
        );
    }
    let retry_service = app_source("app/services/model_completion_retry.rs");
    let completion_retry_service_body = retry_service
        .split("impl ModelCompletionReliabilityService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelCompletionRetryOrchestrator").next())
        .expect("model completion retry service body");
    assert!(
        completion_retry_service_body
            .contains("PromptExecutionWorkflow::provider_error_classified_payload"),
        "model completion retry service must delegate provider error payload construction to workflow"
    );
    assert!(
        !completion_retry_service_body.contains("ProviderErrorClassifiedPayload {"),
        "model completion retry service must not construct provider error payloads inline"
    );
    let tool_boundary = runtime_tool_boundary_source();
    let tool_calls_runtime_port_body = tool_boundary
        .split("impl ModelToolCallRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("tool calls runtime port adapter body");
    assert!(
        tool_calls_runtime_port_body
            .contains("PromptExecutionWorkflow::model_call_completed_payload"),
        "tool calls runtime port adapter must delegate model call completed payload construction to workflow"
    );
    assert!(
        !tool_calls_runtime_port_body.contains("ModelCallCompletedPayload {"),
        "tool calls runtime port adapter must not construct model call completed payloads inline"
    );
    let model_assistant_completion_service =
        app_source("app/services/model_assistant_completion.rs");
    let assistant_persist_body = model_assistant_completion_service
        .split("impl ModelAssistantCompletionService")
        .nth(1)
        .and_then(|tail| {
            tail.split("impl ModelAssistantCompletionOrchestrator")
                .next()
        })
        .expect("model assistant completion service body");
    assert!(
        assistant_persist_body.contains("PromptExecutionWorkflow::model_call_completed_payload"),
        "assistant turn persistence must delegate model call completed payload construction to workflow"
    );
    assert!(
        !assistant_persist_body.contains("ModelCallCompletedPayload {"),
        "assistant turn persistence must not construct model call completed payloads inline"
    );
    let assistant_completion_service_body = assistant_persist_body;
    assert!(
        assistant_completion_service_body
            .contains("PromptExecutionWorkflow::assistant_delta_payload"),
        "model assistant completion service must own assistant delta payload construction"
    );
    assert!(
        assistant_completion_service_body
            .contains("PromptExecutionWorkflow::model_call_completed_payload"),
        "model assistant completion service must own model call completed payload construction"
    );
    assert!(
        assistant_completion_service_body
            .contains("PromptExecutionWorkflow::assistant_turn_completed_payload"),
        "model assistant completion service must own assistant turn completed payload construction"
    );
    assert!(
        !assistant_completion_service_body.contains("AssistantDeltaPayload {")
            && !assistant_completion_service_body.contains("ModelCallCompletedPayload {")
            && !assistant_completion_service_body.contains("AssistantTurnCompletedPayload {"),
        "model assistant completion service must not construct payloads inline"
    );
    let model_boundary = runtime_model_boundary_source();
    let assistant_completion_port_body = model_boundary
        .split("impl ModelAssistantCompletionRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model assistant completion runtime port adapter body");
    for forbidden in [
        "PromptExecutionWorkflow::assistant_delta_payload",
        "PromptExecutionWorkflow::model_call_completed_payload",
        "PromptExecutionWorkflow::assistant_turn_completed_payload",
    ] {
        assert!(
            !assistant_completion_port_body.contains(forbidden),
            "model assistant completion runtime port adapter must not own payload construction: {forbidden}"
        );
    }
    let chat_request_runtime_port_body = model_boundary
        .split("impl ModelChatRequestRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("chat model request runtime port adapter body");
    let model_chat_request_service = app_source("app/services/model_chat_request.rs");
    assert!(
        model_chat_request_service.contains("PromptExecutionWorkflow::assistant_delta_payload"),
        "model chat request service must own assistant delta payload construction"
    );
    assert!(
        !chat_request_runtime_port_body
            .contains("PromptExecutionWorkflow::assistant_delta_payload"),
        "chat model request runtime port adapter must not own assistant delta payload construction"
    );
    assert!(
        !chat_request_runtime_port_body.contains("AssistantDeltaPayload {"),
        "chat model request runtime port adapter must not construct assistant delta payloads inline"
    );
    assert!(
        model_chat_request_service
            .contains("PromptExecutionWorkflow::assistant_thinking_delta_payload"),
        "model chat request service must own assistant thinking delta payload construction"
    );
    assert!(
        !chat_request_runtime_port_body
            .contains("PromptExecutionWorkflow::assistant_thinking_delta_payload"),
        "chat model request runtime port adapter must not own assistant thinking delta payload construction"
    );
    assert!(
        !chat_request_runtime_port_body.contains("AssistantThinkingDeltaPayload {"),
        "chat model request runtime port adapter must not construct assistant thinking delta payloads inline"
    );
    assert!(
        assistant_persist_body.contains("PromptExecutionWorkflow::assistant_delta_payload"),
        "assistant turn persistence must delegate assistant delta payload construction to workflow"
    );
    assert!(
        !assistant_persist_body.contains("AssistantDeltaPayload {"),
        "assistant turn persistence must not construct assistant delta payloads inline"
    );
    let provider_usage_body = composition
        .split("async fn record_provider_usage_and_cost")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("provider usage and cost body");
    assert!(
        provider_usage_body.contains("PromptExecutionWorkflow::provider_usage_recorded_payload"),
        "provider usage recording must delegate usage payload construction to workflow"
    );
    assert!(
        !provider_usage_body.contains("ProviderUsageRecordedPayload {"),
        "provider usage recording must not construct usage payloads inline"
    );
    assert!(
        provider_usage_body.contains("PromptExecutionWorkflow::provider_cost_estimated_payload"),
        "provider usage recording must delegate cost payload construction to workflow"
    );
    assert!(
        !provider_usage_body.contains("ProviderCostEstimatedPayload {"),
        "provider usage recording must not construct cost payloads inline"
    );
    assert!(
        assistant_persist_body
            .contains("PromptExecutionWorkflow::assistant_turn_completed_payload"),
        "assistant turn persistence must delegate assistant turn completed payload construction to workflow"
    );
    assert!(
        !assistant_persist_body.contains("AssistantTurnCompletedPayload {"),
        "assistant turn persistence must not construct assistant turn completed payloads inline"
    );
    let task_state_body = composition
        .split("async fn append_task_state_changed_event")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn transition_task_and_record_runtime_event")
                .next()
        })
        .expect("task state changed event body");
    assert!(
        task_state_body.contains("PromptExecutionWorkflow::task_state_changed_payload"),
        "task state event helper must delegate task state payload construction to workflow"
    );
    assert!(
        !task_state_body.contains("TaskStateChangedPayload {"),
        "task state event helper must not construct task state payloads inline"
    );
    let approval_body = method_body(&composition, "create_prompt_approval_request");
    assert!(
        approval_body.contains("crate::app::scoped_approval_handoff::scoped_approval_required_projection"),
        "approval prompt must delegate payload construction to the scoped approval projection"
    );
    assert!(
        !approval_body.contains("ApprovalRequiredPayload {"),
        "approval prompt must not construct approval required payloads inline"
    );
    let context_signal_body = composition
        .split("async fn emit_context_signal")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_provider_usage_and_cost").next())
        .expect("context signal body");
    assert!(
        context_signal_body.contains("PromptExecutionWorkflow::context_signal_emitted_payload"),
        "context signal helper must delegate hot-path context signal payload construction to workflow"
    );
    assert!(
        !context_signal_body.contains("ContextSignalEmittedPayload {"),
        "context signal helper must not construct context signal payloads inline"
    );
    let memory_service = app_source("app/services/memory.rs");
    let memory_write_body = memory_service
        .split("pub(crate) async fn attempt_session_memory_write_for_test")
        .nth(1)
        .and_then(|tail| tail.split("async fn list_memory_evidence").next())
        .expect("memory write diagnostic body");
    assert!(
        memory_write_body
            .contains("PromptExecutionWorkflow::memory_write_context_signal_emitted_payload"),
        "memory write diagnostic path must delegate context signal payload construction to workflow from MemoryService"
    );
    assert!(
        !memory_write_body.contains("ContextSignalEmittedPayload {"),
        "memory write diagnostic path must not construct context signal payloads inline"
    );
    let stewardship_service = app_source("app/services/stewardship.rs");
    let draft_resume_body = stewardship_service
        .split("pub(crate) async fn execute_draft_resume_handoff")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn evaluate_follow_up_triggers")
                .next()
        })
        .expect("draft resume owner body");
    assert!(
        draft_resume_body
            .contains("PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload"),
        "draft resume flow must delegate blocked payload construction to workflow from StewardshipService"
    );
    assert!(
        !draft_resume_body.contains("DraftFollowUpResumeBlockedPayload {"),
        "draft resume flow must not construct blocked payloads inline"
    );
    assert!(
        draft_resume_body
            .contains("PromptExecutionWorkflow::draft_follow_up_resume_created_payload"),
        "draft resume flow must delegate created payload construction to workflow"
    );
    assert!(
        !draft_resume_body.contains("DraftFollowUpResumeCreatedPayload {"),
        "draft resume flow must not construct created payloads inline"
    );
    assert!(
        draft_resume_body
            .contains("PromptExecutionWorkflow::draft_follow_up_resume_approval_escalated_payload"),
        "draft resume flow must delegate approval escalation payload construction to workflow"
    );
    assert!(
        !draft_resume_body.contains("DraftFollowUpResumeApprovalEscalatedPayload {"),
        "draft resume flow must not construct approval escalation payloads inline"
    );
    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("legacy_submit_prompt"),
        "Task 9 must not create permanent legacy prompt execution paths"
    );
}

#[test]
fn stewardship_handoff_boundary_is_thin_after_m4() {
    let handoff = runtime_stewardship_handoff_boundary_source();
    let draft_resume_impl = handoff
        .split("impl DraftFollowUpResumeHandoff for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| {
            tail.split("impl ScheduledAutomationHandoff for RuntimeArchitecture")
                .next()
        })
        .expect("DraftFollowUpResumeHandoff RuntimeArchitecture impl body");
    assert!(
        draft_resume_impl.contains("stewardship_service()")
            && draft_resume_impl
                .contains("execute_draft_resume_handoff(self, follow_up, goal, request, None)"),
        "DraftFollowUpResumeHandoff boundary impl must delegate to the stewardship owner service"
    );

    for forbidden in [
        "PromptGuardRequest",
        "PromptExecutionWorkflow::",
        "DraftFollowUpResumeSnapshot {",
        "execute_prepared_submit_for_session",
        "append_runtime_event",
        "record_goal_memory_link",
        ".handles.",
    ] {
        assert!(
            !draft_resume_impl.contains(forbidden),
            "DraftFollowUpResumeHandoff boundary impl must not own draft-resume workflow body token {forbidden}"
        );
    }
}

#[test]
fn approved_tool_continuation_is_owned_by_tool_runtime_contract() {
    if legacy_facade_deleted() {
        return;
    }
    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("execute_approved"),
        "approved tool continuation must go through ToolRuntime"
    );
    assert!(
        contracts.contains("ApprovedToolContinuationInput"),
        "approved continuation input must be a shared core DTO"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("async fn execute_allowed_tool_request"),
        "compatibility runtime must not retain approved tool execution implementation"
    );
}

#[test]
fn prompt_execution_engine_is_wired_through_bounded_service_contracts() {
    let services_mod = app_source("app/services/mod.rs");
    assert!(
        services_mod.contains("pub(crate) mod prompt_execution;"),
        "service module registry must expose prompt execution engine"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("trait SessionRuntimeReader: Send + Sync"),
        "SessionRuntimeReader must exist as a bounded session read contract"
    );
    assert!(
        contracts.contains("trait ModelTurnGateway: Send + Sync"),
        "ModelTurnGateway must exist as a bounded turn contract"
    );
    assert!(
        contracts.contains("trait RuntimeSideEffects: Send + Sync"),
        "RuntimeSideEffects must exist as a staged side-effects contract"
    );
    assert!(
        contracts.contains("trait TaskCommands: Send + Sync"),
        "TaskCommands must exist as a bounded task command contract"
    );
    assert!(
        contracts.contains("trait ApprovalCommands: Send + Sync"),
        "ApprovalCommands must exist as a bounded approval command contract"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("pub prompt_execution: Arc<PromptExecutionEngine>"),
        "RuntimeServices must carry a shared prompt execution engine handle"
    );

    let coordinator = app_source("app/coordinator.rs");
    assert!(
        !coordinator.contains("execute_model_turn_loop")
            && !coordinator.contains("submit_prompt_for_session"),
        "RuntimeCoordinator must not own model/tool loop implementation"
    );

    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("struct PromptExecutionEngine"),
        "PromptExecutionEngine source must exist"
    );
    assert!(
        !engine.contains("pub sessions: Arc<dyn SessionRuntimeReader>")
            && !engine.contains("pub journal: Arc<dyn RuntimeEventJournal>")
            && !engine.contains("pub context_sources: Arc<dyn PromptContextSources>")
            && !engine.contains("pub approvals: Arc<dyn ApprovalCommands>")
            && !engine.contains("pub turns: Arc<dyn ModelTurnGateway>")
            && !engine.contains("pub tasks: Arc<dyn TaskCommands>")
            && !engine.contains("pub tools: Arc<dyn ToolRuntime>")
            && !engine.contains("pub side_effects: Arc<dyn RuntimeSideEffects>"),
        "PromptExecutionEngine deps must drop direct session reads, task commands, tool runtime, unused journal/context sources, approval request, model turn gateway, and terminal side-effect dependencies"
    );
    assert!(
        !engine.contains("StorePort") && !engine.contains("zen_agent_ports"),
        "PromptExecutionEngine must not depend on external store ports"
    );
    assert!(
        !engine.contains("SessionRuntimeAppService")
            && !engine.contains("RuntimeArchitecture")
            && !engine.contains("RuntimeServices"),
        "PromptExecutionEngine must not depend on compatibility runtime containers"
    );
}

#[test]
fn runtime_side_effects_boundary_replaces_core_runtime_observers_in_core_services() {
    let turn_service = app_source("app/services/turn.rs");
    assert!(
        turn_service.contains("RuntimeSideEffects"),
        "TurnService must depend on RuntimeSideEffects"
    );
    assert!(
        !turn_service.contains("CoreRuntimeObservers"),
        "TurnService must not keep the legacy CoreRuntimeObservers boundary"
    );

    let tool_service = app_source("app/services/tool.rs");
    let tool_outcome = app_source("app/services/tool/container_dispatcher/outcome.rs");
    assert!(
        tool_service.contains("RuntimeSideEffects"),
        "ToolService must depend on RuntimeSideEffects"
    );
    assert!(
        !tool_service.contains("CoreRuntimeObservers"),
        "ToolService must not keep the legacy CoreRuntimeObservers boundary"
    );
    assert!(
        tool_outcome.contains("on_post_tool_use"),
        "ToolService must call staged post-tool side effects through RuntimeSideEffects"
    );
}

#[test]
fn tool_execution_outcomes_expose_task_transition_recommendations() {
    let core_types = app_source("app/core_types.rs");
    assert!(
        core_types.contains("struct TaskTransitionRecommendation"),
        "core tool runtime DTOs must define a task transition recommendation shape"
    );
    assert!(
        core_types
            .contains("pub recommended_task_transition: Option<TaskTransitionRecommendation>"),
        "registered tool execution outcome must expose a recommended task transition"
    );

    let tool_service = app_source("app/services/tool.rs");
    let tool_outcome = app_source("app/services/tool/container_dispatcher/outcome.rs");
    assert!(
        tool_outcome.contains("recommended_task_transition: Some(")
            && tool_outcome.contains("TaskTransitionRecommendation::tool_execution_finished()"),
        "ToolService must populate transition recommendations in executed outcomes"
    );
    let tool_service_all = format!("{tool_service}\n{tool_outcome}");
    assert!(
        !tool_service_all.contains(
            "transition_task_and_record_runtime_event(\n                &session.session_id,\n                waiting_task,\n                TaskLifecycleState::Executing"
        ),
        "ToolService success path must not directly apply the final executing transition"
    );
}

#[test]
fn runtime_services_wire_real_runtime_side_effects_into_core_workflow() {
    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("struct RuntimeSideEffectBridge"),
        "RuntimeServices must build a real RuntimeSideEffects bridge"
    );
    assert!(
        composition.contains("impl RuntimeSideEffects for RuntimeSideEffectBridge"),
        "RuntimeSideEffectBridge must implement the staged side-effects contract"
    );
    assert!(
        composition.contains("side_effects: Some(side_effects.clone())"),
        "ToolService and TurnService must receive the shared RuntimeSideEffects bridge"
    );
    assert!(
        !composition.contains("side_effects: side_effects.clone()"),
        "PromptExecutionEngine must not receive RuntimeSideEffects after terminal observation moved behind executor"
    );
    assert!(
        !composition.contains("NoopRuntimeSideEffects"),
        "RuntimeServices must not wire NoopRuntimeSideEffects into the core workflow"
    );
}

#[test]
fn prompt_execution_engine_owns_recommended_tool_transition_application() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("apply_recommended_tool_transition"),
        "PromptExecutionEngine must own recommended tool transition application"
    );
    assert!(
        engine.contains("recommended_task_transition.take()"),
        "PromptExecutionEngine must consume transition recommendations exactly once"
    );
    assert!(
        engine.contains(".apply_recommended_tool_transition(")
            && !engine.contains(".deps.tasks")
            && !engine.contains("TaskCommands"),
        "PromptExecutionEngine must route recommended transitions through the submit executor"
    );
    assert!(
        engine.contains(".apply_tool_transition_intent(")
            && !engine.contains("mark_tool_requested")
            && !engine.contains("mark_tool_failed")
            && !engine.contains("mark_task_failed"),
        "PromptExecutionEngine must route tool transition intents through the submit executor"
    );
    assert!(
        engine.contains("observe_terminal_task") && !engine.contains(".deps.side_effects"),
        "PromptExecutionEngine must delegate terminal task side effects through the submit executor"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("async fn apply_recommended_tool_transition")
            && composition.contains(".apply_recommended_task_transition("),
        "RuntimeArchitecture should expose the submit-executor recommended transition port"
    );

    assert!(
        composition.contains(".prompt_execution")
            && composition
                .contains(".apply_recommended_tool_transition(executor, session_id, outcome)"),
        "RuntimeArchitecture must route recommended transition application through PromptExecutionEngine"
    );
}

#[test]
fn runtime_architecture_routes_tool_execution_through_prompt_execution_engine() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("execute_tool_call")
            && engine.contains("execute_approved_tool_call")
            && engine.contains(".execute_tool_call(")
            && engine.contains(".execute_approved_tool_call(")
            && !engine.contains(".deps.tools"),
        "PromptExecutionEngine must expose tool execution entrypoints through the submit executor"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains(".prompt_execution")
            && composition.contains(".execute_tool_call(executor, input)")
            && composition.contains(".prompt_execution")
            && composition.contains(".execute_approved_tool_call(executor, input)"),
        "RuntimeArchitecture tool execution methods must route through PromptExecutionEngine"
    );
    assert!(
        !composition.contains("ToolService as crate::app::contracts::ToolRuntime>::execute")
            && !composition
                .contains("ToolService as crate::app::contracts::ToolRuntime>::execute_approved"),
        "RuntimeArchitecture must not bypass PromptExecutionEngine for tool execution"
    );
}

#[test]
fn coordinator_submit_flow_is_routed_through_prompt_execution_engine() {
    if legacy_facade_deleted() {
        return;
    }
    let coordinator = app_source("app/coordinator.rs");
    assert!(
        coordinator.contains("pub(crate) async fn submit_prompt("),
        "RuntimeCoordinator must expose the default submit entrypoint"
    );
    assert!(
        coordinator.contains("pub(crate) async fn submit_prompt_with_skills("),
        "RuntimeCoordinator must expose the skill-aware submit entrypoint"
    );
    assert!(
        coordinator.contains(".prompt_execution")
            && coordinator.contains(".execute_submit(")
            && coordinator.contains(".execute_submit_with_skills("),
        "RuntimeCoordinator submit methods must delegate to PromptExecutionEngine"
    );

    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("pub(crate) async fn execute_submit("),
        "PromptExecutionEngine must expose the default submit executor"
    );
    assert!(
        engine.contains("pub(crate) async fn execute_submit_with_skills("),
        "PromptExecutionEngine must expose the skill-aware submit executor"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("self.coordinator")
            && composition.contains(".submit_prompt(executor, session_id, prompt_text)")
            && composition.contains(
                ".submit_prompt_with_skills(executor, session_id, prompt_text, skill_names)"
            ),
        "RuntimeArchitecture must route public submit calls through RuntimeCoordinator"
    );

    let runtime = runtime_impl_source();
    let public_submit_body = runtime
        .split("pub async fn submit_prompt(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn submit_prompt_with_skills").next())
        .expect("public submit prompt body");
    assert!(
        runtime_body_uses_architecture(public_submit_body)
            && public_submit_body.contains(".submit_prompt(")
            && public_submit_body.contains("session_id")
            && public_submit_body.contains("prompt_text"),
        "SessionRuntimeAppService::submit_prompt must forward through RuntimeArchitecture"
    );
    let public_submit_with_skills_body = runtime
        .split("pub async fn submit_prompt_with_skills(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn submit_gateway_prompt").next())
        .expect("public skill-aware submit body");
    assert!(
        runtime_body_uses_architecture(public_submit_with_skills_body)
            && public_submit_with_skills_body.contains(".submit_prompt_with_skills("),
        "SessionRuntimeAppService::submit_prompt_with_skills must forward through RuntimeArchitecture"
    );
}

#[test]
fn prompt_execution_engine_owns_submit_session_preparation() {
    let engine = app_source("app/services/prompt_execution.rs");
    let execute_submit_body = engine
        .split("pub(crate) async fn admit_submit_through_skills")
        .nth(1)
        .and_then(|tail| tail.split("async fn execute_prepared_task_submit").next())
        .expect("prompt execution admission body");
    assert!(
        execute_submit_body.contains("prepare_submit_session(PreparedSubmitSessionInput {")
            && execute_submit_body.contains("let session = prepared_session.session;"),
        "PromptExecutionEngine must delegate submit session lookup and lifecycle checks through typed preparation"
    );
    for forbidden in [
        ".sessions.get_session",
        "SessionLifecycleState::Interrupted",
        "session not found",
        "session interrupted",
    ] {
        assert!(
            !execute_submit_body.contains(forbidden),
            "PromptExecutionEngine public submit path must not inline session preparation detail: {forbidden}"
        );
    }
    assert!(
        engine.contains(".resolve_submit_skill_attachments(&session, &skill_names)")
            && engine.contains(".execute_prepared_task_submit(")
            && engine.contains("PreparedPromptSubmit {"),
        "PromptExecutionEngine must orchestrate skill resolution before prepared submit execution"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("prepare_submit_session")
            && contracts.contains("PreparedSubmitSessionInput")
            && contracts.contains("PreparedSubmitSessionOutcome")
            && contracts.contains("resolve_submit_skill_attachments")
            && contracts.contains("load_submit_prompt_context"),
        "PromptSubmitExecutor must expose typed session preparation hooks"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("async fn legacy_execute_submit_with_skills"),
        "legacy skill-aware submit hook must be deleted after engine owns session preparation"
    );
    assert!(
        !runtime.contains("async fn execute_model_prompt_remainder"),
        "prepared submit compatibility hook must be deleted after engine owns model turn entry"
    );
}

#[test]
fn prompt_execution_engine_owns_public_prepared_submit_orchestration() {
    let engine = app_source("app/services/prompt_execution.rs");
    let execute_submit_body = engine
        .split("pub(crate) async fn admit_submit_through_skills")
        .nth(1)
        .and_then(|tail| tail.split("async fn execute_prepared_task_submit").next())
        .expect("prompt execution admission body");
    assert!(
        execute_submit_body
            .contains("load_submit_prompt_context(PreparedSubmitPromptContextInput {")
            && execute_submit_body.contains("let prompt_context = prompt_context.prompt_context;")
            && execute_submit_body.contains("create_submit_prompt_task(")
            && execute_submit_body.contains("prompt_text.clone()")
            && execute_submit_body.contains("turn_id"),
        "PromptExecutionEngine must load submit context through a typed input/outcome before delegating public prompt task creation"
    );
    assert!(
        !execute_submit_body.contains("load_submit_prompt_context(&session)"),
        "PromptExecutionEngine public submit path must not use untyped prompt-context loading"
    );
    assert!(
        !execute_submit_body.contains(".deps")
            || !execute_submit_body.contains(".tasks")
            || !execute_submit_body.contains(".create_prompt_task("),
        "PromptExecutionEngine public submit path must not create prompt tasks directly through TaskCommands"
    );
    for forbidden in [".deps.journal", ".deps.side_effects"] {
        assert!(
            !execute_submit_body.contains(forbidden),
            "PromptExecutionEngine public submit path must not directly use runtime event or side-effect deps: {forbidden}"
        );
    }
    assert!(
        execute_submit_body.contains("record_submit_user_prompt("),
        "PromptExecutionEngine must delegate public user prompt recording through the submit executor"
    );
    for forbidden in [
        "RuntimeEventKind::UserPromptSubmitted",
        "user_prompt_submitted_payload",
        "on_user_prompt_submitted",
        "observe_user_prompt_submitted",
    ] {
        assert!(
            !execute_submit_body.contains(forbidden),
            "PromptExecutionEngine public submit path must not inline user prompt detail: {forbidden}"
        );
    }
    assert!(
        execute_submit_body.contains("record_submit_skill_context("),
        "PromptExecutionEngine must delegate public skill context recording through the submit executor"
    );
    for forbidden in [
        "RuntimeEventKind::SkillContextSkipped",
        "RuntimeEventKind::SkillContextAttached",
        "skill_context_skipped_payload",
        "skill_context_attached_payload",
        "record_lifecycle_skill_attachment",
    ] {
        assert!(
            !execute_submit_body.contains(forbidden),
            "PromptExecutionEngine public submit path must not inline skill context detail: {forbidden}"
        );
    }
    assert!(
        engine.contains("PreparedSubmitUserPromptInput {")
            && engine.contains("PreparedSubmitPromptContextInput {")
            && engine.contains("PreparedSubmitSkillContextInput {"),
        "PromptExecutionEngine should pass typed submit inputs"
    );
    assert!(
        engine.contains(".execute_prepared_task_submit("),
        "PromptExecutionEngine must delegate only the remaining prepared task execution"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("load_submit_prompt_context")
            && contracts.contains("PreparedSubmitPromptContextInput")
            && contracts.contains("PreparedSubmitPromptContextOutcome")
            && contracts.contains("create_submit_prompt_task")
            && contracts.contains("record_submit_user_prompt")
            && contracts.contains("record_submit_skill_context"),
        "PromptSubmitExecutor must expose context-load and branch continuation hooks"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("async fn legacy_execute_prepared_submit"),
        "runtime must not keep the old broad prepared-submit compatibility hook"
    );
}

#[test]
fn prompt_execution_engine_owns_prepared_submit_branch_selection() {
    if legacy_facade_deleted() {
        return;
    }
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("resolve_prepared_submit_branch")
            && engine.contains("match branch")
            && engine.contains("PreparedTaskSubmitBranch::Background")
            && engine.contains("PreparedTaskSubmitBranch::Tool")
            && engine.contains("PreparedTaskSubmitBranch::Approval")
            && engine.contains("PreparedTaskSubmitBranch::Model"),
        "PromptExecutionEngine must own prepared submit branch selection"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("async fn execute_prepared_task_submit")
            && !runtime.contains("async fn execute_model_prompt_branch"),
        "runtime must not keep whole prepared-submit/model-branch dispatchers"
    );
}

#[test]
fn prompt_submit_executor_no_longer_exposes_prepared_task_submit_bridge() {
    if legacy_facade_deleted() {
        return;
    }
    let contracts = app_source("app/contracts.rs");
    let runtime = runtime_impl_source();

    assert!(
        !contracts.contains("execute_prepared_task_submit"),
        "PromptSubmitExecutor must not expose the old whole prepared-task submit bridge"
    );
    assert!(
        !runtime.contains("async fn execute_prepared_task_submit"),
        "session_runtime must not keep the old prepared-task submit branch dispatcher"
    );
}

#[test]
fn prompt_execution_engine_no_longer_delegates_branch_selection_to_runtime() {
    let contracts = app_source("app/contracts.rs");
    let runtime = runtime_impl_source();
    let engine = app_source("app/services/prompt_execution.rs");

    assert!(
        !contracts.contains("resolve_prepared_submit_branch"),
        "PromptSubmitExecutor must not expose prepared-submit branch selection"
    );
    assert!(
        !runtime.contains("async fn resolve_prepared_submit_branch"),
        "session_runtime must not own prepared-submit branch selection"
    );
    assert!(
        engine.contains("parse_background_echo_prompt")
            && engine.contains("parse_background_unsupported_prompt")
            && engine.contains("parse_tool_prompt")
            && engine.contains("parse_approval_prompt"),
        "PromptExecutionEngine must own prepared-submit branch parser calls"
    );
}

#[test]
fn prompt_submit_executor_no_longer_exposes_background_branch_bridge() {
    let contracts = app_source("app/contracts.rs");
    let runtime = runtime_impl_source();
    let engine = app_source("app/services/prompt_execution.rs");

    assert!(
        !contracts.contains("execute_background_prompt_branch"),
        "PromptSubmitExecutor must not expose a whole background-branch bridge"
    );
    assert!(
        !runtime.contains("async fn execute_background_prompt_branch"),
        "session_runtime must not keep a whole background-branch bridge"
    );
    assert!(
        contracts.contains("register_background_prompt")
            && engine.contains(".register_background_prompt("),
        "background branch should use the narrow background registration command"
    );
}

#[test]
fn prompt_submit_executor_no_longer_exposes_tool_branch_bridge() {
    let contracts = app_source("app/contracts.rs");
    let runtime = runtime_impl_source();
    let engine = app_source("app/services/prompt_execution.rs");

    assert!(
        !contracts.contains("execute_tool_prompt_branch"),
        "PromptSubmitExecutor must not expose a whole tool-branch bridge"
    );
    assert!(
        !runtime.contains("async fn execute_tool_prompt_branch"),
        "session_runtime must not keep a whole tool-branch bridge"
    );
    assert!(
        contracts.contains("execute_tool_prompt(") && engine.contains(".execute_tool_prompt("),
        "tool branch should use the narrow tool prompt execution command"
    );
}

#[test]
fn prompt_submit_executor_no_longer_exposes_approval_or_retired_tool_branch_bridges() {
    let contracts = app_source("app/contracts.rs");
    let runtime = runtime_impl_source();
    let engine = app_source("app/services/prompt_execution.rs");

    for forbidden in ["fail_retired_tool_alias", "execute_approval_prompt_branch"] {
        assert!(
            !contracts.contains(forbidden),
            "PromptSubmitExecutor must not expose whole-branch command: {forbidden}"
        );
        assert!(
            !runtime.contains(&format!("async fn {forbidden}")),
            "session_runtime must not keep whole-branch command: {forbidden}"
        );
    }
    assert!(
        contracts.contains("reject_retired_tool_alias")
            && engine.contains(".reject_retired_tool_alias(")
            && contracts.contains("request_prompt_approval")
            && engine.contains(".request_prompt_approval("),
        "retired-tool and approval branches should use narrow command names"
    );
}

#[test]
fn retired_tool_alias_rejection_uses_task_transition_input() {
    let model_boundary = runtime_model_boundary_source();
    let body = model_boundary
        .split("async fn reject_retired_tool_alias")
        .nth(1)
        .and_then(|tail| tail.split("async fn request_prompt_approval").next())
        .expect("retired tool alias rejection body");
    assert!(
        body.contains("TaskTransitionInput {")
            && body.contains("TaskLifecycleState::Failed")
            && body.contains("\"retired tool alias\""),
        "retired tool alias rejection should delegate task failure through a transition input"
    );
    for forbidden in ["task_event_store", ".transition_task("] {
        assert!(
            !body.contains(forbidden),
            "retired tool alias rejection must not inline task-event transition detail: {forbidden}"
        );
    }
}

#[test]
fn request_prompt_approval_uses_prepared_approval_request() {
    let model_boundary = runtime_model_boundary_source();
    let body = model_boundary
        .split("async fn request_prompt_approval")
        .nth(1)
        .and_then(|tail| tail.split("async fn prepare_model_prompt").next())
        .expect("request prompt approval body");
    assert!(
        body.contains("list_task_event_records")
            && body.contains("create_prompt_approval_request("),
        "request_prompt_approval should delegate through the RuntimeArchitecture approval request command"
    );
    for forbidden in ["task_event_store", "list_task_events("] {
        assert!(
            !body.contains(forbidden),
            "request_prompt_approval must not inline task-event loading: {forbidden}"
        );
    }
}

#[test]
fn approval_prompt_helper_uses_narrow_command_name() {
    let composition = app_source("app/composition.rs");
    assert!(
        !composition.contains("async fn execute_approval_prompt"),
        "RuntimeArchitecture must not keep the old approval prompt execution helper name"
    );
    assert!(
        composition.contains("async fn create_prompt_approval_request")
            && composition.contains("create_prompt_approval_request("),
        "approval prompt path should use a narrow approval request command name"
    );
}

#[test]
fn prepared_approval_prompt_uses_task_event_loader() {
    let model_boundary = runtime_model_boundary_source();
    let body = model_boundary
        .split("async fn request_prompt_approval(")
        .nth(1)
        .and_then(|tail| tail.split("async fn prepare_model_prompt").next())
        .expect("request prompt approval body");
    assert!(
        body.contains("list_task_event_records("),
        "request_prompt_approval should delegate task event loading"
    );
    for forbidden in ["task_event_store", "list_task_events("] {
        assert!(
            !body.contains(forbidden),
            "request_prompt_approval must not directly load task events: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_does_not_keep_dead_prepared_submit_helpers() {
    let runtime = runtime_impl_source();
    for forbidden in [
        "#[allow(dead_code)]\r\n    async fn execute_model_prompt_remainder",
        "#[allow(dead_code)]\n    async fn execute_model_prompt_remainder",
        "#[allow(dead_code)]\r\n    async fn prepare_inline_prompt_submit",
        "#[allow(dead_code)]\n    async fn prepare_inline_prompt_submit",
    ] {
        assert!(
            !runtime.contains(forbidden),
            "session_runtime must delete dead prepared-submit helper copy: {forbidden}"
        );
    }
}

#[test]
fn prompt_submit_executor_no_longer_exposes_model_prompt_branch_bridge() {
    if legacy_facade_deleted() {
        return;
    }
    let contracts = app_source("app/contracts.rs");
    let runtime = runtime_impl_source();
    let engine = app_source("app/services/prompt_execution.rs");

    assert!(
        !contracts.contains("execute_model_prompt_branch("),
        "PromptSubmitExecutor must not expose the old whole model-prompt branch bridge"
    );
    assert!(
        !runtime.contains("async fn execute_model_prompt_branch"),
        "session_runtime must not keep the old model-prompt branch bridge"
    );
    assert!(
        engine.contains("async fn execute_model_prompt_branch("),
        "PromptExecutionEngine should retain the private model-prompt branch owner"
    );
}

#[test]
fn prompt_execution_engine_owns_model_prompt_orchestration() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("prepare_model_prompt")
            && engine.contains("emit_model_context_signal")
            && engine.contains("append_inline_execution_started")
            && engine.contains("execute_model_turn_loop"),
        "PromptExecutionEngine must own model prompt context/signal/task-state orchestration"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("prepare_model_prompt")
            && contracts.contains("emit_model_context_signal")
            && contracts.contains("append_inline_execution_started"),
        "PromptSubmitExecutor must expose narrow model prompt hooks"
    );

    let runtime = legacy_compat_runtime_source();
    assert!(
        !runtime.contains("async fn execute_model_prompt_remainder")
            && !runtime.contains("async fn execute_model_prompt_branch"),
        "runtime must not keep model prompt orchestration bridge copies"
    );
}

#[test]
fn session_runtime_inline_submit_adapter_is_not_legacy_named() {
    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("prepare_legacy_inline_submit"),
        "inline submit compatibility adapter must not retain legacy naming"
    );
    assert!(
        !runtime.contains("async fn prepare_inline_prompt_submit"),
        "session runtime should not keep the old inline submit adapter after engine owns inline preparation"
    );
}

#[test]
fn session_runtime_model_call_start_adapter_is_not_legacy_named() {
    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("prepare_legacy_model_call_start"),
        "model call start compatibility adapter must not retain legacy naming"
    );
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");
    assert!(
        !runtime_model_boundary_source()
            .contains("ModelCallStartService::prepare_model_call_start")
            && model_turn_loop_service.contains("ModelCallStartService::prepare_model_call_start"),
        "model call start orchestration should be owned by ModelTurnLoopService, not boundary forwarding"
    );
}

#[test]
fn prompt_execution_engine_owns_model_turn_loop_entrypoint() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("async fn execute_model_turn_loop")
            && engine.contains("self.execute_model_turn_loop("),
        "PromptExecutionEngine must expose and call the model turn loop entrypoint"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime
            .contains("async fn execute_model_turn_loop(\r\n        &self,\r\n        session:")
            && !runtime
                .contains("async fn execute_model_turn_loop(\n        &self,\n        session:"),
        "SessionRuntimeAppService must not own the target-named model loop entrypoint"
    );
}

#[test]
fn prompt_submit_executor_no_longer_exposes_model_turn_loop_hook() {
    let contracts = app_source("app/contracts.rs");
    let prompt_submit_executor = contracts
        .split("trait PromptSubmitExecutor")
        .nth(1)
        .and_then(|tail| tail.split("trait RuntimeSideEffects").next())
        .expect("PromptSubmitExecutor body");
    assert!(
        !prompt_submit_executor.contains("execute_model_turn_loop"),
        "PromptSubmitExecutor must not expose the model loop as a compatibility hook"
    );

    let model_boundary = runtime_model_boundary_source();
    let prompt_submit_impl = model_boundary
        .split("impl PromptSubmitExecutor for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("PromptSubmitExecutor impl body");
    assert!(
        !prompt_submit_impl.contains("async fn execute_model_turn_loop"),
        "SessionRuntimeAppService PromptSubmitExecutor impl must not retain the model loop hook"
    );
}

#[test]
fn prompt_submit_executor_runtime_port_is_owned_by_runtime_architecture() {
    let runtime = runtime_impl_source();
    let composition = app_source("app/composition.rs");

    assert!(
        !runtime.contains("PromptSubmitExecutor\r\n    for SessionRuntimeAppService")
            && !runtime.contains("PromptSubmitExecutor\n    for SessionRuntimeAppService")
            && !runtime
                .contains("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> PromptSubmitExecutor"),
        "PromptSubmitExecutor must not be implemented by the compatibility facade"
    );
    assert!(
        !composition.contains("impl PromptSubmitExecutor for RuntimeArchitecture"),
        "PromptSubmitExecutor boundary impl must move out of the composition root"
    );
    let model_boundary = app_source("app/boundaries/model.rs");
    assert!(
        model_boundary.contains("impl PromptSubmitExecutor for RuntimeArchitecture"),
        "RuntimeArchitecture must own PromptSubmitExecutor orchestration callbacks from app/boundaries/model.rs"
    );
}

#[test]
fn session_runtime_no_longer_retains_legacy_model_turn_loop_helper() {
    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("legacy_execute_model_turn_loop"),
        "SessionRuntimeAppService must not retain a legacy model turn loop helper"
    );
    assert!(
        runtime_model_boundary_source().contains("ModelTurnLoopService::execute_model_turn_loop"),
        "RuntimeArchitecture prompt submit executor should call the extracted model turn loop service directly"
    );
}

#[test]
fn prompt_execution_engine_owns_model_call_start_and_tool_visibility_gate() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("ModelCallStartService::prepare_model_call_start")
            && engine.contains("ModelCallStartInput {")
            && !engine.contains(".deps.tools")
            && !engine.contains("record_model_call_started")
            && !engine.contains("handle_unsupported_model_tools")
            && !engine.contains("PromptExecutionWorkflow::model_call_started_payload"),
        "PromptExecutionEngine must delegate model call start and unsupported tool capability gate to ModelCallStartService"
    );
    assert!(
        !engine.contains(".deps.journal") && !engine.contains("RuntimeEventKind::ModelCallStarted"),
        "PromptExecutionEngine must not append model-call-start runtime events directly"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("trait PromptSubmitExecutor: ModelCallStartRuntimePort + Sync")
            && contracts.contains("execute_model_completion_with_reactive_retry")
            && !contracts.contains("record_model_call_started")
            && !contracts.contains("handle_unsupported_model_tools"),
        "PromptSubmitExecutor must inherit model-call-start wiring via ModelCallStartRuntimePort instead of duplicate hooks"
    );

    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");
    let legacy_loop = model_turn_loop_service
        .split("impl ModelTurnLoopService")
        .nth(1)
        .expect("model turn loop service body");
    for forbidden in [
        "resolve_visible_tools_for_prompt_mode",
        "would_be_visible_without_model_capability_count",
        "unsupported_capability",
    ] {
        assert!(
            !legacy_loop.contains(forbidden),
            "legacy model loop must not own model-call start gate: {forbidden}"
        );
    }
}

#[test]
fn model_call_start_runtime_adapter_delegates_to_service() {
    let runtime = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let model_call_start_service = app_source("app/services/model_call_start.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_call_start;"),
        "app services module should expose model call start service"
    );
    assert!(
        model_call_start_service.contains("pub(crate) struct ModelCallStartService")
            && model_call_start_service.contains("pub(crate) struct ModelCallStartInput")
            && model_call_start_service.contains("pub(crate) struct ModelCallStartOutcome")
            && model_call_start_service.contains("pub(crate) trait ModelCallStartRuntimePort")
            && model_call_start_service.contains("pub(crate) struct ModelCallStartOrchestrator"),
        "model call start seam should live outside session_runtime"
    );

    let service_body = model_call_start_service
        .split("impl ModelCallStartService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelCallStartOrchestrator").next())
        .expect("model call start service body");
    for required in [
        "prepare_model_call_start",
        "ModelCallStartInput {",
        "model_call_capabilities",
        "record_model_call_started",
        "resolve_model_call_visible_tools",
        "fail_unsupported_model_call_tools",
        "ModelCallStartOrchestrator::requires_tool_capability",
        "ModelCallStartOrchestrator::unsupported_tools_error",
        "PromptExecutionWorkflow::model_call_started_payload",
        "PromptExecutionWorkflow::provider_error_classified_payload",
    ] {
        assert!(
            service_body.contains(required),
            "model call start service must own call-start orchestration detail: {required}"
        );
    }

    let orchestrator_body = model_call_start_service
        .split("impl ModelCallStartOrchestrator")
        .nth(1)
        .expect("model call start orchestrator body");
    for required in [
        "fn requires_tool_capability",
        "would_be_visible_without_model_capability_count",
        "fn unsupported_tools_error",
        "unsupported_capability",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model call start orchestrator must own unsupported-tool mapping detail: {required}"
        );
    }

    assert!(
        !runtime.contains("ModelCallStartRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime.contains("ModelCallStartRuntimePort\n    for SessionRuntimeAppService"),
        "ModelCallStartRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelCallStartRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model call start runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelCallStartRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model call start runtime port impl body");
    for required in [
        "capability_metadata",
        "supports_tools",
        "append_model_call_start_runtime_event",
        "resolve_visible_tools_for_session",
        "transition_task_failed_with_runtime_effects",
        "TaskLifecycleState::Failed",
        "transition_task_record",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime model call start port adapter must own runtime wiring detail: {required}"
        );
    }
    for forbidden in [
        "PromptExecutionWorkflow::model_call_started_payload",
        "PromptExecutionWorkflow::provider_error_classified_payload",
        "would_be_visible_without_model_capability_count",
        "unsupported_capability",
        "async fn transition_task_failed(",
        "async fn reload_task_events(",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime model call start port adapter must not own event payload construction: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("struct ModelCallStartOrchestrator")
            && !runtime.contains("struct ModelCallStartInput"),
        "session_runtime must not define model call start seam types"
    );
}

#[test]
fn legacy_model_turn_loop_delegates_completion_request_and_provider_recovery() {
    let runtime = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let retry_service = app_source("app/services/model_completion_retry.rs");
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_completion_retry;"),
        "app services module should expose model completion retry service"
    );
    assert!(
        retry_service.contains("pub(crate) struct ModelCompletionReliabilityService")
            && retry_service.contains("pub(crate) struct ModelCompletionRetryInput")
            && retry_service.contains("pub(crate) trait ModelCompletionRetryRuntimePort")
            && retry_service.contains("pub(crate) struct ModelCompletionRetryOrchestrator"),
        "model completion retry seam should live outside session_runtime"
    );

    let legacy_loop = model_turn_loop_service
        .split("impl ModelTurnLoopService")
        .nth(1)
        .expect("model turn loop service body");

    assert!(
        legacy_loop.contains("ModelCompletionReliabilityService::execute"),
        "legacy model loop should delegate model completion request/recovery to the retry service"
    );
    assert!(
        legacy_loop.contains("execute_model_completion_with_reactive_retry"),
        "legacy model loop should still route completion recovery through its private helper"
    );
    for forbidden in [
        "execute_chat_model_request(",
        "normalize_provider_error",
        "RuntimeEventKind::ProviderErrorClassified",
        "RuntimeEventKind::ReactiveRetryAttemptRecorded",
        "get_latest_compaction_checkpoint",
        "prepare_reactive_retry_compaction",
    ] {
        assert!(
            !legacy_loop.contains(forbidden),
            "legacy model loop common must not inline completion recovery detail: {forbidden}"
        );
    }

    let model_boundary = runtime_model_boundary_source();
    let prompt_submit_impl = model_boundary
        .split("impl PromptSubmitExecutor for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("PromptSubmitExecutor impl body");
    let helper_body = prompt_submit_impl
        .split("async fn execute_model_completion_with_reactive_retry")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn continue_model_completion_after_attempt")
                .next()
        })
        .expect("model completion retry helper body");
    assert!(
        helper_body.contains("ModelCompletionReliabilityService::execute"),
        "runtime model completion retry helper should delegate orchestration to the retry service"
    );
    for forbidden in [
        "execute_chat_model_request(",
        "normalize_provider_error",
        "RuntimeEventKind::ProviderErrorClassified",
        "RuntimeEventKind::ReactiveRetryAttemptRecorded",
        "get_latest_compaction_checkpoint",
        "prepare_reactive_retry_compaction",
        "apply_optional_llm_compaction_to_reactive_retry",
        "insert_compaction_checkpoint",
        "HookLifecycleEvent::CompactionCheckpoint",
        "TaskLifecycleState::Failed",
    ] {
        assert!(
            !helper_body.contains(forbidden),
            "runtime completion retry helper must not inline delegated detail: {forbidden}"
        );
    }

    let service_body = retry_service
        .split("impl ModelCompletionReliabilityService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelCompletionRetryOrchestrator").next())
        .expect("model completion retry service body");
    for required in [
        "pub(crate) async fn execute",
        "ReliabilityAttemptState",
        "classify_recovery",
        "deterministic_retry_delay_ms",
        "execute_model_completion_request",
        "record_attempt_provider_error_classified",
        "prepare_reactive_retry_compaction",
        "apply_reactive_retry_compaction",
        "run_reactive_retry_llm_compaction_summary",
        "reactive_retry_llm_compaction_config",
        "reactive_retry_deterministic_summary",
        "reactive_retry_compaction_summarizer_request",
        "reactive_retry_stub_summarizer_output",
        "record_reactive_retry_attempt",
        "record_attempt_model_call_started",
        "record_model_retry_scheduled",
        "record_provider_client_rebuilt",
        "converge_failed_model_completion",
        "persist_failed_model_completion",
        "PromptExecutionWorkflow::provider_error_classified_payload",
        "PromptExecutionWorkflow::model_call_started_payload",
        "RuntimeEventKind::ProviderErrorClassified",
        "RuntimeEventKind::ReactiveRetryAttemptRecorded",
        "ModelCompletionRetryOrchestrator::normalize_provider_error",
    ] {
        assert!(
            service_body.contains(required),
            "model completion retry service must own retry orchestration detail: {required}"
        );
    }

    let orchestrator_body = retry_service
        .split("impl ModelCompletionRetryOrchestrator")
        .nth(1)
        .expect("model completion retry orchestrator body");
    for required in [
        "fn normalize_provider_error",
        "prompt_too_long",
        "fn reactive_retry_deterministic_summary",
        "fn reactive_retry_compaction_summarizer_request",
        "fn reactive_retry_stub_summarizer_output",
        "CompressionLayer::ReactiveRetryCompaction",
        "retain_checkpoint_context_for_single_retry",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model completion retry orchestrator must own error mapping detail: {required}"
        );
    }

    assert!(
        !runtime.contains("ModelCompletionRetryRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime
                .contains("ModelCompletionRetryRuntimePort\n    for SessionRuntimeAppService"),
        "ModelCompletionRetryRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelCompletionRetryRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model completion retry runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelCompletionRetryRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model completion retry runtime port impl body");
    for required in [
        "ModelChatRequestService::execute_chat_model_request",
        "sleep_model_retry",
        "append_completion_retry_runtime_event",
        "transition_task_failed",
        "reload_task_events",
        "get_latest_compaction_checkpoint",
        "run_reactive_retry_llm_compaction_summary",
        "reactive_retry_llm_compaction_config",
        "apply_llm_compaction_summary",
        "insert_compaction_checkpoint",
        "HookLifecycleEvent::CompactionCheckpoint",
        "TaskLifecycleState::Failed",
        "transition_task_record",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime completion retry port adapter must own runtime wiring detail: {required}"
        );
    }
    for forbidden in [
        "PromptExecutionWorkflow::provider_error_classified_payload",
        "PromptExecutionWorkflow::model_call_started_payload",
        "fn prepare_reactive_retry_compaction",
        "REACTIVE RETRY COMPACTION",
        "retain_checkpoint_context_for_single_retry",
        "drop_redundant_prompt_context_for_retry",
        "replace_summary_text",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime completion retry port adapter must not own event payload construction: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("struct ModelCompletionRetryOrchestrator")
            && !runtime.contains("struct ModelCompletionRetryInput"),
        "session_runtime must not define model completion retry seam types"
    );
}

#[test]
fn legacy_chat_model_request_delegates_streaming_state_machine() {
    let runtime = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let chat_request_service = app_source("app/services/model_chat_request.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_chat_request;"),
        "app services module should expose model chat request service"
    );
    assert!(
        chat_request_service.contains("pub(crate) struct ModelChatRequestService")
            && chat_request_service.contains("pub(crate) struct ModelChatRequestInput")
            && chat_request_service.contains("pub(crate) trait ModelChatRequestRuntimePort")
            && chat_request_service.contains("pub(crate) struct ModelChatRequestOrchestrator"),
        "model chat request seam should live outside session_runtime"
    );

    assert!(
        !runtime.contains("async fn execute_chat_model_request"),
        "compatibility facade must not retain a private chat model request helper after architecture ownership moves"
    );

    let service_body = chat_request_service
        .split("impl ModelChatRequestService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelChatRequestOrchestrator").next())
        .expect("model chat request service body");
    for required in [
        "execute_chat_model_request",
        "ModelChatRequestInput {",
        "model_supports_streaming",
        "complete_model_request",
        "stream_model_request",
        "record_stream_assistant_delta",
        "record_stream_assistant_thinking_delta",
        "record_stream_provider_usage",
        "ChatModelStreamEvent::AssistantTextDelta",
        "ChatModelStreamEvent::ToolCallEnded",
        "ChatModelStreamEvent::Usage",
        "ModelChatRequestOrchestrator::complete_streamed_response",
    ] {
        assert!(
            service_body.contains(required),
            "model chat request service must own streaming orchestration detail: {required}"
        );
    }

    let orchestrator_body = chat_request_service
        .split("impl ModelChatRequestOrchestrator")
        .nth(1)
        .expect("model chat request orchestrator body");
    for required in [
        "fn complete_streamed_response",
        "ChatCompletionOutcome::ToolCalls",
        "ModelMessage::assistant",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model chat request orchestrator must own streamed response mapping: {required}"
        );
    }

    assert!(
        !runtime.contains("ModelChatRequestRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime.contains("ModelChatRequestRuntimePort\n    for SessionRuntimeAppService"),
        "ModelChatRequestRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelChatRequestRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model chat request runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelChatRequestRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model chat request runtime port impl body");
    for required in [
        "supports_streaming",
        "complete_attempt",
        "stream_attempt",
        "ModelChatRequestService::record_stream_assistant_delta",
        "ModelChatRequestService::record_stream_assistant_thinking_delta",
        "record_provider_usage_and_cost",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime chat request port adapter must delegate runtime side effect detail: {required}"
        );
    }
    for forbidden in [
        "PromptExecutionWorkflow::assistant_delta_payload",
        "PromptExecutionWorkflow::assistant_thinking_delta_payload",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime chat request port adapter must not own payload construction: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("struct ModelChatRequestOrchestrator")
            && !runtime.contains("struct ModelChatRequestInput"),
        "session_runtime must not define model chat request seam types"
    );
}

#[test]
fn model_turn_loop_state_machine_is_owned_by_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_turn_loop;"),
        "app services module should expose model turn loop service"
    );
    assert!(
        model_turn_loop_service.contains("pub(crate) struct ModelTurnLoopService")
            && model_turn_loop_service.contains("pub(crate) struct ModelTurnLoopInput")
            && model_turn_loop_service.contains("pub(crate) enum ModelTurnLoopInitialCompletion")
            && model_turn_loop_service.contains("pub(crate) trait ModelTurnLoopRuntimePort"),
        "model turn loop seam should live outside session_runtime"
    );

    assert!(
        !runtime.contains("async fn legacy_execute_model_turn_loop_common"),
        "compatibility runtime must not retain the model turn loop state machine"
    );

    let service_body = model_turn_loop_service
        .split("impl ModelTurnLoopService")
        .nth(1)
        .expect("model turn loop service body");
    for required in [
        "for turn_index in 0..max_model_tool_turns",
        "ModelLoopContextService::emit_repeated_model_loop_context_signal",
        "ModelTurnLoopInitialCompletion::Completion",
        "ModelTurnLoopInitialCompletion::ModelCall",
        "ModelCallStartService::prepare_model_call_start",
        "ModelCompletionReliabilityService::execute",
        "ChatCompletionOutcome::FinalAssistantMessage",
        "ModelAssistantCompletionService::complete_final_assistant_model_turn",
        "ChatCompletionOutcome::ToolCalls",
        "ModelToolCallOutcomeService::handle_model_tool_calls_outcome",
        "LegacyModelToolCallsOutcome::Continue",
        "ModelLoopControlService::fail_exhausted_model_tool_loop",
    ] {
        assert!(
            service_body.contains(required),
            "model turn loop service must own loop orchestration detail: {required}"
        );
    }

    assert!(
        !runtime.contains("ModelTurnLoopRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime.contains("ModelTurnLoopRuntimePort\n    for SessionRuntimeAppService"),
        "ModelTurnLoopRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelTurnLoopRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model turn loop runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    assert!(
        model_boundary.contains("impl ModelTurnLoopRuntimePort for RuntimeArchitecture {}"),
        "runtime model turn loop port adapter must be a composite marker only"
    );
    let port_impl_body = model_boundary
        .split("impl ModelTurnLoopRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelCallStartRuntimePort").next())
        .expect("model turn loop runtime port impl body");
    for forbidden in [
        "ModelCallStartService::prepare_model_call_start",
        "ModelCompletionReliabilityService::execute",
        "ModelAssistantCompletionService::complete_final_assistant_model_turn",
        "ModelToolCallOutcomeService::handle_model_tool_calls_outcome",
        "ModelLoopControlService::fail_exhausted_model_tool_loop",
        "ModelLoopContextService::emit_repeated_model_loop_context_signal",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime model turn loop port adapter must not forward sub-service orchestration: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("struct ModelTurnLoopInput")
            && !runtime.contains("enum ModelTurnLoopInitialCompletion"),
        "session_runtime must not define model turn loop seam types"
    );
}

#[test]
fn legacy_model_turn_loop_delegates_repeated_context_signal() {
    let runtime = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let model_loop_context_service = app_source("app/services/model_loop_context.rs");
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_loop_context;"),
        "app services module should expose model loop context service"
    );
    assert!(
        model_loop_context_service.contains("pub(crate) struct ModelLoopContextService")
            && model_loop_context_service.contains("pub(crate) struct ModelLoopContextSignalInput")
            && model_loop_context_service.contains("pub(crate) trait ModelLoopContextRuntimePort")
            && model_loop_context_service
                .contains("pub(crate) struct ModelLoopContextOrchestrator"),
        "model loop context seam should live outside session_runtime"
    );

    let legacy_loop = model_turn_loop_service
        .split("impl ModelTurnLoopService")
        .nth(1)
        .expect("model turn loop service body");
    assert!(
        legacy_loop.contains("ModelLoopContextService::emit_repeated_model_loop_context_signal"),
        "legacy model loop should delegate repeated context signal orchestration to the loop context service"
    );
    for forbidden in [
        "runtime_event_store",
        "build_prompt_pressure_trace_for_messages",
        "prompt_pressure_input",
        "emit_context_signal(",
    ] {
        assert!(
            !legacy_loop.contains(forbidden),
            "legacy model loop must not inline repeated context signal detail: {forbidden}"
        );
    }

    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelTurnLoopRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model turn loop runtime port impl body");
    for forbidden in [
        "runtime_event_store",
        "build_prompt_pressure_trace_for_messages",
        "prompt_pressure_input",
        "emit_context_signal(",
        "ModelLoopContextService::emit_repeated_model_loop_context_signal",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime repeated context signal port adapter must not inline delegated detail: {forbidden}"
        );
    }

    let service_body = model_loop_context_service
        .split("impl ModelLoopContextService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelLoopContextOrchestrator").next())
        .expect("model loop context service body");
    for required in [
        "emit_repeated_model_loop_context_signal",
        "record_model_loop_context_signal",
        "ModelLoopContextSignalInput {",
        "load_legacy_model_loop_events",
        "model_loop_pressure_input",
        "append_model_loop_context_runtime_event",
        "PromptExecutionWorkflow::context_signal_emitted_payload",
        "ModelLoopContextOrchestrator::build_repeated_context_trace",
    ] {
        assert!(
            service_body.contains(required),
            "model loop context service must own repeated context orchestration detail: {required}"
        );
    }

    let orchestrator_body = model_loop_context_service
        .split("impl ModelLoopContextOrchestrator")
        .nth(1)
        .expect("model loop context orchestrator body");
    for required in [
        "fn build_repeated_context_trace",
        "build_prompt_pressure_trace_for_messages",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model loop context orchestrator must own context trace mapping detail: {required}"
        );
    }

    assert!(
        !runtime.contains("ModelLoopContextRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime.contains("ModelLoopContextRuntimePort\n    for SessionRuntimeAppService"),
        "ModelLoopContextRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelLoopContextRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model loop context runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelLoopContextRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model loop context runtime port impl body");
    for required in [
        "runtime_events",
        "prompt_pressure_input",
        "append_model_loop_context_runtime_event",
        "append_runtime_event",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime model loop context port adapter must own runtime wiring detail: {required}"
        );
    }
    for forbidden in [
        "PromptExecutionWorkflow::context_signal_emitted_payload",
        "emit_context_signal(",
        "ContextSignalEmittedPayload {",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime model loop context port adapter must not own payload construction: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("struct ModelLoopContextOrchestrator")
            && !runtime.contains("struct ModelLoopContextSignalInput"),
        "session_runtime must not define model loop context seam types"
    );
}

#[test]
fn prompt_execution_engine_owns_initial_model_completion_attempt_orchestration() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("execute_model_completion_with_reactive_retry")
            && engine.contains("continue_model_completion_after_attempt")
            && engine.contains("PreparedModelCompletionAttempt")
            && engine.contains("PreparedModelCompletionContinuation"),
        "PromptExecutionEngine must orchestrate the initial model completion attempt before runtime continuation"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("execute_model_completion_with_reactive_retry")
            && contracts.contains("continue_model_completion_after_attempt"),
        "PromptSubmitExecutor must expose narrow attempt and continuation hooks"
    );
    let prompt_submit_executor = contracts
        .split("trait PromptSubmitExecutor")
        .nth(1)
        .and_then(|tail| tail.split("trait RuntimeSideEffects").next())
        .expect("PromptSubmitExecutor body");
    assert!(
        !prompt_submit_executor.contains("async fn execute_model_completion("),
        "PromptSubmitExecutor must not expose the old whole model-completion hook"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("async fn execute_model_completion("),
        "session_runtime must not keep the old whole model-completion hook"
    );
}

#[test]
fn legacy_model_turn_loop_delegates_final_assistant_completion_branch() {
    let runtime = runtime_impl_source();
    let composition = app_source("app/composition.rs");
    let services_mod = app_source("app/services/mod.rs");
    let assistant_completion_service = app_source("app/services/model_assistant_completion.rs");
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_assistant_completion;"),
        "app services module should expose model assistant completion service"
    );
    assert!(
        assistant_completion_service.contains("pub(crate) struct ModelAssistantCompletionService")
            && assistant_completion_service
                .contains("pub(crate) struct FinalAssistantCompletionInput")
            && assistant_completion_service
                .contains("pub(crate) trait ModelAssistantCompletionRuntimePort")
            && assistant_completion_service
                .contains("pub(crate) struct ModelAssistantCompletionOrchestrator"),
        "model assistant completion seam should live outside session_runtime"
    );

    let final_branch = {
        let start = model_turn_loop_service
            .find("ChatCompletionOutcome::FinalAssistantMessage")
            .expect("final assistant outcome");
        model_turn_loop_service[start..]
            .split("ChatCompletionOutcome::ToolCalls")
            .next()
            .expect("final assistant outcome branch")
    };

    assert!(
        final_branch
            .contains("ModelAssistantCompletionService::complete_final_assistant_model_turn"),
        "legacy model loop should delegate final assistant completion to the assistant completion service"
    );
    for forbidden in [
        "persist_assistant_turn_and_complete_task",
        "SubmitPromptResult {",
        "assistant reply persisted",
        "approval_request_id: None",
    ] {
        assert!(
            !final_branch.contains(forbidden),
            "legacy final assistant branch must not inline submit-result completion detail: {forbidden}"
        );
    }

    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelTurnLoopRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model turn loop runtime port impl body");
    for forbidden in [
        "persist_assistant_turn_and_complete_task",
        "SubmitPromptResult {",
        "assistant reply persisted",
        "approval_request_id: None",
        "ModelAssistantCompletionService::complete_final_assistant_model_turn",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime final assistant port adapter must not inline delegated completion detail: {forbidden}"
        );
    }

    let service_body = assistant_completion_service
        .split("impl ModelAssistantCompletionService")
        .nth(1)
        .and_then(|tail| {
            tail.split("impl ModelAssistantCompletionOrchestrator")
                .next()
        })
        .expect("model assistant completion service body");
    for required in [
        "complete_final_assistant_model_turn",
        "FinalAssistantCompletionInput",
        "persist_final_assistant_turn",
        "ModelAssistantCompletionOrchestrator::complete_submit_result",
        "PromptExecutionWorkflow::assistant_delta_payload",
        "PromptExecutionWorkflow::model_call_completed_payload",
        "PromptExecutionWorkflow::assistant_turn_completed_payload",
    ] {
        assert!(
            service_body.contains(required),
            "model assistant completion service must own final assistant orchestration detail: {required}"
        );
    }
    assert!(
        !service_body.contains("SubmitPromptResult {"),
        "model assistant completion service must not inline pure submit-result mapping"
    );

    let input_constructor_body = assistant_completion_service
        .split("impl FinalAssistantCompletionInput")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("final assistant completion input constructors");
    assert!(
        input_constructor_body.contains("model_assistant")
            && input_constructor_body.contains("\"assistant reply persisted\""),
        "final assistant completion input should own model assistant completion defaults"
    );

    let orchestrator_body = assistant_completion_service
        .split("impl ModelAssistantCompletionOrchestrator")
        .nth(1)
        .expect("model assistant completion orchestrator body");
    for required in [
        "fn complete_submit_result",
        "SubmitPromptResult {",
        "approval_request_id: None",
        "background_job_id: None",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model assistant completion orchestrator must own result mapping detail: {required}"
        );
    }

    assert!(
        !runtime
            .contains("ModelAssistantCompletionRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime
                .contains("ModelAssistantCompletionRuntimePort\n    for SessionRuntimeAppService"),
        "ModelAssistantCompletionRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelAssistantCompletionRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model assistant completion runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelAssistantCompletionRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model assistant completion runtime port impl body");
    for required in [
        "append_assistant_completion_runtime_event",
        "transition_task_completed_with_runtime_effects",
        "append_task_state_changed",
        "fire_task_outcome_watch_triggers",
        "supports_streaming",
        "observe_assistant_turn_completed_hook",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime final assistant port adapter must own runtime wiring detail: {required}"
        );
    }
    for forbidden in [
        "PromptExecutionWorkflow::assistant_delta_payload",
        "PromptExecutionWorkflow::model_call_completed_payload",
        "PromptExecutionWorkflow::assistant_turn_completed_payload",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime final assistant port adapter must not own event payload construction: {forbidden}"
        );
    }
    assert!(
        composition.contains(".project_terminal_experience_for_task("),
        "RuntimeArchitecture must preserve terminal experience projection for assistant completion"
    );
    assert!(
        !runtime.contains("struct ModelAssistantCompletionOrchestrator")
            && !runtime.contains("struct FinalAssistantCompletionInput"),
        "session_runtime must not define model assistant completion seam types"
    );
}

#[test]
fn legacy_model_turn_loop_delegates_tool_calls_completion_branch() {
    let runtime = runtime_impl_source();
    let composition = app_source("app/composition.rs");
    let services_mod = app_source("app/services/mod.rs");
    let model_tool_call_service = app_source("app/services/model_tool_call.rs");
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_tool_call;"),
        "app services module should expose model tool-call orchestration service"
    );
    assert!(
        model_tool_call_service.contains("pub(crate) struct ModelToolCallOutcomeOrchestrator")
            && model_tool_call_service.contains("pub(crate) enum ModelToolCallsFailFastDecision")
            && model_tool_call_service.contains("pub(crate) struct ModelToolCallsOutcomeInput")
            && model_tool_call_service.contains("pub(crate) struct ModelToolCallsExecutionInput")
            && model_tool_call_service.contains("pub(crate) trait ModelToolCallRuntimePort")
            && model_tool_call_service.contains("pub(crate) struct ModelToolCallOutcomeService"),
        "model tool-call outcome seam should live outside session_runtime"
    );
    assert!(
        !runtime.contains("struct ModelToolCallOutcomeOrchestrator")
            && !runtime.contains("enum ModelToolCallsFailFastDecision"),
        "session_runtime must not define model tool-call orchestration seam types"
    );

    let tool_calls_branch = model_turn_loop_service
        .split("ChatCompletionOutcome::ToolCalls { tool_calls } =>")
        .nth(1)
        .expect("tool calls outcome branch");

    assert!(
        tool_calls_branch.contains("ModelToolCallOutcomeService::handle_model_tool_calls_outcome"),
        "legacy model loop should delegate tool calls outcome handling to the tool-call service"
    );
    assert!(
        tool_calls_branch.contains("ModelToolCallsOutcomeInput {"),
        "legacy model loop should aggregate owned tool-call outcome inputs into a DTO"
    );
    for forbidden in [
        "PromptExecutionMode::DraftOnlyNoTools",
        "RuntimeEventKind::ModelCallCompleted",
        "model returned empty tool call list",
        "execute_model_requested_tool_call",
        "ApprovalRequired",
    ] {
        assert!(
            !tool_calls_branch.contains(forbidden),
            "legacy tool calls branch must not inline tool-call completion detail: {forbidden}"
        );
    }

    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelTurnLoopRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model turn loop runtime port impl body");
    for forbidden in [
        "PromptExecutionMode::DraftOnlyNoTools",
        "model returned empty tool call list",
        "execute_model_requested_tool_call",
        "ApprovalRequired",
        "fail_fast_model_tool_calls_outcome",
        "execute_model_tool_calls_until_blocked",
        "ModelToolCallsExecutionInput {",
        "ModelToolCallOutcomeService::handle_model_tool_calls_outcome",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "tool calls outcome port adapter must not inline delegated tool-call detail: {forbidden}"
        );
    }

    let service_body = model_tool_call_service
        .split("impl ModelToolCallOutcomeService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelToolCallOutcomeOrchestrator").next())
        .expect("model tool-call outcome service body");
    for required in [
        "handle_model_tool_calls_outcome",
        "fail_fast_model_tool_calls_outcome",
        "execute_model_tool_calls_until_blocked",
        "ModelToolCallsExecutionInput {",
        "ModelMessage::assistant_tool_calls",
        "execute_model_requested_tool_call",
        "ModelToolCallOutcomeOrchestrator::apply_executed_model_tool_call_outcome",
        "ModelToolCallOutcomeOrchestrator::complete_waiting_approval",
    ] {
        assert!(
            service_body.contains(required),
            "model tool-call outcome service must own tool-call orchestration detail: {required}"
        );
    }
    for forbidden in [
        "SubmitPromptResult {",
        "ApprovalRequired",
        "approval_request_id: Some",
        "WAITING_APPROVAL",
        "outcome.next_sequence_no",
        "outcome.task",
        "outcome.tool_result_message",
    ] {
        assert!(
            !service_body.contains(forbidden),
            "model tool-call outcome service must not inline pure result detail: {forbidden}"
        );
    }

    let orchestrator_body = model_tool_call_service
        .split("impl ModelToolCallOutcomeOrchestrator")
        .nth(1)
        .expect("model tool-call outcome orchestrator body");
    for required in [
        "fn apply_executed_model_tool_call_outcome",
        "outcome.next_sequence_no",
        "outcome.task",
        "outcome.tool_result_message",
        "fn complete_waiting_approval",
        "SubmitPromptResult {",
        "ApprovalRequired",
        "approval_request_id: Some",
        "WAITING_APPROVAL",
        "fn evaluate_tool_calls_fail_fast",
        "PromptExecutionMode::DraftOnlyNoTools",
        "tool_calls.is_empty()",
        "ModelToolCallsFailFastDecision::FailTask",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model tool-call outcome orchestrator must own result mapping detail: {required}"
        );
    }
    assert!(
        model_tool_call_service.contains("pub(crate) enum ModelToolCallsFailFastDecision"),
        "model tool-call fail-fast decisions should be represented as a narrow DTO"
    );

    assert!(
        !runtime.contains("ModelToolCallRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime.contains("ModelToolCallRuntimePort\n    for SessionRuntimeAppService"),
        "ModelToolCallRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_tool_boundary_source()
            .contains("impl ModelToolCallRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model tool-call runtime port adapter"
    );
    let tool_boundary = runtime_tool_boundary_source();
    let port_impl_body = tool_boundary
        .split("impl ModelToolCallRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model tool-call runtime port impl body");
    for required in [
        "RuntimeEventKind::ModelCallCompleted",
        "PromptExecutionWorkflow::model_call_completed_payload",
        "execute_tool_runtime_call",
        "compact_executed_tool_outcome_for_replay",
        "apply_recommended_tool_transition",
        "transition_task_record",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime port adapter must own runtime side effect detail: {required}"
        );
    }
    assert!(
        composition.contains("async fn apply_model_tool_transition_intent"),
        "RuntimeArchitecture must own model tool-call transition intent side effects"
    );
    for forbidden in [
        "prompt_mode == PromptExecutionMode::DraftOnlyNoTools",
        "tool_calls.is_empty()",
        "model returned empty tool call list",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "tool calls fail-fast helper must not inline pure validation detail: {forbidden}"
        );
    }
}

#[test]
fn legacy_model_turn_loop_delegates_loop_exhaustion_failure() {
    let runtime = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let model_loop_control_service = app_source("app/services/model_loop_control.rs");
    let model_turn_loop_service = app_source("app/services/model_turn_loop.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_loop_control;"),
        "app services module should expose model loop control service"
    );
    assert!(
        model_loop_control_service.contains("pub(crate) struct ModelLoopControlService")
            && model_loop_control_service.contains("pub(crate) struct ModelLoopExhaustedInput")
            && model_loop_control_service.contains("pub(crate) trait ModelLoopControlRuntimePort")
            && model_loop_control_service
                .contains("pub(crate) struct ModelLoopControlOrchestrator"),
        "model loop control seam should live outside session_runtime"
    );

    let legacy_loop = model_turn_loop_service
        .split("impl ModelTurnLoopService")
        .nth(1)
        .expect("model turn loop service body");
    assert!(
        legacy_loop.contains("ModelLoopControlService::fail_exhausted_model_tool_loop"),
        "legacy model loop should delegate loop exhaustion failure to the loop control service"
    );
    for forbidden in [
        "TaskLifecycleState::Failed",
        "model tool loop exhausted",
        "transition_task(",
    ] {
        assert!(
            !legacy_loop.contains(forbidden),
            "legacy model loop must not inline loop exhaustion failure detail: {forbidden}"
        );
    }

    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelTurnLoopRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model turn loop runtime port impl body");
    for forbidden in [
        "TaskLifecycleState::Failed",
        "model tool loop exhausted",
        "MAX_MODEL_TOOL_TURNS",
        "transition_task(",
        "ModelLoopControlService::fail_exhausted_model_tool_loop",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime loop exhaustion port adapter must not inline delegated detail: {forbidden}"
        );
    }

    let service_body = model_loop_control_service
        .split("impl ModelLoopControlService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelLoopControlOrchestrator").next())
        .expect("model loop control service body");
    for required in [
        "fail_exhausted_model_tool_loop",
        "fail_model_loop_task",
        "ModelLoopExhaustedInput {",
        "transition_task_failed_with_runtime_effects",
        "ModelLoopControlOrchestrator::exhausted_reason",
        "ModelLoopControlOrchestrator::exhausted_error",
    ] {
        assert!(
            service_body.contains(required),
            "model loop control service must own loop exhaustion orchestration detail: {required}"
        );
    }

    let orchestrator_body = model_loop_control_service
        .split("impl ModelLoopControlOrchestrator")
        .nth(1)
        .expect("model loop control orchestrator body");
    for required in [
        "fn exhausted_reason",
        "model tool loop exhausted",
        "fn exhausted_error",
        "MAX_MODEL_TOOL_TURNS",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model loop control orchestrator must own loop exhaustion mapping detail: {required}"
        );
    }

    assert!(
        !runtime.contains("ModelLoopControlRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime.contains("ModelLoopControlRuntimePort\n    for SessionRuntimeAppService"),
        "ModelLoopControlRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_model_boundary_source()
            .contains("impl ModelLoopControlRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the model loop control runtime port adapter"
    );
    let model_boundary = runtime_model_boundary_source();
    let port_impl_body = model_boundary
        .split("impl ModelLoopControlRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("model loop control runtime port impl body");
    for required in [
        "transition_task_failed_with_runtime_effects",
        "transition_task_record_with_runtime_effects",
        "TaskLifecycleState::Failed",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime loop control port adapter must own runtime wiring detail: {required}"
        );
    }
    for forbidden in [
        "model tool loop exhausted",
        "MAX_MODEL_TOOL_TURNS",
        "list_task_events",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "runtime loop control port adapter must not own loop exhaustion orchestration: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("struct ModelLoopControlOrchestrator")
            && !runtime.contains("struct ModelLoopExhaustedInput"),
        "session_runtime must not define model loop control seam types"
    );
}

#[test]
fn tool_runtime_failures_use_typed_outcomes_not_transition_errors() {
    let core_types = app_source("app/core_types.rs");
    assert!(
        !core_types.contains("ToolRuntimeTransitionError"),
        "tool runtime failures must not use an error downcast bridge"
    );
    assert!(
        core_types.contains("ToolCallExecutionOutcome")
            && core_types.contains("Failed(ToolCallFailureOutcome)"),
        "ToolCallExecutionOutcome must expose typed failure outcomes"
    );

    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        !engine.contains("downcast_ref::<ToolRuntimeTransitionError>")
            && !engine.contains("apply_tool_runtime_error"),
        "PromptExecutionEngine must not recover transition intents from error downcasts"
    );

    let tool_service = app_source("app/services/tool.rs");
    assert!(
        !tool_service.contains("runtime_transition_error")
            && !tool_service.contains("ToolRuntimeTransitionError"),
        "ToolService must return typed failure outcomes instead of transition errors"
    );
}

#[test]
fn tool_service_no_longer_depends_on_broad_task_runtime_contract() {
    let tool_service = app_source("app/services/tool.rs");
    assert!(
        !tool_service.contains("TaskRuntime"),
        "ToolService must not depend on the broad TaskRuntime contract"
    );
    assert!(
        !tool_service.contains("TaskCommands") && tool_service.contains("ApprovalCommands"),
        "ToolService must not depend on task command contracts; task transitions are engine-owned"
    );
    assert!(
        !tool_service.contains("pub task_commands: Arc<dyn TaskCommands>")
            && tool_service.contains("pub approvals: Arc<dyn ApprovalCommands>"),
        "ToolServiceDeps must keep approval commands but not task transition commands"
    );
    assert!(
        !tool_service.contains("TaskTransitionInput")
            && !tool_service.contains("TaskStateChangedPayload")
            && !tool_service.contains(".transition("),
        "ToolService must not directly construct task transition inputs or call transition itself"
    );
    assert!(
        !tool_service.contains("async fn transition_task(")
            && !tool_service.contains("async fn transition_task_and_record_runtime_event(")
            && !tool_service.contains("transition_task(")
            && !tool_service.contains("transition_task_and_record_runtime_event("),
        "ToolService must not keep local task transition orchestration helpers"
    );
    let production_tool_service = tool_service
        .split("mod pending_output_tool_call_tests")
        .next()
        .expect("tool service production source");
    assert!(
        !production_tool_service.contains("TaskLifecycleState::WaitingTool")
            && !production_tool_service.contains("TaskLifecycleState::Failed")
            && !production_tool_service.contains("TaskLifecycleState::Executing"),
        "ToolService must not decide task lifecycle transitions; the engine/runtime boundary must own them"
    );
}

#[test]
fn approval_response_resolution_is_owned_by_task_service() {
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("resolve_approval_response"),
        "approval response resolution must be implemented in TaskService"
    );
    assert!(
        task_service.contains("ApprovalResponseResolution"),
        "TaskService must return a narrow approval response resolution DTO"
    );

    let runtime = runtime_impl_source();
    assert!(
        runtime.contains("resolve_approval_response"),
        "compatibility runtime must use TaskService for approval response state changes"
    );
}

#[test]
fn approval_response_completion_without_tool_continuation_is_owned_by_task_service() {
    if legacy_facade_deleted() {
        return;
    }
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("complete_resolved_approval_without_tool_continuation"),
        "TaskService must complete approval responses that do not continue tool execution"
    );
    assert!(
        task_service.contains("stub-approval-approved"),
        "TaskService must own approved non-tool approval assistant completion"
    );
    assert!(
        task_service.contains("stub-approval-denied"),
        "TaskService must own denied approval assistant completion"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("stub-approval-approved"),
        "compatibility runtime must not own approved non-tool approval completion"
    );
    assert!(
        !runtime.contains("stub-approval-denied"),
        "compatibility runtime must not own denied approval completion"
    );
}

#[test]
fn approved_tool_continuation_task_preparation_is_owned_by_task_service() {
    if legacy_facade_deleted() {
        return;
    }
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("prepare_approved_tool_continuation"),
        "TaskService must prepare approved tool continuation task transitions"
    );
    assert!(
        task_service.contains("ApprovedToolContinuationPreparation"),
        "TaskService must return a narrow approved tool continuation preparation DTO"
    );

    let runtime = runtime_impl_source();
    assert!(
        !runtime.contains("\"approval granted\""),
        "compatibility runtime must not own approved tool continuation planned transition"
    );
    assert!(
        !runtime.contains("\"resuming after approval\""),
        "compatibility runtime must not own approved tool continuation executing transition"
    );
}

#[test]
fn task_app_service_routes_migrated_methods_through_runtime_architecture() {
    let source = app_source("task/service.rs");
    for forbidden in [
        "self.runtime.task_store_ref()",
        "SessionRuntimeAppService",
        "RuntimeArchitecture",
    ] {
        assert!(
            !source.contains(forbidden),
            "TaskAppService migrated method still calls compatibility runtime: {forbidden}"
        );
    }
    assert!(
        source.contains("trait TaskAppRuntimePort"),
        "TaskAppService must define a narrow runtime port for migrated methods"
    );
    assert!(
        source.contains("runtime: &'a dyn TaskAppRuntimePort"),
        "TaskAppService must hold the narrow runtime port for migrated methods"
    );
    assert!(
        source.contains("task_store: &'a T"),
        "TaskAppService must hold the narrow task store reference for graph methods"
    );
    assert!(
        source.contains("trait ApprovedToolContinuationRunner"),
        "TaskAppService must use a narrowly named approved tool continuation bridge"
    );
    assert!(
        source
            .contains("approved_tool_continuation_runner: &'a dyn ApprovedToolContinuationRunner"),
        "TaskAppService must name the remaining approval bridge by its actual continuation role"
    );
    assert!(
        !source.contains("TaskApprovalResponder"),
        "TaskAppService must not retain broad approval responder naming"
    );
    assert!(
        !source.contains("approval_responder"),
        "TaskAppService must not retain broad approval responder field naming"
    );
    assert!(
        !source.contains("runtime: &'a SessionRuntimeAppService"),
        "TaskAppService must not store the concrete compatibility runtime"
    );
}

#[test]
fn task_diagnostics_are_routed_through_runtime_architecture() {
    let task_facade = app_source("task/service.rs");
    assert!(
        task_facade.contains("self.runtime")
            && task_facade.contains(".inspect_task(task_id, after_sequence_no, limit)"),
        "TaskAppService::inspect_task must route through TaskAppRuntimePort"
    );
    assert!(
        !task_facade.contains("trait TaskDiagnosticsReader"),
        "TaskAppService must not keep a diagnostics compatibility bridge"
    );
    assert!(
        !task_facade.contains("diagnostics_reader: &'a dyn TaskDiagnosticsReader"),
        "TaskAppService must not store a diagnostics compatibility bridge"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("pub(crate) async fn inspect_task("),
        "RuntimeArchitecture must own task diagnostics composition"
    );
}

#[test]
fn task_approval_bridge_only_exposes_with_options_execution() {
    let source = app_source("task/service.rs");
    let trait_start = source
        .find("pub(crate) trait ApprovedToolContinuationRunner")
        .expect("ApprovedToolContinuationRunner trait should exist");
    let trait_end = source[trait_start..]
        .find("pub(crate) trait TaskTerminalObserver")
        .expect("ApprovedToolContinuationRunner trait should precede TaskTerminalObserver");
    let approval_bridge_trait = &source[trait_start..trait_start + trait_end];

    assert!(
        !approval_bridge_trait.contains("fn respond_approval("),
        "TaskApprovalResponder must not bridge the default approval response helper"
    );
    assert!(
        source.contains("RespondApprovalOptions::default()"),
        "TaskAppService::respond_approval must delegate to with-options using default options"
    );
    assert!(
        !approval_bridge_trait.contains("fn respond_approval_with_options("),
        "TaskApprovalResponder must not bridge the full with-options approval API"
    );
}

#[test]
fn task_approval_with_options_is_orchestrated_before_continuation_bridge() {
    let source = app_source("task/service.rs");
    let trait_start = source
        .find("pub(crate) trait ApprovedToolContinuationRunner")
        .expect("ApprovedToolContinuationRunner trait should exist");
    let trait_end = source[trait_start..]
        .find("pub(crate) trait TaskTerminalObserver")
        .expect("ApprovedToolContinuationRunner trait should precede TaskTerminalObserver");
    let approval_bridge_trait = &source[trait_start..trait_start + trait_end];

    assert!(
        !approval_bridge_trait.contains("respond_approval_with_options"),
        "ApprovedToolContinuationRunner must not bridge the full approval response API"
    );
    assert!(
        approval_bridge_trait.contains("continue_approved_tool_response"),
        "ApprovedToolContinuationRunner should only bridge approved tool continuation execution"
    );
    assert!(
        !approval_bridge_trait.contains("observe_terminal_approval_task"),
        "ApprovedToolContinuationRunner must not own terminal side-effect observation"
    );
    assert!(
        source.contains("trait TaskTerminalObserver"),
        "TaskAppService should isolate terminal side effects behind a separate observer bridge"
    );
    assert!(
        source.contains("terminal_observer: &'a dyn TaskTerminalObserver"),
        "TaskAppService should not route terminal side effects through the approval responder"
    );
    assert!(
        source.contains(".resolve_approval_response("),
        "TaskAppService::respond_approval_with_options must own approval response resolution"
    );
    assert!(
        source.contains(".complete_resolved_approval_without_tool_continuation("),
        "TaskAppService::respond_approval_with_options must complete non-tool approval responses through RuntimeArchitecture"
    );
}

#[test]
fn approved_tool_continuation_bridge_uses_target_service_entrypoint() {
    if legacy_facade_deleted() {
        return;
    }
    let task_source = app_source("task/service.rs");
    let runtime_source = runtime_impl_source();
    let approved_tool_service = app_source("app/services/approved_tool_continuation.rs");

    assert!(
        !task_source.contains("legacy_continue_approved_tool_response"),
        "approved tool continuation bridge must not call a legacy-named compatibility runtime helper"
    );
    assert!(
        !runtime_source.contains("pub(crate) async fn legacy_continue_approved_tool_response"),
        "compatibility runtime approved-tool continuation helper must no longer be legacy-named"
    );
    assert!(
        runtime_source.contains("pub(crate) async fn continue_approved_tool_response"),
        "compatibility runtime should expose the target-style approved continuation adapter"
    );
    assert!(
        approved_tool_service.contains("continue_after_approved_tool"),
        "approved tool continuation service should own the full approved-tool continuation entrypoint"
    );
    assert!(
        !task_source.contains("legacy_observe_terminal_approval_task"),
        "terminal observer bridge must not call a legacy-named compatibility runtime helper"
    );
    assert!(
        !runtime_source.contains("pub(crate) async fn legacy_observe_terminal_approval_task"),
        "compatibility runtime terminal observer helper must no longer be legacy-named"
    );
    assert!(
        runtime_source.contains("pub(crate) async fn observe_terminal_approval_task"),
        "compatibility runtime should expose the target-style terminal observer adapter"
    );
}

#[test]
fn approved_tool_continuation_service_owns_remaining_model_loop_continuation() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime_source = runtime_impl_source();
    let approved_tool_service = app_source("app/services/approved_tool_continuation.rs");
    let continuation_start = runtime_source
        .find("pub(crate) async fn continue_approved_tool_response")
        .expect("approved continuation adapter should remain explicit");
    let terminal_start = runtime_source
        .find("pub(crate) async fn observe_terminal_approval_task")
        .expect("terminal observer adapter should remain after approved continuation");
    let continuation_body = &runtime_source[continuation_start..terminal_start];
    assert!(
        !continuation_body.contains("Task 9/10 blocked"),
        "approved continuation adapter should no longer be marked as a Task 9/10 legacy blocker"
    );
    assert!(
        !continuation_body.contains("execute_model_turn_loop"),
        "approved continuation adapter must not directly enter the model turn loop"
    );
    assert!(
        approved_tool_service.contains("continue_after_approved_tool")
            && approved_tool_service.contains("continue_approved_tool_model_loop"),
        "approved tool continuation service must own the remaining model loop continuation"
    );
    for moved_dependency in [
        "load_approved_tool_prompt_context",
        "build_approved_tool_replay_events",
        "emit_approved_tool_context_signal",
        "assemble_replay_messages_with_trace",
        "execute_approved_tool_call",
        "apply_approved_tool_transition",
        "complete_stub_tool_result",
    ] {
        assert!(
            approved_tool_service.contains(moved_dependency),
            "approved tool continuation service must own moved replay dependency: {moved_dependency}"
        );
    }
    assert!(
        !runtime_source.contains("Task 9/10 blocked: terminal observer side effects"),
        "terminal observer side effects should no longer be marked as a Task 9/10 legacy blocker"
    );
}

#[test]
fn approved_tool_continuation_delegates_stub_tool_completion_to_assistant_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime_source = runtime_impl_source();
    let assistant_completion_service = app_source("app/services/model_assistant_completion.rs");
    let approved_tool_service = app_source("app/services/approved_tool_continuation.rs");
    let continuation_start = runtime_source
        .find("pub(crate) async fn continue_approved_tool_response")
        .expect("approved continuation adapter should remain explicit");
    let terminal_start = runtime_source
        .find("pub(crate) async fn observe_terminal_approval_task")
        .expect("terminal observer adapter should remain after approved continuation");
    let continuation_body = &runtime_source[continuation_start..terminal_start];

    assert!(
        approved_tool_service.contains("complete_stub_tool_result"),
        "approved tool continuation service should delegate stub-tool completion through its runtime port"
    );
    assert!(
        !runtime_source
            .contains("ModelAssistantCompletionService::complete_final_assistant_model_turn")
            && !runtime_source.contains("FinalAssistantCompletionInput::stub_tool_completion"),
        "approved tool continuation compatibility facade must not own assistant completion service details"
    );
    assert!(
        runtime_task_boundary_source()
            .contains("impl ApprovedToolContinuationRuntimePort for RuntimeArchitecture")
            && runtime_task_boundary_source()
                .contains("ModelAssistantCompletionService::complete_final_assistant_model_turn")
            && runtime_task_boundary_source()
                .contains("FinalAssistantCompletionInput::stub_tool_completion"),
        "RuntimeArchitecture approved tool continuation runtime port should use the assistant completion service and stub-tool input constructor"
    );
    assert!(
        !continuation_body.contains("persist_assistant_turn_and_complete_task"),
        "approved tool continuation must not inline assistant turn persistence"
    );
    assert!(
        assistant_completion_service.contains("\"tool result persisted\"")
            && assistant_completion_service.contains("write_assistant_delta: Some(true)"),
        "assistant completion service must preserve stub-tool completion reason and assistant delta behavior"
    );
}

#[test]
fn approved_tool_continuation_delegates_model_loop_replay_preparation_to_service() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime_source = runtime_impl_source();
    let services_mod = app_source("app/services/mod.rs");
    let approved_tool_service = app_source("app/services/approved_tool_continuation.rs");
    let continuation_start = runtime_source
        .find("pub(crate) async fn continue_approved_tool_response")
        .expect("approved continuation adapter should remain explicit");
    let terminal_start = runtime_source
        .find("pub(crate) async fn observe_terminal_approval_task")
        .expect("terminal observer adapter should remain after approved continuation");
    let continuation_body = &runtime_source[continuation_start..terminal_start];

    assert!(
        services_mod.contains("pub(crate) mod approved_tool_continuation;"),
        "app services module should expose approved tool continuation service"
    );
    assert!(
        approved_tool_service.contains("pub(crate) struct ApprovedToolContinuationService")
            && approved_tool_service.contains("pub(crate) struct ApprovedToolModelLoopReplayInput")
            && approved_tool_service.contains("pub(crate) struct ApprovedToolModelLoopReplay")
            && approved_tool_service
                .contains("pub(crate) trait ApprovedToolContinuationRuntimePort"),
        "approved tool continuation replay seam should live outside session_runtime"
    );
    assert!(
        continuation_body.contains("ApprovedToolContinuationService::continue_after_approved_tool"),
        "approved tool continuation adapter should delegate full continuation through the service"
    );
    assert!(
        approved_tool_service
            .contains("ApprovedToolContinuationService::prepare_model_loop_replay"),
        "approved tool continuation service should delegate model-loop replay preparation through its replay helper"
    );
    assert!(
        !runtime_source
            .contains("ApprovedToolContinuationRuntimePort\r\n    for SessionRuntimeAppService")
            && !runtime_source
                .contains("ApprovedToolContinuationRuntimePort\n    for SessionRuntimeAppService"),
        "ApprovedToolContinuationRuntimePort must not be implemented by the compatibility facade"
    );
    assert!(
        runtime_task_boundary_source()
            .contains("impl ApprovedToolContinuationRuntimePort for RuntimeArchitecture"),
        "RuntimeArchitecture must own the approved tool continuation runtime port adapter"
    );
    let task_boundary = runtime_task_boundary_source();
    let port_impl_body = task_boundary
        .split("impl ApprovedToolContinuationRuntimePort for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("approved tool continuation runtime port impl body");
    for required in [
        "prepare_approved_tool_continuation",
        "execute_approved_tool_runtime_call",
        "compact_executed_tool_outcome_for_replay",
        "apply_recommended_tool_transition",
        "ModelTurnLoopService::execute_model_turn_loop",
        "ModelAssistantCompletionService::complete_final_assistant_model_turn",
        "load_or_rebuild_session_prompt_context",
        "build_replay_events_with_compacted_tool_outputs",
        "emit_context_signal",
    ] {
        assert!(
            port_impl_body.contains(required),
            "approved tool continuation runtime port adapter must own side effect detail: {required}"
        );
    }
    for forbidden in [
        "load_or_rebuild_session_prompt_context",
        "list_memories_for_context",
        "list_active_profile_facts_for_context",
        "build_recovery_note(",
        "build_replay_events_with_compacted_tool_outputs",
        "assemble_replay_messages_with_trace",
        "emit_context_signal(",
    ] {
        assert!(
            !continuation_body.contains(forbidden),
            "approved tool continuation bridge must not inline replay preparation detail: {forbidden}"
        );
    }
}

#[test]
fn core_runtime_dtos_do_not_reference_store_ports_or_runtime_container() {
    let source = app_source("app/core_types.rs");
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("SessionRuntimeAppService"));
    assert!(!source.contains("RuntimeDependencyHandles"));
}

#[ignore = "enabled after M2 coordinator switch removes legacy core method bodies"]
#[test]
fn legacy_core_runtime_method_bodies_are_removed_after_m2() {
    let source = runtime_impl_source();
    for needle in [
        "async fn submit_prompt_for_session",
        "async fn transition_task",
    ] {
        assert!(
            !source.contains(needle),
            "legacy runtime method body remains: {needle}"
        );
    }
}

#[test]
fn background_prompt_registration_runtime_method_is_only_an_architecture_adapter() {
    let composition = app_source("app/composition.rs");
    let boundary = app_source("app/boundaries/model.rs");
    let body = method_body(&boundary, "register_background_prompt");
    assert!(
        body.contains("self.task_service()")
            && body.contains(".register_background_prompt(")
            && body.contains(".await"),
        "background prompt registration should be routed directly through TaskService"
    );
    assert!(
        !composition.contains("async fn register_background_prompt("),
        "RuntimeArchitecture must not retain pass-through register_background_prompt wrapper"
    );
    for forbidden in [
        "background_job_store",
        "append_event(",
        "BackgroundJobScheduled",
        "TaskLifecycleState::WaitingBackground",
        "BackgroundJobRecord",
    ] {
        assert!(
            !body.contains(forbidden),
            "background prompt registration adapter must not inline background orchestration detail: {forbidden}"
        );
    }
}

#[test]
fn task_transition_runtime_method_delegates_state_change_to_architecture() {
    let composition = app_source("app/composition.rs");
    let body = composition
        .split("async fn transition_task_record_with_runtime_effects(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn project_terminal_experience_for_task")
                .next()
        })
        .or_else(|| {
            composition
                .split("async fn transition_task(")
                .nth(1)
                .and_then(|tail| {
                    tail.split("async fn project_terminal_experience_for_task")
                        .next()
                })
        })
        .expect("task transition adapter body");
    assert!(
        composition.contains(".transition_task_record(task, next, reason)")
            || composition.contains("transition_task_record_with_runtime_effects"),
        "task transition runtime method should delegate state changes through RuntimeArchitecture"
    );
    for forbidden in [
        "TaskStateChangedPayload",
        "append_task_event(",
        "TaskEventKind::TaskStateChanged",
        "TaskLifecycleState::Queued",
    ] {
        assert!(
            !body.contains(forbidden),
            "task transition runtime method must not inline task-state event detail: {forbidden}"
        );
    }
    assert!(
        body.contains("project_terminal_experience_for_task"),
        "remaining blocker is terminal experience projection side effect"
    );
}

#[test]
fn submit_prompt_for_session_is_only_a_prepared_submit_adapter() {
    let source = app_source("app/services/prompt_execution.rs");
    let body = source
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("self.execute_prepared_task_submit").next())
        .expect("submit prompt for session body");

    assert!(
        body.contains(".execute_prepared_submit_for_session(")
            || body.contains(".record_submit_evidence("),
        "prepared submit orchestration should delegate through PromptExecutionEngine"
    );
    for forbidden in [
        "load_or_rebuild_session_prompt_context",
        "create_prompt_task(",
        "PromptSubmitExecutor::execute_prepared_task_submit",
        "RuntimeEventKind::UserPromptSubmitted",
        "runtime_event_store",
        "append_event(",
    ] {
        assert!(
            !body.contains(forbidden),
            "session runtime submit adapter must not inline prepared submit orchestration: {forbidden}"
        );
    }
}

#[test]
fn submit_prompt_for_session_delegates_prompt_task_planning() {
    let source = app_source("app/services/prompt_execution.rs");
    let body = source
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("let evidence = executor").next())
        .expect("submit prompt planning body");
    assert!(
        body.contains(".create_submit_prompt_task(")
            && body.contains("&session")
            && body.contains("prompt_text.clone()"),
        "prepared submit orchestration should delegate prompt task planning through executor"
    );
    for forbidden in [
        "task_store",
        "create_task(TaskRecord",
        "append_task_event(TaskEventRecord",
        "TaskLifecycleState::Queued",
        "TaskEventKind::TaskCreated",
        "PromptExecutionWorkflow::task_created_payload",
        "TaskLifecycleState::Planned",
        "\"prompt accepted\"",
    ] {
        assert!(
            !body.contains(forbidden),
            "submit prompt planning must not inline task planning detail: {forbidden}"
        );
    }
}

#[test]
fn submit_prompt_for_session_delegates_gateway_channel_evidence_recording() {
    let prompt_execution = app_source("app/services/prompt_execution.rs");
    let body = prompt_execution
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("record_submit_user_prompt").next())
        .expect("submit prompt evidence body");
    assert!(
        body.contains("record_submit_evidence("),
        "submit prompt should delegate gateway/channel evidence recording"
    );

    let composition = app_source("app/composition.rs");
    let evidence_helper = composition
        .split("async fn record_submit_evidence")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_submit_user_prompt").next())
        .expect("submit evidence helper body");
    for required in [
        "GatewayIngressReceived",
        "channel_prompt_evidence_snapshot",
        "ChannelPromptEvidenceRecorded",
        "GoalMemoryLinkKind::ChannelEvidence",
        "record_goal_memory_link",
    ] {
        assert!(
            evidence_helper.contains(required),
            "submit evidence helper must own evidence detail: {required}"
        );
    }
}

#[test]
fn submit_prompt_for_session_delegates_user_prompt_event_recording() {
    let source = app_source("app/services/prompt_execution.rs");
    let body = source
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("let guard = self").next())
        .expect("submit prompt user event body");
    assert!(
        body.contains(".record_submit_user_prompt("),
        "prepared submit orchestration should delegate user prompt event and hook observation"
    );
    for forbidden in [
        "RuntimeEventKind::UserPromptSubmitted",
        "user_prompt_submitted_payload",
        "HookLifecycleEvent::UserPromptSubmitted",
        "observe_hook_lifecycle_best_effort",
    ] {
        assert!(
            !body.contains(forbidden),
            "submit prompt body must not inline user prompt event detail: {forbidden}"
        );
    }

    let composition = app_source("app/composition.rs");
    let helper = composition
        .split("async fn record_submit_user_prompt")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_submit_skill_context").next())
        .expect("submit user prompt helper body");
    for required in [
        "RuntimeEventKind::UserPromptSubmitted",
        "user_prompt_with_memory_provenance",
        "HookLifecycleEvent::UserPromptSubmitted",
        "observe_hook_lifecycle_best_effort",
    ] {
        assert!(
            helper.contains(required),
            "submit user prompt helper must own user prompt event detail: {required}"
        );
    }
}

#[test]
fn submit_executor_no_longer_exposes_user_prompt_side_effect_hook() {
    let contracts = app_source("app/contracts.rs");
    let prompt_submit_executor = contracts
        .split("trait PromptSubmitExecutor")
        .nth(1)
        .and_then(|tail| tail.split("trait RuntimeSideEffects").next())
        .expect("PromptSubmitExecutor body");
    assert!(
        !prompt_submit_executor.contains("observe_user_prompt_submitted"),
        "PromptSubmitExecutor should not expose a separate user-prompt side-effect hook after record_submit_user_prompt owns the event and hook observation"
    );

    let model_boundary = runtime_model_boundary_source();
    let prompt_submit_impl = model_boundary
        .split("impl PromptSubmitExecutor for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("PromptSubmitExecutor impl body");
    assert!(
        !prompt_submit_impl.contains("async fn observe_user_prompt_submitted"),
        "SessionRuntimeAppService PromptSubmitExecutor impl should not keep the old user-prompt side-effect hook"
    );
}

#[test]
fn submit_executor_no_longer_exposes_lifecycle_skill_side_effect_hook() {
    let contracts = app_source("app/contracts.rs");
    let prompt_submit_executor = contracts
        .split("trait PromptSubmitExecutor")
        .nth(1)
        .and_then(|tail| tail.split("trait RuntimeSideEffects").next())
        .expect("PromptSubmitExecutor body");
    assert!(
        !prompt_submit_executor.contains("record_lifecycle_skill_attachment"),
        "PromptSubmitExecutor should not expose a separate lifecycle skill side-effect hook after record_submit_skill_context owns skill context recording"
    );

    let model_boundary = runtime_model_boundary_source();
    let prompt_submit_impl = model_boundary
        .split("impl PromptSubmitExecutor for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("PromptSubmitExecutor impl body");
    assert!(
        !prompt_submit_impl.contains("async fn record_lifecycle_skill_attachment"),
        "SessionRuntimeAppService PromptSubmitExecutor impl should not keep the old lifecycle skill side-effect hook"
    );
}

#[test]
fn submit_prompt_for_session_delegates_prompt_guard_orchestration() {
    let source = app_source("app/services/prompt_execution.rs");
    let body = source
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("record_submit_skill_context(").next())
        .expect("submit prompt guard body");
    assert!(
        body.contains(".evaluate_prepared_submit_guard(")
            && body.contains("PreparedPromptGuardInput {")
            && body.contains("source_kind: PromptExecutionWorkflow::prompt_guard_source_kind("),
        "prepared submit orchestration should delegate guard evaluation and failed-task orchestration"
    );
    for forbidden in [
        "evaluate_prompt_guard_for_task",
        "PromptGuardVerdictOutcome",
        "transition_task_and_record_runtime_event",
        "prompt guard review required",
        "prompt guard blocked",
    ] {
        assert!(
            !body.contains(forbidden),
            "submit prompt must not inline prompt guard orchestration detail: {forbidden}"
        );
    }

    let model_boundary = runtime_model_boundary_source();
    let helper = model_boundary
        .split("async fn evaluate_prepared_submit_guard")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_submit_user_prompt").next())
        .expect("prepared prompt guard helper body");
    for required in [
        "source_kind",
        "evaluate_prompt_guard_for_task",
        "PromptGuardVerdictOutcome",
        "transition_task_and_record_runtime_event",
    ] {
        assert!(
            helper.contains(required),
            "prepared prompt guard helper must own guard detail: {required}"
        );
    }
}

#[test]
fn submit_prompt_for_session_delegates_skill_context_recording() {
    let source = app_source("app/services/prompt_execution.rs");
    let body = source
        .split("pub(crate) async fn execute_prepared_submit_for_session")
        .nth(1)
        .and_then(|tail| tail.split("self.execute_prepared_task_submit").next())
        .expect("submit prompt skill context body");
    assert!(
        body.contains(".record_submit_skill_context("),
        "prepared submit orchestration should delegate skill context event recording"
    );
    for forbidden in [
        "for skipped in &skill_resolution.skipped",
        "for attachment in &skill_resolution.attached",
        "RuntimeEventKind::SkillContextSkipped",
        "RuntimeEventKind::SkillContextAttached",
        "skill_context_skipped_payload",
        "skill_context_attached_payload",
        "GoalMemoryLinkKind::SkillVersion",
        "record_goal_memory_link",
    ] {
        assert!(
            !body.contains(forbidden),
            "submit prompt must not inline skill context detail: {forbidden}"
        );
    }

    let composition = app_source("app/composition.rs");
    let helper = composition
        .split("async fn record_submit_skill_context")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn build_prompt_context_snapshot_from_loaded_context")
                .next()
        })
        .expect("submit skill context helper body");
    for required in [
        "RuntimeEventKind::SkillContextSkipped",
        "RuntimeEventKind::SkillContextAttached",
        "skill_context_skipped_payload",
        "skill_context_attached_payload",
        "GoalMemoryLinkKind::SkillVersion",
        "record_goal_memory_link",
    ] {
        assert!(
            helper.contains(required),
            "submit skill context helper must own skill context detail: {required}"
        );
    }
}

#[test]
fn migrated_core_runtime_method_bodies_are_removed_after_m2() {
    let source = legacy_compat_runtime_source();
    for needle in [
        "async fn execute_model_turn_loop",
        "async fn execute_registered_tool_request",
        "async fn execute_background_job",
    ] {
        assert!(
            !source.contains(needle),
            "migrated runtime method body must not return to session_runtime: {needle}"
        );
    }
}

#[tokio::test]
async fn runtime_service_dependency_counts_match_m1_design() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_zen_agent_app().await?;
    let snapshot = service.runtime_architecture_snapshot_for_test();

    assert_eq!(
        snapshot.dependency_counts,
        vec![
            ("session".to_owned(), 7),
            ("session_skill_state".to_owned(), 3),
            ("turn".to_owned(), 14),
            ("task".to_owned(), 13),
            ("tool".to_owned(), 23),
            ("prompt_execution".to_owned(), 0),
            ("memory".to_owned(), 10),
            ("knowledge".to_owned(), 6),
            ("prompt_context".to_owned(), 5),
            ("learning".to_owned(), 11),
            ("channel".to_owned(), 12),
            ("stewardship".to_owned(), 9),
            ("autonomy".to_owned(), 2),
        ]
    );
    Ok(())
}

#[test]
fn runtime_services_store_shareable_arc_handles() {
    let source = app_source("app/composition.rs");
    for handle in [
        "pub session: Arc<SessionService>",
        "pub turn: Arc<TurnService>",
        "pub task: Arc<TaskService>",
        "pub tool: Arc<ToolService>",
        "pub prompt_execution: Arc<PromptExecutionEngine>",
    ] {
        assert!(source.contains(handle), "missing shared handle: {handle}");
    }
}

#[test]
fn legacy_domain_services_do_not_retain_full_runtime_after_m3() {
    for file in [
        "memory/service.rs",
        "learning/service.rs",
        "channel/service.rs",
        "stewardship/service.rs",
        "autonomy/service.rs",
        "extensions/service.rs",
    ] {
        let source = app_source(file);
        for forbidden in [
            "SessionRuntimeAppService",
            "RuntimeArchitecture",
            "RuntimeCoordinator",
            "RuntimeServices",
            "RuntimeDependencyHandles",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} must not retain full runtime dependency after M3: {forbidden}"
            );
        }
    }
}

#[test]
fn m3_app_services_own_domain_methods() {
    for (file, methods) in [
        (
            "app/services/memory.rs",
            [
                "remember_user_memory",
                "remember_workspace_memory",
                "remember_session_memory",
                "list_memory_evidence_for_session",
            ]
            .as_slice(),
        ),
        (
            "app/services/learning.rs",
            [
                "list_learning_intents",
                "review_learning_intent",
                "route_learning_intent",
                "list_profile_facts",
                "accept_skill_candidate",
                "activate_skill_version",
                "project_terminal_experience_for_task",
            ]
            .as_slice(),
        ),
        (
            "app/services/channel.rs",
            [
                "ensure_builtin_channel_seeds",
                "submit_channel_ingress",
                "queue_channel_assistant_response",
                "tick_channel_delivery",
            ]
            .as_slice(),
        ),
        (
            "app/services/stewardship.rs",
            [
                "create_stewardship_goal",
                "create_follow_up",
                "create_schedule_intent",
                "execute_scheduled_automation_runs",
                "link_task_to_goal_memory",
            ]
            .as_slice(),
        ),
        (
            "app/services/autonomy.rs",
            [
                "set_workspace_autonomy_level",
                "grant_delegation_scope",
                "decide_autonomy",
                "list_autonomy_audit_events",
            ]
            .as_slice(),
        ),
        (
            "app/services/extensions.rs",
            [
                "list_extensions",
                "list_skill_packages",
                "open_remote_registry_install_review",
                "inspect_executable_source_lifecycle",
            ]
            .as_slice(),
        ),
    ] {
        let source = app_source(file);
        for method in methods {
            assert!(
                source.contains(method),
                "{file} must own representative M3 domain method: {method}"
            );
        }
    }
}

#[test]
fn extension_service_owns_skill_package_listing() {
    let service = app_source("app/services/extensions.rs");
    let body = service
        .split("pub(crate) async fn list_skill_packages(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn open_remote_registry_install_review")
                .next()
        })
        .expect("ExtensionService::list_skill_packages body");

    assert!(
        !body.contains("requires operator workflow migration"),
        "ExtensionService::list_skill_packages must not remain a placeholder"
    );
    for required in [
        "list_skill_package_states",
        "list_skill_packages",
        "list_skill_authoring_diagnostics",
        "build_skill_package_summary_snapshot",
    ] {
        assert!(
            body.contains(required),
            "ExtensionService::list_skill_packages must own {required}"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_skill_package_listing() {
    let facade = app_source("extensions/service.rs");
    let body = facade
        .split("pub async fn list_skill_packages(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn inspect_skill_package").next())
        .expect("ExtensionsAppService::list_skill_packages body");

    assert!(
        body.contains("self.runtime.list_skill_packages().await"),
        "legacy ExtensionsAppService::list_skill_packages must delegate through its bounded runtime facade"
    );
    for forbidden in [
        "skill_package_state_store_ref",
        "extension_catalog_ref",
        "build_skill_package_summary_snapshot",
        "state_records_by_skill_name",
    ] {
        assert!(
            !body.contains(forbidden),
            "legacy ExtensionsAppService::list_skill_packages must not inline package listing: {forbidden}"
        );
    }
}

#[test]
fn extension_service_owns_remote_registry_install_review_opening() {
    let service = app_source("app/services/extensions.rs");
    let body = service
        .split("pub(crate) async fn open_remote_registry_install_review(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn inspect_executable_source_lifecycle")
                .next()
        })
        .expect("ExtensionService::open_remote_registry_install_review body");

    assert!(
        !body.contains("requires operator workflow migration"),
        "ExtensionService::open_remote_registry_install_review must not remain a placeholder"
    );
    for required in [
        "latest_remote_registry_evidence",
        "require_remote_catalog_entry",
        "build_remote_registry_install_review_record",
        "record_remote_registry_install_review",
        "build_remote_registry_install_review_snapshot",
    ] {
        assert!(
            body.contains(required),
            "ExtensionService::open_remote_registry_install_review must own {required}"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_remote_registry_install_review_opening() {
    let facade = app_source("extensions/service.rs");
    let body = facade
        .split("pub async fn open_remote_registry_install_review(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn approve_remote_registry_install_review")
                .next()
        })
        .expect("ExtensionsAppService::open_remote_registry_install_review body");

    assert!(
        body.contains("self.runtime\n            .open_remote_registry_install_review")
            || body.contains("self.runtime.open_remote_registry_install_review"),
        "legacy ExtensionsAppService::open_remote_registry_install_review must delegate through its bounded runtime facade"
    );
    for forbidden in [
        "latest_remote_registry_evidence",
        "require_remote_catalog_entry",
        "build_remote_registry_install_review_record",
        "record_remote_registry_install_review",
    ] {
        assert!(
            !body.contains(forbidden),
            "legacy ExtensionsAppService::open_remote_registry_install_review must not inline install review opening: {forbidden}"
        );
    }
}

#[test]
fn extension_service_owns_remote_registry_install_review_decisions() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "approve_remote_registry_install_review",
            "pub(crate) async fn reject_remote_registry_install_review",
            [
                "get_remote_registry_install_review",
                "approve_review_record",
                "build_remote_registry_staged_proposal",
                "record_remote_registry_staged_proposal",
                "build_remote_registry_install_review_snapshot",
            ]
            .as_slice(),
        ),
        (
            "reject_remote_registry_install_review",
            "pub(crate) async fn inspect_executable_source_lifecycle",
            [
                "get_remote_registry_install_review",
                "reject_review_record",
                "build_remote_registry_install_review_snapshot",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }
}

#[test]
fn legacy_extension_facade_delegates_remote_registry_install_review_decisions() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        (
            "approve_remote_registry_install_review",
            "pub async fn reject_remote_registry_install_review",
        ),
        (
            "reject_remote_registry_install_review",
            "pub async fn list_remote_registry_staged_proposals",
        ),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "get_remote_registry_install_review",
            "approve_review_record",
            "reject_review_record",
            "record_remote_registry_staged_proposal",
        ] {
            assert!(
                !body.contains(forbidden),
                "legacy ExtensionsAppService::{method} must not inline review decision logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_remote_registry_staged_proposal_listing() {
    let service = app_source("app/services/extensions.rs");
    let body = service
        .split("pub(crate) async fn list_remote_registry_staged_proposals(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn inspect_executable_source_lifecycle")
                .next()
        })
        .expect("ExtensionService::list_remote_registry_staged_proposals body");

    for required in [
        "remote_registry_review_store",
        "list_remote_registry_staged_proposals",
        "RemoteRegistryStagedProposalQuery",
        "build_remote_registry_staged_proposal_snapshot",
    ] {
        assert!(
            body.contains(required),
            "ExtensionService::list_remote_registry_staged_proposals must own {required}"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_remote_registry_staged_proposal_listing() {
    let facade = app_source("extensions/service.rs");
    let body = facade
        .split("pub async fn list_remote_registry_staged_proposals(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn list_skill_packages").next())
        .expect("ExtensionsAppService::list_remote_registry_staged_proposals body");

    assert!(
        body.contains("self.runtime\n            .list_remote_registry_staged_proposals")
            || body.contains("self.runtime.list_remote_registry_staged_proposals"),
        "legacy ExtensionsAppService::list_remote_registry_staged_proposals must delegate through its bounded runtime facade"
    );
    for forbidden in [
        "remote_registry_review_store",
        "RemoteRegistryStagedProposalQuery",
        "build_remote_registry_staged_proposal_snapshot",
    ] {
        assert!(
            !body.contains(forbidden),
            "legacy ExtensionsAppService::list_remote_registry_staged_proposals must not inline staged proposal listing: {forbidden}"
        );
    }
}

#[test]
fn extension_service_owns_remote_registry_refresh_and_catalog_reads() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "refresh_remote_registry",
            "pub(crate) async fn list_remote_registries",
            [
                "list_remote_registry_sources",
                "remote_registry_catalog_store",
                "remote_registry_evidence_store",
                "refresh_registry_catalog",
                "record_remote_registry_refresh_evidence",
                "build_remote_registry_refresh_snapshot",
            ]
            .as_slice(),
        ),
        (
            "list_remote_registries",
            "pub(crate) async fn inspect_remote_registry",
            [
                "list_remote_registry_sources",
                "latest_remote_registry_refresh_evidence",
                "build_remote_registry_source_operator_snapshot",
            ]
            .as_slice(),
        ),
        (
            "inspect_remote_registry",
            "pub(crate) async fn list_remote_catalog_entries",
            ["list_remote_registries", "registry_id"].as_slice(),
        ),
        (
            "list_remote_catalog_entries",
            "pub(crate) async fn inspect_remote_catalog_entry",
            [
                "latest_remote_registry_evidence",
                "build_remote_catalog_entry_operator_snapshot",
            ]
            .as_slice(),
        ),
        (
            "inspect_remote_catalog_entry",
            "pub(crate) async fn open_remote_registry_install_review",
            ["list_remote_catalog_entries", "entry_id"].as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }
}

#[test]
fn legacy_extension_facade_delegates_remote_registry_refresh_and_catalog_reads() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        (
            "refresh_remote_registry",
            "pub async fn list_remote_registries",
        ),
        (
            "list_remote_registries",
            "pub async fn inspect_remote_registry",
        ),
        (
            "inspect_remote_registry",
            "pub async fn list_remote_catalog_entries",
        ),
        (
            "list_remote_catalog_entries",
            "pub async fn inspect_remote_catalog_entry",
        ),
        (
            "inspect_remote_catalog_entry",
            "pub async fn open_remote_registry_install_review",
        ),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "list_remote_registry_sources",
            "refresh_registry_catalog",
            "record_remote_registry_refresh_evidence",
            "build_remote_registry_refresh_snapshot",
            "build_remote_registry_source_operator_snapshot",
            "build_remote_catalog_entry_operator_snapshot",
            "latest_remote_registry_evidence",
        ] {
            assert!(
                !body.contains(forbidden),
                "legacy ExtensionsAppService::{method} must not inline remote registry read logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_skill_package_inspect_and_file_view() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "inspect_skill_package",
            "pub(crate) async fn view_skill_package_file",
            [
                "require_skill_package",
                "skill_package_state_snapshot",
                "get_skill_authoring_diagnostics",
                "build_skill_package_inspect_snapshot",
            ]
            .as_slice(),
        ),
        (
            "view_skill_package_file",
            "pub(crate) async fn inspect_executable_source_lifecycle",
            [
                "require_skill_package",
                "view_skill_package_file",
                "MAX_SKILL_PACKAGE_VIEW_BYTES",
                "SkillPackageFileViewSnapshot",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }
}

#[test]
fn legacy_extension_facade_delegates_skill_package_inspect_and_file_view() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        (
            "inspect_skill_package",
            "pub async fn view_skill_package_file",
        ),
        (
            "view_skill_package_file",
            "pub async fn disable_skill_package",
        ),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "require_skill_package",
            "skill_package_state_snapshot",
            "get_skill_authoring_diagnostics",
            "view_skill_package_file",
            "build_skill_package_inspect_snapshot",
        ] {
            assert!(
                !body.contains(forbidden) || forbidden == method,
                "legacy ExtensionsAppService::{method} must not inline skill package read logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_skill_package_state_transitions() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "disable_skill_package",
            "pub(crate) async fn enable_skill_package",
            [
                "set_skill_package_state",
                "SkillPackageRuntimeState::Disabled",
                "disabled_reason",
            ]
            .as_slice(),
        ),
        (
            "enable_skill_package",
            "pub(crate) async fn inspect_executable_source_lifecycle",
            [
                "set_skill_package_state",
                "SkillPackageRuntimeState::Enabled",
                "None",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }

    let helper = service
        .split("async fn set_skill_package_state(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn latest_remote_registry_evidence")
                .next()
        })
        .expect("ExtensionService::set_skill_package_state body");
    for expected in [
        "require_skill_package",
        "SkillPackageStateRecord",
        "upsert_skill_package_state",
        "skill_package_state_snapshot",
    ] {
        assert!(
            helper.contains(expected),
            "ExtensionService::set_skill_package_state must own {expected}"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_skill_package_state_transitions() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        ("disable_skill_package", "pub async fn enable_skill_package"),
        ("enable_skill_package", "pub async fn explain_skill_package"),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "set_skill_package_state",
            "SkillPackageStateRecord",
            "upsert_skill_package_state",
            "skill_package_state_store_ref",
        ] {
            assert!(
                !body.contains(forbidden) || forbidden == method,
                "legacy ExtensionsAppService::{method} must not inline skill package state transition logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_skill_package_explanation_and_readiness() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "explain_skill_package",
            "pub(crate) async fn inspect_skill_package_readiness",
            [
                "require_skill_package",
                "skill_package_state_snapshot",
                "build_skill_runtime_environment",
                "evaluate_skill_package_attachment",
                "SkillPackageExplanationSnapshot",
            ]
            .as_slice(),
        ),
        (
            "inspect_skill_package_readiness",
            "pub(crate) async fn inspect_executable_source_lifecycle",
            [
                "list_skill_package_states",
                "list_skill_packages",
                "build_skill_runtime_environment",
                "build_skill_package_readiness_snapshot",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }
}

#[test]
fn legacy_extension_facade_delegates_skill_package_explanation_and_readiness() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        (
            "explain_skill_package",
            "pub async fn inspect_skill_package_readiness",
        ),
        (
            "inspect_skill_package_readiness",
            "pub async fn inspect_local_executable_source_readiness_checks",
        ),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "build_skill_runtime_environment",
            "evaluate_skill_package_attachment",
            "build_skill_package_readiness_snapshot",
            "list_skill_package_states",
            "tool_registry_ref",
        ] {
            assert!(
                !body.contains(forbidden),
                "legacy ExtensionsAppService::{method} must not inline skill package explanation/readiness logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_local_executable_source_readiness_checks() {
    let service = app_source("app/services/extensions.rs");
    let body = service
        .split("pub(crate) async fn inspect_local_executable_source_readiness_checks(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn inspect_executable_source_lifecycle")
                .next()
        })
        .expect("ExtensionService::inspect_local_executable_source_readiness_checks body");

    for expected in [
        "list_skill_package_states",
        "list_local_executable_sources",
        "overlay_skill_package_state_on_executable_sources",
        "build_local_executable_sources_readiness_input",
        "build_local_executable_sources_readiness_check",
        "build_local_plugin_executable_readiness_check",
        "build_skill_executable_readiness_check",
    ] {
        assert!(
            body.contains(expected),
            "ExtensionService::inspect_local_executable_source_readiness_checks must own {expected}"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_local_executable_source_readiness_checks() {
    let facade = app_source("extensions/service.rs");
    let body = facade
        .split("pub async fn inspect_local_executable_source_readiness_checks(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn list_executable_source_lifecycles")
                .next()
        })
        .expect("ExtensionsAppService::inspect_local_executable_source_readiness_checks body");

    assert!(
        body.contains(".inspect_local_executable_source_readiness_checks("),
        "legacy ExtensionsAppService::inspect_local_executable_source_readiness_checks must delegate through its bounded runtime facade"
    );
    for forbidden in [
        "list_skill_package_states",
        "list_local_executable_sources",
        "overlay_skill_package_state_on_executable_sources",
        "build_local_executable_sources_readiness_input",
        "build_local_executable_sources_readiness_check",
        "build_local_plugin_executable_readiness_check",
        "build_skill_executable_readiness_check",
    ] {
        assert!(
            !body.contains(forbidden),
            "legacy ExtensionsAppService::inspect_local_executable_source_readiness_checks must not inline readiness logic: {forbidden}"
        );
    }
}

#[test]
fn extension_service_owns_executable_source_lifecycle_reads() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "list_executable_source_lifecycles",
            "pub(crate) async fn inspect_executable_source_lifecycle",
            [
                "local_executable_sources_with_lifecycle_overlay",
                "executable_lifecycle_store",
                "latest_executable_source_lifecycle_evidence",
                "build_executable_source_lifecycle_snapshot",
                "snapshots.sort_by",
            ]
            .as_slice(),
        ),
        (
            "inspect_executable_source_lifecycle",
            "fn remote_registry_review_store",
            [
                "require_local_executable_source",
                "executable_lifecycle_store",
                "latest_executable_source_lifecycle_evidence",
                "build_executable_source_lifecycle_snapshot",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
        assert!(
            !body.contains("requires operator workflow migration"),
            "ExtensionService::{method} must not remain a placeholder"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_executable_source_lifecycle_reads() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        (
            "list_executable_source_lifecycles",
            "pub async fn inspect_executable_source_lifecycle",
        ),
        (
            "inspect_executable_source_lifecycle",
            "pub async fn enable_executable_source",
        ),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "local_executable_sources_with_lifecycle_overlay",
            "require_local_executable_source",
            "executable_lifecycle_store",
            "latest_executable_source_lifecycle_evidence",
            "build_executable_source_lifecycle_snapshot",
        ] {
            assert!(
                !body.contains(forbidden),
                "legacy ExtensionsAppService::{method} must not inline lifecycle read logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_executable_source_lifecycle_transitions() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "enable_executable_source",
            "pub(crate) async fn disable_executable_source",
            [
                "record_executable_source_lifecycle_transition",
                "ExecutableSourceLifecycleAction::Enable",
                "ExecutableSourceLifecycleReasonCode::OperatorEnabled",
            ]
            .as_slice(),
        ),
        (
            "disable_executable_source",
            "pub(crate) async fn degrade_executable_source",
            [
                "record_executable_source_lifecycle_transition",
                "ExecutableSourceLifecycleAction::Disable",
                "ExecutableSourceLifecycleReasonCode::OperatorDisabled",
            ]
            .as_slice(),
        ),
        (
            "degrade_executable_source",
            "pub(crate) async fn recover_executable_source",
            [
                "record_executable_source_lifecycle_transition",
                "ExecutableSourceLifecycleAction::Degrade",
                "ExecutableSourceLifecycleReasonCode::RuntimeDegraded",
            ]
            .as_slice(),
        ),
        (
            "recover_executable_source",
            "pub(crate) async fn record_executable_source_rollback_evidence",
            [
                "require_local_executable_source",
                "ensure_recoverable_manifest",
                "ExecutableSourceLifecycleAction::Recover",
                "ExecutableSourceLifecycleReasonCode::RuntimeRecovered",
            ]
            .as_slice(),
        ),
        (
            "record_executable_source_rollback_evidence",
            "fn remote_registry_review_store",
            [
                "ExecutableSourceLifecycleAction::RecordRollback",
                "ExecutableSourceLifecycleReasonCode::RollbackEvidenceRecorded",
                "request.rollback_posture",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }

    let helper = service
        .split("async fn record_executable_source_lifecycle_transition(")
        .nth(1)
        .and_then(|tail| tail.split("fn remote_registry_review_store").next())
        .expect("ExtensionService::record_executable_source_lifecycle_transition body");
    for expected in [
        "require_local_executable_source",
        "latest_executable_source_lifecycle_evidence",
        "build_executable_source_lifecycle_evidence",
        "record_executable_source_lifecycle_evidence",
    ] {
        assert!(
            helper.contains(expected),
            "ExtensionService::record_executable_source_lifecycle_transition must own {expected}"
        );
    }
}

#[test]
fn legacy_extension_facade_delegates_executable_source_lifecycle_transitions() {
    let facade = app_source("extensions/service.rs");
    for (method, next_method) in [
        (
            "enable_executable_source",
            "pub async fn disable_executable_source",
        ),
        (
            "disable_executable_source",
            "pub async fn degrade_executable_source",
        ),
        (
            "degrade_executable_source",
            "pub async fn recover_executable_source",
        ),
        (
            "recover_executable_source",
            "pub async fn record_executable_source_rollback_evidence",
        ),
        (
            "record_executable_source_rollback_evidence",
            "async fn require_local_executable_source",
        ),
    ] {
        let body = facade
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionsAppService::{method} body"));
        assert!(
            body.contains(&format!(".{method}(")),
            "legacy ExtensionsAppService::{method} must delegate through its bounded runtime facade"
        );
        for forbidden in [
            "record_executable_source_lifecycle_transition",
            "ExecutableSourceLifecycleAction",
            "ExecutableSourceLifecycleReasonCode",
            "ensure_recoverable_manifest",
            "build_executable_source_lifecycle_evidence",
        ] {
            assert!(
                !body.contains(forbidden),
                "legacy ExtensionsAppService::{method} must not inline lifecycle transition logic: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_mcp_operator_workflow() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "list_mcp_servers_for_operator",
            "pub(crate) async fn inspect_mcp_server_for_operator",
            [
                "mcp_operator_config_catalog",
                "snapshot_for_mcp_config",
                "snapshot_for_invalid_mcp_config",
            ]
            .as_slice(),
        ),
        (
            "inspect_mcp_server_for_operator",
            "pub(crate) async fn enable_mcp_server_for_operator",
            [
                "mcp_operator_config",
                "snapshot_for_mcp_config",
                "snapshot_for_invalid_mcp_config",
            ]
            .as_slice(),
        ),
        (
            "enable_mcp_server_for_operator",
            "pub(crate) async fn disable_mcp_server_for_operator",
            ["set_mcp_server_enabled_override"].as_slice(),
        ),
        (
            "disable_mcp_server_for_operator",
            "pub(crate) async fn check_mcp_server_for_operator",
            ["set_mcp_server_enabled_override"].as_slice(),
        ),
        (
            "check_mcp_server_for_operator",
            "fn mcp_operator_config",
            [
                "mcp_operator_store",
                "get_mcp_server_enabled_override",
                "mcp_check_trust_block_reason",
                "build_mcp_check_evidence",
                "record_mcp_server_check_evidence",
                "mcp_client",
                "McpInitializeRequest",
                "McpListToolsRequest",
                "McpListResourcesRequest",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }

    let helper = service
        .split("async fn mcp_check_trust_block_reason(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn set_mcp_server_enabled_override")
                .next()
        })
        .expect("ExtensionService::mcp_check_trust_block_reason body");
    for expected in [
        "external_source_trust_policy",
        "get_trust_policy_for_source",
        "remote_trust_block_reason",
    ] {
        assert!(
            helper.contains(expected),
            "ExtensionService::mcp_check_trust_block_reason must own {expected}"
        );
    }
}

#[test]
fn session_runtime_delegates_mcp_operator_workflow() {
    if legacy_facade_deleted() {
        return;
    }
    let source = app_source("session_runtime_delegates.rs");
    for (method, next_method) in [
        (
            "list_mcp_servers_for_operator",
            "pub async fn inspect_mcp_server_for_operator",
        ),
        (
            "inspect_mcp_server_for_operator",
            "pub async fn enable_mcp_server_for_operator",
        ),
        (
            "enable_mcp_server_for_operator",
            "pub async fn disable_mcp_server_for_operator",
        ),
        (
            "disable_mcp_server_for_operator",
            "pub async fn check_mcp_server_for_operator",
        ),
        ("check_mcp_server_for_operator", "}"),
    ] {
        let body = source
            .split(&format!("pub async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("SessionRuntimeAppService::{method} body"));
        assert!(
            runtime_body_uses_architecture(body),
            "SessionRuntimeAppService::{method} must delegate through RuntimeArchitecture"
        );
        for forbidden in [
            "mcp_operator_config_catalog_ref",
            "mcp_operator_store_ref",
            "mcp_client_for_operator",
            "external_source_trust_policy_store_ref",
            "record_mcp_server_check_evidence",
            "McpInitializeRequest",
        ] {
            assert!(
                !body.contains(forbidden),
                "SessionRuntimeAppService::{method} must not inline MCP operator workflow: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_dependency_preparation_workflow() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "inspect_dependency_preparation",
            "pub(crate) fn create_dependency_preparation_proposal",
            ["LocalDependencyPreparationInspector::new", ".inspect("].as_slice(),
        ),
        (
            "create_dependency_preparation_proposal",
            "pub(crate) fn review_dependency_preparation_proposal",
            [
                "LocalDependencyPreparationInspector::new",
                ".inspect(",
                "build_prepare_proposal",
            ]
            .as_slice(),
        ),
        (
            "review_dependency_preparation_proposal",
            "pub(crate) fn run_dependency_preparation_proposal",
            [
                "DependencyPreparationReviewDecision::Approved",
                "DependencyPreparationReasonCode::Approved",
                "DependencyPreparationReasonCode::Rejected",
            ]
            .as_slice(),
        ),
        (
            "run_dependency_preparation_proposal",
            "pub(crate) async fn refresh_remote_registry",
            [
                "DependencyPreparationRunEvidence",
                "DependencyReadinessState::PolicyBlocked",
                "DependencyPreparationReasonCode::RunDisabled",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }
}

#[test]
fn readiness_dependency_preparation_delegates_to_extension_service() {
    let source = app_source("readiness/dependency_preparation.rs");
    for (method, next_method) in [
        (
            "inspect_dependency_preparation",
            "pub fn create_dependency_preparation_proposal",
        ),
        (
            "create_dependency_preparation_proposal",
            "pub fn review_dependency_preparation_proposal",
        ),
        (
            "review_dependency_preparation_proposal",
            "pub fn run_dependency_preparation_proposal",
        ),
        ("run_dependency_preparation_proposal", "}"),
    ] {
        let body = source
            .split(&format!("pub fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("readiness::dependency_preparation::{method} body"));
        assert!(
            body.contains(&format!("ExtensionService::{method}(")),
            "readiness::dependency_preparation::{method} must delegate to ExtensionService"
        );
        for forbidden in [
            "LocalDependencyPreparationInspector",
            "DependencyReadinessState::PolicyBlocked",
            "DependencyPreparationReasonCode::RunDisabled",
            "build_prepare_proposal",
        ] {
            assert!(
                !body.contains(forbidden),
                "readiness::dependency_preparation::{method} must not inline dependency preparation workflow: {forbidden}"
            );
        }
    }
}

#[test]
fn extension_service_owns_managed_runtime_bootstrap_and_cache_workflows() {
    let service = app_source("app/services/extensions.rs");
    for (method, next_method, required) in [
        (
            "run_managed_runtime_bootstrap_workflow",
            "pub(crate) async fn list_managed_runtime_cache_entries",
            [
                "RuntimeBootstrapRequest",
                "bootstrap_runtime",
                "RuntimeResolutionState::Ready",
                "RuntimeResolveRequest",
                "ManagedRuntimeBootstrapWorkflowOutput",
            ]
            .as_slice(),
        ),
        (
            "list_managed_runtime_cache_entries",
            "pub(crate) async fn inspect_managed_runtime_cache_entry",
            ["RuntimeCacheLifecycleListRequest", "list_cache_entries"].as_slice(),
        ),
        (
            "inspect_managed_runtime_cache_entry",
            "pub(crate) async fn verify_managed_runtime_cache_entry",
            ["RuntimeCacheLifecycleInspectRequest", "inspect_cache_entry"].as_slice(),
        ),
        (
            "verify_managed_runtime_cache_entry",
            "pub(crate) async fn create_managed_runtime_cache_prune_proposal",
            ["RuntimeCacheLifecycleVerifyRequest", "verify_cache_entry"].as_slice(),
        ),
        (
            "create_managed_runtime_cache_prune_proposal",
            "pub(crate) async fn apply_managed_runtime_cache_cleanup",
            ["RuntimeCachePruneProposalRequest", "create_prune_proposal"].as_slice(),
        ),
        (
            "apply_managed_runtime_cache_cleanup",
            "pub(crate) async fn refresh_remote_registry",
            [
                "RuntimeCacheCleanupEvidence",
                "RuntimeCacheLifecycleReasonCode::CleanupNoop",
                "RuntimeCacheCleanupApplyRequest",
                "apply_cleanup",
            ]
            .as_slice(),
        ),
    ] {
        let body = service
            .split(&format!("pub(crate) async fn {method}("))
            .nth(1)
            .and_then(|tail| tail.split(next_method).next())
            .unwrap_or_else(|| panic!("ExtensionService::{method} body"));
        for expected in required {
            assert!(
                body.contains(expected),
                "ExtensionService::{method} must own {expected}"
            );
        }
    }
}

#[test]
fn readiness_managed_runtime_workflows_delegate_to_extension_service() {
    for (file, methods) in [
        (
            "readiness/managed_runtime_bootstrap.rs",
            [(
                "run_managed_runtime_bootstrap_workflow",
                "}",
                [
                    "RuntimeBootstrapRequest",
                    "RuntimeResolveRequest",
                    "bootstrap_runtime",
                    "resolve_runtime",
                ]
                .as_slice(),
            )]
            .as_slice(),
        ),
        (
            "readiness/managed_runtime_cache_lifecycle.rs",
            [
                (
                    "list_managed_runtime_cache_entries",
                    "pub async fn inspect_managed_runtime_cache_entry",
                    ["RuntimeCacheLifecycleListRequest", "list_cache_entries"].as_slice(),
                ),
                (
                    "inspect_managed_runtime_cache_entry",
                    "pub async fn verify_managed_runtime_cache_entry",
                    ["RuntimeCacheLifecycleInspectRequest", "inspect_cache_entry"].as_slice(),
                ),
                (
                    "verify_managed_runtime_cache_entry",
                    "pub async fn create_managed_runtime_cache_prune_proposal",
                    ["RuntimeCacheLifecycleVerifyRequest", "verify_cache_entry"].as_slice(),
                ),
                (
                    "create_managed_runtime_cache_prune_proposal",
                    "pub async fn apply_managed_runtime_cache_cleanup",
                    ["RuntimeCachePruneProposalRequest", "create_prune_proposal"].as_slice(),
                ),
                (
                    "apply_managed_runtime_cache_cleanup",
                    "}",
                    [
                        "RuntimeCacheCleanupApplyRequest",
                        "RuntimeCacheLifecycleReasonCode::CleanupNoop",
                    ]
                    .as_slice(),
                ),
            ]
            .as_slice(),
        ),
    ] {
        let source = app_source(file);
        for (method, next_method, forbidden) in methods {
            let body = source
                .split(&format!("pub async fn {method}("))
                .nth(1)
                .and_then(|tail| tail.split(next_method).next())
                .unwrap_or_else(|| panic!("{file}::{method} body"));
            assert!(
                body.contains(&format!("ExtensionService::{method}(")),
                "{file}::{method} must delegate to ExtensionService"
            );
            for forbidden in *forbidden {
                assert!(
                    !body.contains(forbidden),
                    "{file}::{method} must not inline managed runtime workflow: {forbidden}"
                );
            }
        }
    }
}

#[test]
fn extension_service_owns_managed_runtime_status_workflow() {
    let service = app_source("app/services/extensions.rs");
    let body = service
        .split("pub(crate) async fn list_managed_runtime_statuses(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn refresh_remote_registry")
                .next()
        })
        .expect("ExtensionService::list_managed_runtime_statuses body");

    for expected in [
        "ManagedRuntimeKind::Node",
        "ManagedRuntimeKind::Python",
        "RuntimeResolveRequest",
        "resolve_runtime",
        "status_from_managed_runtime_evidence",
    ] {
        assert!(
            body.contains(expected),
            "ExtensionService::list_managed_runtime_statuses must own {expected}"
        );
    }

    let helper = service
        .split("fn status_from_managed_runtime_evidence(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn refresh_remote_registry")
                .next()
        })
        .expect("ExtensionService::status_from_managed_runtime_evidence body");
    for expected in [
        "ManagedRuntimeStatusSnapshot",
        "ManagedRuntimeLatestBootstrapSummary",
        "resolution_state",
        "latest_bootstrap",
    ] {
        assert!(
            helper.contains(expected),
            "ExtensionService::status_from_managed_runtime_evidence must own {expected}"
        );
    }
}

#[test]
fn readiness_managed_runtime_status_delegates_to_extension_service() {
    let source = app_source("readiness/managed_runtime_status.rs");
    let body = source
        .split("pub async fn list_managed_runtime_statuses(")
        .nth(1)
        .and_then(|tail| tail.split("fn status_from_evidence").next())
        .expect("readiness::managed_runtime_status::list_managed_runtime_statuses body");
    assert!(
        body.contains("ExtensionService::list_managed_runtime_statuses("),
        "readiness::managed_runtime_status::list_managed_runtime_statuses must delegate to ExtensionService"
    );
    for forbidden in [
        "ManagedRuntimeKind::Node",
        "ManagedRuntimeKind::Python",
        "RuntimeResolveRequest",
        "resolve_runtime",
        "status_from_evidence",
    ] {
        assert!(
            !body.contains(forbidden),
            "readiness::managed_runtime_status::list_managed_runtime_statuses must not inline status workflow: {forbidden}"
        );
    }
    assert!(
        !source.contains("fn status_from_evidence("),
        "readiness::managed_runtime_status must not keep projection helper after migration"
    );
}

#[test]
fn extension_service_owns_mcp_resource_read_workflow() {
    let service = app_source("app/services/extensions.rs");
    let body = service
        .split("pub(crate) async fn read_mcp_resource(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn refresh_remote_registry")
                .next()
        })
        .expect("ExtensionService::read_mcp_resource body");

    for expected in [
        "normalize_mcp_resource_uri",
        "allowed_uri_prefixes",
        "connection_status",
        "McpConnectionState::Ready",
        "McpReadResourceRequest",
        "read_resource",
        "McpResourceReadSnapshot",
        "mcp.resource.read_succeeded",
    ] {
        assert!(
            body.contains(expected),
            "ExtensionService::read_mcp_resource must own {expected}"
        );
    }

    let helper = service
        .split("pub(crate) fn normalize_mcp_resource_uri(")
        .nth(1)
        .and_then(|tail| tail.split("fn operator_workspace_id").next())
        .expect("ExtensionService::normalize_mcp_resource_uri body");
    for expected in ["mcp://", "split_once", "server_id"] {
        assert!(
            helper.contains(expected),
            "ExtensionService::normalize_mcp_resource_uri must own {expected}"
        );
    }
}

#[test]
fn mcp_resource_read_compatibility_delegates_to_extension_service() {
    let source = app_source("mcp/resource_read.rs");
    let body = source
        .split("pub async fn read_mcp_resource(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) fn normalize_resource_uri_for_test")
                .next()
        })
        .expect("mcp::resource_read::read_mcp_resource body");
    assert!(
        body.contains("ExtensionService::read_mcp_resource_with_client("),
        "mcp::resource_read::read_mcp_resource must delegate to ExtensionService"
    );
    for forbidden in [
        "allowed_uri_prefixes",
        "connection_status",
        "read_resource",
        "McpReadinessReasonCode",
        "McpReadResourceRequest",
    ] {
        assert!(
            !body.contains(forbidden),
            "mcp::resource_read::read_mcp_resource must not inline resource read workflow: {forbidden}"
        );
    }
}

#[test]
fn session_runtime_delegates_mcp_resource_read_for_test() {
    let source = runtime_impl_source();
    let body = source
        .split("pub async fn read_mcp_resource_for_test(")
        .nth(1)
        .and_then(|tail| tail.split("fn prompt_pressure_input").next())
        .expect("SessionRuntimeAppService::read_mcp_resource_for_test body");
    assert!(
        runtime_body_uses_architecture(body),
        "SessionRuntimeAppService::read_mcp_resource_for_test must delegate through RuntimeArchitecture"
    );
    for forbidden in [
        "mcp_client",
        "read_mcp_resource(",
        "MCP client is not configured",
    ] {
        assert!(
            !body.contains(forbidden),
            "SessionRuntimeAppService::read_mcp_resource_for_test must not inline MCP resource read workflow: {forbidden}"
        );
    }
}

#[test]
fn m3_operator_services_use_reader_contracts() {
    if legacy_facade_deleted() {
        return;
    }
    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("ReadinessSessionReader")
            && contracts.contains("ReadinessProviderReader")
            && contracts.contains("ReadinessToolReader")
            && contracts.contains("ReadinessExtensionReader")
            && contracts.contains("ReadinessLearningReader")
            && contracts.contains("ReadinessPromptContextReader"),
        "app contracts must declare service-owned readiness reader contracts"
    );
    for expected in [
        "trait SessionDiagnosticsReader",
        "trait TaskDiagnosticsReader",
        "trait ToolDiagnosticsReader",
        "trait MemoryDiagnosticsReader",
        "trait LearningDiagnosticsReader",
        "trait ChannelDiagnosticsReader",
        "trait ExtensionDiagnosticsReader",
        "trait PromptContextDiagnosticsReader",
        "trait StewardshipDiagnosticsReader",
        "trait AutonomyDiagnosticsReader",
        "trait AggregatedDiagnosticsReader",
    ] {
        assert!(
            contracts.contains(expected),
            "app contracts must declare narrow service-owned diagnostics reader contracts: {expected}"
        );
    }

    for file in ["app/services/readiness.rs", "app/services/diagnostics.rs"] {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not import or call SessionRuntimeAppService"
        );
    }

    let readiness = app_source("app/services/readiness.rs");
    let diagnostics = app_source("app/services/diagnostics.rs");
    for expected in [
        "session_reader: Arc<dyn SessionDiagnosticsReader>",
        "task_reader: Arc<dyn TaskDiagnosticsReader>",
        "tool_reader: Arc<dyn ToolDiagnosticsReader>",
        "memory_reader: Arc<dyn MemoryDiagnosticsReader>",
        "learning_reader: Arc<dyn LearningDiagnosticsReader>",
        "channel_reader: Arc<dyn ChannelDiagnosticsReader>",
        "extension_reader: Arc<dyn ExtensionDiagnosticsReader>",
        "prompt_context_reader: Arc<dyn PromptContextDiagnosticsReader>",
        "stewardship_reader: Arc<dyn StewardshipDiagnosticsReader>",
        "autonomy_reader: Arc<dyn AutonomyDiagnosticsReader>",
    ] {
        assert!(
            diagnostics.contains(expected),
            "DiagnosticsServiceDeps must expose each service-owned diagnostics reader: {expected}"
        );
    }
    assert!(
        !diagnostics.contains("reader: Arc<dyn DiagnosticsReader>"),
        "DiagnosticsServiceDeps must not depend on one generic diagnostics reader"
    );
    // Reader invocation, payload and error semantics are covered by services_build::reader_tests.

    assert!(
        contracts.contains("async fn inspect_tool_diagnostics")
            && diagnostics.contains("pub(crate) async fn inspect_tool_diagnostics"),
        "DiagnosticsService must expose tool diagnostics through a service-owned reader"
    );
    assert!(
        readiness.contains("Arc<dyn") && readiness.contains("Readiness"),
        "ReadinessServiceDeps must contain explicit readiness reader trait object fields"
    );
    assert!(
        contracts.contains("async fn resolve_readiness_session")
            && contracts.contains("async fn inspect_tool_diagnostics")
            && contracts.contains("async fn estimate_prompt_context_readiness_input"),
        "ReadinessReader must expose service-owned readiness aggregation parts"
    );
    for expected in [
        "trait ReadinessSessionReader",
        "trait ReadinessProviderReader",
        "trait ReadinessToolReader",
        "trait ReadinessExtensionReader",
        "trait ReadinessSkillReader",
        "trait ReadinessLearningReader",
        "trait ReadinessPromptContextReader",
    ] {
        assert!(
            contracts.contains(expected),
            "Readiness reader graph must use narrow service-owned traits: {expected}"
        );
    }
    assert!(
        !readiness.contains("reader: Arc<dyn ReadinessReader>"),
        "ReadinessServiceDeps must not depend on one generic readiness reader"
    );
    assert!(
        !readiness.contains("struct ReadinessReaderGraph")
            && !readiness.contains("build_readiness_with_graph"),
        "ReadinessService must not keep the temporary override reader graph after services are wired"
    );
    assert!(
        readiness.contains("pub(crate) async fn get_readiness"),
        "ReadinessService must expose get_readiness after M3"
    );
    assert!(
        !readiness.contains("#[allow(dead_code)]"),
        "ReadinessService::get_readiness must be live wiring, not a dead-code-suppressed skeleton"
    );
    assert!(
        readiness.contains(".resolve_readiness_session(")
            && readiness.contains(".inspect_tool_diagnostics(")
            && readiness.contains(".estimate_prompt_context_readiness_input("),
        "ReadinessService::get_readiness must call reader dependencies"
    );
    assert!(
        readiness.contains("checks.extend(") && readiness.contains("checks.push("),
        "ReadinessService must own readiness check aggregation order"
    );
    assert!(
        readiness.contains("ReadinessRequest") && readiness.contains("ReadinessSnapshot"),
        "ReadinessService must own the public readiness request/snapshot surface"
    );
    for expected in [
        "build_credential_readiness_check",
        "build_hook_lifecycle_readiness_check",
        "load_credential_readiness_input",
        "load_hook_readiness_input",
    ] {
        assert!(
            readiness.contains(expected),
            "ReadinessService must own operator readiness assembly: {expected}"
        );
    }
    let runtime = runtime_impl_source();
    for expected in [
        "build_basic_readiness_snapshot",
        "build_provider_readiness_check",
        "build_shell_readiness_check",
        "build_path_readiness_check",
        "build_readiness_snapshot",
    ] {
        assert!(
            readiness.contains(expected),
            "ReadinessService must own low-coupling readiness assembly: {expected}"
        );
    }
    assert!(
        !runtime.contains("struct SessionRuntimeReadinessReader")
            && !runtime.contains("trait RuntimeReadinessAdapter"),
        "compatibility runtime must not keep a readiness adapter after service-owned readers are wired"
    );
    let runtime_readiness = runtime
        .split("pub async fn get_readiness(&self, request: ReadinessRequest)")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn create_stewardship_goal").next())
        .expect("SessionRuntimeAppService::get_readiness body");
    for forbidden in [
        "checks.extend(",
        "checks.push(",
        "build_basic_readiness_snapshot",
        "build_provider_readiness_check",
        "build_shell_readiness_check",
        "build_path_readiness_check",
        "build_readiness_snapshot",
        "build_credential_readiness_check",
        "build_hook_lifecycle_readiness_check",
        "load_credential_readiness_input",
        "load_hook_readiness_input",
        "CredentialReadinessInput",
        "HookReadinessInput",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not own low-coupling readiness assembly: {forbidden}"
        );
    }
    let composition = app_source("app/composition.rs");
    for expected in [
        "session_reader: session.clone()",
        "task_reader: task.clone()",
        "tool_reader: tool.clone()",
        "memory_reader: memory.clone()",
        "learning_reader: learning.clone()",
        "channel_reader: channel.clone()",
        "extension_reader: extensions.clone()",
        "prompt_context_reader: turn.clone()",
        "stewardship_reader: stewardship.clone()",
        "autonomy_reader: autonomy.clone()",
    ] {
        assert!(
            composition.contains(expected),
            "RuntimeServices must wire DiagnosticsService to service-owned diagnostics readers: {expected}"
        );
    }
    assert!(
        !composition.contains("struct RuntimeDiagnosticsReader")
            && !composition.contains("impl DiagnosticsReader for RuntimeDiagnosticsReader"),
        "RuntimeArchitecture composition must not keep a generic diagnostics reader placeholder"
    );
    let runtime_tool_diagnostics = composition
        .split("pub(crate) async fn inspect_tool_diagnostics(&self)")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn inspect_tool_diagnostics_with_mcp_evidence")
                .next()
        })
        .expect("RuntimeArchitecture::inspect_tool_diagnostics body");
    assert!(
        runtime_tool_diagnostics
            .contains("self.services.diagnostics.diagnostics().inspect_tool_diagnostics()"),
        "RuntimeArchitecture::inspect_tool_diagnostics must delegate through DiagnosticsService"
    );
    assert!(
        !runtime_tool_diagnostics
            .contains("self.services.tool.diagnostics().inspect_tool_diagnostics()"),
        "RuntimeArchitecture::inspect_tool_diagnostics must not bypass DiagnosticsService"
    );
    let runtime_tool_diagnostics_with_evidence = composition
        .split("pub(crate) async fn inspect_tool_diagnostics_with_mcp_evidence")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn list_task_tool_calls")
                .next()
        })
        .expect("RuntimeArchitecture::inspect_tool_diagnostics_with_mcp_evidence body");
    assert!(
        runtime_tool_diagnostics_with_evidence.contains("self.services")
            && runtime_tool_diagnostics_with_evidence.contains(".diagnostics")
            && runtime_tool_diagnostics_with_evidence
                .contains(".inspect_tool_diagnostics_with_mcp_evidence("),
        "RuntimeArchitecture::inspect_tool_diagnostics_with_mcp_evidence must delegate through DiagnosticsService"
    );
    for forbidden in [
        "self.list_registered_tools(",
        "resolve_visible_tools_for_prompt_mode",
        "self.list_tool_registry_conflicts(",
        "self.services.extensions.inspect_tool_diagnostics_evidence(",
        "build_tool_diagnostics_snapshot_with_runtime_evidence",
    ] {
        assert!(
            !runtime_tool_diagnostics_with_evidence.contains(forbidden),
            "RuntimeArchitecture::inspect_tool_diagnostics_with_mcp_evidence must not assemble tool diagnostics inline: {forbidden}"
        );
    }
    assert!(
        contracts.contains("async fn inspect_session_diagnostics")
            && diagnostics.contains("pub(crate) async fn inspect_session_diagnostics"),
        "DiagnosticsService must expose session diagnostics through a service-owned reader"
    );
    assert!(
        diagnostics.contains("SessionDiagnosticsSnapshot {"),
        "DiagnosticsService must own full session diagnostics snapshot assembly"
    );
    let session = app_source("app/services/session.rs");
    assert!(
        contracts.contains("struct SessionDiagnosticsBaseInput")
            && contracts.contains("async fn read_session_diagnostics_base")
            && (session.contains(
                "impl crate::app::contracts::SessionDiagnosticsReader for SessionService"
            ) || session.contains("impl SessionDiagnosticsReader for SessionService")),
        "Session diagnostics base input must be read through SessionService-owned diagnostics reader"
    );
    let task = app_source("app/services/task.rs");
    let tool = app_source("app/services/tool.rs");
    let runtime_inspect_session = runtime
        .split("pub async fn inspect_session(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn inspect_session_diagnostics")
                .next()
        })
        .expect("SessionRuntimeAppService::inspect_session body");
    assert!(
        runtime_inspect_session.contains(".inspect_session("),
        "SessionRuntimeAppService::inspect_session must delegate through RuntimeArchitecture"
    );
    assert!(
        diagnostics.contains(".read_session_diagnostics_base("),
        "DiagnosticsService::inspect_session must read base session diagnostics through SessionDiagnosticsReader"
    );
    assert!(
        !runtime_inspect_session.contains("SessionDiagnosticsSnapshot {"),
        "SessionRuntimeAppService::inspect_session must not assemble SessionDiagnosticsSnapshot inline"
    );
    assert!(
        contracts.contains("struct SessionTaskDiagnosticsInput")
            && contracts.contains("async fn read_session_task_diagnostics")
            && (task.contains("impl crate::app::contracts::TaskDiagnosticsReader for TaskService")
                || task.contains("impl TaskDiagnosticsReader for TaskService")),
        "Session task diagnostics input must be read through TaskService-owned diagnostics reader"
    );
    assert!(
        diagnostics.contains(".read_session_task_diagnostics("),
        "DiagnosticsService::inspect_session must read task diagnostics through TaskDiagnosticsReader"
    );
    assert!(
        contracts.contains("fn inspect_session_stuck_reason")
            && diagnostics.contains(".inspect_session_stuck_reason("),
        "DiagnosticsService::inspect_session must read stuck reason through TaskDiagnosticsReader"
    );
    assert!(
        contracts.contains("async fn read_session_budget_usage")
            && (tool.contains("impl crate::app::contracts::ToolDiagnosticsReader for ToolService")
                || tool.contains("impl ToolDiagnosticsReader for ToolService")),
        "Session budget usage diagnostics must be read through ToolService-owned diagnostics reader"
    );
    assert!(
        diagnostics.contains(".read_session_budget_usage("),
        "DiagnosticsService::inspect_session must read budget diagnostics through ToolDiagnosticsReader"
    );
    let memory = app_source("app/services/memory.rs");
    let learning = app_source("app/services/learning.rs");
    let channel = app_source("app/services/channel.rs");
    let stewardship = app_source("app/services/stewardship.rs");
    let autonomy = app_source("app/services/autonomy.rs");
    assert!(
        contracts.contains("struct MemoryEvidenceDiagnosticsProjection")
            && contracts.contains("async fn inspect_memory_evidence_diagnostics")
            && (memory
                .contains("impl crate::app::contracts::MemoryDiagnosticsReader for MemoryService")
                || memory.contains("impl MemoryDiagnosticsReader for MemoryService")),
        "memory evidence diagnostics must be read through MemoryService-owned diagnostics reader"
    );
    assert!(
        diagnostics.contains(".inspect_memory_evidence_diagnostics("),
        "DiagnosticsService::inspect_session must read memory evidence diagnostics through MemoryDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionMemoryPromptDiagnosticsInput")
            && contracts.contains("async fn inspect_session_memory_prompt_diagnostics")
            && diagnostics.contains(".inspect_session_memory_prompt_diagnostics("),
        "DiagnosticsService::inspect_session must read prompt memory diagnostics through MemoryDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionMemorySourceOrderingDiagnosticsInput")
            && contracts.contains("async fn inspect_session_memory_source_ordering")
            && diagnostics.contains(".inspect_session_memory_source_ordering("),
        "DiagnosticsService::inspect_session must read memory source ordering through StewardshipDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct LearningIntentDiagnostics")
            && contracts.contains("async fn inspect_learning_intent_diagnostics")
            && (learning.contains(
                "impl crate::app::contracts::LearningDiagnosticsReader for LearningService"
            ) || learning.contains("impl LearningDiagnosticsReader for LearningService")),
        "learning intent diagnostics must be read through LearningService-owned diagnostics reader"
    );
    assert!(
        contracts.contains("async fn inspect_latest_autonomy_decision_kind")
            && (autonomy.contains(
                "impl crate::app::contracts::AutonomyDiagnosticsReader for AutonomyService"
            ) || autonomy.contains("impl AutonomyDiagnosticsReader for AutonomyService")),
        "latest autonomy decision diagnostics must be read through AutonomyService-owned diagnostics reader"
    );
    assert!(
        contracts.contains("struct ScheduleIntentDiagnostics")
            && contracts.contains("struct RecurringTriggerDiagnostics")
            && contracts.contains("struct ScheduledAutomationDiagnostics")
            && contracts.contains("struct AggregatedGoalDiagnosticsInput")
            && contracts.contains("async fn inspect_schedule_intent_diagnostics_for_workspace")
            && contracts.contains("async fn inspect_schedule_intent_diagnostics_for_goal")
            && contracts.contains("async fn inspect_recurring_trigger_diagnostics_for_goal")
            && contracts.contains("async fn inspect_scheduled_automation_diagnostics_for_goal")
            && contracts.contains("async fn read_aggregated_goal_diagnostics")
            && (stewardship.contains(
                "impl crate::app::contracts::StewardshipDiagnosticsReader for StewardshipService"
            ) || stewardship
                .contains("impl StewardshipDiagnosticsReader for StewardshipService")),
        "stewardship diagnostics must be read through StewardshipService-owned diagnostics reader"
    );
    let turn = app_source("app/services/turn.rs");
    assert!(
        contracts.contains("struct ToolCompactionDiagnostics")
            && contracts.contains("async fn inspect_tool_compaction_diagnostics")
            && contracts.contains("struct PromptGuardDiagnostics")
            && contracts.contains("fn inspect_prompt_guard_diagnostics")
            && (turn.contains(
                "impl crate::app::contracts::PromptContextDiagnosticsReader for TurnService"
            ) || turn.contains("impl PromptContextDiagnosticsReader for TurnService")),
        "prompt context diagnostics must be read through TurnService-owned prompt context diagnostics reader"
    );
    assert!(
        diagnostics.contains(".inspect_tool_compaction_diagnostics("),
        "DiagnosticsService::inspect_session must read tool compaction diagnostics through PromptContextDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionProjectionDiagnosticsInput")
            && contracts.contains("async fn inspect_session_projection_diagnostics")
            && diagnostics.contains(".inspect_session_projection_diagnostics("),
        "DiagnosticsService::inspect_session must read projection/LLM compaction diagnostics through PromptContextDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionRuntimeEventDiagnosticsInput")
            && contracts.contains("fn inspect_session_runtime_event_diagnostics")
            && diagnostics.contains(".inspect_session_runtime_event_diagnostics("),
        "DiagnosticsService::inspect_session must read runtime-event diagnostics through PromptContextDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionProviderToolDiagnosticsInput")
            && contracts.contains("fn inspect_session_provider_tool_diagnostics")
            && diagnostics.contains(".inspect_session_provider_tool_diagnostics("),
        "DiagnosticsService::inspect_session must read provider/tool diagnostics through PromptContextDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionLearningDiagnosticsInput")
            && contracts.contains("async fn inspect_session_learning_diagnostics")
            && diagnostics.contains(".inspect_session_learning_diagnostics("),
        "DiagnosticsService::inspect_session must read learning/session diagnostics through LearningDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionActiveSkillDiagnosticsInput")
            && contracts.contains("async fn inspect_session_active_skill_diagnostics")
            && diagnostics.contains(".inspect_session_active_skill_diagnostics("),
        "DiagnosticsService::inspect_session must read active skill diagnostics through LearningDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionSkillContextEventDiagnosticsInput")
            && contracts.contains("fn inspect_session_skill_context_event_diagnostics")
            && diagnostics.contains(".inspect_session_skill_context_event_diagnostics("),
        "DiagnosticsService::inspect_session must read skill context event diagnostics through LearningDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionChannelDiagnosticsInput")
            && contracts.contains("async fn inspect_session_channel_diagnostics")
            && contracts.contains("latest_channel_message_id")
            && diagnostics.contains(".inspect_session_channel_diagnostics("),
        "DiagnosticsService::inspect_session must read channel/session diagnostics through ChannelDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct SessionToolEcosystemDiagnosticsInput")
            && contracts.contains("async fn inspect_session_tool_ecosystem_diagnostics")
            && diagnostics.contains(".inspect_session_tool_ecosystem_diagnostics("),
        "DiagnosticsService::inspect_session must read tool/local ecosystem diagnostics through ToolDiagnosticsReader"
    );
    for forbidden in [
        "latest_channel_prompt_evidence(&all_runtime_events, None)",
        "build_local_ecosystem_snapshot(LocalEcosystemBuildInput",
        "build_latest_stuck_reason(",
    ] {
        assert!(
            !diagnostics.contains(forbidden),
            "DiagnosticsService::inspect_session must not assemble service-owned diagnostics inline: {forbidden}"
        );
    }
    for forbidden in [
        ".session_store\n.session()            .get_session(",
        ".runtime_event_store\n            .list_session_events(",
        ".list_runtime_events_after_bounded(",
        "self.task().get_task(task_id)",
        "self.task().get_approval_request(approval_id)",
        "self.get_background_job(background_job_id)",
        "self.session().get_session_budget_usage(",
        "self.collect_memory_evidence_diagnostics(",
        "self.collect_tool_compaction_diagnostics_from_events(",
        "self.context_projection_store",
        "build_latest_compaction_checkpoint_diagnostics(",
        "build_llm_compaction_diagnostics(",
        "self.experience_record_store",
        "self.skill_candidate_store",
        "self.gateway_binding_store",
        "self.skill_registry_store",
        "self.extension_catalog",
        "collect_active_skill_filesystem_diagnostics(",
        "retrieve_memory_evidence_for_prompt(",
        "self.active_goal_for_session(",
        "thinking_delta_count(",
        "thinking_event_summary(",
        "provider_usage_summary(",
        "provider_cost_summary(",
        "latest_context_payload(",
        "latest_model_call_started_payload(",
        "latest_provider_error_payload(",
        "latest_policy_tool_metadata_projection(",
        "latest_sandbox_tool_metadata_projection(",
        "latest_budget_tool_metadata_projection(",
        "build_latest_failure_chain(",
        "build_latest_recovery_path(",
        "build_latest_replay_rebuild_source(",
        "SkillContextAttachedPayload",
    ] {
        assert!(
            !runtime_inspect_session.contains(forbidden),
            "SessionRuntimeAppService::inspect_session must not inline base session diagnostics reads: {forbidden}"
        );
    }
    let runtime_session_diagnostics = composition
        .split("pub(crate) async fn inspect_session_diagnostics")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn list_channel_ingress_diagnostics")
                .next()
        })
        .expect("RuntimeArchitecture::inspect_session_diagnostics body");
    assert!(
        runtime_session_diagnostics.contains("self.services")
            && runtime_session_diagnostics.contains(".diagnostics")
            && runtime_session_diagnostics.contains(".inspect_session_diagnostics("),
        "RuntimeArchitecture::inspect_session_diagnostics must delegate through DiagnosticsService"
    );
    assert!(
        diagnostics.contains("pub(crate) async fn inspect_aggregated_diagnostics")
            && composition.contains("pub(crate) async fn inspect_aggregated_diagnostics"),
        "DiagnosticsService and RuntimeArchitecture must expose aggregated diagnostics entry points"
    );
    for expected in [
        "async fn inspect_aggregated_diagnostics_for_session",
        "async fn inspect_aggregated_diagnostics_for_goal",
        "async fn inspect_aggregated_diagnostics_for_channel",
    ] {
        assert!(
            contracts.contains(expected),
            "AggregatedDiagnosticsReader must expose narrow scope readers: {expected}"
        );
    }
    let diagnostics_aggregated_entry = diagnostics
        .split("pub(crate) async fn inspect_aggregated_diagnostics")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn read_session_diagnostics_base")
                .next()
        })
        .expect("DiagnosticsService::inspect_aggregated_diagnostics body");
    assert!(
        diagnostics_aggregated_entry.contains("scope_count")
            && diagnostics_aggregated_entry.contains("exactly one of session_id"),
        "DiagnosticsService must own aggregated diagnostics scope routing and validation"
    );
    assert!(
        contracts.contains("struct AggregatedChannelDiagnosticsInput")
            && contracts.contains("async fn read_aggregated_channel_diagnostics")
            && (channel.contains(
                "impl crate::app::contracts::ChannelDiagnosticsReader for ChannelService"
            ) || channel.contains("impl ChannelDiagnosticsReader for ChannelService")),
        "channel aggregated diagnostics input must be read through ChannelService-owned diagnostics reader"
    );
    assert!(
        diagnostics_aggregated_entry.contains("read_aggregated_channel_diagnostics")
            && diagnostics_aggregated_entry.contains("scope_kind: \"CHANNEL\""),
        "DiagnosticsService must own CHANNEL aggregated diagnostics assembly"
    );
    assert!(
        diagnostics_aggregated_entry.contains(".inspect_aggregated_session_diagnostics("),
        "DiagnosticsService must route SESSION aggregated diagnostics to service-owned assembly"
    );
    assert!(
        diagnostics_aggregated_entry.contains(".inspect_aggregated_goal_diagnostics("),
        "DiagnosticsService must route GOAL aggregated diagnostics to service-owned assembly"
    );
    let diagnostics_boundary = app_source("app/boundaries/diagnostics.rs");
    let runtime_aggregated_reader_impl = diagnostics_boundary
        .split("impl AggregatedDiagnosticsReader for RuntimeArchitecture")
        .nth(1)
        .and_then(|tail| tail.split("#[async_trait").next())
        .expect("RuntimeArchitecture AggregatedDiagnosticsReader impl body");
    for forbidden in ["scope_count", "exactly one of session_id"] {
        assert!(
            !runtime_aggregated_reader_impl.contains(forbidden),
            "AggregatedDiagnosticsReader runtime impl must not own scope routing validation: {forbidden}"
        );
    }
    assert!(
        !runtime.contains("async fn inspect_aggregated_diagnostics_for_channel("),
        "SessionRuntimeAppService must not keep a CHANNEL aggregated diagnostics helper after DiagnosticsService owns that assembly"
    );
    assert!(
        !runtime.contains("async fn inspect_aggregated_diagnostics_for_goal("),
        "SessionRuntimeAppService must not keep a GOAL aggregated diagnostics helper after DiagnosticsService owns that assembly"
    );
    let runtime_aggregated_session = runtime
        .split("pub async fn inspect_aggregated_diagnostics")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn get_experience_record_for_task(")
                .next()
        })
        .expect("SessionRuntimeAppService::inspect_aggregated_diagnostics body");
    let diagnostics_aggregated_session = diagnostics
        .split("async fn inspect_aggregated_session_diagnostics")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn inspect_aggregated_channel_diagnostics")
                .next()
        })
        .expect("DiagnosticsService::inspect_aggregated_session_diagnostics body");
    let diagnostics_aggregated_goal = diagnostics
        .split("async fn inspect_aggregated_goal_diagnostics(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn read_session_diagnostics_base")
                .next()
        })
        .expect("DiagnosticsService::inspect_aggregated_goal_diagnostics body");
    for (name, body) in [
        (
            "session aggregated diagnostics",
            diagnostics_aggregated_session,
        ),
        ("goal aggregated diagnostics", diagnostics_aggregated_goal),
    ] {
        assert!(
            body.contains(".inspect_memory_evidence_diagnostics("),
            "{name} must read memory evidence diagnostics through MemoryDiagnosticsReader"
        );
        assert!(
            !body.contains("self.collect_memory_evidence_diagnostics("),
            "{name} must not inline memory evidence diagnostics reads"
        );
        assert!(
            body.contains(".inspect_tool_compaction_diagnostics("),
            "{name} must read tool compaction diagnostics through PromptContextDiagnosticsReader"
        );
        assert!(
            body.contains(".inspect_prompt_guard_diagnostics("),
            "{name} must read prompt guard diagnostics through PromptContextDiagnosticsReader"
        );
        assert!(
            !body.contains("self.collect_tool_compaction_diagnostics_from_events("),
            "{name} must not inline tool compaction diagnostics reads"
        );
        assert!(
            !body.contains("build_prompt_guard_diagnostics("),
            "{name} must not inline prompt guard diagnostics reads"
        );
    }
    assert!(
        diagnostics_aggregated_goal.contains(".inspect_learning_intent_diagnostics("),
        "goal aggregated diagnostics must read learning intent diagnostics through LearningDiagnosticsReader"
    );
    assert!(
        diagnostics_aggregated_goal.contains(".read_aggregated_goal_diagnostics("),
        "goal aggregated diagnostics must read base goal diagnostics through StewardshipDiagnosticsReader"
    );
    assert!(
        contracts.contains("struct AggregatedSessionDiagnosticsInput")
            && contracts.contains("async fn read_aggregated_session_diagnostics"),
        "contracts must expose service-owned aggregated session diagnostics input on StewardshipDiagnosticsReader"
    );
    assert!(
        diagnostics_aggregated_session.contains(".read_aggregated_session_diagnostics("),
        "session aggregated diagnostics must read base stewardship diagnostics through StewardshipDiagnosticsReader"
    );
    for forbidden in [
        "self.active_goal_for_session(",
        "self.stewardship_store",
        ".list_follow_ups_for_goal(",
        ".list_watch_triggers_for_goal(",
        ".list_goal_memory_links(",
    ] {
        assert!(
            !runtime_aggregated_session.contains(forbidden),
            "runtime aggregated session compatibility reader must not inline stewardship-owned reads: {forbidden}"
        );
        assert!(
            !diagnostics_aggregated_session.contains(forbidden),
            "session aggregated diagnostics must not inline stewardship-owned reads: {forbidden}"
        );
    }
    assert!(
        diagnostics_aggregated_session.contains(".read_session_runtime_events("),
        "session aggregated diagnostics must read runtime events through SessionDiagnosticsReader"
    );
    assert!(
        contracts.contains("async fn read_session_runtime_events")
            && diagnostics_aggregated_goal.contains(".read_session_runtime_events("),
        "goal aggregated diagnostics must read session runtime events through SessionDiagnosticsReader"
    );
    for forbidden in [
        "self.stewardship_store.get_goal(",
        ".list_follow_ups_for_goal(",
        ".list_watch_triggers_for_goal(",
        ".list_goal_memory_links(",
        "self.runtime_event_store",
        ".list_session_events(",
    ] {
        assert!(
            !diagnostics_aggregated_goal.contains(forbidden),
            "goal aggregated diagnostics must not inline service-owned diagnostics reads: {forbidden}"
        );
    }
    assert!(
        !diagnostics_aggregated_goal
            .contains("self.collect_learning_intent_diagnostics_for_workspace("),
        "goal aggregated diagnostics must not inline learning intent diagnostics reads"
    );
    assert!(
        diagnostics_aggregated_session.contains(".inspect_latest_autonomy_decision_kind("),
        "session aggregated diagnostics must read latest autonomy decision through AutonomyDiagnosticsReader"
    );
    assert!(
        !runtime_aggregated_session.contains("self.autonomy_store")
            && !runtime_aggregated_session.contains(".list_autonomy_audit_events("),
        "runtime aggregated session compatibility reader must not inline autonomy diagnostics reads"
    );
    assert!(
        !diagnostics_aggregated_session.contains("self.autonomy_store")
            && !diagnostics_aggregated_session.contains(".list_autonomy_audit_events("),
        "session aggregated diagnostics must not inline autonomy diagnostics reads"
    );
    for (name, body) in [
        (
            "session aggregated diagnostics",
            diagnostics_aggregated_session,
        ),
        ("goal aggregated diagnostics", diagnostics_aggregated_goal),
    ] {
        assert!(
            body.contains(".inspect_schedule_intent_diagnostics_"),
            "{name} must read schedule intent diagnostics through StewardshipDiagnosticsReader"
        );
        assert!(
            body.contains(".inspect_recurring_trigger_diagnostics_for_goal(")
                || body.contains("RecurringTriggerDiagnostics::default()"),
            "{name} must read recurring trigger diagnostics through StewardshipDiagnosticsReader or default when no active goal exists"
        );
        assert!(
            body.contains(".inspect_scheduled_automation_diagnostics_for_goal(")
                || body.contains("ScheduledAutomationDiagnostics::default()"),
            "{name} must read scheduled automation diagnostics through StewardshipDiagnosticsReader or default when no active goal exists"
        );
        for forbidden in [
            "self.collect_schedule_intent_diagnostics_for_workspace(",
            "self.collect_schedule_intent_diagnostics_for_goal(",
            "self.collect_scheduled_automation_diagnostics_for_goal(",
            "build_recurring_trigger_diagnostics(",
        ] {
            assert!(
                !body.contains(forbidden),
                "{name} must not inline stewardship diagnostics reads: {forbidden}"
            );
        }
    }
    for forbidden in [
        "scope_kind: \"SESSION\"",
        "latest_prompt_guard_verdict",
        "goal_memory_links:",
        ".inspect_memory_evidence_diagnostics(",
        ".inspect_tool_compaction_diagnostics(",
        ".inspect_prompt_guard_diagnostics(",
        ".inspect_latest_autonomy_decision_kind(",
        ".read_aggregated_session_diagnostics(",
    ] {
        assert!(
            !runtime_aggregated_session.contains(forbidden),
            "runtime aggregated session compatibility reader must not assemble SESSION diagnostics: {forbidden}"
        );
    }
    let runtime_public_session_diagnostics = runtime
        .split("pub async fn inspect_session_diagnostics")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn inspect_aggregated_diagnostics")
                .next()
        })
        .expect("SessionRuntimeAppService::inspect_session_diagnostics body");
    assert!(
        runtime_body_uses_architecture(runtime_public_session_diagnostics)
            && runtime_public_session_diagnostics.contains(".inspect_session_diagnostics("),
        "SessionRuntimeAppService::inspect_session_diagnostics must delegate through RuntimeArchitecture"
    );
    assert!(
        !runtime_public_session_diagnostics.contains("self.session().inspect_session("),
        "SessionRuntimeAppService::inspect_session_diagnostics must not bypass DiagnosticsService"
    );
    let runtime_public_aggregated_diagnostics = runtime
        .split("pub async fn inspect_aggregated_diagnostics")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn inspect_aggregated_diagnostics_for_session")
                .next()
        })
        .expect("SessionRuntimeAppService::inspect_aggregated_diagnostics body");
    assert!(
        runtime_body_uses_architecture(runtime_public_aggregated_diagnostics)
            && runtime_public_aggregated_diagnostics.contains(".inspect_aggregated_diagnostics("),
        "SessionRuntimeAppService::inspect_aggregated_diagnostics must delegate through RuntimeArchitecture"
    );
    for forbidden in [
        "scope_count",
        "inspect_aggregated_diagnostics_for_session",
        "inspect_aggregated_diagnostics_for_goal",
        "inspect_aggregated_diagnostics_for_channel",
        "exactly one of session_id",
    ] {
        assert!(
            !runtime_public_aggregated_diagnostics.contains(forbidden),
            "SessionRuntimeAppService::inspect_aggregated_diagnostics must not own aggregated scope routing: {forbidden}"
        );
    }
    assert!(
        composition.contains("struct RuntimeReadinessSessionReader")
            && composition
                .contains("impl ReadinessSessionReader for RuntimeReadinessSessionReader"),
        "RuntimeArchitecture composition must provide a narrow readiness session reader facade"
    );
    for forbidden in ["Uuid::parse_str", "build_bootstrap_workspace"] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline readiness session/workspace resolution: {forbidden}"
        );
    }
    let extensions = app_source("app/services/extensions.rs");
    assert!(
        extensions.contains("pub(crate) async fn inspect_extension_readiness_checks"),
        "ExtensionService must expose readiness checks for ReadinessService/reader aggregation"
    );
    assert!(
        extensions.contains("build_skill_package_catalog_readiness_check"),
        "ExtensionService must own skill package readiness check projection"
    );
    for forbidden in [
        "inspect_local_executable_source_readiness_checks",
        "inspect_skill_package_readiness",
        "build_skill_package_catalog_readiness_check",
        "SkillPackageReadinessCheckInput",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline extension readiness assembly: {forbidden}"
        );
    }
    assert!(
        extensions.contains("pub(crate) async fn inspect_static_external_readiness_checks"),
        "ExtensionService must expose static MCP/registry/trust readiness checks for reader aggregation"
    );
    assert!(
        extensions.contains("impl ReadinessExtensionReader for ExtensionService"),
        "ExtensionService must implement the extension readiness reader directly"
    );
    assert!(
        !runtime_readiness
            .contains("impl<R> ReadinessExtensionReader for SessionRuntimeReadinessReader"),
        "SessionRuntimeReadinessReader must not keep the extension readiness reader implementation"
    );
    for forbidden in [
        "impl<R> ReadinessProviderReader for SessionRuntimeReadinessReader",
        "impl<R> ReadinessToolReader for SessionRuntimeReadinessReader",
        "impl<R> ReadinessLearningReader for SessionRuntimeReadinessReader",
        "impl<R> ReadinessPromptContextReader for SessionRuntimeReadinessReader",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "SessionRuntimeReadinessReader must not reintroduce non-session readiness reader implementations after service-owned readiness readers are wired: {forbidden}"
        );
    }
    for forbidden in [
        "struct RuntimeReadinessReader",
        "impl ReadinessProviderReader for RuntimeReadinessReader",
        "impl ReadinessToolReader for RuntimeReadinessReader",
        "impl ReadinessLearningReader for RuntimeReadinessReader",
        "impl ReadinessPromptContextReader for RuntimeReadinessReader",
    ] {
        assert!(
            !composition.contains(forbidden),
            "RuntimeReadinessReader must not be reintroduced after readiness aggregation moved to service-owned readers: {forbidden}"
        );
    }
    for expected in [
        "build_mcp_static_readiness_check",
        "build_registry_static_readiness_check",
        "build_external_source_trust_readiness_check",
    ] {
        assert!(
            extensions.contains(expected),
            "ExtensionService must own static external readiness projection: {expected}"
        );
    }
    for forbidden in [
        "load_mcp_static_readiness_input",
        "load_registry_static_readiness_input",
        "provider_trust_readiness_source",
        "mcp_trust_readiness_source",
        "build_mcp_static_readiness_check",
        "build_registry_static_readiness_check",
        "build_external_source_trust_readiness_input",
        "build_external_source_trust_readiness_check",
        "McpStaticReadinessInput",
        "RegistryStaticReadinessInput",
        "ExternalSourceTrustReadinessSourceInput",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline static external readiness assembly: {forbidden}"
        );
    }
    let learning = app_source("app/services/learning.rs");
    assert!(
        learning.contains("pub(crate) async fn inspect_learning_readiness_checks"),
        "LearningService must expose readiness checks for ReadinessService/reader aggregation"
    );
    assert!(
        learning.contains("impl ReadinessLearningReader for LearningService"),
        "LearningService must implement the learning readiness reader directly"
    );
    assert!(
        learning.contains("build_skill_lifecycle_readiness_check"),
        "LearningService must own skill lifecycle readiness check projection"
    );
    for forbidden in [
        "inspect_skill_lifecycle_readiness",
        "build_skill_lifecycle_readiness_check",
        "SkillLifecycleReadinessCheckInput",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline learning readiness assembly: {forbidden}"
        );
    }
    assert!(
        extensions.contains("pub(crate) async fn inspect_skill_readiness_with_resolution"),
        "ExtensionService must expose skill readiness with attachment resolution for reader aggregation"
    );
    assert!(
        composition.contains("struct RuntimeReadinessSkillReader")
            && composition.contains("impl ReadinessSkillReader for RuntimeReadinessSkillReader"),
        "RuntimeArchitecture composition must provide a narrow readiness skill reader facade"
    );
    assert!(
        !runtime_readiness.contains("inspect_skill_readiness_with_resolution"),
        "runtime readiness reader must not own skill readiness resolution"
    );
    assert!(
        !composition
            .contains("pub(crate) async fn inspect_readiness_skill_readiness_with_resolution"),
        "RuntimeArchitecture must not expose skill readiness as a broad architecture method once the skill reader facade owns it"
    );
    assert!(
        !runtime_readiness.contains("self.list_visible_tools_for_model"),
        "runtime readiness reader must obtain visible tools through RuntimeArchitecture/ToolService, not the compatibility runtime facade"
    );
    assert!(
        !runtime_readiness.contains("skill_attachment_policy_source"),
        "runtime readiness reader must not read runtime skill policy source directly"
    );
    assert!(
        extensions.contains("build_skill_readiness_check"),
        "ExtensionService must own skill readiness check projection"
    );
    for forbidden in [
        "resolve_skill_readiness_with_resolution",
        "build_skill_readiness_check",
        "SkillReadinessInput",
        "SkillReadinessSkip",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline skill readiness assembly: {forbidden}"
        );
    }
    let tool = app_source("app/services/tool.rs");
    assert!(
        tool.contains("pub(crate) fn inspect_tool_readiness_checks"),
        "ToolService must expose readiness checks for ReadinessService/reader aggregation"
    );
    assert!(
        tool.contains("impl ReadinessToolReader for ToolService"),
        "ToolService must implement the tool readiness reader directly"
    );
    assert!(
        !runtime_readiness.contains("self.diagnostics().inspect_tool_diagnostics()"),
        "runtime readiness reader must obtain tool diagnostics through RuntimeArchitecture/diagnostics boundaries, not the compatibility runtime facade"
    );
    for expected in [
        "build_tool_readiness_check",
        "build_ecosystem_readiness_check",
        "build_local_ecosystem_snapshot",
    ] {
        assert!(
            tool.contains(expected),
            "ToolService must own tool/ecosystem readiness projection: {expected}"
        );
    }
    for forbidden in [
        "build_tool_readiness_check",
        "ToolReadinessInput",
        "build_ecosystem_readiness_check",
        "EcosystemReadinessInput",
        "build_local_ecosystem_snapshot",
        "LocalEcosystemBuildInput",
        "EcosystemToolProjectionInput",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline tool/ecosystem readiness assembly: {forbidden}"
        );
    }
    assert!(
        tool.contains("pub(crate) async fn inspect_policy_sandbox_budget_readiness_check"),
        "ToolService must expose policy/sandbox/budget readiness checks for reader aggregation"
    );
    assert!(
        tool.contains("build_policy_sandbox_budget_readiness_check"),
        "ToolService must own policy/sandbox/budget readiness check projection"
    );
    for forbidden in [
        "build_policy_sandbox_budget_readiness_check",
        "PolicySandboxBudgetReadinessInput",
        "get_budget_usage",
        "BudgetUsageQuery::session",
        "session_tool_budget_limit",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline policy/sandbox/budget readiness assembly: {forbidden}"
        );
    }
    let turn = app_source("app/services/turn.rs");
    assert!(
        turn.contains("pub(crate) fn inspect_provider_readiness_input"),
        "TurnService must expose provider readiness input for reader aggregation"
    );
    assert!(
        turn.contains("impl ReadinessProviderReader for TurnService"),
        "TurnService must implement the provider readiness reader directly"
    );
    assert!(
        turn.contains("fn requested_tool_name(&self, prompt_text: Option<&str>)"),
        "TurnService must own readiness prompt requested-tool parsing"
    );
    assert!(
        turn.contains("ProviderReadinessInput"),
        "TurnService must own provider readiness input projection"
    );
    let forbidden = "capability_metadata";
    assert!(
        !runtime_readiness.contains(forbidden),
        "runtime readiness reader must not inline provider readiness input assembly: {forbidden}"
    );
    assert!(
        turn.contains("pub(crate) async fn inspect_llm_compaction_readiness_check"),
        "TurnService must expose LLM compaction readiness checks for reader aggregation"
    );
    assert!(
        turn.contains("build_llm_compaction_readiness_check"),
        "TurnService must own LLM compaction readiness check projection"
    );
    for forbidden in [
        "build_llm_compaction_readiness_check",
        "LlmCompactionReadinessInput",
        "build_llm_compaction_diagnostics",
        "LlmCompactionDiagnosticsSnapshot",
    ] {
        assert!(
            !runtime_readiness.contains(forbidden),
            "runtime readiness reader must not inline LLM compaction readiness assembly: {forbidden}"
        );
    }
    assert!(
        turn.contains("pub(crate) fn inspect_prompt_context_readiness_check"),
        "TurnService must expose prompt context readiness checks for reader aggregation"
    );
    assert!(
        composition.contains("prompt_context_reader: turn.clone()"),
        "RuntimeServices must inject TurnService directly as the prompt-context readiness reader"
    );
    assert!(
        turn.contains("estimate_prompt_context_readiness_input"),
        "TurnService must own prompt context readiness input estimation"
    );
    assert!(
        turn.contains("impl ReadinessPromptContextReader for TurnService"),
        "TurnService must implement the prompt-context readiness reader directly"
    );
    assert!(
        !runtime_readiness.contains("self.estimate_prompt_context_for_readiness"),
        "runtime readiness reader must not call runtime-owned prompt context readiness estimation"
    );
    assert!(
        turn.contains("build_prompt_context_readiness_check"),
        "TurnService must own prompt context readiness check projection"
    );
    assert!(
        !runtime_readiness.contains("build_prompt_context_readiness_check"),
        "runtime readiness reader must not inline prompt context readiness check projection"
    );
    assert!(
        turn.contains("pub(crate) fn inspect_prompt_context_compression_readiness_evidence"),
        "TurnService must expose prompt context compression readiness evidence for reader aggregation"
    );
    assert!(
        turn.contains("build_prompt_context_compression_readiness_evidence"),
        "TurnService must own prompt context compression readiness evidence projection"
    );
    assert!(
        !runtime_readiness.contains("build_prompt_context_compression_readiness_evidence"),
        "runtime readiness reader must not build prompt context compression readiness evidence directly"
    );
    assert!(
        !runtime.contains("ReadinessReader\n    for SessionRuntimeAppService")
            && !runtime.contains("ReadinessReader for SessionRuntimeAppService"),
        "SessionRuntimeAppService must not directly implement ReadinessReader after the reader adapter is introduced"
    );
    // Reader invocation, payload and error semantics are covered by services_build::reader_tests.


    let diagnostics = app_source("app/services/diagnostics.rs");
    assert!(
        diagnostics.contains("Arc<dyn") && diagnostics.contains("Diagnostics"),
        "DiagnosticsServiceDeps must contain explicit diagnostics reader trait object fields"
    );
    assert!(
        !diagnostics.contains("pub(crate) struct DiagnosticsServiceDeps;"),
        "DiagnosticsServiceDeps must not remain a unit dependency after M3"
    );
    // Reader invocation, payload and error semantics are covered by services_build::reader_tests.

    let aggregated_diagnostics = diagnostics
        .split("async fn inspect_aggregated_goal_diagnostics(")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn read_session_diagnostics_base")
                .next()
        })
        .expect("DiagnosticsService aggregated goal diagnostics body");
    assert!(
        !aggregated_diagnostics.contains("self.diagnostics().inspect_tool_diagnostics()"),
        "aggregated diagnostics must obtain tool diagnostics through RuntimeArchitecture/diagnostics boundaries, not the compatibility runtime facade"
    );
}

const V0_8_2_6_BASELINE_DOC: &str = include_str!(
    "../../../docs/operations/2026-06-19-zen-agent-v0.8.2.6-entry-convergence-baseline.md"
);

const V0_8_2_6_M3_NOTES: &str = include_str!(
    "../../../docs/operations/2026-06-20-zen-agent-v0.8.2.6-m3-compatibility-facade-freeze-notes.md"
);

const V0_8_2_8_DELETION_INVENTORY: &str = include_str!(
    "../../../docs/operations/2026-06-20-zen-agent-v0.8.2.8-facade-deletion-inventory.md"
);

const V0_8_2_6_FACADE_LINE_BASELINE: [(&str, usize); 4] = [
    ("crates/zen-agent-app/src/session_runtime.rs", 425),
    (
        "crates/zen-agent-app/src/session_runtime_facade_accessors.rs",
        76,
    ),
    (
        "crates/zen-agent-app/src/session_runtime_facade_delegates.rs",
        1277,
    ),
    (
        "crates/zen-agent-app/src/session_runtime_facade_support.rs",
        286,
    ),
];

const V0_8_2_6_M2_LEGACY_FACADE_ALLOWLIST: &str = include_str!("legacy_facade_allowlist.txt");
const V0_8_2_6_M2_LEGACY_ENTRY_TOKENS: [&str; 5] = [
    "build_sqlite_backed_app_service",
    "SessionRuntimeAppService",
    "SqliteSessionRuntimeAppService",
    "ConfiguredSqliteSessionRuntimeAppService",
    "TestAppService",
];

fn v0_8_2_6_facade_line_count(relative: &str) -> usize {
    let relative = relative
        .strip_prefix("crates/zen-agent-app/src/")
        .unwrap_or(relative);
    app_source(relative).lines().count()
}

#[test]
fn v0_8_2_8_inventory_records_deletion_targets() {
    for required in [
        "Legacy allowlist entries",
        "gRPC `.session_runtime()` call sites",
        "`lib.rs` old helper/type points",
        "Facade module files present",
        "M1 locks deletion targets",
    ] {
        assert!(
            V0_8_2_8_DELETION_INVENTORY.contains(required),
            "v0.8.2.8 deletion inventory must mention `{required}`"
        );
    }
}

#[test]
fn v0_8_2_8_legacy_facade_allowlist_is_empty_or_absent() {
    let entries = v0_8_2_8_legacy_allowlist_entries();
    assert!(
        entries.is_empty(),
        "v0.8.2.8 requires legacy_facade_allowlist.txt to be empty or absent; remaining entries: {entries:?}"
    );
}

#[test]
fn v0_8_2_8_service_grpc_has_no_session_runtime_compat_calls() {
    let grpc_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bins/zen-agent-service/src");
    let mut parts = vec![fs::read_to_string(grpc_root.join("grpc.rs")).expect("grpc source should be readable")];
    for entry in fs::read_dir(grpc_root.join("grpc")).expect("grpc dir") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            parts.push(fs::read_to_string(path).expect("grpc submodule should be readable"));
        }
    }
    let grpc = parts.join("\n");
    assert!(
        !grpc.contains(".session_runtime("),
        "v0.8.2.8 requires grpc.rs to remove all `.session_runtime()` compatibility calls"
    );
}

#[test]
fn v0_8_2_8_app_public_api_has_no_session_runtime_facade_exports() {
    let lib_source = app_source("lib.rs");
    for forbidden in [
        "pub type SqliteSessionRuntimeAppService",
        "pub type ConfiguredSqliteSessionRuntimeAppService",
        "pub type ConfiguredSqliteSessionRuntimeAppServiceWithCatalog",
        "pub type MemoryAwareTestAppService",
        "pub async fn build_sqlite_backed_app_service",
        "pub use session_runtime::",
        "SessionRuntimeAppService",
    ] {
        assert!(
            !lib_source.contains(forbidden),
            "v0.8.2.8 requires lib.rs to remove legacy facade export token `{forbidden}`"
        );
    }
}

#[test]
fn v0_8_2_8_session_runtime_facade_modules_are_deleted() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "session_runtime.rs",
        "session_runtime_facade_accessors.rs",
        "session_runtime_facade_delegates.rs",
        "session_runtime_facade_support.rs",
    ] {
        assert!(
            !root.join(file).exists(),
            "v0.8.2.8 requires deleting legacy facade module `{file}`"
        );
    }
}

#[test]
fn v0_8_2_8_zen_agent_app_has_no_legacy_facade_downcast() {
    let runtime = app_source("app/runtime.rs");
    for forbidden in [
        "CompatFacadeHolder",
        "from_session_runtime",
        "from_architecture_and_compat",
        "session_runtime_compat",
        "pub fn runtime(",
    ] {
        assert!(
            !runtime.contains(forbidden),
            "v0.8.2.8 requires ZenAgentApp to remove legacy facade accessor `{forbidden}`"
        );
    }
}

#[test]
fn v0_8_2_8_runtime_construction_has_no_compatibility_facade_path() {
    for relative in [
        "app/runtime_builder.rs",
        "app/test_support/runtime_test_builder.rs",
        "app/test_builders.rs",
    ] {
        let source = app_source(relative);
        for forbidden in [
            "CompatFacadeHolder",
            "from_session_runtime",
            "from_architecture_and_compat",
            "session_runtime_compat",
            "pub fn runtime(",
            "build_compat",
            "_compat(",
            "SessionRuntimeAppService",
        ] {
            assert!(
                !source.contains(forbidden),
                "v0.8.2.8 requires {relative} to remove compatibility construction token `{forbidden}`"
            );
        }
    }
}

#[test]
fn v0_8_2_8_grpc_missing_operations_have_bounded_owner_entry_points() {
    let channel = app_source("channel/service.rs");
    let extensions = app_source("extensions/service.rs");
    let diagnostics = app_source("app/runtime.rs");
    let stewardship = app_source("stewardship/service.rs");

    for required in [
        "pub async fn submit_gateway_prompt(",
        "pub async fn list_channel_binding_decisions(",
        "pub async fn list_channel_ingress_diagnostics(",
    ] {
        assert!(
            channel.contains(required),
            "gRPC channel operation must have bounded ChannelAppService entry point `{required}`"
        );
    }
    for required in [
        "pub async fn list_mcp_servers_for_operator(",
        "pub async fn inspect_mcp_server_for_operator(",
        "pub async fn enable_mcp_server_for_operator(",
        "pub async fn disable_mcp_server_for_operator(",
    ] {
        assert!(
            extensions.contains(required),
            "gRPC MCP operation must have bounded ExtensionsAppService entry point `{required}`"
        );
    }
    assert!(
        diagnostics.contains("pub async fn check_mcp_server_for_operator("),
        "MCP diagnostic check must remain on DiagnosticsAppService"
    );
    assert!(
        stewardship.contains("pub async fn list_scheduled_automation_runs_for_goal("),
        "scheduled automation reads must remain on StewardshipAppService"
    );

    for forbidden in [
        "pub async fn submit_gateway_prompt(",
        "pub async fn list_mcp_servers_for_operator(",
        "pub async fn inspect_mcp_server_for_operator(",
        "pub async fn enable_mcp_server_for_operator(",
        "pub async fn disable_mcp_server_for_operator(",
    ] {
        assert!(
            !diagnostics.contains(forbidden),
            "bounded operation `{forbidden}` must live on its owner service, not ZenAgentApp/runtime.rs"
        );
    }
}

#[test]
fn v0_8_2_8_grpc_watch_and_background_paths_have_owned_runners() {
    let session = app_source("session/service.rs");
    let task = app_source("task/service.rs");

    for (source, runner) in [
        (&session, "pub struct SessionEventWatchRunner"),
        (&task, "pub struct TaskEventWatchRunner"),
        (&task, "pub struct BackgroundSchedulerRunner"),
    ] {
        assert!(
            source.contains(runner),
            "gRPC spawned paths require owned runner `{runner}`"
        );
        assert!(
            source.contains("Arc<dyn "),
            "owned runners must retain only Arc-backed narrow ports"
        );
    }
    assert!(
        session.contains("self.reader.get_session(session_id).await"),
        "SessionEventWatchRunner must own the narrow session cursor reader"
    );
}

#[test]
fn v0_8_2_8_grpc_task_graph_commands_have_production_neutral_names() {
    let task = app_source("task/service.rs");
    for required in [
        "pub async fn create_delegated_task_plan(",
        "pub async fn approve_delegated_task_plan(",
        "pub async fn reject_delegated_task_plan(",
        "pub async fn cancel_child_task(",
        "pub async fn cancel_task_graph(",
        "pub async fn resume_parent_from_task_graph(",
    ] {
        assert!(
            task.contains(required),
            "production gRPC command requires owner entry point `{required}`"
        );
    }
}

#[test]
fn v0_8_2_8_tests_do_not_construct_legacy_facade() {
    let test_roots = [
        "tests",
        "../../bins/zen-agent-service/tests",
        "../../bins/zen-agent-cli/tests",
        "../../bins/zen-agent-tui/tests",
    ];
    let forbidden = [
        "build_sqlite_backed_app_service",
        "SessionRuntimeAppService",
        "SqliteSessionRuntimeAppService",
        "ConfiguredSqliteSessionRuntimeAppService",
        "TestAppService",
    ];
    let mut offenders = Vec::new();
    for root in test_roots {
        let root_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(root);
        for entry in fs::read_dir(&root_path).expect("test root should be readable") {
            let path = entry.expect("test root entry should be readable").path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
                continue;
            }
            let relative = path
                .strip_prefix(PathBuf::from(env!("CARGO_MANIFEST_DIR")))
                .unwrap_or(&path)
                .display()
                .to_string()
                .replace('\\', "/");
            if relative.ends_with("tests/runtime_architecture_smoke.rs") {
                continue;
            }
            let source = fs::read_to_string(&path).expect("test source should be readable");
            if forbidden.iter().any(|token| source.contains(token)) {
                offenders.push(relative);
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "v0.8.2.8 requires tests to stop constructing the legacy facade: {offenders:?}"
    );
}

#[test]
fn v0_8_2_8_production_sources_do_not_name_session_runtime_app_service() {
    let scan_roots = [
        "src",
        "src/app/test_support",
        "../../bins/zen-agent-service/src",
        "../../bins/zen-agent-cli/src",
        "../../bins/zen-agent-tui/src",
        "tests",
        "../../bins/zen-agent-service/tests",
        "../../bins/zen-agent-cli/tests",
        "../../bins/zen-agent-tui/tests",
    ];
    let forbidden = [
        "SessionRuntimeAppService",
        "SqliteSessionRuntimeAppService",
        "ConfiguredSqliteSessionRuntimeAppService",
        "build_sqlite_backed_app_service",
        "session_runtime_compat",
        "from_session_runtime",
        "CompatFacadeHolder",
        ".session_runtime(",
        "fn session_runtime(",
    ];
    let mut offenders = Vec::new();
    for root in scan_roots {
        let root_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(root);
        if !root_path.exists() {
            continue;
        }
        let entries = if root_path.is_dir() {
            fs::read_dir(&root_path)
                .expect("scan root should be readable")
                .map(|entry| entry.expect("scan entry should be readable").path())
                .collect::<Vec<_>>()
        } else {
            vec![root_path]
        };
        for path in entries {
            if path.is_dir() {
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
                continue;
            }
            let relative = path
                .strip_prefix(PathBuf::from(env!("CARGO_MANIFEST_DIR")))
                .unwrap_or(&path)
                .display()
                .to_string()
                .replace('\\', "/");
            if relative.ends_with("tests/runtime_architecture_smoke.rs") {
                continue;
            }
            let source = fs::read_to_string(&path).expect("production source should be readable");
            for token in forbidden {
                if source.contains(token) {
                    offenders.push(format!("{relative}: `{token}`"));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "v0.8.2.8 requires production sources to remove legacy facade tokens: {offenders:?}"
    );
}

#[test]
fn v0_8_2_6_entry_convergence_baseline_is_exact() {
    for forbidden in ["~", "<count>", "<summary>", "TODO", "approx"] {
        assert!(
            !V0_8_2_6_BASELINE_DOC.contains(forbidden),
            "baseline document must not contain placeholder token `{forbidden}`"
        );
    }
    for (path, expected) in V0_8_2_6_FACADE_LINE_BASELINE {
        assert!(
            V0_8_2_6_BASELINE_DOC.contains(path),
            "baseline document must list facade path `{path}`"
        );
        assert!(
            V0_8_2_6_BASELINE_DOC.contains(&expected.to_string()),
            "baseline document must contain exact line count for `{path}`"
        );
    }
}

#[test]
fn v0_8_2_6_session_runtime_facade_line_counts_do_not_increase() {
    if legacy_facade_deleted() {
        return;
    }
    let mut baseline_total = 0usize;
    let mut current_total = 0usize;
    for (relative, baseline) in V0_8_2_6_FACADE_LINE_BASELINE {
        let current = v0_8_2_6_facade_line_count(relative);
        assert!(
            current <= baseline,
            "{relative} grew from {baseline} to {current} lines"
        );
        baseline_total += baseline;
        current_total += current;
    }
    assert!(
        current_total <= baseline_total,
        "facade module family grew from {baseline_total} to {current_total} lines"
    );
}

#[test]
fn v0_8_2_6_m3_facade_public_surface_has_deprecation_context() {
    if legacy_facade_deleted() {
        return;
    }
    let runtime = app_source("session_runtime.rs");
    assert!(
        runtime.contains("#[deprecated") && runtime.contains("use ZenAgentApp and RuntimeBuilder"),
        "facade type must carry production deprecation guidance"
    );
    assert!(
        runtime
            .lines()
            .take(8)
            .collect::<Vec<_>>()
            .join("\n")
            .contains("compatibility facade"),
        "session_runtime.rs header must identify the module as a compatibility facade"
    );
}

#[test]
fn v0_8_2_6_m3_facade_modules_do_not_inline_sql_business_logic() {
    if legacy_facade_deleted() {
        return;
    }
    let forbidden = ["INSERT INTO", "UPDATE ", "DELETE FROM"];
    for relative in [
        "session_runtime.rs",
        "session_runtime_facade_accessors.rs",
        "session_runtime_facade_delegates.rs",
        "session_runtime_facade_support.rs",
    ] {
        let source = app_source(relative);
        for token in forbidden {
            assert!(
                !source.contains(token),
                "{relative} must not inline SQL business implementation token: {token}"
            );
        }
    }
}

#[test]
fn v0_8_2_6_m3_session_runtime_production_surface_is_deprecated() {
    if legacy_facade_deleted() {
        let lib_source = app_source("lib.rs");
        for alias in [
            "SqliteSessionRuntimeAppService",
            "ConfiguredSqliteSessionRuntimeAppService",
            "ConfiguredSqliteSessionRuntimeAppServiceWithCatalog",
        ] {
            assert!(
                !lib_source.contains(&format!("pub type {alias}")),
                "v0.8.2.8 requires removing deprecated facade alias `{alias}`"
            );
        }
        return;
    }
    let runtime = app_source("session_runtime.rs");
    let struct_prefix = runtime
        .split("pub struct SessionRuntimeAppService")
        .next()
        .expect("runtime source prefix");
    assert!(
        struct_prefix.contains("#[deprecated")
            && struct_prefix.contains("use ZenAgentApp and RuntimeBuilder"),
        "SessionRuntimeAppService must be deprecated with migration guidance"
    );

    let lib_source = app_source("lib.rs");
    for alias in [
        "SqliteSessionRuntimeAppService",
        "ConfiguredSqliteSessionRuntimeAppService",
        "ConfiguredSqliteSessionRuntimeAppServiceWithCatalog",
    ] {
        let prefix = lib_source
            .split(&format!("pub type {alias}"))
            .next()
            .unwrap_or_else(|| panic!("{alias} alias should exist"));
        assert!(
            prefix
                .rsplit('\n')
                .take(4)
                .collect::<Vec<_>>()
                .join("\n")
                .contains("#[deprecated"),
            "{alias} must be deprecated with migration guidance"
        );
    }
}

#[test]
fn v0_8_2_6_m3_test_only_compat_helpers_are_doc_hidden() {
    if legacy_facade_deleted() {
        let lib_source = app_source("lib.rs");
        for helper in [
            "build_sqlite_backed_app_service",
            "build_sqlite_backed_app_service_with_database_url",
            "build_sqlite_backed_app_service_with_workspace_root",
            "build_sqlite_backed_app_service_with_database_url_and_chat_model",
            "build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model",
            "build_sqlite_backed_app_service_with_session_tool_budget",
        ] {
            assert!(
                !lib_source.contains(&format!("pub async fn {helper}")),
                "v0.8.2.8 requires removing legacy facade builder `{helper}`"
            );
        }
        return;
    }
    let lib_source = app_source("lib.rs");
    for helper in [
        "build_sqlite_backed_app_service",
        "build_sqlite_backed_app_service_with_database_url",
        "build_sqlite_backed_app_service_with_workspace_root",
        "build_sqlite_backed_app_service_with_database_url_and_chat_model",
        "build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model",
        "build_sqlite_backed_app_service_with_session_tool_budget",
    ] {
        let prefix = lib_source
            .split(&format!("pub async fn {helper}"))
            .next()
            .unwrap_or_else(|| panic!("{helper} should exist"));
        assert!(
            prefix
                .rsplit('\n')
                .take(6)
                .collect::<Vec<_>>()
                .join("\n")
                .contains("#[doc(hidden)]"),
            "{helper} must be hidden from public docs after M3"
        );
    }
}

#[test]
fn v0_8_2_6_m3_notes_record_v0_8_3_deletion_preconditions() {
    for required in [
        "deprecated production facade",
        "facade line-count freeze",
        "legacy allowlist",
        "v0.8.2.8 deletion preconditions",
        "RuntimeBuilder",
        "RuntimeTestBuilder",
        "ZenAgentApp",
    ] {
        assert!(
            V0_8_2_6_M3_NOTES.contains(required),
            "M3 notes must mention `{required}`"
        );
    }
}

#[test]
fn v0_8_2_6_m2_legacy_facade_allowlist_is_explicit_and_sorted() {
    let entries = v0_8_2_6_m2_allowlist_entries();
    let mut sorted = entries.clone();
    sorted.sort_unstable();
    assert_eq!(entries, sorted, "M2 legacy facade allowlist must be sorted");

    for entry in entries {
        assert!(
            entry.ends_with(".rs") && !entry.contains('\\') && !entry.starts_with('/'),
            "M2 legacy facade allowlist entry must be a normalized relative Rust path: {entry}"
        );
    }
}

#[test]
fn v0_8_2_6_m2_legacy_facade_test_usage_matches_allowlist() {
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut actual = Vec::new();
    for relative_root in [
        "crates/zen-agent-app/tests",
        "bins/zen-agent-service/tests",
        "bins/zen-agent-cli/tests",
        "bins/zen-agent-tui/tests",
    ] {
        v0_8_2_6_m2_collect_legacy_entry_files(
            &workspace_root,
            &workspace_root.join(relative_root),
            &mut actual,
        );
    }
    actual.sort_unstable();
    actual.dedup();

    assert_eq!(
        actual,
        v0_8_2_6_m2_allowlist_entries(),
        "M2 legacy facade allowlist must exactly enumerate construction consumers; migrate the file or update the initial inventory deliberately"
    );
}

#[test]
fn v0_8_2_6_m2_default_test_builders_route_through_runtime_test_builder() {
    if legacy_facade_deleted() {
        let source =
            fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"))
                .expect("lib.rs should be readable")
                .replace("\r\n", "\n");
        assert!(
            source.contains("build_sqlite_zen_agent_app") && source.contains("RuntimeTestBuilder"),
            "v0.8.2.8 requires sqlite zen-agent builders to route through RuntimeTestBuilder"
        );
        return;
    }
    let source = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"))
        .expect("lib.rs should be readable")
        .replace("\r\n", "\n");
    for (builder, next_builder) in [
        (
            "build_sqlite_backed_app_service",
            "build_sqlite_backed_app_service_with_database_url",
        ),
        (
            "build_sqlite_backed_app_service_with_database_url",
            "build_sqlite_backed_app_service_with_workspace_root",
        ),
        (
            "build_sqlite_backed_app_service_with_workspace_root",
            "build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model",
        ),
        (
            "build_sqlite_backed_app_service_with_database_url_and_chat_model",
            "build_sqlite_backed_app_service_with_session_tool_budget",
        ),
        (
            "build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model",
            "build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog",
        ),
    ] {
        let body = source
            .split(&format!("pub async fn {builder}"))
            .nth(1)
            .and_then(|tail| tail.split(&format!("pub async fn {next_builder}")).next())
            .unwrap_or_else(|| panic!("{builder} definition should exist"));
        assert!(
            body.contains("RuntimeTestBuilder"),
            "{builder} must delegate test construction through RuntimeTestBuilder"
        );
    }
}

#[test]
fn v0_8_2_6_m2_runtime_test_builder_exists_and_returns_test_context() {
    let test_support = app_source("app/test_support/mod.rs");
    let builder = app_source("app/test_support/runtime_test_builder.rs");
    assert!(
        test_support.contains("RuntimeTestBuilder") && test_support.contains("RuntimeTestContext"),
        "app/test_support must export RuntimeTestBuilder and RuntimeTestContext"
    );
    assert!(
        builder.contains("pub struct RuntimeTestBuilder") && builder.contains("RuntimeTestContext"),
        "RuntimeTestBuilder must be declared against RuntimeTestContext"
    );
}

#[test]
fn v0_8_2_6_runtime_builder_is_declared_as_entry_owner() {
    let runtime_builder = app_source("app/runtime_builder.rs");
    assert!(
        runtime_builder.contains("struct RuntimeBuilder"),
        "RuntimeBuilder must be declared in app/runtime_builder.rs"
    );
    assert!(
        runtime_builder.contains("struct RuntimeDependencyConfig"),
        "RuntimeDependencyConfig must be declared alongside RuntimeBuilder"
    );
    assert!(
        runtime_builder.contains("async fn build"),
        "RuntimeBuilder must expose async build for sqlite construction"
    );
    assert!(
        runtime_builder.contains("ZenAgentApp"),
        "RuntimeBuilder must construct ZenAgentApp"
    );
}

#[test]
fn v0_8_2_6_zen_agent_app_owns_runtime_architecture() {
    let runtime = app_source("app/runtime.rs");
    let struct_body = runtime
        .split("pub struct ZenAgentApp")
        .nth(1)
        .and_then(|tail| tail.split("impl ZenAgentApp").next())
        .expect("ZenAgentApp struct definition should exist");
    assert!(
        runtime.contains("RuntimeArchitecture"),
        "ZenAgentApp must reference RuntimeArchitecture"
    );
    assert!(
        runtime.contains("architecture: RuntimeArchitecture"),
        "ZenAgentApp must store RuntimeArchitecture directly"
    );
    assert!(
        !runtime.contains("pub struct ZenAgentApp<Runtime>"),
        "ZenAgentApp must not remain a generic wrapper around an arbitrary runtime type"
    );
    assert!(
        !struct_body.contains("SessionRuntimeAppService"),
        "ZenAgentApp must not depend on SessionRuntimeAppService in its struct definition"
    );
}

#[test]
fn v0_8_2_6_production_code_does_not_default_to_session_runtime_facade() {
    for relative in ["app/runtime.rs", "app/wiring.rs"] {
        let source = app_source(relative);
        assert!(
            !source.contains("ConfiguredSqliteSessionRuntimeAppService"),
            "{relative} must not default to configured session runtime facade aliases"
        );
        assert!(
            !source.contains("ZenAgentApp<SessionRuntimeAppService"),
            "{relative} must not wrap SessionRuntimeAppService as the primary runtime holder"
        );
    }

    let grpc = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bins/zen-agent-service/src/grpc.rs"),
    )
    .expect("grpc source should be readable")
    .replace("\r\n", "\n");
    assert!(
        !grpc.contains("session_runtime: ConfiguredSqliteSessionRuntimeAppService"),
        "service grpc must not default to configured session runtime facade field type"
    );
    assert!(
        grpc.contains("app: ConfiguredSqliteZenAgentAppWithCatalog")
            || grpc.contains("app: ZenAgentApp"),
        "service grpc must default to ZenAgentApp holder"
    );
}

#[test]
fn v0_8_2_6_m2_fault_injection_stores_live_in_test_support() {
    let lib_source = app_source("lib.rs");
    let fault_store_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/test_support/fault_stores.rs");
    let fault_store_source = fs::read_to_string(&fault_store_path)
        .unwrap_or_default()
        .replace("\r\n", "\n");

    for fixture in [
        "ProjectionReadSpyRuntimeEventStore",
        "FaultInjectingMemoryStore",
        "FaultInjectingProfileFactStore",
        "FaultInjectingAutonomyStore",
    ] {
        assert!(
            fault_store_source.contains(&format!("pub struct {fixture}")),
            "{fixture} must be owned by app/test_support/fault_stores.rs"
        );
        assert!(
            !lib_source.contains(&format!("pub struct {fixture}")),
            "{fixture} must not retain its implementation in lib.rs"
        );
    }
}

#[test]
fn v0_8_2_6_m2_memory_learning_profile_smokes_do_not_use_default_legacy_builders() {
    for file in [
        "learning_projection_smoke.rs",
        "profile_projection_smoke.rs",
        "profile_prompt_assembly_smoke.rs",
        "stewardship_memory_link_smoke.rs",
    ] {
        let source = fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(file),
        )
        .expect("M2 smoke source should be readable");
        assert!(
            !source.contains("build_sqlite_backed_app_service"),
            "{file} must build its default runtime through RuntimeTestBuilder"
        );
    }
}

#[test]
fn v0_8_2_6_m2_memory_learning_profile_smokes_use_runtime_test_builder_fixtures() {
    let builder_source = app_source("app/test_support/runtime_test_builder.rs");
    assert!(
        builder_source.contains("build_memory_aware"),
        "RuntimeTestBuilder must expose the memory-aware fixture"
    );
    assert!(
        builder_source.contains("build_profile_recall_failing"),
        "RuntimeTestBuilder must expose the profile-recall-failing fixture"
    );

    for file in [
        "learning_projection_smoke.rs",
        "profile_projection_smoke.rs",
        "profile_prompt_assembly_smoke.rs",
        "stewardship_memory_link_smoke.rs",
    ] {
        let source = fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(file),
        )
        .expect("M2 smoke source should be readable");
        for legacy_fixture in [
            "build_memory_aware_test_service",
            "build_profile_recall_failing_test_service",
        ] {
            assert!(
                !source.contains(legacy_fixture),
                "{file} must use RuntimeTestBuilder instead of {legacy_fixture}"
            );
        }
    }
}

use std::{
    fs,
    path::{Path, PathBuf},
};

fn legacy_facade_deleted() -> bool {
    !PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/session_runtime.rs")
        .exists()
}

fn runtime_accessor_source() -> String {
    if legacy_facade_deleted() {
        app_source("app/runtime.rs")
    } else {
        app_source("session_runtime_adapter_impls.rs")
    }
}

fn runtime_delegate_source() -> String {
    if legacy_facade_deleted() {
        app_source("app/runtime.rs")
    } else {
        app_source("session_runtime_delegates.rs")
    }
}

fn compat_runtime_ref_token() -> &'static str {
    if legacy_facade_deleted() {
        "self.architecture()"
    } else {
        "self.runtime_architecture_ref()"
    }
}

fn app_source(relative: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let path = root.join(relative);
    if relative == "app/composition.rs" {
        let mut parts = vec![fs::read_to_string(&path)
            .expect("app source should be readable")
            .replace("\r\n", "\n")];
        let mut subfiles: Vec<_> = fs::read_dir(root.join("app/composition"))
            .expect("app/composition dir should be readable")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|entry| entry.extension().and_then(|e| e.to_str()) == Some("rs"))
            .collect();
        subfiles.sort();
        for subfile in subfiles {
            parts.push(
                fs::read_to_string(subfile)
                    .expect("composition submodule should be readable")
                    .replace("\r\n", "\n"),
            );
        }
        return parts.join("\n");
    }
    if relative.starts_with("app/services/") && relative.ends_with(".rs") {
        let mut parts = vec![fs::read_to_string(&path)
            .expect("app source should be readable")
            .replace("\r\n", "\n")];
        let subdir = path.with_extension("");
        if subdir.is_dir() {
            let mut subfiles: Vec<_> = fs::read_dir(&subdir)
                .expect("service submodule dir should be readable")
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|entry| {
                    entry.extension().and_then(|e| e.to_str()) == Some("rs")
                        && entry
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name != "tests.rs" && !name.ends_with("_tests.rs"))
                })
                .collect();
            subfiles.sort();
            for subfile in subfiles {
                parts.push(
                    fs::read_to_string(subfile)
                        .expect("service submodule should be readable")
                        .replace("\r\n", "\n"),
                );
            }
        }
        return parts.join("\n");
    }
    if !path.exists() {
        match relative {
            "session_runtime.rs"
            | "session_runtime_facade_accessors.rs"
            | "session_runtime_facade_delegates.rs"
            | "session_runtime_facade_support.rs" => return String::new(),
            "session_runtime_adapter_impls.rs" => {
                return runtime_accessor_source();
            }
            "session_runtime_delegates.rs" => {
                return runtime_delegate_source();
            }
            "session_runtime_support.rs"
            | "session_runtime_helpers.rs"
            | "session_runtime_hot_path.rs" => return String::new(),
            _ => return String::new(),
        }
    }
    fs::read_to_string(path)
        .expect("app source should be readable")
        .replace("\r\n", "\n")
}

fn module_source_files(root_file: &std::path::Path) -> Vec<PathBuf> {
    fn collect(directory: &std::path::Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(directory).expect("module directory") {
            let entry = entry.expect("module source entry");
            let kind = entry.file_type().expect("module source type");
            let path = entry.path();
            if kind.is_dir() {
                collect(&path, files);
            } else if kind.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                files.push(path);
            }
        }
    }
    let mut files = vec![root_file.to_path_buf()];
    let directory = if root_file.file_name().and_then(|name| name.to_str()) == Some("mod.rs") {
        root_file.parent().expect("module parent").to_path_buf()
    } else {
        root_file.with_extension("")
    };
    if directory.is_dir() {
        collect(&directory, &mut files);
    }
    // A separately declared #[cfg(test)] mod tests is not production code.
    let root_source = fs::read_to_string(root_file).expect("module source").replace("\r\n", "\n");
    if root_source.contains("#[cfg(test)]\nmod tests;") {
        let test_file = directory.join("tests.rs");
        files.retain(|path| path != &test_file);
    }
    files.sort();
    files.dedup();
    files
}

fn assert_module_has_no_forbidden_dependency(root_file: &std::path::Path, forbidden: &[&str]) {
    for path in module_source_files(root_file) {
        let content = fs::read_to_string(&path)
            .expect("app source should be readable")
            .replace("\r\n", "\n");
        // Existing conservative text rule: exclude each file's trailing test module.
        // This is a source boundary guard, not Rust name resolution.
        let prod_only = content.split("\n#[cfg(test)]").next().unwrap_or(&content);
        for dependency in forbidden {
            assert!(
                !prod_only.contains(dependency),
                "{} production code must not reference {dependency}",
                path.display()
            );
        }
    }
}

fn assert_module_has_no_sqlite_runtime_dependency(root_file: &std::path::Path) {
    assert_module_has_no_forbidden_dependency(root_file, &["SqliteRuntimeStateStore"]);
}

#[test]
fn sqlite_dependency_guard_checks_submodules_after_root_tests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("composition.rs");
    fs::write(&root, "struct Runtime;\n#[cfg(test)]\nmod tests {}\n").unwrap();
    fs::create_dir(dir.path().join("composition")).unwrap();
    let child = dir.path().join("composition/services_build.rs");
    fs::write(&child, "use zen_agent_adapters::SqliteRuntimeStateStore;\n").unwrap();
    assert!(
        std::panic::catch_unwind(|| assert_module_has_no_sqlite_runtime_dependency(&root)).is_err(),
        "the dependency guard must reject SQLite references in composition submodules"
    );
    fs::write(
        &child,
        "struct Service;\n#[cfg(test)]\nmod tests { use zen_agent_adapters::SqliteRuntimeStateStore; }\n",
    )
    .unwrap();
    assert_module_has_no_sqlite_runtime_dependency(&root);
}

fn legacy_compat_runtime_source() -> String {
    if legacy_facade_deleted() {
        return String::new();
    }
    let mut source = app_source("session_runtime.rs");
    source.push('\n');
    source.push_str(&app_source("session_runtime_support.rs"));
    source.push('\n');
    source.push_str(&app_source("session_runtime_adapter_impls.rs"));
    source.push('\n');
    source.push_str(&app_source("session_runtime_delegates.rs"));
    source.push('\n');
    source.push_str(&app_source("session_runtime_helpers.rs"));
    source.push('\n');
    source.push_str(&app_source("session_runtime_hot_path.rs"));
    source
}

fn runtime_impl_source() -> String {
    if legacy_facade_deleted() {
        return [
            "session/service.rs",
            "task/service.rs",
            "channel/service.rs",
            "stewardship/service.rs",
            "memory/service.rs",
            "learning/service.rs",
            "autonomy/service.rs",
            "extensions/service.rs",
            "app/runtime.rs",
            "app/services/prompt_execution.rs",
            "app/services/model_turn_loop.rs",
            "app/services/session.rs",
            "app/services/task.rs",
            "app/services/tool.rs",
            "app/services/turn.rs",
        ]
        .into_iter()
        .map(app_source)
        .collect::<Vec<_>>()
        .join("\n");
    }
    legacy_compat_runtime_source()
}

fn runtime_body_uses_architecture(body: &str) -> bool {
    body.contains("runtime_architecture")
        || body.contains("self.arch()")
        || body.contains(".architecture()")
        || body.contains("self.runtime.")
        || body.contains("self.runtime ")
}

fn v0_8_2_6_m2_allowlist_entries() -> Vec<String> {
    V0_8_2_6_M2_LEGACY_FACADE_ALLOWLIST
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn v0_8_2_8_legacy_allowlist_entries() -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/legacy_facade_allowlist.txt");
    if !path.exists() {
        return Vec::new();
    }
    fs::read_to_string(path)
        .expect("legacy allowlist should be readable")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn v0_8_2_6_m2_collect_legacy_entry_files(
    workspace_root: &Path,
    directory: &Path,
    files: &mut Vec<String>,
) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", directory.display()));
    for entry in entries {
        let entry = entry.expect("test directory entry should be readable");
        let path = entry.path();
        if path.is_dir() {
            v0_8_2_6_m2_collect_legacy_entry_files(workspace_root, &path, files);
            continue;
        }
        if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
            continue;
        }
        let relative = path
            .strip_prefix(workspace_root)
            .expect("test path must be inside workspace")
            .to_string_lossy()
            .replace('\\', "/");
        if relative == "crates/zen-agent-app/tests/runtime_architecture_smoke.rs" {
            continue;
        }
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        if V0_8_2_6_M2_LEGACY_ENTRY_TOKENS
            .iter()
            .any(|token| source.contains(token))
        {
            files.push(relative);
        }
    }
}

fn runtime_model_boundary_source() -> String {
    app_source("app/boundaries/model.rs")
}

fn runtime_task_boundary_source() -> String {
    app_source("app/boundaries/task.rs")
}

fn runtime_stewardship_handoff_boundary_source() -> String {
    app_source("app/boundaries/stewardship_handoff.rs")
}

fn runtime_tool_boundary_source() -> String {
    app_source("app/boundaries/tool.rs")
}
#[test]
fn channel_service_dependency_count_includes_transport_registry() {
    let source = include_str!("../src/app/services/channel.rs");
    let count_method = source
        .split("pub(crate) fn dependency_count(&self) -> usize")
        .nth(1)
        .expect("channel dependency_count");
    assert!(count_method.contains("&self.deps.transport_registry"));
    assert!(count_method.contains("&self.deps.channel_traces"));
    assert!(count_method.contains("&self.deps.control_sessions"));
    assert!(count_method.contains("&self.deps.delivery_governance"));
    assert!(count_method.contains("&self.deps.delivery_source_authorization"));
    assert!(count_method.contains("12"));
}

#[test]
fn skill_recommendation_scorer_remains_pure_and_transport_free() {
    let source = include_str!("../src/extensions/skill_recommendation.rs");
    assert!(source.contains("pub fn evaluate_skill_recommendations"));
    for forbidden in [
        "ExtensionCatalogPort",
        "SkillRegistryStorePort",
        "ToolExecutorPort",
        "ChatCompletion",
        "tonic::",
        "reqwest::",
        "sqlx::",
        "std::fs",
        "std::net",
        "std::process",
        "tokio::fs",
        "tokio::process",
        "recommend_skills(",
    ] {
        assert!(
            !source.contains(forbidden),
            "pure scorer contains forbidden dependency: {forbidden}"
        );
    }
}

#[test]
fn extensions_service_owns_catalog_backed_skill_recommendation_use_case() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/services/extensions.rs"),
    )
    .expect("extensions service source");
    let body = method_body(&source, "recommend_skills");

    assert!(body.contains("validate_recommend_skills_request(request)"));
    assert!(body.contains("ListSkillCatalogRequest { refresh: false }"));
    assert_eq!(body.matches(".list_skill_catalog(").count(), 1);
    assert!(body.contains("evaluate_skill_recommendations(&request, &catalog)"));

    for forbidden in [
        "skill_package_catalog_source_revisions",
        "list_skill_package_states",
        "list_skill_registry_entries",
        "list_active_skill_versions",
        "load_skill_versions_for_entries",
        "session",
        "transcript",
        "memory",
        "ChatCompletion",
        "ToolExecutorPort",
        "insert(",
        "update(",
        "replace(",
        "refresh: true",
    ] {
        assert!(
            !body.contains(forbidden),
            "forbidden recommendation dependency: {forbidden}"
        );
    }
}

#[test]
fn skill_recommendation_m3_keeps_cli_tui_and_chat_surfaces_absent() {
    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    let surfaces = ["bins/zen-agent-cli", "bins/zen-agent-tui"];

    for surface in surfaces {
        let path = workspace_root.join(surface).join("src");
        assert!(
            path.exists(),
            "recommendation surface path missing: {surface}"
        );
        let matches = collect_rust_source_matches(&path, &["RecommendSkills", "recommend_skills"]);
        assert!(
            matches.is_empty(),
            "{surface} unexpectedly exposes recommendation surface: {}",
            matches.join(", ")
        );
    }
}

#[test]
fn skill_recommendation_m3_transport_is_mapping_only_and_ux_free() {
    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    let proto = std::fs::read_to_string(
        workspace_root.join("crates/zen-agent-proto/proto/zen_agent/control_plane.proto"),
    )
    .expect("control plane proto");
    let service = std::fs::read_to_string(
        workspace_root.join("bins/zen-agent-service/src/grpc/runtime_extension_control.rs"),
    )
    .expect("grpc service source");
    let client_skill =
        std::fs::read_to_string(workspace_root.join("crates/zen-agent-client/src/skill.rs"))
            .expect("client skill source");
    let chat_session =
        std::fs::read_to_string(workspace_root.join("crates/zen-agent-client/src/chat_session.rs"))
            .expect("client chat session source");

    assert!(proto.contains("rpc RecommendSkills(RecommendSkillsRequest)"));
    assert!(service.contains(".recommend_skills(zen_agent_app::RecommendSkillsRequest"));
    assert!(client_skill.contains(".recommend_skills(ProtoRecommendSkillsRequest"));
    assert!(!chat_session.contains("RecommendSkills"));
    assert!(!chat_session.contains("recommend_skills"));

    let service_method = method_body(&service, "recommend_skills");
    let client_method = method_body(&client_skill, "recommend_skills");
    for source in [&service_method, &client_method] {
        for forbidden in [
            "evaluate_skill_recommendations",
            "score_skill_recommendation_text",
            "list_skill_catalog(ListSkillCatalogRequest",
            "activate_skill_version",
            "enable_skill_package",
            "recommended_count",
            "selected_count",
            "correction_count",
        ] {
            assert!(
                !source.contains(forbidden),
                "M3 transport contains {forbidden}"
            );
        }
    }

    for surface in ["bins/zen-agent-cli", "bins/zen-agent-tui"] {
        let matches = collect_rust_source_matches(
            &workspace_root.join(surface).join("src"),
            &["RecommendSkills", "recommend_skills"],
        );
        assert!(
            matches.is_empty(),
            "M3 UX surface leaked into {surface}: {matches:?}"
        );
    }
}
#[test]
fn rust_source_scan_finds_nested_matches_without_external_tools() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/extensions");

    let matches = collect_rust_source_matches(&root, &["pub mod skill_recommendation"]);

    assert!(matches
        .iter()
        .any(|path| path.ends_with("src/extensions/mod.rs")));
}
#[test]
fn skill_recommendation_application_source_excludes_llm_tool_session_and_feedback_dependencies() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/services/extensions.rs"),
    )
    .expect("extensions service source");
    let body = method_body(&source, "recommend_skills");

    for forbidden in [
        "ChatCompletion",
        "embedding",
        "ToolExecutorPort",
        "submit_prompt",
        "load_skill_index_entries",
        "linked_files",
        "recommended_count",
        "selected_count",
        "correction_count",
        "auto_enable",
        "activate_skill_version",
        "disable_skill_package",
        "enable_skill_package",
    ] {
        assert!(
            !body.contains(forbidden),
            "recommendation application source contains forbidden dependency: {forbidden}"
        );
    }
}
fn collect_rust_source_matches(root: &std::path::Path, tokens: &[&str]) -> Vec<String> {
    let mut matches = Vec::new();
    let entries = std::fs::read_dir(root)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", root.display()));
    for entry in entries {
        let path = entry.expect("source scan entry").path();
        if path.is_dir() {
            matches.extend(collect_rust_source_matches(&path, tokens));
            continue;
        }
        if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        if tokens.iter().any(|token| source.contains(token)) {
            matches.push(path.to_string_lossy().replace('\\', "/"));
        }
    }
    matches.sort();
    matches
}
fn method_body(source: &str, method: &str) -> String {
    let marker = format!("fn {method}(");
    let mut search_start = 0usize;
    while let Some(relative_start) = source[search_start..].find(&marker) {
        let start = search_start + relative_start;
        let tail = &source[start..];
        let body_start = tail.find('{').expect("method body start");
        if tail[..body_start].contains(';') {
            search_start = start + marker.len();
            continue;
        }
        let mut depth = 0i32;
        for (index, ch) in tail[body_start..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return tail[..body_start + index + 1].to_owned();
                    }
                }
                _ => {}
            }
        }
        panic!("method body end not found: {method}");
    }
    panic!("method not found: {method}");
}

#[test]
fn skill_recommendation_application_path_is_bounded_and_delegating() {
    let facade = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/extensions/service.rs"),
    )
    .expect("extensions facade source");
    let boundary = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/boundaries/extensions.rs"),
    )
    .expect("extensions boundary source");
    let composition = app_source("app/composition.rs");

    let facade_body = method_body(&facade, "recommend_skills");
    let boundary_body = method_body(&boundary, "recommend_skills");

    assert!(facade_body.contains("self.runtime.recommend_skills(request).await"));
    assert!(boundary_body.contains("self.extensions_service().recommend_skills(request).await"));
    assert!(
        !composition.contains("async fn recommend_skills("),
        "RuntimeArchitecture must not retain pass-through recommend_skills wrapper"
    );

    for body in [&facade_body, &boundary_body] {
        for forbidden in [
            "validate_recommend_skills_request",
            "evaluate_skill_recommendations",
            "ListSkillCatalogRequest",
            ".list_skill_catalog(",
            "refresh: true",
        ] {
            assert!(
                !body.contains(forbidden),
                "delegation layer must not contain {forbidden}"
            );
        }
    }
}

#[test]
fn v0132_m1_authoring_contract_has_no_mutation_execution_or_transport_dependencies() {
    let authoring = app_source("extensions/skill_authoring.rs");
    for forbidden in [
        "std::fs::write",
        "create_dir",
        "remove_",
        "rename(",
        "ToolExecutorPort",
        "Command::new",
        "McpClient",
        "reqwest",
        "SkillPackageStateStorePort",
        "SkillRegistryStorePort",
        "tonic",
        "zen_agent_proto",
    ] {
        assert!(
            !authoring.contains(forbidden),
            "M1 authoring contract must not contain {forbidden}"
        );
    }
    let adapter = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../zen-agent-adapters/src/extensions/workspace_skill_target_policy.rs"),
    )
    .unwrap();
    for forbidden in ["write(", "create_dir", "remove_", "rename(", "OpenOptions"] {
        assert!(
            !adapter.contains(forbidden),
            "M1 path policy must remain read-only: {forbidden}"
        );
    }
}

#[test]
fn v0132_m2_create_check_boundaries_remain_service_owned() {
    let application_create_check = [
        app_source("extensions/skill_authoring.rs"),
        app_source("extensions/skill_authoring_template.rs"),
        app_source("extensions/skill_authoring_check.rs"),
        app_source("extensions/skill_authoring_service.rs"),
    ]
    .join("\n");
    let application_check = app_source("extensions/skill_authoring_check.rs");
    let writer_port = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../zen-agent-ports/src/skill_package_writer.rs"),
    )
    .expect("writer port source");
    let writer_adapter = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../zen-agent-adapters/src/extensions/filesystem_skill_package_writer.rs"),
    )
    .expect("writer adapter source");

    for forbidden in [
        "ToolExecutorPort",
        "McpClientPort",
        "reqwest",
        "Command::",
        "enable_skill",
        "activate",
        "import_candidate",
        "remove_dir_all",
    ] {
        assert!(
            !application_create_check.contains(forbidden),
            "M2 application boundary contains {forbidden}"
        );
    }
    for forbidden in ["read_dir", "read_to_string", "std::fs::read"] {
        assert!(
            !application_check.contains(forbidden),
            "fresh check must consume catalog truth, not scan files: {forbidden}"
        );
    }
    for forbidden in [
        "overwrite",
        "remove_existing",
        "update_existing",
        "rename_existing",
    ] {
        assert!(
            !writer_port.contains(forbidden),
            "writer port exposes forbidden capability: {forbidden}"
        );
    }
    assert!(writer_adapter.contains("STAGING_PREFIX"));
    assert!(writer_adapter.contains(".zen-agent-authoring-"));
    assert!(writer_adapter.contains("remove_dir_all(&self.staging)"));
    for forbidden_public in [
        "pub fn cleanup",
        "pub fn remove",
        "pub fn overwrite",
        "pub fn update",
    ] {
        assert!(
            !writer_adapter.contains(forbidden_public),
            "writer adapter exposes forbidden public API: {forbidden_public}"
        );
    }
}

#[test]
fn v0132_m3_dry_run_has_no_execution_or_mutation_capability() {
    let source = [
        app_source("extensions/skill_authoring_dry_run.rs"),
        app_source("extensions/skill_authoring_service.rs"),
    ]
    .join("\n");
    let service = app_source("extensions/skill_authoring_service.rs");
    let body = method_body(&service, "dry_run_skill_package");
    for forbidden in ["self.writer", "create_new", "SkillPackageWriterPort"] {
        assert!(
            !body.contains(forbidden),
            "dry-run method contains {forbidden}"
        );
    }
    for forbidden in [
        "ToolExecutorPort",
        "McpClientPort",
        "reqwest",
        "Command::",
        "spawn(",
        "bootstrap",
        "install_dependency",
        "SkillPackageStateStorePort",
        "SkillRegistryStorePort",
        "BudgetLedgerPort",
    ] {
        assert!(
            !source.contains(forbidden),
            "dry-run boundary contains {forbidden}"
        );
    }
}
#[test]
fn v0133_m1_daily_plan_contract_is_pure_and_capability_free() {
    let source = [
        app_source("extensions/skill_daily_plan.rs"),
        app_source("extensions/skill_daily_plan_projection.rs"),
    ]
    .join("\n");

    for forbidden in [
        "std::fs",
        "tokio",
        "async fn",
        "Arc<dyn",
        "Port",
        "Store",
        "reqwest",
        "Command::",
        "spawn",
        "ToolExecutor",
        "McpClient",
        "SkillPackageWriter",
        "catalog_projection_fresh",
        "recommend_skills",
        "score_skill_recommendation",
        "evaluate_skill_availability",
        "activate",
        "enable_skill",
        "import_skill",
        "rollback",
        "transcript",
        "session",
    ] {
        assert!(
            !source.contains(forbidden),
            "v0.13.3 M1 daily plan contract contains forbidden token: {forbidden}"
        );
    }
}

#[test]
fn v0133_m2_service_owns_daily_plan_orchestration() {
    let source = app_source("app/services/extensions.rs");
    let planner_body = method_body(&source, "preview_skill_daily_plan");

    assert_eq!(planner_body.matches(".list_skill_catalog(").count(), 1);
    assert_eq!(planner_body.matches(".recommend_skills(").count(), 1);
    assert!(planner_body.contains("validate_preview_skill_daily_plan_request(request)"));
    assert!(!planner_body.contains("evaluate_skill_recommendations"));
    assert!(!planner_body.contains("score_skill_recommendation"));

    for forbidden in [
        "SkillPackageWriter",
        "SkillPackageStateStorePort",
        "ToolExecutor",
        "McpClient",
        "Command::",
        "reqwest",
        "transcript",
        "session_store",
    ] {
        assert!(
            !planner_body.contains(forbidden),
            "daily planner orchestration contains forbidden capability: {forbidden}"
        );
    }
}

#[test]
fn v0133_m2_daily_plan_application_path_is_bounded_and_delegating() {
    let facade = app_source("extensions/service.rs");
    let boundary = app_source("app/boundaries/extensions.rs");
    let composition = app_source("app/composition.rs");

    let facade_body = method_body(&facade, "preview_skill_daily_plan");
    let boundary_body = method_body(&boundary, "preview_skill_daily_plan");

    assert!(facade_body.contains("self.runtime.preview_skill_daily_plan(request).await"));
    assert!(
        boundary_body.contains("self.extensions_service()")
            && boundary_body.contains(".preview_skill_daily_plan(request)")
            && boundary_body.contains(".await")
    );
    assert!(
        !composition.contains("async fn preview_skill_daily_plan("),
        "RuntimeArchitecture must not retain pass-through preview_skill_daily_plan wrapper"
    );

    for body in [&facade_body, &boundary_body] {
        for forbidden in [
            "validate_preview_skill_daily_plan_request",
            "focused_plan_from_catalog",
            "recommended_plan_from_snapshot",
            "ListSkillCatalogRequest",
            "RecommendSkillsRequest",
            ".list_skill_catalog(",
            ".recommend_skills(",
            "refresh: true",
        ] {
            assert!(
                !body.contains(forbidden),
                "daily plan delegation layer must not contain {forbidden}"
            );
        }
    }
}

#[test]
fn v0133_m2_transport_daily_plan_rpc_is_mapping_only() {
    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    let service = std::fs::read_to_string(
        workspace_root.join("bins/zen-agent-service/src/grpc/runtime_extension_control.rs"),
    )
    .expect("grpc service source");
    let method = method_body(&service, "preview_skill_daily_plan");

    assert_eq!(method.matches(".preview_skill_daily_plan(").count(), 1);
    assert!(method.contains("zen_agent_app::PreviewSkillDailyPlanRequest"));
    for forbidden in [
        "evaluate_skill_recommendations",
        "score_skill_recommendation_text",
        "list_skill_catalog",
        "sort",
        "Command::",
        "ToolExecutor",
        "McpClient",
        "enable_skill",
        "activate",
        "transcript",
    ] {
        assert!(
            !method.contains(forbidden),
            "daily plan transport contains forbidden logic: {forbidden}"
        );
    }
}

#[test]
fn v0133_m2_client_daily_plan_api_is_typed_and_mapping_only() {
    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    let client_skill =
        std::fs::read_to_string(workspace_root.join("crates/zen-agent-client/src/skill.rs"))
            .expect("client skill source");
    let client_mapping =
        std::fs::read_to_string(workspace_root.join("crates/zen-agent-client/src/mapping.rs"))
            .expect("client mapping source");

    assert!(client_skill.contains("pub async fn preview_skill_daily_plan"));
    assert!(client_skill.contains("PreviewSkillDailyPlanRequest"));
    assert!(client_skill.contains(".preview_skill_daily_plan("));
    assert!(client_mapping.contains("map_skill_daily_plan_snapshot"));

    let client_method = method_body(&client_skill, "preview_skill_daily_plan");
    let mapper_body = method_body(&client_mapping, "map_skill_daily_plan_snapshot");
    for source in [&client_method, &mapper_body] {
        for forbidden in [
            "list_skill_catalog",
            "evaluate_skill_recommendations",
            "score_skill_recommendation_text",
            ".sort",
            "sort_by",
            "Command::",
            "ToolExecutor",
            "McpClient",
            "std::fs",
            "tokio::fs",
            "transcript",
            "enable_skill",
            "activate_skill",
            "set_skill_package_state",
            "create_skill_package",
        ] {
            assert!(
                !source.contains(forbidden),
                "daily plan client boundary contains forbidden logic: {forbidden}"
            );
        }
    }
}

#[test]
fn v0134_m4_typed_feedback_transport_preserves_application_ownership() {
    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    let proto = std::fs::read_to_string(
        workspace_root.join("crates/zen-agent-proto/proto/zen_agent/control_plane.proto"),
    )
    .expect("control-plane proto");
    let client = std::fs::read_to_string(
        workspace_root.join("crates/zen-agent-client/src/skill_effectiveness.rs"),
    )
    .expect("skill effectiveness client");
    let grpc = std::fs::read_to_string(
        workspace_root.join("bins/zen-agent-service/src/grpc/runtime_extension_control.rs"),
    )
    .expect("grpc service source");
    let recommendation = std::fs::read_to_string(
        workspace_root.join("crates/zen-agent-app/src/extensions/skill_recommendation.rs"),
    )
    .expect("recommendation source");
    let record_handler = method_body(&grpc, "record_explicit_skill_feedback");
    let get_handler = method_body(&grpc, "get_skill_effectiveness_feedback");

    assert!(!proto.contains("rpc RecordSkillFeedbackSignal"));
    assert!(proto.contains("rpc RecordExplicitSkillFeedback"));
    assert!(proto.contains("rpc GetSkillEffectivenessFeedback"));
    assert!(!client.contains("negative_ratio"));
    assert!(!client.contains("consider_disable =>"));
    for handler in [&record_handler, &get_handler] {
        assert!(!handler.contains("set_skill_package_state("));
        assert!(!handler.contains("command_hint.parse"));
    }
    assert!(recommendation.contains(".clamp(0, 100)"));
}

#[test]
fn unified_ingress_facade_only_validates_delegates_and_wraps() {
    let service = app_source("channel/service.rs");
    let body = service
        .split("pub async fn submit_ingress(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn submit_gateway_prompt(").next())
        .expect("ChannelAppService::submit_ingress body");
    let compact: String = body.split_whitespace().collect();

    assert!(compact.contains("validate_submit_ingress_request"));
    assert_eq!(compact.matches("matchrequest{").count(), 1);
    assert_eq!(compact.matches("self.").count(), 2);
    assert_eq!(compact.matches("self.submit_gateway_prompt(").count(), 1);
    assert_eq!(compact.matches("self.submit_channel_ingress(").count(), 1);
    assert!(compact.contains("SubmitIngressResult::Gateway"));
    assert!(compact.contains("SubmitIngressResult::Channel"));
    for forbidden in [
        "self.runtime",
        "gateway_bindings",
        "channel_traces",
        "session_store",
        "task_store",
        "extension_catalog",
        "get_gateway",
        "get_channel_by_adapter_id",
        "execute_channel_ingress_prompt_submit",
    ] {
        assert!(
            !compact.contains(forbidden),
            "unified ingress facade must not own workflow dependency {forbidden}"
        );
    }
}

#[test]
fn verified_feishu_text_hands_off_through_unified_ingress_once() {
    let public_service = include_str!("../src/channel/service.rs");
    let body = public_service
        .split("pub async fn submit_feishu_callback_ingress")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn run_feishu_transport_check").next())
        .expect("public Feishu callback method");
    assert_eq!(body.matches(".submit_ingress(").count(), 1);
    assert!(body.contains("ingress_kind: \"channel\".to_owned()"));
    assert!(!body.contains(".submit_channel_ingress("));

    let runtime_service = include_str!("../src/app/services/channel.rs");
    let body = runtime_service
        .split("pub(crate) async fn submit_feishu_callback_ingress")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub(crate) async fn upsert_feishu_channel_config")
                .next()
        })
        .expect("runtime Feishu callback method");
    assert!(body.contains("FeishuCallbackIngressWorkflowStep::SubmitIngress(request)"));
    assert!(!body.contains("self.submit_channel_ingress"));
}

#[test]
fn context_planning_preparation_owns_shared_plan_render_and_shadow_assembly() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let preparation = std::fs::read_to_string(root.join("session/context_planning/preparation.rs"))
        .expect("preparation source");
    let retry = std::fs::read_to_string(root.join("app/services/model_completion_retry.rs"))
        .expect("retry source");

    for owned_call in [
        "plan_context(",
        "render_context_plan(",
        "resolve_provider_request_envelope(",
        "evaluate_final_hard_limit(",
    ] {
        assert!(
            preparation.contains(owned_call),
            "preparation must own {owned_call}"
        );
    }
    assert_eq!(retry.matches("prepare_provider_attempt(").count(), 1);
    assert!(!retry.contains("compute_context_planning_shadow("));
    assert!(!retry.contains("build_legacy_model_request("));
    assert!(!retry.contains("fn build_model_completion_request("));
    for owned_call in [
        "plan_context(",
        "render_context_plan(",
        "resolve_provider_request_envelope(",
        "evaluate_final_hard_limit(",
    ] {
        assert!(
            !retry.contains(owned_call),
            "retry must not duplicate {owned_call}"
        );
    }
}

#[test]
fn v0191_m2_frontier_planner_and_materializer_keep_pure_boundaries() {
    let planner = include_str!("../src/session/workflow/frontier/planner.rs");
    let materialize = include_str!("../src/session/workflow/frontier/materialize.rs");
    for forbidden in [
        "ContextProjectionStorePort",
        ".await",
        "Uuid::new_v4",
        "now_utc",
        "ModelProviderPort",
    ] {
        assert!(!planner.contains(forbidden), "planner contains {forbidden}");
        assert!(
            !materialize.contains(forbidden),
            "materializer contains {forbidden}"
        );
    }
}

#[test]
fn v0191_m3_frontier_commit_keeps_bounded_deterministic_coordination() {
    let coordinator = include_str!("../src/session/workflow/frontier_commit.rs");
    for forbidden in ["Uuid::new_v4", "now_utc", "ModelProviderPort"] {
        assert!(!coordinator.contains(forbidden));
    }
    assert!(coordinator.contains("MAX_CONFLICT_RECOMPUTES: u8 = 2"));
}

#[test]
fn v0231_s1_app_services_and_workspace_do_not_depend_on_sqlite_runtime_state_store() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    for rel in [
        "workspace.rs",
        "workspace/command.rs",
        "workspace/session.rs",
        "workspace/storage.rs",
        "workspace_delivery.rs",
        "repository_publish.rs",
        "team_governance.rs",
        "team_approval_cards.rs",
        "team_iam.rs",
        "app/composition.rs",
        "app/services/channel.rs",
        "app/services/session.rs",
        "app/services/tool.rs",
    ] {
        assert_module_has_no_sqlite_runtime_dependency(&root.join(rel));
    }

    let workspace = app_source("workspace.rs");
    assert!(
        workspace.contains("pub struct WorkspaceService {"),
        "WorkspaceService must be non-generic after S1-T1"
    );
}

#[test]
fn v024_sqlite_dependency_guard_rejects_deeply_nested_production_modules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("composition.rs");
    fs::write(&root, "struct Runtime;\n#[cfg(test)]\nmod tests {}\n").unwrap();
    fs::create_dir_all(dir.path().join("composition/nested")).unwrap();
    fs::write(dir.path().join("composition/nested/deeper.rs"),
        "use zen_agent_adapters::SqliteRuntimeStateStore as Backend;\n").unwrap();
    assert!(std::panic::catch_unwind(|| assert_module_has_no_sqlite_runtime_dependency(&root)).is_err(),
        "nested production SQLite dependency must be rejected after root tests");
}

#[test]
fn v024_app_services_do_not_depend_on_facade_or_full_container() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/services/mod.rs");
    assert_module_has_no_forbidden_dependency(&root, &[
        "ZenAgentApp", "SessionRuntimeAppService", "RuntimeDependencyHandles",
        "RuntimeCoordinator", "RuntimeServices",
    ]);
}

#[test]
fn v024_facade_dependency_guard_rejects_nested_aliases_and_allows_test_fixture() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("services.rs");
    fs::write(&root, "struct Services;\n#[cfg(test)]\nmod tests {}\n").unwrap();
    fs::create_dir_all(dir.path().join("services/memory")).unwrap();
    let nested = dir.path().join("services/memory/query.rs");
    fs::write(&nested, "use crate::ZenAgentApp as HiddenFacade;\n").unwrap();
    assert!(std::panic::catch_unwind(||
        assert_module_has_no_forbidden_dependency(&root, &["ZenAgentApp"])).is_err());
    fs::write(&nested, "struct Query;\n#[cfg(test)]\nmod tests { use crate::ZenAgentApp; }\n").unwrap();
    assert_module_has_no_forbidden_dependency(&root, &["ZenAgentApp"]);
}

#[test]
fn v024_dependency_guard_excludes_only_explicitly_declared_test_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("services")).unwrap();
    let root = dir.path().join("services/mod.rs");
    let sidecar = dir.path().join("services/tests.rs");
    fs::write(&root, "struct Service;\n").unwrap();
    fs::write(&sidecar, "use crate::ZenAgentApp;\n").unwrap();
    assert!(std::panic::catch_unwind(||
        assert_module_has_no_forbidden_dependency(&root, &["ZenAgentApp"])).is_err(),
        "a tests.rs filename alone must not bypass the guard");
    fs::write(&root, "struct Service;\n#[cfg(test)]\nmod tests;\n").unwrap();
    assert_module_has_no_forbidden_dependency(&root, &["ZenAgentApp"]);
    fs::create_dir(dir.path().join("services/nested")).unwrap();
    fs::write(dir.path().join("services/nested/production.rs"),
        "use crate::ZenAgentApp as Facade;\n").unwrap();
    assert!(std::panic::catch_unwind(||
        assert_module_has_no_forbidden_dependency(&root, &["ZenAgentApp"])).is_err());
}
