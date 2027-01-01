#[allow(unused_imports)]
use super::*;
use zen_agent_ports::{ExecutionCancellationSafety, ModelDispatch};

pub(crate) fn sqlite_database_path(database_url: &str) -> Result<PathBuf> {
    let path = database_url
        .strip_prefix("sqlite://")
        .ok_or_else(|| anyhow::anyhow!("M5 sandbox bootstrap requires a sqlite:// database URL"))?;
    if path.is_empty() || path.contains(['?', '#']) {
        anyhow::bail!("M5 sandbox bootstrap requires a plain SQLite filesystem path");
    }
    Ok(PathBuf::from(path))
}

#[derive(Debug, Clone)]
pub enum ConfiguredChatModel {
    Stub(StubChatModel),
    OpenAiCompatible(OpenAiCompatibleChatModel),
    AnthropicCompatible(AnthropicCompatibleChatModel),
    Taiyi(TaiyiChatModel),
}

struct PrimaryEntry {
    model: ConfiguredChatModel,
    status: ResolvedProviderStatus,
    scope_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SwitchableChatModel {
    pub(super) inner: Arc<RwLock<ConfiguredChatModel>>,
    pub(super) status: Arc<RwLock<ResolvedProviderStatus>>,
    pub(super) reliability: ResolvedModelReliabilityConfig,
    fallbacks_cooperative: bool,
    pub(super) scoped_routes: Arc<
        RwLock<std::collections::BTreeMap<String, (ConfiguredChatModel, ResolvedProviderStatus)>>,
    >,
}

impl SwitchableChatModel {
    pub fn new(
        inner: ConfiguredChatModel,
        status: ResolvedProviderStatus,
        reliability: ResolvedModelReliabilityConfig,
    ) -> Self {
        // An approved continuation can resume any configured fallback, even with
        // automatic failover off. Check the fixed fallback set once at startup.
        let fallbacks_cooperative = reliability.fallback_routes.iter().all(|status| {
            build_chat_model_from_provider_status(status).is_ok_and(|model| {
                model.cancellation_safety() == ExecutionCancellationSafety::Cooperative
            })
        });
        Self {
            inner: Arc::new(RwLock::new(inner)),
            status: Arc::new(RwLock::new(status)),
            reliability,
            fallbacks_cooperative,
            scoped_routes: Arc::new(RwLock::new(std::collections::BTreeMap::new())),
        }
    }

    pub fn set_scoped_model(
        &self,
        scope_key: impl Into<String>,
        model: ConfiguredChatModel,
        status: ResolvedProviderStatus,
    ) -> Result<()> {
        let mut routes = self
            .scoped_routes
            .write()
            .map_err(|_| anyhow::anyhow!("switchable chat model scoped routes lock poisoned"))?;
        routes.insert(scope_key.into(), (model, status));
        Ok(())
    }

    pub fn clear_scoped_model(&self, scope_key: &str) -> Result<bool> {
        let mut routes = self
            .scoped_routes
            .write()
            .map_err(|_| anyhow::anyhow!("switchable chat model scoped routes lock poisoned"))?;
        Ok(routes.remove(scope_key).is_some())
    }

    pub fn has_scoped_model(&self, scope_key: &str) -> bool {
        self.scoped_routes
            .read()
            .map(|routes| routes.contains_key(scope_key))
            .unwrap_or(false)
    }

    fn resolve_scoped_entry(&self) -> Result<Option<PrimaryEntry>> {
        let Some(scope) = zen_agent_ports::current_model_route_scope() else {
            return Ok(None);
        };
        let routes = self
            .scoped_routes
            .read()
            .map_err(|_| anyhow::anyhow!("switchable chat model scoped routes lock poisoned"))?;
        let candidates = [
            scope
                .profile_id
                .as_deref()
                .map(|id| format!("profile:{id}")),
            scope
                .session_id
                .as_deref()
                .map(|id| format!("session:{id}")),
            scope
                .project_id
                .as_deref()
                .map(|id| format!("project:{id}")),
        ];
        for key in candidates.into_iter().flatten() {
            if let Some((model, status)) = routes.get(&key) {
                return Ok(Some(PrimaryEntry {
                    model: model.clone(),
                    status: status.clone(),
                    scope_key: Some(key),
                }));
            }
        }
        Ok(None)
    }

    fn resolve_scoped_model(&self) -> Result<Option<ConfiguredChatModel>> {
        Ok(self.resolve_scoped_entry()?.map(|entry| entry.model))
    }

    fn effective_status(&self) -> ResolvedProviderStatus {
        if let Ok(Some(entry)) = self.resolve_scoped_entry() {
            return entry.status;
        }
        self.status
            .read()
            .map(|status| status.clone())
            .unwrap_or_else(|_| ResolvedProviderStatus {
                provider: "configured".to_owned(),
                api_format: "stub".to_owned(),
                configured_tool_name_policy: ToolNamePolicy::Auto,
                effective_tool_name_policy: EffectiveToolNamePolicy::Passthrough,
                provider_family: None,
                api_version: None,
                active_model: "configured".to_owned(),
                base_url: None,
                api_key_env: None,
                timeout_secs: self.reliability.request_timeout_secs,
                stream_idle_timeout_secs: self.reliability.stream_idle_timeout_secs,
                streaming: false,
                tool_calls: true,
                streaming_state: "unsupported".to_owned(),
                streaming_unsupported_reason: None,
                tool_calls_state: "supported".to_owned(),
                tool_calls_unsupported_reason: None,
                max_context_units: None,
                unsupported_feature_reason: None,
                models: Vec::new(),
            })
    }

    fn fingerprint(status: &ResolvedProviderStatus, scope_key: Option<&str>) -> Result<String> {
        use sha2::{Digest, Sha256};
        let endpoint = (
            &status.base_url,
            &status.api_format,
            &status.api_version,
            &status.api_key_env,
        );
        // Explicit profiles are checked separately. Bind implicit overrides to
        // their actual source, even if the global endpoint has identical labels.
        let binding = match scope_key {
            Some(key) if !key.starts_with("profile:") => serde_json::to_vec(&(key, endpoint))?,
            _ => serde_json::to_vec(&endpoint)?,
        };
        Ok(format!("{:x}", Sha256::digest(binding)))
    }

    fn primary_descriptor(&self, status: ResolvedProviderStatus) -> ModelRouteDescriptor {
        ModelRouteDescriptor::from_provider_status(
            "primary",
            status.provider,
            status.active_model,
            status.tool_calls,
            status.streaming,
            status.max_context_units,
            // Reliability config (service.json chat_model.timeout_secs) is SSOT for long-request budgets.
            StdDuration::from_secs(self.reliability.request_timeout_secs),
            StdDuration::from_secs(self.reliability.stream_idle_timeout_secs),
        )
    }

    // A scoped entry is already a pair under one lock. Never silently fall
    // through to a session or global model after an explicit profile disappears.
    fn dispatch_entry(&self) -> Result<PrimaryEntry> {
        let scoped = self.resolve_scoped_entry()?;
        if let Some(id) = zen_agent_ports::current_model_route_scope().and_then(|s| s.profile_id) {
            let expected = format!("profile:{id}");
            return scoped
                .filter(|entry| entry.scope_key.as_ref() == Some(&expected))
                .ok_or_else(|| anyhow::anyhow!("subagent.model_route_unavailable"));
        }
        if let Some(entry) = scoped {
            return Ok(entry);
        }
        let model = self
            .inner
            .read()
            .map_err(|_| anyhow::anyhow!("subagent.model_route_unavailable"))?;
        let status = self
            .status
            .read()
            .map_err(|_| anyhow::anyhow!("subagent.model_route_unavailable"))?;
        Ok(PrimaryEntry {
            model: model.clone(),
            status: status.clone(),
            scope_key: None,
        })
    }

    async fn admit_dispatch(
        &self,
        attempt: &ModelAttemptContext,
        dispatch: &mut ModelDispatch<'_>,
    ) -> Result<ConfiguredChatModel> {
        dispatch.authorize().await?;
        let model = self.model_for_attempt(attempt)?;
        if let Some(cap) = dispatch.max_output_tokens {
            anyhow::ensure!(cap > 0, "team.tokens.invalid_output_cap");
            anyhow::ensure!(
                model.supports_bounded_attempts(),
                "team.tokens.bounded_provider_required"
            );
        }
        if let Some(expected) = dispatch.frozen_output_limit {
            anyhow::ensure!(
                model.effective_output_limit(None, dispatch.max_output_tokens)? == expected,
                "subagent.model_route_unavailable"
            );
        }
        // Only this adapter may be used after recording attachment evidence.
        dispatch.confirm().await?;
        Ok(model)
    }

    fn model_for_attempt(&self, attempt: &ModelAttemptContext) -> Result<ConfiguredChatModel> {
        if let Some(index) = attempt.fallback_route_index {
            let approved = attempt.approved_route_fingerprint.as_ref();
            let status = self.reliability.fallback_routes.get(index).ok_or_else(|| {
                if approved.is_some() {
                    anyhow::anyhow!("subagent.model_route_unavailable")
                } else {
                    anyhow::anyhow!("unknown fallback route index {index}")
                }
            })?;
            if let Some(expected) = approved {
                if let Some(id) =
                    zen_agent_ports::current_model_route_scope().and_then(|s| s.profile_id)
                {
                    anyhow::ensure!(
                        self.has_scoped_model(&format!("profile:{id}")),
                        "subagent.model_route_unavailable"
                    );
                }
                anyhow::ensure!(
                    Self::fingerprint(status, None)? == *expected
                        && provider_status_route(format!("fallback-{index}"), status)
                            == attempt.route,
                    "subagent.model_route_unavailable"
                );
            }
            return build_chat_model_from_provider_status(status);
        }

        // Authorizations may await quota or storage. Validate this snapshot
        // after those awaits, then rebuild only from the same bound adapter.
        let entry = self.dispatch_entry()?;
        if let Some(expected) = &attempt.approved_route_fingerprint {
            anyhow::ensure!(
                Self::fingerprint(&entry.status, entry.scope_key.as_deref())? == *expected
                    && self.primary_descriptor(entry.status) == attempt.route,
                "subagent.model_route_unavailable"
            );
        }
        // Auxiliary summaries start at generation one without a preceding retry.
        if attempt.identity.attempt_no > 1 && attempt.provider_generation > 0 {
            return entry.model.rebuild_client();
        }
        Ok(entry.model)
    }
}

#[tonic::async_trait]
impl ChatModelPort for ConfiguredChatModel {
    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        match self {
            Self::Stub(m) => m.effective_output_limit(fallback, requested),
            Self::OpenAiCompatible(m) => m.effective_output_limit(fallback, requested),
            Self::AnthropicCompatible(m) => m.effective_output_limit(fallback, requested),
            Self::Taiyi(m) => m.effective_output_limit(fallback, requested),
        }
    }

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        match self {
            Self::Stub(m) => m.cancellation_safety(),
            Self::OpenAiCompatible(m) => m.cancellation_safety(),
            Self::AnthropicCompatible(m) => m.cancellation_safety(),
            Self::Taiyi(m) => m.cancellation_safety(),
        }
    }

    fn supports_bounded_attempts(&self) -> bool {
        match self {
            Self::Stub(m) => m.supports_bounded_attempts(),
            Self::OpenAiCompatible(m) => m.supports_bounded_attempts(),
            Self::AnthropicCompatible(m) => m.supports_bounded_attempts(),
            Self::Taiyi(m) => m.supports_bounded_attempts(),
        }
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatCompletionWithUsage> {
        match self {
            Self::Stub(m) => m.complete_bounded_attempt(request, attempt, cap).await,
            Self::OpenAiCompatible(m) => m.complete_bounded_attempt(request, attempt, cap).await,
            Self::AnthropicCompatible(m) => m.complete_bounded_attempt(request, attempt, cap).await,
            Self::Taiyi(m) => m.complete_bounded_attempt(request, attempt, cap).await,
        }
    }
    async fn stream_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatModelStream> {
        match self {
            Self::Stub(m) => m.stream_bounded_attempt(request, attempt, cap).await,
            Self::OpenAiCompatible(m) => m.stream_bounded_attempt(request, attempt, cap).await,
            Self::AnthropicCompatible(m) => m.stream_bounded_attempt(request, attempt, cap).await,
            Self::Taiyi(m) => m.stream_bounded_attempt(request, attempt, cap).await,
        }
    }

    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        match self {
            Self::Stub(model) => model.complete(request).await,
            Self::OpenAiCompatible(model) => model.complete(request).await,
            Self::AnthropicCompatible(model) => model.complete(request).await,
            Self::Taiyi(model) => model.complete(request).await,
        }
    }

    async fn complete_attempt_with_usage(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        match self {
            Self::Stub(model) => model.complete_attempt_with_usage(request, attempt).await,
            Self::OpenAiCompatible(model) => {
                model.complete_attempt_with_usage(request, attempt).await
            }
            Self::AnthropicCompatible(model) => {
                model.complete_attempt_with_usage(request, attempt).await
            }
            Self::Taiyi(model) => model.complete_attempt_with_usage(request, attempt).await,
        }
    }

    async fn stream(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<ChatModelStream> {
        match self {
            Self::Stub(model) => model.stream(request).await,
            Self::OpenAiCompatible(model) => model.stream(request).await,
            Self::AnthropicCompatible(model) => model.stream(request).await,
            Self::Taiyi(model) => model.stream(request).await,
        }
    }
}

impl ConfiguredChatModel {
    fn rebuild_client(self) -> Result<Self> {
        match self {
            Self::Stub(model) => Ok(Self::Stub(model)),
            Self::OpenAiCompatible(model) => model.rebuild_client().map(Self::OpenAiCompatible),
            Self::AnthropicCompatible(model) => {
                model.rebuild_client().map(Self::AnthropicCompatible)
            }
            Self::Taiyi(model) => model.rebuild_client().map(Self::Taiyi),
        }
    }

    pub fn implementation_label(&self) -> &'static str {
        match self {
            Self::Stub(_) => "stub",
            Self::OpenAiCompatible(_) => "openai_compatible",
            Self::AnthropicCompatible(_) => "anthropic_compatible",
            Self::Taiyi(_) => "taiyi",
        }
    }
}

#[tonic::async_trait]
impl ChatModelPort for SwitchableChatModel {
    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        let Some(index) = fallback else {
            return self
                .dispatch_entry()?
                .model
                .effective_output_limit(None, requested);
        };
        // Match model_for_attempt's explicit profile gate without creating a
        // fallback HTTP client or loading credentials during planning.
        if let Some(id) = zen_agent_ports::current_model_route_scope().and_then(|s| s.profile_id) {
            anyhow::ensure!(
                self.has_scoped_model(&format!("profile:{id}")),
                "subagent.model_route_unavailable"
            );
        }
        let status = self
            .reliability
            .fallback_routes
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("subagent.model_route_unavailable"))?;
        let format = parse_provider_api_format(&status.api_format)?;
        let configured = if should_use_taiyi_provider_impl()? && format != ProviderApiFormat::Stub {
            crate::config::single_request_output_tokens()?
        } else {
            None
        };
        Ok(zen_agent_llm_bridge::model::request_output_limit(
            configured,
            requested,
            format == ProviderApiFormat::AnthropicCompatible,
        ))
    }

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        // This query has no attempt index, so it must also be safe for fallback dispatch.
        if !self.fallbacks_cooperative {
            return ExecutionCancellationSafety::Unbounded;
        }
        self.dispatch_entry()
            .map(|entry| entry.model.cancellation_safety())
            .unwrap_or(ExecutionCancellationSafety::Unbounded)
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatCompletionWithUsage> {
        let dispatch = ModelDispatch {
            max_output_tokens: Some(cap),
            ..Default::default()
        };
        self.complete_attempt_with_dispatch(request, attempt, dispatch)
            .await
    }

    async fn stream_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatModelStream> {
        let dispatch = ModelDispatch {
            max_output_tokens: Some(cap),
            ..Default::default()
        };
        self.stream_attempt_with_dispatch(request, attempt, dispatch)
            .await
    }

    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        let model = if let Some(scoped) = self.resolve_scoped_model()? {
            scoped
        } else {
            self.inner
                .read()
                .map_err(|_| anyhow::anyhow!("switchable chat model lock poisoned"))?
                .clone()
        };
        model.complete(request).await
    }

    async fn complete_attempt(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        let model = self.model_for_attempt(attempt)?;
        tokio::time::timeout(attempt.request_timeout, model.complete(request))
            .await
            .map_err(|_| {
                NormalizedProviderError::timeout(format!(
                    "model request exceeded {} ms",
                    attempt.request_timeout.as_millis()
                ))
            })?
    }

    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        self.complete_attempt_with_dispatch(request, attempt, ModelDispatch::default())
            .await
    }

    async fn complete_attempt_with_dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        mut dispatch: ModelDispatch<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        let model = self.admit_dispatch(attempt, &mut dispatch).await?;
        let send = match dispatch.max_output_tokens {
            Some(cap) => model.complete_bounded_attempt(request, attempt, cap),
            None => model.complete_attempt_with_usage(request, attempt),
        };
        tokio::time::timeout(attempt.request_timeout, send)
            .await
            .map_err(|_| {
                if dispatch.max_output_tokens.is_some() {
                    NormalizedProviderError::timeout("bounded model request timeout")
                } else {
                    NormalizedProviderError::timeout(format!(
                        "model request exceeded {} ms",
                        attempt.request_timeout.as_millis()
                    ))
                }
            })?
    }

    async fn stream_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatModelStream> {
        self.stream_attempt_with_dispatch(request, attempt, ModelDispatch::default())
            .await
    }

    async fn stream_attempt_with_dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        mut dispatch: ModelDispatch<'_>,
    ) -> Result<ChatModelStream> {
        let model = self.admit_dispatch(attempt, &mut dispatch).await?;
        let send = match dispatch.max_output_tokens {
            Some(cap) => model.stream_bounded_attempt(request, attempt, cap),
            None => model.stream(request),
        };
        tokio::time::timeout(attempt.request_timeout, send)
            .await
            .map_err(|_| {
                if dispatch.max_output_tokens.is_some() {
                    NormalizedProviderError::timeout("bounded model stream timeout")
                } else {
                    NormalizedProviderError::timeout(format!(
                        "model stream establishment exceeded {} ms",
                        attempt.request_timeout.as_millis()
                    ))
                }
            })?
    }

    fn reliability_policy(&self) -> zen_agent_domain::ModelReliabilityPolicy {
        self.reliability.policy.clone()
    }

    async fn validate_resume_route(&self) -> Result<()> {
        if let Some(profile) = zen_agent_ports::current_model_route_scope().and_then(|scope| scope.profile_id) {
            anyhow::ensure!(self.has_scoped_model(&format!("profile:{profile}")), "interaction.model_profile_unavailable");
        }
        Ok(())
    }

    fn research_route_fingerprint(&self) -> Result<Option<String>> {
        self.delegated_route_fingerprint(None)
    }

    fn delegated_route_fingerprint(&self, fallback: Option<usize>) -> Result<Option<String>> {
        if let Some(index) = fallback {
            let status = self
                .reliability
                .fallback_routes
                .get(index)
                .ok_or_else(|| anyhow::anyhow!("subagent.model_route_unavailable"))?;
            return Self::fingerprint(status, None).map(Some);
        }
        let entry = self.dispatch_entry()?;
        Self::fingerprint(&entry.status, entry.scope_key.as_deref()).map(Some)
    }

    fn primary_route(&self) -> ModelRouteDescriptor {
        self.primary_descriptor(self.effective_status())
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        self.reliability
            .fallback_routes
            .iter()
            .enumerate()
            .map(|(index, status)| provider_status_route(format!("fallback-{index}"), status))
            .collect()
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        self.effective_status().effective_tool_name_policy
    }

    fn fallback_tool_name_policy(&self, index: usize) -> EffectiveToolNamePolicy {
        self.reliability.fallback_routes.get(index)
            .map_or_else(|| self.tool_name_policy(), |status| status.effective_tool_name_policy)
    }

    fn provider_label(&self) -> String {
        self.effective_status().provider
    }

    fn model_label(&self) -> String {
        self.effective_status().active_model
    }

    fn supports_tools(&self) -> bool {
        self.effective_status().tool_calls
    }

    fn supports_streaming(&self) -> bool {
        self.effective_status().streaming
    }

    fn max_context_units(&self) -> Option<u32> {
        self.effective_status().max_context_units
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        let status = self.effective_status();
        ChatModelCapabilityMetadata {
            provider: status.provider,
            model: status.active_model,
            streaming_state: status.streaming_state,
            streaming_unsupported_reason: status.streaming_unsupported_reason,
            tool_calls_state: status.tool_calls_state,
            tool_calls_unsupported_reason: status.tool_calls_unsupported_reason,
            max_context_units: status.max_context_units,
        }
    }
}

pub(super) fn provider_status_route(
    route_id: impl Into<String>,
    status: &ResolvedProviderStatus,
) -> ModelRouteDescriptor {
    ModelRouteDescriptor::from_provider_status(
        route_id,
        status.provider.clone(),
        status.active_model.clone(),
        status.tool_calls,
        status.streaming,
        status.max_context_units,
        StdDuration::from_secs(status.timeout_secs),
        StdDuration::from_secs(status.stream_idle_timeout_secs),
    )
}

pub(super) fn apply_service_reliability_timeouts(
    status: &mut ResolvedProviderStatus,
    reliability: &ResolvedModelReliabilityConfig,
) {
    status.timeout_secs = reliability.request_timeout_secs;
    status.stream_idle_timeout_secs = reliability.stream_idle_timeout_secs;
}

#[allow(dead_code)]
pub(super) fn default_configured_route() -> ModelRouteDescriptor {
    ModelRouteDescriptor::from_provider_status(
        "primary",
        "configured",
        "configured",
        true,
        false,
        None,
        StdDuration::from_secs(30),
        StdDuration::from_secs(30),
    )
}

pub(super) fn build_chat_model(config: &ResolvedChatModelConfig) -> Result<ConfiguredChatModel> {
    let status = config.provider_status();
    if should_use_taiyi_provider_impl()? && status.api_format.as_str() != "stub" {
        return build_taiyi_chat_model_from_provider_status(&status);
    }

    match config {
        ResolvedChatModelConfig::Stub { .. } => Ok(ConfiguredChatModel::Stub(StubChatModel)),
        ResolvedChatModelConfig::OpenAiCompatible {
            base_url,
            model,
            api_key_env,
            timeout_secs,
            ..
        } => {
            let api_key = std::env::var(api_key_env)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing api key env value for {api_key_env}"))?;
            Ok(ConfiguredChatModel::OpenAiCompatible(
                OpenAiCompatibleChatModel::new(
                    base_url.clone(),
                    model.clone(),
                    api_key,
                    std::time::Duration::from_secs(*timeout_secs),
                )?,
            ))
        }
    }
}

pub(super) fn build_chat_model_from_provider_status(
    status: &ResolvedProviderStatus,
) -> Result<ConfiguredChatModel> {
    build_chat_model_from_provider_status_with_secret(status, None)
}

pub(super) fn build_chat_model_from_provider_status_with_secret(
    status: &ResolvedProviderStatus,
    resolved_secret: Option<zeroize::Zeroizing<String>>,
) -> Result<ConfiguredChatModel> {
    if should_use_taiyi_provider_impl()? && status.api_format.as_str() != "stub" {
        return build_taiyi_chat_model_from_provider_status_with_secret(status, resolved_secret);
    }

    match status.api_format.as_str() {
        "stub" => Ok(ConfiguredChatModel::Stub(StubChatModel)),
        "openai_compatible" => {
            let base_url = status
                .base_url
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing base_url"))?;
            let api_key = match resolved_secret {
                Some(secret) => secret.as_str().to_owned(),
                None => {
                    let api_key_env = status
                        .api_key_env
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("provider status missing api_key_env"))?;
                    std::env::var(&api_key_env)
                        .ok()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| anyhow::anyhow!("missing api key env value for {api_key_env}"))?
                }
            };
            Ok(ConfiguredChatModel::OpenAiCompatible(
                OpenAiCompatibleChatModel::new(
                    base_url,
                    status.active_model.clone(),
                    api_key,
                    std::time::Duration::from_secs(status.timeout_secs),
                )?,
            ))
        }
        "anthropic_compatible" => {
            let base_url = status
                .base_url
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing base_url"))?;
            let api_key = match resolved_secret {
                Some(secret) => secret.as_str().to_owned(),
                None => {
                    let api_key_env = status
                        .api_key_env
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("provider status missing api_key_env"))?;
                    std::env::var(&api_key_env)
                        .ok()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| NormalizedProviderError::auth_missing(&api_key_env))?
                }
            };
            let api_version = status
                .api_version
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing api_version"))?;
            Ok(ConfiguredChatModel::AnthropicCompatible(
                AnthropicCompatibleChatModel::new(
                    base_url,
                    status.active_model.clone(),
                    api_key,
                    api_version,
                    std::time::Duration::from_secs(status.timeout_secs),
                )?,
            ))
        }
        provider => Err(anyhow::anyhow!(
            "unsupported provider api format in runtime status `{provider}`"
        )),
    }
}

pub(super) fn should_use_taiyi_provider_impl() -> Result<bool> {
    match std::env::var("ZEN_AGENT_LLM_PROVIDER_IMPL")
        .unwrap_or_else(|_| "taiyi".to_owned())
        .to_ascii_lowercase()
        .as_str()
    {
        "taiyi" => Ok(true),
        "legacy" | "" => Ok(false),
        other => Err(anyhow::anyhow!(
            "unsupported ZEN_AGENT_LLM_PROVIDER_IMPL `{other}`"
        )),
    }
}

pub(super) fn build_taiyi_chat_model_from_provider_status(
    status: &ResolvedProviderStatus,
) -> Result<ConfiguredChatModel> {
    build_taiyi_chat_model_from_provider_status_with_secret(status, None)
}

pub(super) fn build_taiyi_chat_model_from_provider_status_with_secret(
    status: &ResolvedProviderStatus,
    resolved_secret: Option<zeroize::Zeroizing<String>>,
) -> Result<ConfiguredChatModel> {
    let api_format = parse_provider_api_format(&status.api_format)?;
    let (credential_env_key, override_store) = if let Some(secret) = resolved_secret {
        let key = status
            .api_key_env
            .clone()
            .unwrap_or_else(|| "ZEN_AGENT_WORKBENCH_SECRET".to_owned());
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert(key.clone(), secret);
        (
            Some(key),
            Some(Arc::new(zen_agent_llm_bridge::factory::OverrideCredentialStore::new(overrides))
                as Arc<dyn zen_agent_llm_bridge::factory::CredentialStore>),
        )
    } else {
        let credential_env_names = status.api_key_env.clone().into_iter().collect::<Vec<_>>();
        for api_key_env in &credential_env_names {
            let _ = std::env::var(api_key_env)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| NormalizedProviderError::auth_missing(api_key_env))?;
        }
        (status.api_key_env.clone(), None)
    };
    let credential_env_names = credential_env_key.clone().into_iter().collect::<Vec<_>>();
    let projection = provider_status_to_runtime_config(&ZenAgentProviderStatusInput {
        profile_id: status.provider.clone(),
        provider_id: status.provider.clone(),
        api_format,
        base_url: status.base_url.clone(),
        api_version: status.api_version.clone(),
        credential_ref: credential_env_key,
        credential_env_names,
        active_model: status.active_model.clone(),
        supports_tools: status.tool_calls,
        supports_streaming: status.streaming,
        max_context_units: status.max_context_units,
        readiness_state: "ready".to_owned(),
        trust_state: "trusted".to_owned(),
        fallback_routes: Vec::new(),
    })?;
    let metadata =
        TaiyiChatModelMetadata::new(status.provider.clone(), status.active_model.clone())
            .with_tools(
                status.tool_calls,
                status.tool_calls_unsupported_reason.clone(),
            )
            .with_streaming(
                status.streaming,
                status.streaming_unsupported_reason.clone(),
            )
            .with_max_context_units(status.max_context_units)
            .with_provider_profile(Some(status.provider.clone()));

    let limits = crate::config::single_request_output_tokens()?
        .map(SingleRequestLimits::new)
        .transpose()?;
    Ok(ConfiguredChatModel::Taiyi(
        TaiyiChatModel::from_runtime_projection_with_limits_and_credentials(
            projection,
            metadata,
            status.timeout_secs.saturating_mul(1_000).max(1),
            limits,
            override_store,
        )?,
    ))
}

pub(super) async fn seed_default_provider_profile(
    store: &SqliteRuntimeStateStore,
    status: &ResolvedProviderStatus,
) -> Result<()> {
    let default_name = ProviderProfileName::new("default")?;
    if let Some(existing) = store.get_provider_profile_by_name(&default_name).await? {
        // Bootstrap profile stays aligned with service.json chat_model on every start so
        // operator surfaces (GetProviderStatus/ListModels) cannot drift from the
        // configuration used to construct the in-memory chat model.
        let profile =
            build_default_provider_profile_from_status_with_id(status, existing.profile_id)?;
        store.upsert_provider_profile(profile).await?;
        return Ok(());
    }

    if store.get_active_provider_profile().await?.is_some() {
        // A non-default active profile owns provider runtime; leave it alone.
        return Ok(());
    }

    let profile = build_default_provider_profile_from_status_with_id(
        status,
        ProviderProfileId(uuid::Uuid::new_v4()),
    )?;
    store.upsert_provider_profile(profile).await?;
    Ok(())
}

pub(super) fn build_default_provider_profile_from_status_with_id(
    status: &ResolvedProviderStatus,
    profile_id: ProviderProfileId,
) -> Result<ProviderProfile> {
    let max_context_units = status.max_context_units.unwrap_or(8_000);
    let credential_ref = status
        .api_key_env
        .as_ref()
        .map(|_| CredentialReference::new("provider.openai-compatible.default"))
        .transpose()?;
    ProviderProfile::new(
        profile_id,
        ProviderProfileName::new("default")?,
        status.provider.clone(),
        api_format_from_provider(&status.provider)?,
        if credential_ref.is_some() {
            ProviderAuthSource::CredentialRef
        } else {
            ProviderAuthSource::None
        },
        credential_ref,
        status.base_url.clone(),
        status.api_version.clone(),
        status.active_model.clone(),
        status.active_model.clone(),
        status
            .models
            .iter()
            .map(provider_model_descriptor_from_resolved)
            .collect(),
        status.tool_calls_state.clone(),
        status.tool_calls_unsupported_reason.clone(),
        status.streaming_state.clone(),
        status.streaming_unsupported_reason.clone(),
        max_context_units,
        auto_compact_threshold(max_context_units),
        ProviderProfileReadinessState::Ready,
        Some("provider.default".to_owned()),
    )
}

pub(super) async fn seed_default_provider_trust_policy(
    store: &SqliteRuntimeStateStore,
) -> Result<()> {
    let source_id = ExternalSourceId::new("provider.default")?;
    if store
        .get_trust_policy_for_source(ExternalSourceKind::Provider, &source_id)
        .await?
        .is_some()
    {
        return Ok(());
    }
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
        ExternalSourceKind::Provider,
        source_id,
        vec![CredentialScope::Provider],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Local],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("default-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )?;
    store.upsert_trust_policy(policy).await?;
    Ok(())
}

pub(super) fn resolved_status_from_provider_profile(
    profile: &ProviderProfile,
) -> ResolvedProviderStatus {
    let active = profile.active_model_descriptor();
    ResolvedProviderStatus {
        provider: profile.provider.clone(),
        api_format: profile.api_format.as_str().to_owned(),
        configured_tool_name_policy: ToolNamePolicy::Auto,
        effective_tool_name_policy: ToolNamePolicy::Auto.resolve(profile.api_format),
        provider_family: Some(profile.provider_family().as_str().to_owned()),
        api_version: profile.api_version.clone(),
        active_model: profile.active_model.clone(),
        base_url: profile.base_url.clone(),
        api_key_env: profile
            .credential_ref
            .as_ref()
            .map(|credential_ref| credential_ref.as_str().to_owned()),
        timeout_secs: 30,
        stream_idle_timeout_secs: 30,
        streaming: active
            .map(|model| model.supports_streaming)
            .unwrap_or(profile.streaming_state == "supported"),
        tool_calls: active
            .map(|model| model.supports_tools)
            .unwrap_or(profile.tool_calls_state == "supported"),
        streaming_state: active
            .map(|model| model.streaming_state.clone())
            .unwrap_or_else(|| profile.streaming_state.clone()),
        streaming_unsupported_reason: active
            .and_then(|model| model.streaming_unsupported_reason.clone())
            .or_else(|| profile.streaming_unsupported_reason.clone()),
        tool_calls_state: active
            .map(|model| model.tool_calls_state.clone())
            .unwrap_or_else(|| profile.tool_calls_state.clone()),
        tool_calls_unsupported_reason: active
            .and_then(|model| model.tool_calls_unsupported_reason.clone())
            .or_else(|| profile.tool_calls_unsupported_reason.clone()),
        max_context_units: active
            .and_then(|model| model.max_context_units)
            .or(Some(profile.max_context_units)),
        unsupported_feature_reason: None,
        models: profile
            .allowed_models
            .iter()
            .map(resolved_model_entry_from_provider_descriptor)
            .collect(),
    }
}

pub(crate) fn provider_profile_from_json(value: &str) -> Result<ProviderProfile> {
    let value: serde_json::Value = serde_json::from_str(value)?;
    let profile_name = string_field(&value, "profile_name")?;
    let provider = string_field(&value, "provider")?;
    let api_format = string_field(&value, "api_format")?;
    let auth_source = string_field(&value, "auth_source")?;
    let credential_ref = value
        .get("credential_ref")
        .and_then(|value| value.as_str())
        .map(CredentialReference::new)
        .transpose()?;
    let allowed_models = value
        .get("allowed_models")
        .and_then(|value| value.as_array())
        .ok_or_else(|| anyhow::anyhow!("allowed_models must be an array"))?
        .iter()
        .map(provider_model_descriptor_from_json)
        .collect::<Result<Vec<_>>>()?;
    let max_context_units = u32_field(&value, "max_context_units")?;
    let api_version = value
        .get("api_version")
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    ProviderProfile::new(
        ProviderProfileId(uuid::Uuid::new_v4()),
        ProviderProfileName::new(profile_name)?,
        provider,
        parse_provider_api_format(&api_format)?,
        parse_provider_auth_source(&auth_source)?,
        credential_ref,
        value
            .get("base_url")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        api_version,
        string_field(&value, "default_model")?,
        string_field(&value, "active_model")?,
        allowed_models,
        value
            .get("tool_calls_state")
            .and_then(|value| value.as_str())
            .unwrap_or("supported")
            .to_owned(),
        value
            .get("tool_calls_unsupported_reason")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        value
            .get("streaming_state")
            .and_then(|value| value.as_str())
            .unwrap_or("supported")
            .to_owned(),
        value
            .get("streaming_unsupported_reason")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        max_context_units,
        u32_field(&value, "auto_compact_threshold")?,
        ProviderProfileReadinessState::Ready,
        value
            .get("trust_policy_ref")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
    )
}

pub(super) fn resolve_switched_provider_status(
    current: &ResolvedProviderStatus,
    selected: &ResolvedModelEntry,
) -> ResolvedProviderStatus {
    let mut next = current.clone();
    next.active_model = selected.model.clone();
    next.streaming = selected.supports_streaming;
    next.tool_calls = selected.supports_tools;
    next.streaming_state = selected.streaming_state.clone();
    next.streaming_unsupported_reason = selected.streaming_unsupported_reason.clone();
    next.tool_calls_state = selected.tool_calls_state.clone();
    next.tool_calls_unsupported_reason = selected.tool_calls_unsupported_reason.clone();
    next.max_context_units = selected.max_context_units;
    next
}

pub(super) fn provider_model_descriptor_from_resolved(
    entry: &ResolvedModelEntry,
) -> ProviderModelDescriptor {
    let mut descriptor = ProviderModelDescriptor::new(
        entry.model.clone(),
        entry.display_name.clone(),
        entry.max_context_units,
        entry.supports_tools,
        entry.supports_streaming,
    );
    descriptor.tool_calls_state = entry.tool_calls_state.clone();
    descriptor.tool_calls_unsupported_reason = entry.tool_calls_unsupported_reason.clone();
    descriptor.streaming_state = entry.streaming_state.clone();
    descriptor.streaming_unsupported_reason = entry.streaming_unsupported_reason.clone();
    descriptor
}

pub(super) fn resolved_model_entry_from_provider_descriptor(
    entry: &ProviderModelDescriptor,
) -> ResolvedModelEntry {
    ResolvedModelEntry {
        model: entry.model.clone(),
        display_name: entry.display_name.clone(),
        max_context_units: entry.max_context_units,
        supports_tools: entry.supports_tools,
        supports_streaming: entry.supports_streaming,
        timeout_secs: None,
        stream_idle_timeout_secs: None,
        tool_calls_state: entry.tool_calls_state.clone(),
        tool_calls_unsupported_reason: entry.tool_calls_unsupported_reason.clone(),
        streaming_state: entry.streaming_state.clone(),
        streaming_unsupported_reason: entry.streaming_unsupported_reason.clone(),
    }
}

pub(super) fn provider_model_descriptor_from_json(
    value: &serde_json::Value,
) -> Result<ProviderModelDescriptor> {
    let supports_tools = bool_field(value, "supports_tools")?;
    let supports_streaming = bool_field(value, "supports_streaming")?;
    let mut descriptor = ProviderModelDescriptor::new(
        string_field(value, "model")?,
        string_field(value, "display_name")?,
        value
            .get("max_context_units")
            .and_then(|value| value.as_u64())
            .map(u64_to_u32)
            .transpose()?,
        supports_tools,
        supports_streaming,
    );
    if let Some(reason) = value
        .get("tool_calls_unsupported_reason")
        .and_then(|value| value.as_str())
    {
        descriptor.tool_calls_unsupported_reason = Some(reason.to_owned());
    }
    if let Some(reason) = value
        .get("streaming_unsupported_reason")
        .and_then(|value| value.as_str())
    {
        descriptor.streaming_unsupported_reason = Some(reason.to_owned());
    }
    Ok(descriptor)
}

pub(super) fn api_format_from_provider(provider: &str) -> Result<ProviderApiFormat> {
    match provider {
        "stub" => Ok(ProviderApiFormat::Stub),
        "openai-compatible" | "openai_compatible" => Ok(ProviderApiFormat::OpenAiCompatible),
        "anthropic" => Ok(ProviderApiFormat::AnthropicCompatible),
        _ => Err(anyhow::anyhow!("unsupported provider profile api format")),
    }
}

pub(super) fn parse_provider_api_format(value: &str) -> Result<ProviderApiFormat> {
    match value {
        "stub" => Ok(ProviderApiFormat::Stub),
        "openai_compatible" | "openai-compatible" => Ok(ProviderApiFormat::OpenAiCompatible),
        "anthropic_compatible" | "anthropic-compatible" => {
            Ok(ProviderApiFormat::AnthropicCompatible)
        }
        _ => Err(anyhow::anyhow!("unknown provider api_format: {value}")),
    }
}

pub(super) fn parse_provider_auth_source(value: &str) -> Result<ProviderAuthSource> {
    match value {
        "none" => Ok(ProviderAuthSource::None),
        "credential_ref" => Ok(ProviderAuthSource::CredentialRef),
        _ => Err(anyhow::anyhow!("unknown provider auth_source: {value}")),
    }
}

pub(super) fn auto_compact_threshold(max_context_units: u32) -> u32 {
    let threshold = max_context_units.saturating_mul(3) / 4;
    threshold.clamp(1, max_context_units.saturating_sub(1).max(1))
}

pub(super) fn string_field(value: &serde_json::Value, field: &str) -> Result<String> {
    value
        .get(field)
        .and_then(|value| value.as_str())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("{field} must be a string"))
}

pub(super) fn bool_field(value: &serde_json::Value, field: &str) -> Result<bool> {
    value
        .get(field)
        .and_then(|value| value.as_bool())
        .ok_or_else(|| anyhow::anyhow!("{field} must be a bool"))
}

pub(super) fn u32_field(value: &serde_json::Value, field: &str) -> Result<u32> {
    value
        .get(field)
        .and_then(|value| value.as_u64())
        .map(u64_to_u32)
        .transpose()?
        .ok_or_else(|| anyhow::anyhow!("{field} must be a u32"))
}

pub(super) fn u64_to_u32(value: u64) -> Result<u32> {
    u32::try_from(value).map_err(|_| anyhow::anyhow!("u32 value out of range: {value}"))
}

pub(super) fn internal_error(error: anyhow::Error) -> tonic::Status {
    tonic::Status::internal(error.to_string())
}

pub(super) fn map_normalized_provider_status(
    error: &zen_agent_domain::NormalizedProviderError,
) -> tonic::Status {
    match error.category.as_str() {
        "auth_missing" | "auth_rejected" => tonic::Status::unauthenticated(error.message.clone()),
        "timeout" => tonic::Status::deadline_exceeded(error.message.clone()),
        "http_error" => tonic::Status::unavailable(error.message.clone()),
        "unsupported_capability" => tonic::Status::failed_precondition(error.message.clone()),
        "schema_mismatch" => tonic::Status::data_loss(error.message.clone()),
        _ => tonic::Status::internal(error.message.clone()),
    }
}

pub(super) fn provider_check_output_from_error_for(
    family: &str,
    error: anyhow::Error,
) -> ProviderCheckRunOutput {
    if let Some(normalized) = error.downcast_ref::<NormalizedProviderError>() {
        let outcome = match normalized.category.as_str() {
            "auth_missing" | "auth_rejected" => "auth_rejected",
            "rate_limited" => "rate_limited",
            "timeout" => "timeout",
            "schema_mismatch" => "schema_mismatch",
            "prompt_too_long" => "prompt_too_long",
            _ => "failed",
        };
        return ProviderCheckRunOutput {
            status: "failed".to_owned(),
            reason_code: format!("provider.{family}.check.{outcome}"),
            message: normalized.operator_note.clone(),
        };
    }

    ProviderCheckRunOutput {
        status: "failed".to_owned(),
        reason_code: format!("provider.{family}.check.failed"),
        message: "Provider check failed".to_owned(),
    }
}

pub(super) fn map_provider_status_snapshot(
    status: ResolvedProviderStatus,
    runtime_implementation: String,
    latest_check: Option<&zen_agent_domain::ProviderCheckEvidence>,
) -> ProviderStatusSnapshot {
    let active_route_summary = format!("{}/{}", status.provider, status.active_model);
    let streaming_mode = if status.streaming {
        "stream"
    } else {
        "complete_fallback"
    }
    .to_owned();
    let latest_provider_check_status = latest_check
        .map(|check| check.status.as_str().to_owned())
        .unwrap_or_default();
    let latest_provider_check_reason = latest_check
        .map(|check| check.reason_code.as_str().to_owned())
        .unwrap_or_default();
    ProviderStatusSnapshot {
        provider: status.provider,
        active_model: status.active_model,
        base_url: status.base_url,
        api_key_env: status.api_key_env,
        timeout_secs: status.timeout_secs,
        streaming: status.streaming,
        tool_calls: status.tool_calls,
        max_context_units: status.max_context_units,
        unsupported_feature_reason: status.unsupported_feature_reason,
        streaming_state: status.streaming_state,
        streaming_unsupported_reason: status.streaming_unsupported_reason,
        tool_calls_state: status.tool_calls_state,
        tool_calls_unsupported_reason: status.tool_calls_unsupported_reason,
        api_format: status.api_format,
        configured_tool_name_policy: status.configured_tool_name_policy.as_str().to_owned(),
        effective_tool_name_policy: status.effective_tool_name_policy.as_str().to_owned(),
        provider_family: status.provider_family.unwrap_or_default(),
        api_version: status.api_version,
        runtime_implementation,
        active_route_summary,
        fallback_routes: Vec::<ProviderRouteSummary>::new(),
        streaming_mode,
        catalog_validation_state: "not_enforced".to_owned(),
        rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
        latest_provider_check_status,
        latest_provider_check_reason,
        latest_provider_fallback_summary: "none".to_owned(),
        latest_provider_error_category: String::new(),
        latest_provider_error_message: String::new(),
    }
}

pub(super) fn map_provider_profile_snapshot(
    profile: &ProviderProfile,
    latest_check: Option<ProviderCheckEvidenceSnapshot>,
) -> ProtoProviderProfileSnapshot {
    let snapshot = zen_agent_app::build_provider_profile_snapshot(profile);
    ProtoProviderProfileSnapshot {
        profile_id: snapshot.profile_id,
        profile_name: snapshot.profile_name,
        provider: snapshot.provider,
        api_format: snapshot.api_format,
        auth_source: snapshot.auth_source,
        credential_ref: snapshot.credential_ref,
        base_url_host_summary: snapshot.base_url_host_summary,
        default_model: snapshot.default_model,
        active_model: snapshot.active_model,
        allowed_model_count: snapshot.allowed_model_count,
        tool_calls_state: snapshot.tool_calls_state,
        tool_calls_unsupported_reason: snapshot.tool_calls_unsupported_reason,
        streaming_state: snapshot.streaming_state,
        streaming_unsupported_reason: snapshot.streaming_unsupported_reason,
        max_context_units: snapshot.max_context_units,
        auto_compact_threshold: snapshot.auto_compact_threshold,
        readiness_state: snapshot.readiness_state,
        trust_policy_ref: snapshot.trust_policy_ref,
        provider_family: snapshot.provider_family,
        api_version: snapshot.api_version,
        endpoint_posture: snapshot.endpoint_posture,
        latest_check,
    }
}

pub(super) fn map_provider_check_evidence_snapshot(
    snapshot: AppProviderCheckSnapshot,
) -> ProviderCheckEvidenceSnapshot {
    ProviderCheckEvidenceSnapshot {
        provider: snapshot.provider,
        provider_family: snapshot.provider_family,
        profile_name: snapshot.profile_name,
        profile_id: snapshot.profile_id,
        active_model: snapshot.active_model,
        api_format: snapshot.api_format,
        api_version: snapshot.api_version,
        base_url_host_summary: snapshot.base_url_host_summary,
        transport: snapshot.transport,
        credential_ref: snapshot.credential_ref,
        trust_state: snapshot.trust_state,
        endpoint_posture: snapshot.endpoint_posture,
        redaction_marker: snapshot.redaction_marker,
        checked_at: snapshot.checked_at,
        status: snapshot.status,
        reason_code: snapshot.reason_code,
        message: snapshot.message,
    }
}

pub(super) fn provider_profile_readiness_input(
    profile: &ProviderProfile,
) -> zen_agent_app::ProviderProfileReadinessInput {
    zen_agent_app::ProviderProfileReadinessInput {
        active_profile_name: Some(profile.profile_name.as_str().to_owned()),
        provider: Some(profile.provider.clone()),
        provider_family: Some(profile.provider_family().as_str().to_owned()),
        api_format: Some(profile.api_format.as_str().to_owned()),
        api_version: profile.api_version.clone(),
        endpoint_posture: Some(profile.endpoint_posture(true).as_str().to_owned()),
        base_url_host_summary: profile.base_url_host_summary.clone(),
        credential_ref: profile
            .credential_ref
            .as_ref()
            .map(|credential_ref| credential_ref.as_str().to_owned()),
        credential_state: None,
        default_model: Some(profile.default_model.clone()),
        active_model: Some(profile.active_model.clone()),
        allowed_model_count: profile.allowed_models.len(),
        tool_calls_state: profile.tool_calls_state.clone(),
        streaming_state: profile.streaming_state.clone(),
        max_context_units: Some(profile.max_context_units),
        auto_compact_threshold: Some(profile.auto_compact_threshold),
        readiness_state: profile.readiness_state.as_str().to_owned(),
        trust_policy_ref: profile.trust_policy_ref.clone(),
        trust_policy_state: profile
            .trust_policy_ref
            .as_ref()
            .map(|_| "trusted".to_owned()),
        reason_codes: vec![],
    }
}

pub(super) fn map_model_descriptor(model: ResolvedModelEntry) -> ModelDescriptor {
    ModelDescriptor {
        model: model.model,
        display_name: model.display_name,
        max_context_units: model.max_context_units,
        supports_tools: model.supports_tools,
        supports_streaming: model.supports_streaming,
        streaming_state: model.streaming_state,
        streaming_unsupported_reason: model.streaming_unsupported_reason,
        tool_calls_state: model.tool_calls_state,
        tool_calls_unsupported_reason: model.tool_calls_unsupported_reason,
    }
}

#[cfg(test)]
mod rebuild_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_ports::ExecutionCancellationSafety::{Cooperative, Unbounded};

    #[tokio::test]
    async fn cancellation_safety_requires_the_bound_model_and_all_fallbacks() -> Result<()> {
        let config = ResolvedChatModelConfig::stub_default();
        let mut status = config.provider_status();
        status.provider = "openai-compatible".into();
        status.api_format = "openai_compatible".into();
        status.base_url = Some("http://localhost".into());
        let taiyi = build_taiyi_chat_model_from_provider_status_with_secret(
            &status,
            Some(zeroize::Zeroizing::new("test".to_owned())),
        )?;
        let mut reliability = config.reliability().clone();
        reliability.policy.fallback_enabled = true;
        reliability.fallback_routes.push(config.provider_status());
        let openai = ConfiguredChatModel::OpenAiCompatible(OpenAiCompatibleChatModel::new(
            "http://localhost".into(),
            status.active_model.clone(),
            "test".into(),
            StdDuration::from_secs(1),
        )?);
        let model = SwitchableChatModel::new(openai, status.clone(), reliability.clone());
        assert_eq!(model.cancellation_safety(), Cooperative);

        let scope = zen_agent_ports::ModelRouteScope {
            profile_id: Some("selected".into()),
            ..Default::default()
        };
        zen_agent_ports::with_model_route_scope(scope, async {
            model.set_scoped_model("profile:selected", taiyi, status.clone())?;
            assert_eq!(model.cancellation_safety(), Unbounded);
            assert!(model.supports_bounded_attempts());
            status.provider = "anthropic".into();
            status.api_format = "anthropic_compatible".into();
            status.api_version = Some("2023-06-01".into());
            let anthropic = AnthropicCompatibleChatModel::new(
                "http://localhost".into(),
                status.active_model.clone(),
                "test".into(),
                "2023-06-01".into(),
                StdDuration::from_secs(1),
            )?;
            model.set_scoped_model(
                "profile:selected",
                ConfiguredChatModel::AnthropicCompatible(anthropic),
                status,
            )?;
            assert_eq!(model.cancellation_safety(), Cooperative);
            model.clear_scoped_model("profile:selected")?;
            assert_eq!(model.cancellation_safety(), Unbounded);
            Ok::<_, anyhow::Error>(())
        })
        .await?;
        reliability.fallback_routes[0].api_format = "unavailable".into();
        let unavailable = SwitchableChatModel::new(
            ConfiguredChatModel::Stub(StubChatModel),
            config.provider_status(),
            reliability,
        );
        assert_eq!(unavailable.cancellation_safety(), Unbounded);
        Ok(())
    }
}
