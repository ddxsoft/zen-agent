#[cfg(test)]
use std::time::Instant;
use std::{collections::BTreeMap, sync::Arc};

use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use zen_agent_domain::{
    BackendHealth, BackendKind, BoundedStdioExchange, BoundedStdioReply, ExecutionIdentity,
    ExecutionMode, ProcessOperationKind, SecurityDigest,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ExecutionAuthority, SandboxRuntimePort, ToolExecutionResult,
};

use crate::app::mcp_stdio_admission::{
    promote_granted_stdio_write_tools, retain_stdio_catalog_descriptors,
};
use crate::sandbox_execution::{
    BrokeredOutputApplyRequest, CoordinateExecutionRequest, CoordinatedOneShotResult,
    CoordinatedOutputApplyResult, CoordinatedProcessSession, CoordinatorError,
    CoordinatorErrorCode, CrashSafeExecutionCoordinator, EffectAdmissionGate,
    ProcessSessionDisposition, StartupRecoveryFailure, StartupRecoverySummary,
    REASON_ADMISSION_DENIED,
};
#[cfg(test)]
use crate::sandbox_execution::{BrokeredOutputApprovalContext, PreparedBrokeredOutputApproval};

// M5 freezes and tests typed-authority execution APIs; M6 owns their production
// approval-protocol handoff. Keep the exceptions item-local and production-only:
// `expect` must be removed when M6 callers make an item live.
const REASON_MCP_SESSION_NOT_FOUND: &str = "mcp.stdio_session_not_found";

pub(crate) fn shell_relative_working_directory(
    plan: &zen_agent_domain::SandboxExecutionPlan,
) -> String {
    let root = std::path::Path::new(plan.authorization_root().display_path());
    let cwd = std::path::Path::new(plan.working_directory().display_path());
    let relative = cwd.strip_prefix(root).ok().and_then(|relative| {
        let parts = relative
            .components()
            .filter_map(|component| match component {
                std::path::Component::Normal(part) => Some(part.to_string_lossy()),
                _ => None,
            })
            .collect::<Vec<_>>();
        (!parts.is_empty()).then(|| parts.join("/"))
    });
    relative.unwrap_or_else(|| ".".to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct McpProcessSessionContext {
    pub(crate) server_id: String,
    pub(crate) workspace_id: String,
    pub(crate) application_session_id: String,
}

impl McpProcessSessionContext {
    pub(crate) fn new(
        server_id: impl Into<String>,
        workspace_id: impl Into<String>,
        application_session_id: impl Into<String>,
    ) -> Result<Self, CoordinatorError> {
        let context = Self {
            server_id: server_id.into(),
            workspace_id: workspace_id.into(),
            application_session_id: application_session_id.into(),
        };
        if [
            context.server_id.as_str(),
            context.workspace_id.as_str(),
            context.application_session_id.as_str(),
        ]
        .into_iter()
        .any(|value| {
            value.is_empty()
                || value.len() > 256
                || value.trim() != value
                || value.chars().any(char::is_control)
        }) {
            return Err(admission_denied());
        }
        Ok(context)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct McpProcessSessionBinding {
    context: McpProcessSessionContext,
    execution_id: ExecutionIdentity,
    execution_plan_digest: SecurityDigest,
    authority_identity_digest: SecurityDigest,
    pub(crate) lease_expires_at: time::OffsetDateTime,
    approved_backend: BackendKind,
}

struct McpProcessSessionEntry {
    context: McpProcessSessionContext,
    execution_id: ExecutionIdentity,
    execution_plan_digest: SecurityDigest,
    authority_identity_digest: SecurityDigest,
    lease_expires_at: time::OffsetDateTime,
    approved_backend: BackendKind,
    session: CoordinatedProcessSession,
    closing: bool,
    descriptor_digest: SecurityDigest,
    framing: zen_agent_adapters::McpStdioFraming,
    pending_bytes: Vec<u8>,
    tools: Option<Vec<zen_agent_domain::ToolSpec>>,
    raw_tools: Option<Vec<zen_agent_ports::McpToolDescriptor>>,
}

impl McpProcessSessionEntry {
    fn binding(&self) -> McpProcessSessionBinding {
        McpProcessSessionBinding {
            context: self.context.clone(),
            execution_id: self.execution_id.clone(),
            execution_plan_digest: self.execution_plan_digest.clone(),
            authority_identity_digest: self.authority_identity_digest.clone(),
            lease_expires_at: self.lease_expires_at,
            approved_backend: self.approved_backend,
        }
    }

    fn matches(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
    ) -> bool {
        &self.context == context
            && &binding.context == context
            && self.execution_id == binding.execution_id
            && self.execution_plan_digest == binding.execution_plan_digest
            && self.authority_identity_digest == binding.authority_identity_digest
            && self.lease_expires_at == binding.lease_expires_at
            && self.approved_backend == binding.approved_backend
            && self.approved_backend == BackendKind::Docker
    }
}

pub(crate) struct SandboxProcessBridge {
    shutting_down: std::sync::atomic::AtomicBool,
    coordinator: Arc<CrashSafeExecutionCoordinator>,
    mcp_sessions:
        Arc<Mutex<BTreeMap<McpProcessSessionContext, Arc<Mutex<McpProcessSessionEntry>>>>>,
}

impl SandboxProcessBridge {
    pub(crate) fn document_bridge(
        &self,
        runtime: Arc<dyn SandboxRuntimePort>,
        output: Arc<dyn zen_agent_ports::WorkspaceOutputApplyPort>,
    ) -> Self {
        Self::new(
            self.coordinator.authority.clone(),
            runtime,
            self.coordinator.gate.clone(),
        )
        .with_output_broker(output)
    }
    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        runtime: Arc<dyn SandboxRuntimePort>,
        gate: Arc<EffectAdmissionGate>,
    ) -> Self {
        Self {
            shutting_down: std::sync::atomic::AtomicBool::new(false),
            coordinator: Arc::new(CrashSafeExecutionCoordinator::new(authority, runtime, gate)),
            mcp_sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub(crate) fn with_output_broker(
        mut self,
        output: Arc<dyn zen_agent_ports::WorkspaceOutputApplyPort>,
    ) -> Self {
        self.coordinator = Arc::new(
            Arc::try_unwrap(self.coordinator)
                .ok()
                .expect("bridge not yet shared")
                .with_output_broker(output),
        );
        self
    }

    pub(crate) async fn execute_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        self.coordinator.execute_one_shot(request).await
    }

    // Task 5 wires the typed protocol projection to this Task 4 backend entrypoint.
    #[allow(dead_code)]
    #[cfg(test)]
    pub(crate) async fn prepare_brokered_output_approval(
        &self,
        candidate: zen_agent_domain::BrokeredOutputCandidateEvidence,
        context: BrokeredOutputApprovalContext,
    ) -> Result<PreparedBrokeredOutputApproval, CoordinatorError> {
        self.coordinator
            .prepare_brokered_output_approval(candidate, context)
            .await
    }

    // Task 5 wires the typed protocol projection to this Task 4 backend entrypoint.
    #[allow(dead_code)]
    pub(crate) async fn apply_brokered_output(
        &self,
        request: BrokeredOutputApplyRequest,
    ) -> Result<CoordinatedOutputApplyResult, CoordinatorError> {
        self.coordinator.apply_brokered_output(request).await
    }

    pub(crate) async fn discard_brokered_output_candidate(
        &self,
        candidate: &zen_agent_domain::BrokeredOutputCandidateEvidence,
    ) -> anyhow::Result<()> {
        self.coordinator
            .output
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("sandbox.output_broker_unavailable"))?
            .discard(candidate)
            .await
            .map_err(anyhow::Error::from)
    }

    /// Runs one `OpaqueShell` (native or Docker) or native `ShellReadOnly` one-shot
    /// through the coordinator and returns the typed result so callers can read the
    /// adapter's authoritative `output.interrupted()` and `output.timed_out()`
    /// instead of guessing timeout from the exit code.
    pub(crate) async fn execute_shell_one_shot_raw(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        let operation = request.plan.process().operation;
        let shell_operation_allowed = operation == ProcessOperationKind::OpaqueShell
            || (operation == ProcessOperationKind::ShellReadOnly
                && matches!(
                    request.plan.backend(),
                    BackendKind::LinuxNative | BackendKind::WindowsNative
                ));
        if !shell_operation_allowed || request.plan.process().mode != ExecutionMode::OneShot {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            ));
        }
        self.coordinator.execute_one_shot(request).await
    }

    /// Legacy non-streaming wrapper kept only for bridge tests; production
    /// callers go through the typed raw entrypoint and the owned
    /// [`ShellRunExecution`] in the continuation dispatcher.
    #[cfg(test)]
    pub(crate) async fn execute_shell_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<ToolExecutionResult, CoordinatorError> {
        let backend = request.plan.backend();
        let is_docker = backend == BackendKind::Docker;
        let cwd_relative = shell_relative_working_directory(&request.plan);
        let sandbox_working_directory = if is_docker {
            if cwd_relative == "." {
                "/workspace".to_owned()
            } else {
                format!("/workspace/{cwd_relative}")
            }
        } else {
            request.plan.working_directory().display_path().to_owned()
        };
        let timeout_secs = request.plan.resources().wall_clock_ms().div_ceil(1_000);
        let started_at = Instant::now();
        let coordinated = self.execute_shell_one_shot_raw(request).await?;
        let output = coordinated.output;

        Ok(ToolExecutionResult::succeeded(
            serde_json::json!({
                "exit_code": output.exit_code(),
                "stdout": String::from_utf8_lossy(output.stdout()),
                "stderr": String::from_utf8_lossy(output.stderr()),
                "stdout_truncated": output.truncated(),
                "stderr_truncated": output.truncated(),
                "redacted_env_count": 0,
                "timed_out": output.timed_out(),
                "interrupted": output.interrupted(),
                "timeout_secs": timeout_secs,
                "elapsed_ms": started_at.elapsed().as_millis() as u64,
                "kill_status": "not_needed",
                "shell_host": backend.as_str(),
                "shell_classification": if is_docker { "sandboxed_opaque" } else { "local_supervised_native" },
                "shell_reason_code": if is_docker { "sandbox.opaque_shell" } else { "sandbox.local_supervised_native" },
                "sandbox_working_directory": sandbox_working_directory,
                "cwd_relative": cwd_relative,
                "workspace_view": if is_docker { "isolated_snapshot" } else { "local_workspace" },
                "host_absolute_paths_available": !is_docker,
                "workspace_path_hint": if is_docker {
                    "Use relative paths under /workspace. Large workspaces contain only the explicitly declared workspace_files; host absolute paths are not mounted."
                } else {
                    "Commands execute locally under the current host user inside the authorized workspace directory with scrubbed environment, process-group/job containment, and wall-clock limits (without container filesystem or network namespace isolation)."
                },
            })
            .to_string(),
        ))
    }

    pub(crate) async fn execute_extension_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        if request.plan.backend() != zen_agent_domain::BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::OneShot
            || !matches!(
                request.plan.process().operation,
                ProcessOperationKind::LocalSkillExecutable
                    | ProcessOperationKind::LocalPluginExecutable
            )
        {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            ));
        }

        self.coordinator.execute_one_shot(request).await
    }

    pub(crate) async fn execute_constrained_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        if request.plan.backend() != BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::OneShot
            || request.plan.process().operation != ProcessOperationKind::ConstrainedSnapshotTest
        {
            return Err(admission_denied());
        }
        self.coordinator.execute_one_shot(request).await
    }

    pub(crate) async fn execute_program_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        if !matches!(
            request.plan.backend(),
            BackendKind::LinuxNative | BackendKind::WindowsNative
        ) || request.plan.process().mode != ExecutionMode::OneShot
            || request.plan.process().operation != ProcessOperationKind::FixedProgram
        {
            return Err(admission_denied());
        }
        self.coordinator.execute_one_shot(request).await
    }

    #[cfg(test)]
    pub(crate) async fn execute_readonly_git_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        if request.plan.backend() != BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::OneShot
            || request.plan.process().operation != ProcessOperationKind::ReadonlyGitQuery
        {
            return Err(admission_denied());
        }
        self.coordinator.execute_one_shot(request).await
    }

    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) async fn start_process_session(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedProcessSession, CoordinatorError> {
        self.coordinator.start_process_session(request).await
    }

    pub(crate) async fn start_mcp_stdio_session(
        &self,
        context: McpProcessSessionContext,
        request: CoordinateExecutionRequest,
    ) -> Result<McpProcessSessionBinding, CoordinatorError> {
        if self
            .shutting_down
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(admission_denied());
        }
        if request.plan.backend() != BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::ProcessSession
            || request.plan.process().operation != ProcessOperationKind::McpStdioServer
            || request.plan.workspace_id() != context.workspace_id
            || request.plan.session_id() != context.application_session_id
            || request.plan.tool_name() != format!("mcp.{}.__connect", context.server_id)
        {
            return Err(admission_denied());
        }
        let proposed = McpProcessSessionBinding {
            context: context.clone(),
            execution_id: request.plan.execution_id().clone(),
            execution_plan_digest: request.plan.execution_plan_digest().clone(),
            authority_identity_digest: authority_identity_digest(&request.authority),
            lease_expires_at: time::OffsetDateTime::UNIX_EPOCH,
            approved_backend: request.plan.backend(),
        };
        let mut sessions = self.mcp_sessions.lock().await;
        if let Some(existing) = sessions.get(&context) {
            let existing = existing.lock().await;
            if existing.closing {
                return Err(admission_denied());
            }
            let existing_binding = existing.binding();
            if existing.execution_id == proposed.execution_id
                && existing.execution_plan_digest == proposed.execution_plan_digest
                && existing.authority_identity_digest == proposed.authority_identity_digest
            {
                return Ok(existing_binding);
            }
            return Err(admission_denied());
        }

        let descriptor_digest = request.plan.tool_descriptor_digest().clone();
        let cancellation = request.cancellation.clone();
        let mut session = self.coordinator.start_process_session(request).await?;
        if self
            .shutting_down
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.coordinator
                .terminate_process_session(&mut session, ProcessSessionDisposition::Aborted)
                .await?;
            return Err(admission_denied());
        }
        let entry = McpProcessSessionEntry {
            context: context.clone(),
            execution_id: session.execution_id().clone(),
            execution_plan_digest: proposed.execution_plan_digest,
            authority_identity_digest: proposed.authority_identity_digest,
            lease_expires_at: session.expires_at(),
            approved_backend: BackendKind::Docker,
            session,
            closing: false,
            descriptor_digest,
            framing: zen_agent_adapters::McpStdioFraming::new(),
            pending_bytes: Vec::new(),
            tools: None,
            raw_tools: None,
        };
        let binding = entry.binding();
        let deadline = binding.lease_expires_at;
        let context_key = context.clone();
        let registered = Arc::new(Mutex::new(entry));
        let watched = Arc::downgrade(&registered);
        sessions.insert(context, registered);
        let entries = Arc::downgrade(&self.mcp_sessions);
        let coordinator = self.coordinator.clone();
        tokio::spawn(async move {
            let wait = (deadline - time::OffsetDateTime::now_utc())
                .try_into()
                .unwrap_or(std::time::Duration::ZERO);
            tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = cancellation.cancelled() => {} }
            if let Some(entries) = entries.upgrade() {
                let mut sessions = entries.lock().await;
                let entry = watched.upgrade().filter(|entry| {
                    sessions
                        .get(&context_key)
                        .is_some_and(|current| Arc::ptr_eq(current, entry))
                });
                if entry.is_some() {
                    sessions.remove(&context_key);
                }
                drop(sessions);
                if let Some(entry) = entry {
                    let mut entry = entry.lock().await;
                    entry.closing = true;
                    let _ = coordinator
                        .terminate_process_session(
                            &mut entry.session,
                            ProcessSessionDisposition::Aborted,
                        )
                        .await;
                }
            }
        });
        Ok(binding)
    }

    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) async fn exchange_mcp_stdio_session(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, CoordinatorError> {
        if &binding.context != context {
            return Err(admission_denied());
        }
        let entry = self
            .mcp_sessions
            .lock()
            .await
            .get(context)
            .cloned()
            .ok_or_else(session_not_found)?;
        let entry = entry.lock().await;
        if entry.closing || !entry.matches(context, binding) {
            return Err(admission_denied());
        }
        self.coordinator
            .exchange_process_session(&entry.session, request)
            .await
    }

    pub(crate) async fn close_mcp_stdio_session(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
        disposition: ProcessSessionDisposition,
    ) -> Result<(), CoordinatorError> {
        if &binding.context != context {
            return Err(admission_denied());
        }
        let Some(entry) = self.mcp_sessions.lock().await.get(context).cloned() else {
            return Ok(());
        };
        let mut entry_guard = entry.lock().await;
        if !entry_guard.matches(context, binding) {
            return Err(admission_denied());
        }
        if entry_guard.closing {
            return Ok(());
        }
        entry_guard.closing = true;
        let result = self
            .coordinator
            .terminate_process_session(&mut entry_guard.session, disposition)
            .await;
        drop(entry_guard);
        let mut sessions = self.mcp_sessions.lock().await;
        if sessions
            .get(context)
            .is_some_and(|registered| Arc::ptr_eq(registered, &entry))
        {
            sessions.remove(context);
        }
        result.map(|_| ())
    }

    async fn stdio_rpc(
        &self,
        entry: &mut McpProcessSessionEntry,
        method: &str,
        params: serde_json::Value,
        prefix: Vec<u8>,
        timeout_secs: u64,
        max_bytes: u64,
    ) -> anyhow::Result<serde_json::Value> {
        let framed = entry.framing.request(method, params)?;
        let mut payload = prefix;
        payload.extend_from_slice(framed.payload());
        let operation = async {
            let mut collected = std::mem::take(&mut entry.pending_bytes);
            loop {
                let exchange = BoundedStdioExchange::new(
                    std::mem::take(&mut payload),
                    timeout_secs.max(1) * 1000,
                    max_bytes.min(128 * 1024),
                )?;
                let reply = self
                    .coordinator
                    .exchange_process_session(&entry.session, exchange)
                    .await?;
                anyhow::ensure!(
                    !reply.truncated()
                        && collected.len().saturating_add(reply.payload().len())
                            <= max_bytes.min(128 * 1024) as usize,
                    "mcp.operator.transport.response_too_large"
                );
                collected.extend_from_slice(reply.payload());
                let has_response = collected
                    .split_inclusive(|byte| *byte == b'\n')
                    .filter(|line| line.ends_with(b"\n"))
                    .any(|line| {
                        serde_json::from_slice::<serde_json::Value>(line)
                            .is_ok_and(|value| value.get("id").is_some())
                    });
                if has_response {
                    let end = collected
                        .iter()
                        .rposition(|byte| *byte == b'\n')
                        .expect("response was observed in a complete line")
                        + 1;
                    entry.pending_bytes = collected.split_off(end);
                    return entry.framing.decode_reply(&framed, &collected);
                }
                anyhow::ensure!(
                    collected.len() < max_bytes.min(128 * 1024) as usize,
                    "mcp.operator.transport.response_too_large"
                );
            }
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(timeout_secs.max(1)),
            operation,
        )
        .await
        .map_err(|_| anyhow::anyhow!("mcp.operator.transport.request_timeout"))?
    }

    pub(crate) async fn initialize_mcp_stdio_session(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
        config: &crate::mcp::operator::McpOperatorConfigInput,
        active_grants: &[zen_agent_domain::McpToolGrant],
    ) -> anyhow::Result<Vec<String>> {
        let entry = self
            .mcp_sessions
            .lock()
            .await
            .get(context)
            .cloned()
            .ok_or_else(session_not_found)?;
        let result = async {
            let mut entry = entry.lock().await;
            anyhow::ensure!(
                entry.matches(context, binding) && !entry.closing,
                "mcp.stdio.binding_mismatch"
            );
            let result = self
                .stdio_rpc(
                    &mut entry,
                    "initialize",
                    zen_agent_adapters::mcp_initialize_params("2024-11-05"),
                    vec![],
                    config.request_timeout_secs,
                    config.max_response_bytes,
                )
                .await?;
            let capabilities = zen_agent_adapters::negotiate_mcp_initialize(&result)?;
            let initialized = entry.framing.initialized_notification()?;
            self.stdio_rpc(
                &mut entry,
                "ping",
                serde_json::json!({}),
                initialized,
                config.request_timeout_secs,
                config.max_response_bytes,
            )
            .await?;
            let mut descriptors = Vec::new();
            if capabilities.tools {
                let mut budget = zen_agent_adapters::CatalogPageBudget::default();
                let mut cursor = None;
                loop {
                    let params = cursor.as_ref().map_or_else(
                        || serde_json::json!({}),
                        |cursor| serde_json::json!({"cursor":cursor}),
                    );
                    let result = self
                        .stdio_rpc(
                            &mut entry,
                            "tools/list",
                            params,
                            vec![],
                            config.request_timeout_secs,
                            config.max_response_bytes,
                        )
                        .await?;
                    let page =
                        zen_agent_adapters::map_mcp_tools_list_result_for_test(result.clone())?;
                    cursor = budget.observe(&result, page.len())?;
                    descriptors.extend(page);
                    if cursor.is_none() {
                        break;
                    }
                }
            }
            let raw_tools = descriptors.clone();
            let conflicts = retain_stdio_catalog_descriptors(
                config,
                &mut descriptors,
                active_grants,
                time::OffsetDateTime::now_utc(),
                &crate::mcp::operator::digest_mcp_config(config),
                config.mutation_scope.as_deref().unwrap_or(""),
            );
            let catalog =
                zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
                    server_id: context.server_id.clone(),
                    display_name: config.display_name.clone(),
                    transport: "stdio".into(),
                    enabled: true,
                    connection_state: "ready".into(),
                    trust_state: Some("trusted".into()),
                    credential_refs: vec![],
                    tools: descriptors,
                    resources: vec![],
                })?;
            let mut tools = catalog.source.tools;
            let expected_config_digest = crate::mcp::operator::digest_mcp_config(config);
            let expected_scope = config.mutation_scope.as_deref().unwrap_or("");
            let now = time::OffsetDateTime::now_utc();
            for tool in &mut tools {
                tool.backend = zen_agent_domain::ToolBackend::McpStdio;
                let grant_cap = active_grants
                    .iter()
                    .find(|grant| {
                        grant.risk_class() == zen_agent_domain::McpToolRiskClass::WriteWorkspace
                            && grant.normalized_tool_name() == tool.name
                            && grant.is_active_for(now, &expected_config_digest, expected_scope)
                    })
                    .and_then(|grant| grant.max_output_bytes())
                    .map(|bytes| bytes as u64);
                tool.max_result_bytes = Some(stdio_result_limit(
                    tool.max_result_bytes,
                    config.max_response_bytes,
                    grant_cap,
                ));
            }
            promote_granted_stdio_write_tools(&mut tools);
            entry.tools = Some(tools);
            entry.raw_tools = Some(raw_tools);
            Ok(conflicts)
        }
        .await;
        if result.is_err() {
            self.close_mcp_stdio_session(context, binding, ProcessSessionDisposition::Failed)
                .await?;
        }
        result
    }

    pub(crate) async fn mcp_stdio_raw_catalog(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
    ) -> anyhow::Result<Option<Vec<zen_agent_ports::McpToolDescriptor>>> {
        let entry = self
            .mcp_sessions
            .lock()
            .await
            .get(context)
            .cloned()
            .ok_or_else(session_not_found)?;
        let entry = entry.lock().await;
        anyhow::ensure!(
            entry.matches(context, binding) && !entry.closing,
            "mcp.stdio.binding_mismatch"
        );
        Ok(entry.raw_tools.clone())
    }

    pub(crate) async fn ready_mcp_stdio_tools(
        &self,
        context: &McpProcessSessionContext,
        digest: &SecurityDigest,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        let Some(entry) = self.mcp_sessions.lock().await.get(context).cloned() else {
            return Ok(vec![]);
        };
        let entry = entry.lock().await;
        let binding = entry.binding();
        let valid = !entry.closing
            && entry.descriptor_digest == *digest
            && entry.lease_expires_at > time::OffsetDateTime::now_utc()
            && self
                .coordinator
                .validate_process_session(&entry.session)
                .await
                .is_ok();
        let tools = if valid {
            entry.tools.clone().unwrap_or_default()
        } else {
            vec![]
        };
        drop(entry);
        if !valid {
            self.close_mcp_stdio_session(context, &binding, ProcessSessionDisposition::Aborted)
                .await?;
        }
        Ok(tools)
    }

    pub(crate) async fn invoke_mcp_stdio_tool(
        &self,
        context: &McpProcessSessionContext,
        digest: &SecurityDigest,
        raw_name: &str,
        input_json: &str,
        config: &crate::mcp::operator::McpOperatorConfigInput,
    ) -> anyhow::Result<ToolExecutionResult> {
        let tools = self.ready_mcp_stdio_tools(context, digest).await?;
        let tool = tools
            .iter()
            .find(|tool| tool.name == format!("mcp.{}.{}", context.server_id, raw_name))
            .ok_or_else(|| anyhow::anyhow!("mcp.stdio.session_context_required"))?;
        let max_result_bytes = tool
            .max_result_bytes
            .unwrap_or(config.max_response_bytes as usize)
            .min(config.max_response_bytes as usize) as u64;
        let entry = self
            .mcp_sessions
            .lock()
            .await
            .get(context)
            .cloned()
            .ok_or_else(session_not_found)?;
        let mut entry = entry.lock().await;
        let binding = entry.binding();
        let arguments: serde_json::Value = serde_json::from_str(input_json)?;
        anyhow::ensure!(arguments.is_object(), "mcp.tool.input_invalid");
        let result = self
            .stdio_rpc(
                &mut entry,
                "tools/call",
                serde_json::json!({"name":raw_name,"arguments":arguments}),
                vec![],
                config.tool_execution_timeout_secs,
                max_result_bytes,
            )
            .await;
        drop(entry);
        match result {
            Ok(result) => {
                let output = zen_agent_adapters::map_mcp_tool_call_result_for_test(
                    result,
                    &zen_agent_ports::McpInvokeToolRequest {
                        server_id: context.server_id.clone(),
                        raw_tool_name: raw_name.into(),
                        input_json: input_json.into(),
                        max_result_bytes: max_result_bytes as usize,
                    },
                )?;
                let redacted_output = zen_agent_domain::redact_credential_text(&output.output_json);
                let result_value =
                    serde_json::from_str::<serde_json::Value>(&redacted_output)
                        .unwrap_or(serde_json::Value::String(redacted_output));
                let final_json = serde_json::json!({
                    "contract_kind": "mcp_tool_execution_result",
                    "transport": "stdio",
                    "server_id": context.server_id,
                    "raw_tool_name": raw_name,
                    "content_trust": "untrusted_external_tool_output",
                    "result": result_value,
                })
                .to_string();
                let (final_json, _, _, _) =
                    zen_agent_adapters::bound_mcp_json_output(final_json, max_result_bytes as usize)?;
                if output.is_error {
                    Ok(ToolExecutionResult::failed_with_evidence(
                        "mcp.tool.remote_error",
                        final_json,
                    ))
                } else {
                    Ok(ToolExecutionResult::succeeded(final_json))
                }
            }
            Err(error) => {
                self.close_mcp_stdio_session(context, &binding, ProcessSessionDisposition::Failed)
                    .await?;
                Err(error)
            }
        }
    }

    pub(crate) async fn close_application_mcp_sessions(
        &self,
        application_session_id: &str,
    ) -> anyhow::Result<()> {
        let entries = self
            .mcp_sessions
            .lock()
            .await
            .iter()
            .filter(|(context, _)| context.application_session_id == application_session_id)
            .map(|(context, entry)| (context.clone(), entry.clone()))
            .collect::<Vec<_>>();
        for (context, entry) in entries {
            let binding = entry.lock().await.binding();
            self.close_mcp_stdio_session(&context, &binding, ProcessSessionDisposition::Aborted)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn close_mcp_server(
        &self,
        context: &McpProcessSessionContext,
    ) -> anyhow::Result<()> {
        let entry = self.mcp_sessions.lock().await.get(context).cloned();
        if let Some(entry) = entry {
            let binding = entry.lock().await.binding();
            self.close_mcp_stdio_session(context, &binding, ProcessSessionDisposition::Succeeded)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn retain_application_mcp_servers(
        &self,
        session_id: &str,
        allowed: &[String],
    ) -> anyhow::Result<()> {
        let contexts = self
            .mcp_sessions
            .lock()
            .await
            .keys()
            .filter(|context| {
                context.application_session_id == session_id
                    && !allowed.contains(&context.server_id)
            })
            .cloned()
            .collect::<Vec<_>>();
        for context in contexts {
            let entry = self.mcp_sessions.lock().await.get(&context).cloned();
            if let Some(entry) = entry {
                let binding = entry.lock().await.binding();
                self.close_mcp_stdio_session(
                    &context,
                    &binding,
                    ProcessSessionDisposition::Aborted,
                )
                .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn shutdown_mcp_sessions(&self) -> anyhow::Result<()> {
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::Release);
        let contexts = self
            .mcp_sessions
            .lock()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for context in contexts {
            self.close_mcp_server(&context).await?;
        }
        Ok(())
    }

    pub(crate) async fn recover_startup(
        &self,
        limit: usize,
    ) -> Result<StartupRecoverySummary, StartupRecoveryFailure> {
        self.coordinator.recover_startup(limit).await
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.coordinator.gate.effects_admitted()
    }

    pub(crate) async fn backend_health(&self) -> BackendHealth {
        self.coordinator.runtime.health().await
    }
}

fn authority_identity_digest(authority: &ExecutionAuthority) -> SecurityDigest {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/mcp-process-session-authority/v1\0");
    match authority {
        ExecutionAuthority::Once { request_id } => {
            hasher.update(b"once\0");
            hasher.update(request_id.to_string().as_bytes());
        }
        ExecutionAuthority::Reusable {
            request_id,
            grant_id,
        } => {
            hasher.update(b"reusable\0");
            hasher.update(request_id.to_string().as_bytes());
            hasher.update(b"\0");
            hasher.update(grant_id.to_string().as_bytes());
        }
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
        .expect("SHA-256 always produces a valid security digest")
}

pub(super) fn stdio_result_limit(catalog: Option<usize>, server: u64, grant: Option<u64>) -> usize {
    let limit = server.min(grant.unwrap_or(u64::MAX));
    catalog.unwrap_or(usize::MAX).min(usize::try_from(limit).unwrap_or(usize::MAX))
}

fn admission_denied() -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::AdmissionDenied,
        REASON_ADMISSION_DENIED,
    )
}

fn session_not_found() -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::StateConflict,
        REASON_MCP_SESSION_NOT_FOUND,
    )
}
