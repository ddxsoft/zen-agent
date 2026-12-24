use super::*;
use crate::app::mcp_stdio_admission::{
    promote_granted_stdio_write_tools, retain_stdio_catalog_descriptors,
};
use crate::mcp::operator::McpOperatorConfigInput;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{McpCatalogInput, McpStdioFraming};
use zen_agent_domain::{ActorContext, SessionRecord};
use zen_agent_ports::{SessionCommand, SessionProcessPort};

pub(crate) type SessionMcpPool = BTreeMap<(Uuid, String), Arc<Mutex<Entry>>>;
const SESSION_MCP_IDLE_TTL: Duration = Duration::from_secs(600);
const SESSION_MCP_REAP_INTERVAL: Duration = Duration::from_secs(60);

pub(crate) struct Entry {
    binding: String,
    expires: Instant,
    last_used: Instant,
    process: Box<dyn SessionProcessPort>,
    framing: McpStdioFraming,
    pending: Vec<u8>,
    tools: Vec<ToolSpec>,
}

pub(crate) fn spawn_periodic_eviction(pool: &Arc<Mutex<SessionMcpPool>>) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let weak = Arc::downgrade(pool);
    handle.spawn(async move {
        let mut ticker = tokio::time::interval(SESSION_MCP_REAP_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Some(pool) = weak.upgrade() else {
                break;
            };
            let _ = evict_stale_entries(&pool).await;
        }
    });
}

async fn evict_stale_entries(pool: &Arc<Mutex<SessionMcpPool>>) -> usize {
    let now = Instant::now();
    let evicted: Vec<Arc<Mutex<Entry>>> = {
        let mut guard = pool.lock().await;
        let stale_keys: Vec<(Uuid, String)> = guard
            .iter()
            .filter_map(|(key, entry)| {
                let locked = entry.try_lock().ok()?;
                if locked.expires <= now
                    || now.saturating_duration_since(locked.last_used) >= SESSION_MCP_IDLE_TTL
                {
                    Some(key.clone())
                } else {
                    None
                }
            })
            .collect();
        stale_keys
            .into_iter()
            .filter_map(|key| guard.remove(&key))
            .collect()
    };
    let count = evicted.len();
    // Dropping evicted entries closes attached stdio pipes so the bridge reaps child trees.
    drop(evicted);
    count
}

impl ToolService {
    fn mcp_image_binding(&self, config: &McpOperatorConfigInput, trust: &str) -> Result<String> {
        Ok(format!(
            "{}:{}:{}",
            self.session_workspace
                .as_ref()
                .ok_or_else(|| anyhow!("session.container_unavailable"))?
                .session_execution_identity()?,
            crate::mcp::operator::digest_mcp_config(config),
            trust
        ))
    }

    pub(crate) async fn ready_session_mcp_tools(
        &self,
        session: &SessionRecord,
        config: &McpOperatorConfigInput,
        trust: &str,
    ) -> Result<Vec<ToolSpec>> {
        let key = (session.session_id.0, config.server_id.clone());
        let entry = self.session_mcp.lock().await.get(&key).cloned();
        if let Some(entry) = entry {
            let entry = entry.lock().await;
            if entry.binding == self.mcp_image_binding(config, trust)?
                && entry.expires > Instant::now()
            {
                return Ok(entry.tools.clone());
            }
            drop(entry);
            // Dropping the attached client closes stdin; the existing bridge reaps its child tree.
            self.session_mcp.lock().await.remove(&key);
        }
        Ok(Vec::new())
    }

    async fn session_stdio_rpc(
        &self,
        session: &SessionRecord,
        actor: &ActorContext,
        entry: &mut Entry,
        method: &str,
        params: serde_json::Value,
        prefix: Vec<u8>,
        config: &McpOperatorConfigInput,
        cancel: CancellationToken,
    ) -> Result<serde_json::Value> {
        let framed = entry.framing.request(method, params)?;
        let mut payload = prefix;
        payload.extend_from_slice(framed.payload());
        let limit = (config.max_response_bytes as usize).min(128 * 1024);
        let timeout = config.tool_execution_timeout_secs.clamp(1, 60);
        let workspace = self.session_workspace.as_ref().unwrap();
        let operation = async {
            let mut collected = std::mem::take(&mut entry.pending);
            loop {
                ensure_mcp(entry.expires > Instant::now(), "mcp.stdio.expired")?;
                let bytes = workspace
                    .session_process_exchange(
                        actor,
                        &session.session_id,
                        entry.process.as_mut(),
                        Some(std::mem::take(&mut payload)),
                        timeout,
                        limit,
                        cancel.clone(),
                    )
                    .await?;
                ensure_mcp(
                    collected.len().saturating_add(bytes.len()) <= limit,
                    "mcp.operator.transport.response_too_large",
                )?;
                collected.extend(bytes);
                let has_response = collected
                    .split_inclusive(|b| *b == b'\n')
                    .filter(|line| line.ends_with(b"\n"))
                    .any(|line| {
                        serde_json::from_slice::<serde_json::Value>(line)
                            .is_ok_and(|v| v.get("id").is_some())
                    });
                if has_response {
                    let end = collected.iter().rposition(|b| *b == b'\n').unwrap() + 1;
                    entry.pending = collected.split_off(end);
                    return entry.framing.decode_reply(&framed, &collected);
                }
                ensure_mcp(
                    collected.len() < limit,
                    "mcp.operator.transport.response_too_large",
                )?;
            }
        };
        tokio::time::timeout(Duration::from_secs(timeout + 5), operation)
            .await
            .map_err(|_| anyhow!("mcp.operator.transport.request_timeout"))?
    }

    pub(super) async fn execute_session_mcp(
        &self,
        session: &SessionRecord,
        tool: &ToolSpec,
        input: &str,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<ToolExecutionResult> {
        let actor = turn
            .and_then(TurnExecutionContext::actor)
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        let cancel = turn
            .map(TurnExecutionContext::cancellation_token)
            .unwrap_or_default();
        let (server, name) =
            super::super::admission_gate::parse_normalized_mcp_tool_name(&tool.name)?;
        let (config, trust) = self.stdio_config(&session.workspace_id, &server).await?;
        ensure_mcp(
            config.enabled
                && config.transport == "stdio"
                && config.read_only
                && config.credential_env_keys.is_empty()
                && config.env_keys.is_empty()
                && config.credential_ref.is_none(),
            "mcp.stdio.config_invalid",
        )?;
        let key = (session.session_id.0, server.clone());
        let workspace = self.session_workspace.as_ref().unwrap();
        if name == "__disconnect" {
            if let Some(entry) = self.session_mcp.lock().await.remove(&key) {
                let mut entry = entry.lock().await;
                workspace
                    .session_process_exchange(
                        actor,
                        &session.session_id,
                        entry.process.as_mut(),
                        None,
                        5,
                        128 * 1024,
                        cancel,
                    )
                    .await?;
            }
            return Ok(ToolExecutionResult::succeeded("{\"state\":\"closed\"}"));
        }
        if name == "__connect" {
            ensure_mcp(
                serde_json::from_str::<serde_json::Value>(input)? == serde_json::json!({}),
                "mcp.stdio.connect_input_invalid",
            )?;
            if let Some(entry) = self.session_mcp.lock().await.remove(&key) {
                let mut entry = entry.lock().await;
                workspace
                    .session_process_exchange(
                        actor,
                        &session.session_id,
                        entry.process.as_mut(),
                        None,
                        5,
                        128 * 1024,
                        cancel.clone(),
                    )
                    .await?;
            }
            let command = config
                .command
                .as_deref()
                .ok_or_else(|| anyhow!("session.dependency_unavailable"))?;
            let root = PathBuf::from("/opt/zen-agent/mcp").join(&server);
            let executable = if PathBuf::from(command).is_absolute() {
                PathBuf::from(command)
            } else {
                root.join(command)
            };
            ensure_mcp(
                executable.parent() == Some(root.as_path())
                    && !command.contains(['\\', '\0'])
                    && !config.runtime_kind.is_some(),
                "mcp.stdio.image_bundle_required",
            )?;
            let mut argv = vec![executable.to_string_lossy().into_owned()];
            argv.extend(config.args.clone());
            let process = workspace
                .open_session_process(
                    actor,
                    &session.session_id,
                    SessionCommand {
                        argv,
                        cwd: "/workspace".into(),
                        stdin: Vec::new(),
                        timeout_secs: 15,
                        max_output_bytes: (config.max_response_bytes as usize).min(128 * 1024),
                    },
                    cancel.clone(),
                )
                .await?;
            let mut entry = Entry {
                binding: self.mcp_image_binding(&config, &trust)?,
                expires: Instant::now() + Duration::from_secs(1800),
                last_used: Instant::now(),
                process,
                framing: McpStdioFraming::new(),
                pending: Vec::new(),
                tools: Vec::new(),
            };
            let mut raw_catalog_snapshot_tools = Vec::new();
            let initialized = async {
                let result = self
                    .session_stdio_rpc(
                        session,
                        actor,
                        &mut entry,
                        "initialize",
                        zen_agent_adapters::mcp_initialize_params("2024-11-05"),
                        Vec::new(),
                        &config,
                        cancel.clone(),
                    )
                    .await?;
                let capabilities = zen_agent_adapters::negotiate_mcp_initialize(&result)?;
                let prefix = entry.framing.initialized_notification()?;
                self.session_stdio_rpc(
                    session,
                    actor,
                    &mut entry,
                    "ping",
                    serde_json::json!({}),
                    prefix,
                    &config,
                    cancel.clone(),
                )
                .await?;
                let mut descriptors = Vec::new();
                if capabilities.tools {
                    let mut budget = zen_agent_adapters::CatalogPageBudget::default();
                    let mut cursor: Option<String> = None;
                    loop {
                        let params = cursor.as_ref().map_or_else(
                            || serde_json::json!({}),
                            |c| serde_json::json!({"cursor":c}),
                        );
                        let result = self
                            .session_stdio_rpc(
                                session,
                                actor,
                                &mut entry,
                                "tools/list",
                                params,
                                Vec::new(),
                                &config,
                                cancel.clone(),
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
                let pre_retention_descriptors = descriptors.clone();
                let conflicts = retain_stdio_catalog_descriptors(
                    &config,
                    &mut descriptors,
                    &[],
                    time::OffsetDateTime::now_utc(),
                    &crate::mcp::operator::digest_mcp_config(&config),
                    config.mutation_scope.as_deref().unwrap_or(""),
                );
                let mut snapshot_descriptors = descriptors.clone();
                for conflict in conflicts {
                    if let Some(tool) = pre_retention_descriptors
                        .iter()
                        .find(|tool| tool.name == conflict)
                    {
                        snapshot_descriptors.push(tool.clone());
                    }
                }
                raw_catalog_snapshot_tools = snapshot_descriptors;
                let catalog = zen_agent_adapters::normalize_mcp_catalog(McpCatalogInput {
                    server_id: server.clone(),
                    display_name: config.display_name.clone(),
                    transport: "stdio".into(),
                    enabled: true,
                    connection_state: "ready".into(),
                    trust_state: Some("trusted".into()),
                    credential_refs: Vec::new(),
                    tools: descriptors,
                    resources: Vec::new(),
                })?;
                entry.tools = catalog.source.tools;
                for tool in &mut entry.tools {
                    tool.backend = ToolBackend::McpStdio;
                    tool.max_result_bytes = Some(config.max_response_bytes as usize);
                }
                promote_granted_stdio_write_tools(&mut entry.tools);
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = initialized {
                let _ = workspace
                    .stop_session_container(actor, &session.session_id)
                    .await;
                return Err(error);
            }
            let names = entry
                .tools
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>();
            let _ = evict_stale_entries(&self.session_mcp).await;
            {
                let mut pool = self.session_mcp.lock().await;
                ensure_mcp(
                    pool.len() < 80
                        && pool
                            .keys()
                            .filter(|(sid, _)| sid == &session.session_id.0)
                            .count()
                            < 8,
                    "mcp.stdio.capacity",
                )?;
                pool.insert(key, Arc::new(Mutex::new(entry)));
            }
            if let Some(registry) = self.deps.mcp_catalog_registry.as_ref() {
                if let Err(error) = registry
                    .record_approved_stdio_catalog_snapshot(&config, raw_catalog_snapshot_tools)
                    .await
                {
                    tracing::warn!(
                        server_id = %config.server_id,
                        error = %error,
                        "failed to persist approved stdio MCP catalog snapshot"
                    );
                }
            }
            return Ok(ToolExecutionResult::succeeded(
                serde_json::json!({"state":"ready","tools":names}).to_string(),
            ));
        }
        let entry = self
            .session_mcp
            .lock()
            .await
            .get(&key)
            .cloned()
            .ok_or_else(|| anyhow!("mcp.stdio.connection_required"))?;
        let mut entry = entry.lock().await;
        let now = Instant::now();
        ensure_mcp(
            entry.binding == self.mcp_image_binding(&config, &trust)?
                && entry.expires > now
                && now.saturating_duration_since(entry.last_used) < SESSION_MCP_IDLE_TTL
                && entry.tools.iter().any(|t| t.name == tool.name),
            "mcp.stdio.binding_stale",
        )?;
        entry.last_used = now;
        let arguments: serde_json::Value = serde_json::from_str(input)?;
        ensure_mcp(arguments.is_object(), "mcp.tool.input_invalid")?;
        let result = self
            .session_stdio_rpc(
                session,
                actor,
                &mut entry,
                "tools/call",
                serde_json::json!({"name":name,"arguments":arguments}),
                Vec::new(),
                &config,
                cancel,
            )
            .await;
        drop(entry);
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                self.session_mcp.lock().await.remove(&key);
                let _ = workspace
                    .stop_session_container(actor, &session.session_id)
                    .await;
                return Err(error);
            }
        };
        let output = zen_agent_adapters::map_mcp_tool_call_result_for_test(
            result,
            &zen_agent_ports::McpInvokeToolRequest {
                server_id: server.clone(),
                raw_tool_name: name.clone(),
                input_json: input.into(),
                max_result_bytes: config.max_response_bytes as usize,
            },
        )?;
        let json=serde_json::json!({"contract_kind":"mcp_tool_execution_result","transport":"stdio","server_id":server,"raw_tool_name":name,"result":serde_json::from_str::<serde_json::Value>(&output.output_json)?}).to_string();
        let (json, _, _, _) =
            zen_agent_adapters::bound_mcp_json_output(json, config.max_response_bytes as usize)?;
        Ok(if output.is_error {
            ToolExecutionResult::failed_with_evidence("mcp.tool.remote_error", json)
        } else {
            ToolExecutionResult::succeeded(json)
        })
    }
}
fn ensure_mcp(allowed: bool, reason: &str) -> Result<()> {
    anyhow::ensure!(allowed, "{reason}");
    Ok(())
}
