use super::*;
use zen_agent_ports::SessionCommand;

pub(crate) fn is_local_program(tool: &ToolSpec) -> bool {
    matches!(
        tool.backend,
        ToolBackend::LocalPluginExecutable
            | ToolBackend::LocalSkillExecutable
            | ToolBackend::McpStdio
    ) || tool.name.starts_with("native.fs.")
        || tool.name.starts_with("native.git.")
        || tool.name == "native.shell.run"
}

impl ToolService {
    pub(crate) async fn session_program_binding(
        &self,
        session: &zen_agent_domain::SessionRecord,
        tool: &ToolSpec,
    ) -> Result<String> {
        let identity = self
            .session_workspace
            .as_ref()
            .ok_or_else(|| anyhow!("session.container_unavailable"))?
            .session_execution_identity()?;
        let mcp = if tool.backend == ToolBackend::McpStdio {
            let (server, _) =
                super::super::admission_gate::parse_normalized_mcp_tool_name(&tool.name)?;
            let (config, trust) = self.stdio_config(&session.workspace_id, &server).await?;
            format!(
                "{}:{}",
                crate::mcp::operator::digest_mcp_config(&config),
                trust
            )
        } else {
            String::new()
        };
        let family = zen_agent_domain::session_program_family(&tool.name);
        // Dynamic stdio tool discovery must not change the server/config family.
        let descriptor = if tool.backend == ToolBackend::McpStdio {
            serde_json::to_value((&family, &tool.backend))?
        } else if matches!(
            tool.backend,
            ToolBackend::LocalPluginExecutable | ToolBackend::LocalSkillExecutable
        ) {
            let (_, sources, lifecycle) = self
                .deps
                .diagnostics_evidence
                .inspect_tool_diagnostics_evidence(
                    crate::mcp::diagnostics::McpRuntimeDiagnosticsInput::default(),
                )
                .await?;
            let source = sources
                .iter()
                .find(|source| {
                    source
                        .tools
                        .iter()
                        .any(|manifest| manifest.normalized_tool_name == tool.name)
                })
                .ok_or_else(|| anyhow!("session.program_descriptor_unavailable"))?;
            let manifest = source
                .tools
                .iter()
                .find(|manifest| manifest.normalized_tool_name == tool.name)
                .ok_or_else(|| anyhow!("session.program_descriptor_unavailable"))?;
            let evidence = lifecycle
                .iter()
                .filter(|entry| entry.tool_names.contains(&tool.name))
                .max_by(|a, b| a.recorded_at.cmp(&b.recorded_at));
            serde_json::to_value((
                tool,
                &source.source_id,
                &source.source_version,
                &source.trust_policy_ref,
                source.enabled,
                &source.state,
                manifest,
                evidence,
            ))?
        } else {
            serde_json::to_value(tool)?
        };
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                "session-program-v1", session.owner_id, &session.workspace_id,
                &session.session_id, &session.authorization_root, &session.working_directory,
                self.deps.policy.policy_revision(), identity, family, descriptor, mcp,
                // Fixed M2 contract, including the worker protocol limits. Any
                // change to these controls invalidates existing authority.
                "docker;uid=65532;gid=65532;root=ro;mount=/workspace:rw;network=none;ipc=none;cpu=2;memory=4GiB;pids=256;tmp=512MiB;caps=none;no-new-privileges;worker-timeout=60;output=1MiB",
            ))?)
        ))
    }

    pub(super) async fn execute_session_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool: &ToolSpec,
        input_json: &str,
        profile: &zen_agent_domain::SandboxProfile,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<ToolExecutionResult> {
        let workspace = self
            .session_workspace
            .as_ref()
            .ok_or_else(|| anyhow!("session.container_unavailable"))?;
        let actor = turn
            .and_then(TurnExecutionContext::actor)
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        let input: serde_json::Value = serde_json::from_str(input_json)?;
        let input_json = if let Some(binding) = input.get("__zen_session_binding") {
            anyhow::ensure!(
                binding.as_str()
                    == Some(self.session_program_binding(session, tool).await?.as_str()),
                "approval.session_binding_changed"
            );
            input
                .get("arguments")
                .ok_or_else(|| anyhow!("approval.session_binding_invalid"))?
                .to_string()
        } else {
            anyhow::ensure!(
                !(matches!(
                    tool.backend,
                    ToolBackend::LocalSkillExecutable | ToolBackend::LocalPluginExecutable
                ) || tool.name == "native.shell.run"
                    || tool.name.ends_with(".__connect")),
                "approval.session_binding_required"
            );
            input_json.to_owned()
        };
        let request = ToolExecutionRequest {
            tool_name: tool.name.clone(),
            input_json,
            backend: Some(tool.backend.clone()),
            context: ToolExecutionContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: PathBuf::from("/workspace"),
                working_directory: PathBuf::from(
                    if tool.name.starts_with("native.git.")
                        && session.repository_binding_id.is_some()
                    {
                        "/workspace/repo"
                    } else {
                        "/workspace"
                    },
                ),
                sandbox_profile: profile.clone(),
            },
        };
        if tool.backend == ToolBackend::McpStdio {
            let cancel = turn
                .map(TurnExecutionContext::cancellation_token)
                .unwrap_or_default();
            let result = tokio::select! {result=self.execute_session_mcp(session,tool,&request.input_json,turn)=>result,_=cancel.cancelled()=>Err(anyhow!("turn.cancelled"))};
            if result.is_err() {
                self.session_mcp
                    .lock()
                    .await
                    .retain(|(sid, _), _| *sid != session.session_id.0);
                workspace
                    .stop_session_container(actor, &session.session_id)
                    .await?;
            }
            return result;
        }
        // The executable belongs to the immutable image, never to the writable mount.
        let command = SessionCommand {
            argv: vec!["/opt/zen-agent/session-worker".into()],
            cwd: "/workspace".into(),
            stdin: serde_json::to_vec(&request)?,
            timeout_secs: 60,
            max_output_bytes: 1024 * 1024,
        };
        let cancel = turn
            .map(TurnExecutionContext::cancellation_token)
            .unwrap_or_default();
        let output = workspace
            .execute_session_command(actor, &session.session_id, command, cancel)
            .await?;
        if output.exit_code != 0 {
            workspace
                .stop_session_container(actor, &session.session_id)
                .await?;
            return Err(anyhow!("session.worker_unavailable"));
        }
        match serde_json::from_slice(&output.stdout) {
            Ok(result) => Ok(result),
            Err(_) => {
                workspace
                    .stop_session_container(actor, &session.session_id)
                    .await?;
                Err(anyhow!("session.worker_invalid_output"))
            }
        }
    }
}
