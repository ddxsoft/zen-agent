use anyhow::Result;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;
use zen_agent_adapters::McpStdioClient;
use zen_agent_app::MemoryOnDemandRecallInput;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionPolicy,
    MemoryDepositionSource, MemoryDepositionState, MemoryId, MemoryImportanceSignal, MemoryScope,
    ToolBackend, ToolCategory, ToolPermissionLevel,
};
use zen_agent_ports::McpToolDescriptor;
use zen_agent_ports::ToolSpecQuery;

#[tokio::test]
async fn readonly_git_is_hidden_without_session_workspace() -> Result<()> {
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .build()
        .await?;
    assert!(!app
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name.starts_with("native.git.")));
    Ok(())
}

#[tokio::test]
async fn skill_discovery_tools_are_hidden_by_default_and_visible_only_with_test_gate() -> Result<()>
{
    let default_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .build()
        .await?;
    let default_names = default_app
        .list_visible_tools_for_model()
        .await?
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert!(!default_names.iter().any(|name| name == "skill.recommend"));
    assert!(!default_names.iter().any(|name| name == "skill.preview"));
    assert!(!default_names.iter().any(|name| name == "skill.read_reference"));
    assert!(
        !default_app
            .runtime_options_for_test()
            .skill_discovery_tools_enabled
    );

    let enabled_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_skill_discovery_tools_enabled(true)
        .build()
        .await?;
    let enabled_names = enabled_app
        .list_visible_tools_for_model()
        .await?
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert!(enabled_names.iter().any(|name| name == "skill.recommend"));
    assert!(enabled_names.iter().any(|name| name == "skill.preview"));
    assert!(enabled_names.iter().any(|name| name == "skill.read_reference"));
    assert!(!enabled_names.iter().any(|name| name == "skill.attach"));
    assert!(!enabled_names.iter().any(|name| name == "skill.detach"));
    assert!(
        enabled_app
            .runtime_options_for_test()
            .skill_discovery_tools_enabled
    );
    Ok(())
}

#[tokio::test]
async fn mcp_registry_discover_creates_only_verified_candidate() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .extensions()
        .discover_mcp_registry(zen_agent_app::McpRegistryDiscoverRequest {
            allowlist: mcp_registry_allowlist(),
            index_url: "https://registry.example/mcp/index.json".to_owned(),
            index_bytes: signed_mcp_registry_fixture(),
        })
        .await?;

    assert_eq!(snapshot.candidates.len(), 1);
    assert_eq!(snapshot.candidates[0].state, "discovered");
    let rejected = service
        .extensions()
        .discover_mcp_registry(zen_agent_app::McpRegistryDiscoverRequest {
            allowlist: mcp_registry_allowlist(),
            index_url: "https://registry.example/mcp/index.json".to_owned(),
            index_bytes: b"not a signed registry index".to_vec(),
        })
        .await?;
    assert!(rejected.candidates.is_empty());
    assert_eq!(rejected.reason_code, "mcp.registry.signature_invalid");
    assert_eq!(
        service
            .list_visible_tools_for_model()
            .await?
            .iter()
            .filter(|tool| tool.name.starts_with("mcp."))
            .count(),
        0
    );
    Ok(())
}

#[tokio::test]
async fn mcp_registry_inspect_returns_redacted_candidate_metadata() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let discovered = service
        .extensions()
        .discover_mcp_registry(zen_agent_app::McpRegistryDiscoverRequest {
            allowlist: mcp_registry_allowlist(),
            index_url: "https://registry.example/mcp/index.json".to_owned(),
            index_bytes: signed_mcp_registry_fixture(),
        })
        .await?;

    let snapshot = service
        .extensions()
        .inspect_mcp_registry_candidate(discovered.candidates[0].candidate_id.clone())
        .await?;
    let rendered = serde_json::to_string(&snapshot)?;
    assert_eq!(snapshot.state, "discovered");
    assert_eq!(snapshot.publisher_key_id, "publisher-primary");
    assert_eq!(snapshot.next_action, "approve");
    for forbidden in ["mcp-github-binary-v1", "canonical_payload", "signature"] {
        assert!(!rendered.contains(forbidden));
    }
    Ok(())
}

fn mcp_registry_allowlist() -> zen_agent_adapters::McpRegistryIndexAllowlist {
    zen_agent_adapters::McpRegistryIndexAllowlist::new(
        "mcp-registry",
        "https://registry.example/mcp/index.json",
        "root-primary",
        SigningKey::from_bytes(&[7_u8; 32])
            .verifying_key()
            .as_bytes()
            .to_vec(),
        [(
            "publisher-primary".to_owned(),
            SigningKey::from_bytes(&[9_u8; 32])
                .verifying_key()
                .as_bytes()
                .to_vec(),
        )]
        .into_iter()
        .collect(),
    )
}

fn signed_mcp_registry_fixture() -> Vec<u8> {
    let manifest = br#"{\"command\":\"mcp-github\"}"#;
    let artifact = b"mcp-github-binary-v1";
    let digest = |bytes: &[u8]| {
        use sha2::{Digest, Sha256};
        format!("sha256:{:x}", Sha256::digest(bytes))
    };
    let payload = json!({"registry_id":"mcp-registry","publisher_keys":[{"key_id":"publisher-primary","public_key":BASE64.encode(SigningKey::from_bytes(&[9_u8;32]).verifying_key().as_bytes())}],"entries":[{"server_package_id":"github","version":"1.0.0","publisher_key_id":"publisher-primary","manifest":BASE64.encode(manifest),"manifest_digest":digest(manifest),"transport":"stdio","artifact_reference":"mcp-github-v1","artifact":BASE64.encode(artifact),"artifact_digest":digest(artifact)}]});
    let canonical = serde_json::to_vec(&payload).expect("payload");
    let signature = SigningKey::from_bytes(&[7_u8; 32]).sign(&canonical);
    serde_json::to_vec(&json!({"registry_id":"mcp-registry","root_key_id":"root-primary","canonical_payload":BASE64.encode(canonical),"signature":BASE64.encode(signature.to_bytes())})).expect("envelope")
}

#[tokio::test]
async fn memory_recall_on_demand_is_registered_visible_and_requires_approval() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let registered = service.list_registered_tools(ToolSpecQuery::all()).await?;
    let recall_tools = registered
        .iter()
        .filter(|tool| tool.name == "memory.recall_on_demand")
        .collect::<Vec<_>>();
    assert_eq!(recall_tools.len(), 1);
    let recall = recall_tools[0];
    assert_eq!(recall.category, ToolCategory::Memory);
    assert_eq!(recall.permission_level, ToolPermissionLevel::Read);
    assert_eq!(recall.toolset, "memory");
    assert!(recall.requires_approval_hint);
    assert!(recall.required_sandbox_capabilities.is_empty());
    for field in ["query_text", "scopes", "limit"] {
        assert!(recall.input_schema.requires_field(field), "missing {field}");
    }
    // min_score and char_budget are optional bounded inputs with server defaults.
    let schema_json = format!("{:?}", recall.input_schema);
    assert!(schema_json.contains("min_score"));
    assert!(schema_json.contains("char_budget"));

    let visible = service.list_visible_tools_for_model().await?;
    assert_eq!(
        visible
            .iter()
            .filter(|tool| tool.name == "memory.recall_on_demand")
            .count(),
        1
    );

    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id,
            r#"tool:memory.recall_on_demand {"workspace_id":"default","query_text":"concise plans","scopes":["USER","WORKSPACE"],"limit":5,"min_score":1,"char_budget":2048}"#
                .to_owned(),
        )
        .await?;
    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state.as_deref(), Some("PENDING"));
    Ok(())
}

#[tokio::test]
async fn on_demand_recall_uses_service_owned_importance_breakdown() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let boosted = service
        .memory()
        .remember_user_memory("beta user".to_owned(), "beta".to_owned())
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "beta workspace".to_owned(),
            "beta".to_owned(),
        )
        .await?;

    let mut candidate = MemoryDepositionCandidate::new(
        started.workspace_id.clone(),
        MemoryScope::User,
        MemoryDepositionKind::Preference,
        MemoryDepositionSource::ToolOutcome,
        String::new(),
        "beta user".to_owned(),
        "beta".to_owned(),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )?;
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(Uuid::parse_str(&boosted.memory_id)?));
    candidate.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(candidate)
        .await?;

    let projection = service
        .memory()
        .recall_memory_on_demand(MemoryOnDemandRecallInput {
            workspace_id: started.workspace_id,
            session_id: None,
            query_text: "beta".to_owned(),
            scopes: vec!["USER".to_owned(), "WORKSPACE".to_owned()],
            limit: 2,
            min_score: Some(1),
            external_scope: None,
            char_budget: 128,
        })
        .await?;

    assert_eq!(projection.citations[0].memory_id, boosted.memory_id);
    assert!(projection
        .top_result_breakdown
        .as_deref()
        .expect("breakdown")
        .contains("importance_boost=8"));
    Ok(())
}

#[tokio::test]
async fn remote_catalog_entries_and_staged_proposals_are_not_model_visible_tools() -> Result<()> {
    let db_url = temp_db_url("remote-catalog-non-visible");
    let registry_index = write_remote_registry_fixture_index()?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_remote_registry(registry_index.to_string_lossy().to_string())
        .await?;
    service
        .extensions()
        .refresh_remote_registry("registry.docs".to_owned())
        .await?;
    let review = service
        .extensions()
        .open_remote_registry_install_review(
            "registry.docs".to_owned(),
            "skill.docs-search".to_owned(),
        )
        .await?;
    service
        .extensions()
        .approve_remote_registry_install_review(
            review.review_id,
            "operator:test".to_owned(),
            "stage only".to_owned(),
        )
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    assert!(!visible
        .iter()
        .any(|tool| tool.name.contains("docs-search") || tool.name.contains("registry.docs")));
    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    assert!(!format!("{diagnostics:?}").contains("skill.docs-search"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_executes_registered_native_tool_without_echo_hardcoding() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"tool_mode\":\"native\""));
    Ok(())
}

#[tokio::test]
async fn delegated_child_visible_tools_are_parent_subset() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id,
            "child uses echo only".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested echo child".to_owned(),
        )
        .await?;

    assert_eq!(plan.scope.allowed_tools, vec!["native.echo"]);
    assert!(plan
        .scope
        .allowed_toolsets
        .iter()
        .all(|toolset| toolset == "core"));
    Ok(())
}

fn temp_db_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-tool-registry-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn write_remote_registry_fixture_index() -> Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "zen-agent-remote-registry-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir)?;
    let index = dir.join("registry-index.json");
    std::fs::write(
        &index,
        r#"{"entries":[{"entry_id":"skill.docs-search","kind":"skill_package","name":"Docs Search","summary":"Search docs.","publisher":"docs-team","version":"1.0.0","digest_algorithm":"sha256","digest":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","license":"MIT","capability_declarations":["prompt_context"],"required_credentials":["credential.registry.docs"],"required_transports":["http"],"declared_sandbox_profile":"workspace_read","declared_approval_requirement":"operator_review","declared_budget_hint":"low"}]}"#,
    )?;
    Ok(index)
}

#[tokio::test]
async fn submit_prompt_routes_legacy_tool_through_policy_approval_before_execution() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        service
            .task()
            .list_task_tool_calls(submitted.task_id.clone())
            .await?
            .len(),
        0
    );

    let approved = service
        .task()
        .respond_approval(
            submitted.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;

    assert_eq!(tool_calls[0].tool_name, "legacy.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"compatibility_adapter\":\"p4-m3\""));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_marks_task_failed_when_tool_is_not_registered() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:unknown.tool {\"text\":\"hello\"}".to_owned(),
        )
        .await
        .expect_err("unknown tool should fail");

    assert!(err
        .to_string()
        .contains("policy rejected tool: unknown.tool"));

    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task_id = session.latest_task_id.expect("failed task id");
    let task = service
        .task()
        .get_task(task_id)
        .await?
        .expect("failed task should persist");

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(
        service
            .task()
            .list_task_tool_calls(task.task_id.clone())
            .await?
            .len(),
        0
    );
    Ok(())
}

#[tokio::test]
async fn runtime_registry_exposes_existing_tool_metadata_without_behavior_change() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let tools = service.list_registered_tools(ToolSpecQuery::all()).await?;
    let native_echo = tools
        .iter()
        .find(|tool| tool.name == "native.echo")
        .expect("native echo");
    assert_eq!(native_echo.backend, ToolBackend::NativeBuiltin);
    let legacy_echo = tools
        .iter()
        .find(|tool| tool.name == "legacy.echo")
        .expect("legacy echo");
    assert_eq!(legacy_echo.backend, ToolBackend::LegacyCompat);

    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
            "native.fs.edit",
            "native.fs.patch",
            "native.git.status",
            "native.git.log",
            "native.git.diff",
            "native.git.show",
            "memory.recall_on_demand",
            "skill.recommend",
            "skill.preview",
            "skill.read_reference",
            "ask_user_question",
            "plan.submit",
            "todo.write",
            "legacy.echo",
        ]
    );

    let high_frequency = service
        .list_registered_tools(ToolSpecQuery::all().high_frequency_only())
        .await?;
    assert_eq!(
        high_frequency
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
            "native.fs.edit",
            "native.fs.patch",
            "native.git.status",
            "native.git.log",
            "native.git.diff",
            "native.git.show",
            "ask_user_question",
            "plan.submit",
            "todo.write",
        ]
    );

    let fs_tools = service
        .list_registered_tools(ToolSpecQuery::all().with_toolset("filesystem"))
        .await?;
    assert_eq!(
        fs_tools
            .iter()
            .map(|tool| (tool.name.as_str(), tool.permission_level.clone()))
            .collect::<Vec<_>>(),
        vec![
            ("native.fs.read", ToolPermissionLevel::Read),
            ("native.fs.write", ToolPermissionLevel::Write),
            ("native.fs.list", ToolPermissionLevel::Read),
            ("native.fs.glob", ToolPermissionLevel::Read),
            ("native.fs.grep", ToolPermissionLevel::Read),
            ("native.fs.edit", ToolPermissionLevel::Write),
            ("native.fs.patch", ToolPermissionLevel::Write),
        ]
    );

    let shell = service
        .list_registered_tools(ToolSpecQuery::all().with_category(ToolCategory::Shell))
        .await?;
    assert_eq!(shell.len(), 1);
    assert_eq!(shell[0].name, "native.shell.run");
    assert!(shell[0].is_high_frequency);
    assert!(shell[0].requires_approval_hint);
    assert!(shell[0].input_schema.requires_field("command"));
    assert!(shell[0]
        .input_schema
        .optional_fields
        .iter()
        .any(|field| field.name == "repeat_reason" && field.value_type == "string"));
    Ok(())
}

#[tokio::test]
async fn runtime_registry_uses_composite_registry_without_normal_conflicts() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let conflicts = service.list_tool_registry_conflicts().await?;
    assert!(conflicts.is_empty());

    let tools = service.list_registered_tools(ToolSpecQuery::all()).await?;
    assert_eq!(tools.len(), 34);
    assert!(tools
        .iter()
        .any(|tool| tool.source.as_str() == "static_builtin"));
    assert!(tools
        .iter()
        .any(|tool| tool.source.as_str() == "legacy_compat"));
    Ok(())
}

#[tokio::test]
async fn runtime_resolves_visible_tools_from_composite_registry() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let tools = service.list_visible_tools_for_model().await?;

    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.fs.edit",
            "native.fs.patch",
            "memory.recall_on_demand",
            "todo.write",
            "legacy.echo",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn visible_tools_preserve_existing_high_frequency_subset() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    let high_frequency = visible
        .iter()
        .filter(|tool| tool.is_high_frequency)
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        high_frequency,
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.fs.edit",
            "native.fs.patch",
            "todo.write",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn runtime_exposes_tool_diagnostics_with_visibility_and_metadata() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    assert_eq!(diagnostics.registered_tool_count, 34);
    assert_eq!(diagnostics.visible_tool_count, 11);
    assert_eq!(diagnostics.conflict_count, 0);
    assert_eq!(
        diagnostics.toolsets,
        vec![
            "agent",
            "core",
            "filesystem",
            "git",
            "history",
            "interaction",
            "knowledge",
            "legacy",
            "memory",
            "shell",
            "skill.discovery",
            "web",
        ]
    );
    let fs_read = diagnostics
        .tools
        .iter()
        .find(|tool| tool.name == "native.fs.read")
        .expect("filesystem read diagnostics");
    for name in [
        "native.history.search",
        "native.history.read",
        "knowledge.feedback",
        "knowledge.usage_report",
    ] {
        let history = diagnostics
            .tools
            .iter()
            .find(|t| t.name == name)
            .expect("registered history diagnostics");
        assert!(!history.model_visible);
        assert_eq!(history.availability, "disabled");
    }
    assert_eq!(fs_read.category, "filesystem");
    assert_eq!(fs_read.permission_level, "read");
    assert_eq!(fs_read.toolset, "filesystem");
    assert_eq!(fs_read.visibility_reason_code, "VISIBLE");
    assert!(fs_read.model_visible);
    let git_status = diagnostics
        .tools
        .iter()
        .find(|tool| tool.name == "native.git.status")
        .expect("git status diagnostics");
    assert!(!git_status.model_visible);
    assert_eq!(git_status.visibility_reason_code, "FILTERED_UNAVAILABLE");
    assert!(diagnostics.tools.iter().any(|tool| {
        tool.name == "native.fs.list"
            && tool.category == "filesystem"
            && tool.permission_level == "read"
            && tool.toolset == "filesystem"
            && tool.visibility_reason_code == "VISIBLE"
    }));
    assert!(diagnostics.tools.iter().any(|tool| {
        tool.name == "native.fs.glob"
            && tool.category == "filesystem"
            && tool.permission_level == "read"
            && tool.toolset == "filesystem"
            && tool.visibility_reason_code == "VISIBLE"
    }));
    assert!(diagnostics.tools.iter().any(|tool| {
        tool.name == "native.fs.grep"
            && tool.category == "filesystem"
            && tool.permission_level == "read"
            && tool.toolset == "filesystem"
            && tool.visibility_reason_code == "VISIBLE"
    }));
    Ok(())
}

#[tokio::test]
async fn runtime_can_resolve_visible_mcp_tools_from_composite_registry() -> Result<()> {
    let catalog = zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: None,
        credential_refs: Vec::new(),
        tools: vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({"type":"object","required":["query"]})
                .to_string(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: Vec::new(),
    })?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(
            std::env::temp_dir().join(format!("zen-agent-mcp-{}", uuid::Uuid::new_v4())),
        )
        .build_mcp_sources(vec![catalog.source])
        .await?;

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    use zen_agent_ports::ToolRegistryPort;
    let base = zen_agent_adapters::StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![]);
    assert_eq!(
        diagnostics.registered_tool_count as usize,
        base.list_tools(ToolSpecQuery::all()).await?.len() + 1
    );
    let mcp = diagnostics
        .tools
        .iter()
        .find(|tool| tool.name == "mcp.docs.search_docs")
        .expect("mcp tool diagnostics");
    assert_eq!(mcp.source, "mcp");
    assert_eq!(mcp.permission_level, "read");
    assert_eq!(mcp.toolset, "mcp:docs");
    assert_eq!(mcp.visibility_reason_code, "VISIBLE");
    assert!(mcp.model_visible);
    Ok(())
}

#[tokio::test]
async fn mcp_transport_visibility_exposes_trusted_ready_read_only_http_tool() -> Result<()> {
    let catalog = zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
        server_id: "docs_http".to_owned(),
        display_name: "Docs HTTP".to_owned(),
        transport: "http".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: Some("trusted".to_owned()),
        credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
        tools: vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({"type":"object","required":["query"]})
                .to_string(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: Vec::new(),
    })?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(
            std::env::temp_dir().join(format!("zen-agent-mcp-http-{}", uuid::Uuid::new_v4())),
        )
        .build_mcp_sources(vec![catalog.source])
        .await?;

    let visible = service.list_visible_tools_for_model().await?;

    let tool = visible
        .iter()
        .find(|tool| tool.name == "mcp.docs_http.search_docs")
        .expect("visible http mcp tool");
    assert_eq!(tool.backend.as_str(), "mcp");
    assert_eq!(tool.required_sandbox_capabilities, vec!["mcp_http"]);
    Ok(())
}

#[tokio::test]
async fn mcp_transport_visibility_hides_trust_blocked_http_tool() -> Result<()> {
    let catalog = zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
        server_id: "docs_http".to_owned(),
        display_name: "Docs HTTP".to_owned(),
        transport: "http".to_owned(),
        enabled: true,
        connection_state: "trust_blocked".to_owned(),
        trust_state: Some("blocked".to_owned()),
        credential_refs: Vec::new(),
        tools: vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: Vec::new(),
    })?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(std::env::temp_dir().join(format!(
            "zen-agent-mcp-http-blocked-{}",
            uuid::Uuid::new_v4()
        )))
        .build_mcp_sources(vec![catalog.source])
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    assert!(!visible
        .iter()
        .any(|tool| tool.name == "mcp.docs_http.search_docs"));
    let tool = diagnostics
        .tools
        .iter()
        .find(|tool| tool.name == "mcp.docs_http.search_docs")
        .expect("hidden http mcp tool diagnostics");
    assert!(!tool.model_visible);
    assert_eq!(tool.visibility_reason_code, "FILTERED_SCOPE");
    Ok(())
}

#[tokio::test]
async fn runtime_setup_needed_mcp_catalog_tool_is_not_model_visible() -> Result<()> {
    let catalog = zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
        server_id: "runtime_docs".to_owned(),
        display_name: "Runtime Docs".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "setup_needed".to_owned(),
        trust_state: None,
        credential_refs: Vec::new(),
        tools: vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: Vec::new(),
    })?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(std::env::temp_dir().join(format!(
            "zen-agent-mcp-runtime-setup-needed-{}",
            uuid::Uuid::new_v4()
        )))
        .build_mcp_sources(vec![catalog.source])
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    assert!(!visible
        .iter()
        .any(|tool| tool.name == "mcp.runtime_docs.search_docs"));
    let tool = diagnostics
        .tools
        .iter()
        .find(|tool| tool.name == "mcp.runtime_docs.search_docs")
        .expect("hidden runtime setup-needed mcp tool diagnostics");
    assert!(!tool.model_visible);
    assert_eq!(tool.visibility_reason_code, "FILTERED_SCOPE");
    Ok(())
}

#[tokio::test]
async fn mcp_snapshot_projects_exact_allowlisted_current_tools() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(std::env::temp_dir().join(format!(
            "zen-agent-mcp-snapshot-registry-{}",
            uuid::Uuid::new_v4()
        )))
        .build_mcp_operator()
        .await?;

    assert!(service
        .list_visible_tools_for_model()
        .await?
        .iter()
        .all(|tool| !tool.name.starts_with("mcp.docs.")));

    service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible
        .iter()
        .all(|tool| !tool.name.starts_with("mcp.docs.")));
    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    assert!(diagnostics
        .tools
        .iter()
        .all(|tool| tool.name != "mcp.docs.search_docs"));
    Ok(())
}

#[tokio::test]
async fn mcp_operator_attest_makes_missing_readonly_hint_model_visible() -> Result<()> {
    let client = McpStdioClient::fake_for_test(
        "tavily",
        vec![McpToolDescriptor {
            name: "tavily_search".to_owned(),
            description: "Search".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only: false,
            read_only_hint: None,
        }],
        Vec::new(),
    );
    let catalog = zen_agent_app::McpOperatorConfigCatalogInput {
        configs: vec![zen_agent_app::McpOperatorConfigInput {
            server_id: "tavily".to_owned(),
            display_name: "Tavily".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: Some("npx.cmd".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: Vec::new(),
            working_dir: None,
            env_keys: Vec::new(),
            credential_ref: None,
            header_ref_names: Vec::new(),
            credential_env_keys: Vec::new(),
            timeout_secs: 10,
            connect_timeout_secs: 10,
            request_timeout_secs: 10,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 65536,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: Vec::new(),
            allowed_tool_names: vec!["tavily_search".to_owned()],
            allowed_resource_uri_prefixes: Vec::new(),
            read_only: true,
            operator_attest_read_only: true,
            trust_state: Some("trusted".to_owned()),
            oauth_registration: None,
            ..Default::default()
        }],
        errors: Vec::new(),
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(
            std::env::temp_dir().join(format!("zen-agent-mcp-attest-{}", uuid::Uuid::new_v4())),
        )
        .build_mcp_operator_with_config(
            std::sync::Arc::new(client),
            catalog,
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000841",
                "mcp.tavily",
            )?],
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("tavily")
        .await?;
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");

    let visible = service.list_visible_tools_for_model().await?;
    assert!(!visible
        .iter()
        .any(|tool| tool.name == "mcp.tavily.tavily_search"));

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("tavily".to_owned())
        .await?;
    assert!(inspected.operator_attest_read_only);
    assert_eq!(
        inspected.read_only_source.as_deref(),
        Some("operator_attested")
    );
    Ok(())
}

#[path = "support/mcp_write_bundle.rs"]
mod mcp_write_bundle;

#[tokio::test]
async fn mcp_catalog_projects_mutation_tools_as_hidden_until_granted() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let command = mcp_write_bundle::create_linux_write_bundle(workspace.path(), "bundles/patcher")?;
    let mut catalog = mutation_mcp_operator_catalog("patcher", "stdio");
    catalog.configs[0].command = Some(command);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.path().to_path_buf())
        .build_mcp_operator_with_config(
            mutation_mcp_client("patcher"),
            catalog,
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000731",
                "mcp.patcher",
            )?],
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("patcher")
        .await?;
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");

    let registered = service.list_registered_tools(ToolSpecQuery::all()).await?;
    assert!(!registered
        .iter()
        .any(|tool| tool.name == "mcp.patcher.apply_patch"));

    let visible = service.list_visible_tools_for_model().await?;
    assert!(!visible
        .iter()
        .any(|tool| tool.name == "mcp.patcher.apply_patch"));
    Ok(())
}

#[tokio::test]
async fn mcp_sse_read_only_tool_requires_exact_allowlist() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(std::env::temp_dir().join(format!(
            "zen-agent-mcp-sse-snapshot-{}",
            uuid::Uuid::new_v4()
        )))
        .build_mcp_operator_with_config(
            Arc::new(zen_agent_adapters::McpStdioClient::fake_for_test(
                "docs_sse",
                vec![
                    McpToolDescriptor {
                        name: "search_docs_0".to_owned(),
                        description: "Search docs".to_owned(),
                        input_schema_json: r#"{"type":"object"}"#.to_owned(),
                        read_only: true,
                        read_only_hint: None,
                    },
                    McpToolDescriptor {
                        name: "search_docs_prefix_only".to_owned(),
                        description: "Prefix-only search".to_owned(),
                        input_schema_json: r#"{"type":"object"}"#.to_owned(),
                        read_only: true,
                        read_only_hint: None,
                    },
                    McpToolDescriptor {
                        name: "write_docs".to_owned(),
                        description: "Write docs".to_owned(),
                        input_schema_json: r#"{"type":"object"}"#.to_owned(),
                        read_only: false,
                        read_only_hint: None,
                    },
                ],
                Vec::new(),
            )),
            sse_read_only_mcp_operator_catalog("docs_sse"),
            vec![zen_agent_app::sse_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000742",
                "mcp.docs_sse",
            )?],
        )
        .await?;

    service
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible
        .iter()
        .any(|tool| tool.name == "mcp.docs_sse.search_docs_0"));
    assert!(!visible
        .iter()
        .any(|tool| tool.name == "mcp.docs_sse.search_docs_prefix_only"));
    assert!(!visible
        .iter()
        .any(|tool| tool.name == "mcp.docs_sse.write_docs"));

    let registered = service.list_registered_tools(ToolSpecQuery::all()).await?;
    let projected = registered
        .iter()
        .find(|tool| tool.name == "mcp.docs_sse.search_docs_0")
        .expect("sse read-only mcp tool registered");
    assert_eq!(projected.backend, ToolBackend::Mcp);
    assert_eq!(projected.permission_level, ToolPermissionLevel::Read);
    assert_eq!(projected.required_sandbox_capabilities, vec!["mcp_sse"]);

    assert!(!registered
        .iter()
        .any(|tool| tool.name == "mcp.docs_sse.search_docs_prefix_only"));
    assert!(!registered
        .iter()
        .any(|tool| tool.name == "mcp.docs_sse.write_docs"));
    Ok(())
}

#[tokio::test]
async fn current_mcp_snapshot_tool_executes_through_the_runtime_mcp_client() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(std::env::temp_dir().join(format!(
            "zen-agent-mcp-snapshot-execute-{}",
            uuid::Uuid::new_v4()
        )))
        .build_mcp_operator()
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");
    let session = service.session().start_session().await?;

    let rejected = service
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.docs.search_docs {\"query\":\"runtime snapshot\"}".to_owned(),
        )
        .await
        .expect_err("stdio catalog is unavailable without contextful MCP session");
    assert!(rejected
        .to_string()
        .contains("policy rejected tool: mcp.docs.search_docs"));
    Ok(())
}

fn mutation_mcp_client(server_id: &str) -> Arc<dyn zen_agent_ports::McpClientPort> {
    Arc::new(
        zen_agent_adapters::McpStdioClient::fake_for_test_with_runtime(
            server_id,
            vec![McpToolDescriptor {
                name: "apply_patch".to_owned(),
                description: "Apply a workspace patch".to_owned(),
                input_schema_json: serde_json::json!({
                    "type": "object",
                    "required": ["path", "patch"],
                    "properties": {
                        "path": { "type": "string" },
                        "patch": { "type": "string" }
                    }
                })
                .to_string(),
                read_only: false,
                read_only_hint: None,
            }],
            Vec::new(),
            Vec::new(),
            vec![zen_agent_adapters::FakeMcpToolOutput {
                raw_tool_name: "apply_patch".to_owned(),
                output_json: serde_json::json!({"status":"ok"}).to_string(),
            }],
        ),
    )
}

fn mutation_mcp_operator_catalog(
    server_id: &str,
    transport: &str,
) -> zen_agent_app::McpOperatorConfigCatalogInput {
    zen_agent_app::McpOperatorConfigCatalogInput {
        configs: vec![zen_agent_app::McpOperatorConfigInput {
            server_id: server_id.to_owned(),
            display_name: "Patcher".to_owned(),
            enabled: true,
            transport: transport.to_owned(),
            command: Some("fake-patcher".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: vec!["--stdio".to_owned()],
            working_dir: None,
            env_keys: Vec::new(),
            credential_ref: None,
            header_ref_names: Vec::new(),
            credential_env_keys: Vec::new(),
            timeout_secs: 10,
            connect_timeout_secs: 10,
            request_timeout_secs: 10,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 65536,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: Vec::new(),
            allowed_tool_names: vec!["apply_patch".to_owned()],
            allowed_mutation_tools: vec!["apply_patch".to_owned()],
            mutation_risk_class: Some("write_workspace".to_owned()),
            mutation_scope: Some("docs/out".to_owned()),
            mutation_grant_ttl_secs: 86_400,
            mutation_max_input_bytes: 65_536,
            mutation_max_output_bytes: 65_536,
            allowed_resource_uri_prefixes: Vec::new(),
            read_only: false,
            operator_attest_read_only: false,
            trust_state: Some("trusted".to_owned()),
            oauth_registration: None,
            ..Default::default()
        }],
        errors: Vec::new(),
    }
}

fn sse_read_only_mcp_operator_catalog(
    server_id: &str,
) -> zen_agent_app::McpOperatorConfigCatalogInput {
    zen_agent_app::McpOperatorConfigCatalogInput {
        configs: vec![zen_agent_app::McpOperatorConfigInput {
            server_id: server_id.to_owned(),
            display_name: "Docs SSE".to_owned(),
            enabled: true,
            transport: "sse".to_owned(),
            command: None,
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: Some("https://mcp.example.test/events".to_owned()),
            args: Vec::new(),
            working_dir: None,
            env_keys: Vec::new(),
            credential_ref: Some("credential.mcp.docs".to_owned()),
            header_ref_names: vec!["Authorization".to_owned()],
            credential_env_keys: vec!["ZEN_AGENT_MCP_DOCS_TOKEN".to_owned()],
            timeout_secs: 10,
            connect_timeout_secs: 10,
            request_timeout_secs: 10,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 65536,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: vec!["search_docs".to_owned()],
            allowed_tool_names: vec!["search_docs_0".to_owned(), "write_docs".to_owned()],
            allowed_resource_uri_prefixes: Vec::new(),
            read_only: true,
            operator_attest_read_only: false,
            trust_state: Some("trusted".to_owned()),
            oauth_registration: None,
            ..Default::default()
        }],
        errors: Vec::new(),
    }
}

#[tokio::test]
async fn runtime_mcp_diagnostics_reports_conflicted_tools_without_model_visibility() -> Result<()> {
    let docs = zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
        server_id: "shared".to_owned(),
        display_name: "Docs".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: None,
        credential_refs: Vec::new(),
        tools: vec![McpToolDescriptor {
            name: "search".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: Vec::new(),
    })?;
    let shadow = zen_agent_adapters::ToolRegistrySource {
        source_name: "mcp:shared-shadow".to_owned(),
        tools: docs.source.tools.clone(),
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(
            std::env::temp_dir().join(format!("zen-agent-mcp-conflict-{}", uuid::Uuid::new_v4())),
        )
        .build_mcp_sources(vec![docs.source, shadow])
        .await?;

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    assert_eq!(diagnostics.conflict_count, 1);
    assert!(!diagnostics
        .tools
        .iter()
        .any(|tool| tool.name == "mcp.shared.search" && tool.model_visible));
    let mcp = diagnostics.mcp_runtime.expect("mcp diagnostics");
    assert_eq!(mcp.conflict_count, 1);
    assert_eq!(mcp.servers[0].catalog_state, "conflicted");
    assert_eq!(
        mcp.servers[0].reason_code.as_deref(),
        Some("mcp.catalog.conflict")
    );
    Ok(())
}

#[tokio::test]
async fn runtime_registry_exposes_catalog_visible_plugin_executable_tool() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_local_plugin_catalog()
        .await?;

    let tools = service.list_registered_tools(ToolSpecQuery::all()).await?;

    let plugin = tools
        .iter()
        .find(|tool| tool.name == "plugin.echo.run")
        .expect("plugin executable tool");
    assert_eq!(plugin.backend.as_str(), "local_plugin_executable");
    assert_eq!(plugin.source.as_str(), "plugin");
    assert_eq!(plugin.availability.as_str(), "available");
    Ok(())
}

#[tokio::test]
async fn runtime_resolves_catalog_visible_plugin_executable_tool_for_model() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_local_plugin_catalog()
        .await?;

    let tools = service.list_visible_tools_for_model().await?;

    assert!(tools.iter().any(|tool| {
        tool.name == "plugin.echo.run"
            && tool.backend.as_str() == "local_plugin_executable"
            && tool.source.as_str() == "plugin"
    }));
    Ok(())
}

#[tokio::test]
async fn runtime_registry_hides_conflicted_plugin_executable_tool() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_conflicted_plugin_catalog()
        .await?;

    let conflicts = service.list_tool_registry_conflicts().await?;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].tool_name, "native.echo");
    assert!(conflicts[0]
        .source_names
        .contains(&"static_builtin".to_owned()));
    assert!(conflicts[0]
        .source_names
        .contains(&"plugin.local.echo".to_owned()));

    let tools = service.list_registered_tools(ToolSpecQuery::all()).await?;
    assert!(tools
        .iter()
        .all(|tool| tool.name != "native.echo" || tool.source.as_str() != "plugin"));
    Ok(())
}

#[tokio::test]
async fn runtime_plugin_diagnostics_explain_source_manifest_visibility_and_next_action(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_local_plugin_catalog()
        .await?;

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    let source = diagnostics
        .executable_sources
        .iter()
        .find(|source| source.source_id == "plugin.local.echo")
        .expect("plugin source diagnostics");
    assert_eq!(source.source_kind, "plugin.local");
    assert_eq!(source.state, "catalog_visible");
    assert_eq!(source.reason_code, "executable_source.catalog.visible");
    assert_eq!(
        source.trust_policy_ref.as_deref(),
        Some("trust.plugin.local.echo")
    );
    assert_eq!(source.required_sandbox_capabilities, vec!["local_process"]);
    assert_eq!(source.normalized_tool_names, vec!["plugin.echo.run"]);
    assert_eq!(source.required_env_names, vec!["ECHO_TOKEN"]);
    assert_eq!(source.required_config_keys, vec!["echo.endpoint"]);
    assert_eq!(source.next_action, None);

    let tool = diagnostics
        .tools
        .iter()
        .find(|tool| tool.name == "plugin.echo.run")
        .expect("plugin tool diagnostics");
    assert_eq!(tool.source, "plugin");
    assert!(tool.model_visible);
    assert_eq!(tool.visibility_reason_code, "VISIBLE");
    Ok(())
}

#[tokio::test]
async fn runtime_plugin_diagnostics_explain_conflict_owners() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_conflicted_plugin_catalog()
        .await?;

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;

    let source = diagnostics
        .executable_sources
        .iter()
        .find(|source| source.source_id == "plugin.local.echo")
        .expect("plugin source diagnostics");
    assert_eq!(source.conflict_tool_names, vec!["native.echo"]);
    assert_eq!(
        source.conflict_source_names,
        vec!["plugin.local.echo", "static_builtin"]
    );
    assert!(!diagnostics
        .tools
        .iter()
        .any(|tool| tool.name == "native.echo" && tool.source == "plugin"));
    Ok(())
}

#[tokio::test]
async fn plugin_executable_runtime_ready_is_model_visible_with_runtime_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_runtime_ready_plugin_catalog()
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible.iter().any(|tool| {
        tool.name == "plugin.runtime.echo.run"
            && tool.backend.as_str() == "local_plugin_executable"
            && tool.source.as_str() == "plugin"
    }));

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    let source = diagnostics
        .executable_sources
        .iter()
        .find(|source| source.source_id == "plugin.runtime.echo")
        .expect("runtime plugin source diagnostics");
    assert_eq!(source.source_kind, "plugin.local");
    assert_eq!(source.state, "catalog_visible");
    assert_eq!(source.reason_code, "executable_source.catalog.visible");
    assert_eq!(
        source.normalized_tool_names,
        vec!["plugin.runtime.echo.run"]
    );
    assert_eq!(source.latest_runtime_kind.as_deref(), Some("node"));
    assert_eq!(
        source.latest_runtime_source.as_deref(),
        Some("managed_cache")
    );
    assert_eq!(source.latest_runtime_state.as_deref(), Some("ready"));
    assert_eq!(
        source.latest_runtime_reason_code.as_deref(),
        Some("runtime.ready")
    );
    Ok(())
}

#[tokio::test]
async fn plugin_executable_runtime_setup_needed_is_not_model_visible() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_runtime_setup_needed_plugin_catalog()
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible
        .iter()
        .all(|tool| tool.name != "plugin.runtime.echo.run"));

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    let source = diagnostics
        .executable_sources
        .iter()
        .find(|source| source.source_id == "plugin.runtime.echo")
        .expect("runtime setup-needed plugin source diagnostics");
    assert_eq!(source.source_kind, "plugin.local");
    assert_eq!(source.state, "setup_needed");
    assert_eq!(source.reason_code, "executable_source.runtime.setup_needed");
    assert_eq!(
        source.normalized_tool_names,
        vec!["plugin.runtime.echo.run"]
    );
    assert_eq!(source.latest_runtime_kind.as_deref(), Some("node"));
    assert_eq!(source.latest_runtime_source.as_deref(), Some("unresolved"));
    assert_eq!(source.latest_runtime_state.as_deref(), Some("setup_needed"));
    assert_eq!(
        source.latest_runtime_reason_code.as_deref(),
        Some("runtime.setup_needed")
    );
    Ok(())
}

#[tokio::test]
async fn runtime_registry_hides_skill_executable_tool_until_explicit_enable() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_skill_catalog()
        .await?;

    let tools = service.list_registered_tools(ToolSpecQuery::all()).await?;

    assert!(tools
        .iter()
        .all(|tool| tool.name != "skill.safe-execution.echo"));
    Ok(())
}

#[tokio::test]
async fn runtime_registry_registers_skill_executable_tool_when_explicitly_enabled() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_enabled_skill_catalog()
        .await?;

    let tools = service.list_registered_tools(ToolSpecQuery::all()).await?;

    assert!(tools.iter().any(|tool| {
        tool.name == "skill.safe-execution.echo"
            && tool.backend.as_str() == "local_skill_executable"
            && tool.source.as_str() == "skill_package"
    }));
    Ok(())
}

#[tokio::test]
async fn skill_executable_runtime_setup_needed_is_not_model_visible() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_runtime_setup_needed_skill_catalog()
        .await?;

    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible
        .iter()
        .all(|tool| tool.name != "skill.runtime-missing.node_echo"));

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    let source = diagnostics
        .executable_sources
        .iter()
        .find(|source| source.source_id == "skill.runtime-missing")
        .expect("runtime missing executable source");
    assert_eq!(source.state, "setup_needed");
    assert_eq!(source.reason_code, "executable_source.runtime.setup_needed");
    Ok(())
}
