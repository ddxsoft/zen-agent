use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use zen_agent_ports::ChatModelPort;

use crate::args::{
    LearningIntentCommand, SkillCandidateCommand, SkillCommand, SkillLifecycleCommand,
    SkillPackageCommand, SkillStageCommand, SkillsCommand,
};

use super::{
    snapshot_outcome, CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute,
};
use crate::{client, output::CliError};

pub(crate) fn route(command: &SkillCommand) -> DispatchRoute {
    let action = match command {
        SkillCommand::Use { .. } => "use",
        SkillCommand::Remove { .. } => "remove",
        SkillCommand::Status { .. } => "status",
        SkillCommand::Catalog { .. } => "catalog",
        SkillCommand::Packages { .. } => "packages",
        SkillCommand::Candidates { .. } => "candidates",
        SkillCommand::LearningIntents { .. } => "learning-intents",
        SkillCommand::Lifecycle { .. } => "lifecycle",
        SkillCommand::Eval { .. } => "eval",
        SkillCommand::Stage { .. } => "stage",
        SkillCommand::Extensions => "extensions",
    };
    DispatchRoute::new("skill", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SkillCommand,
) -> CommandResult {
    match command {
        SkillCommand::Use {
            session_id,
            skill_name,
            confirm,
            expected_revision,
        } => {
            crate::commands::skill_usage::dispatch_skill_use(
                context,
                session_id,
                skill_name,
                confirm,
                expected_revision,
            )
            .await
        }
        SkillCommand::Remove {
            session_id,
            skill_name,
        } => {
            let snapshot = crate::commands::skill_usage::request_skill_remove_on_client(
                &context.client.skills(),
                session_id,
                skill_name,
            )
            .await
            .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::commands::skill_usage::format_skill_remove(&snapshot);
            let data = serde_json::to_value(snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Status {
            session_id,
            workspace_id,
            page_size,
            page_token,
            refresh,
        } => {
            let snapshot = context
                .client
                .skills()
                .get_skill_usage(crate::client::GetSkillUsageRequest {
                    session_id,
                    workspace_id,
                    page_size,
                    page_token,
                    refresh,
                })
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let snapshot = zen_agent_presentation::operator_safe_skill_usage(&snapshot);
            let rendered = crate::commands::skill_usage::format_skill_usage_status(&snapshot);
            let data = serde_json::to_value(snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Catalog { command } => dispatch_catalog(context, command).await,
        SkillCommand::Packages { command } => dispatch_packages(context, command).await,
        SkillCommand::Candidates { command } => {
            dispatch_candidates(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::LearningIntents { command } => {
            dispatch_learning_intents(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::Lifecycle { command } => {
            dispatch_lifecycle(context.client.endpoint().to_owned(), command).await
        }
        command @ SkillCommand::Eval { .. } => {
            let profile_dir = context
                .profile_dir
                .clone()
                .unwrap_or_else(crate::config::default_profile_dir);
            dispatch_local_skill_eval(&profile_dir, command).await
        }
        SkillCommand::Stage { command } => dispatch_skill_stage(context, command).await,
        SkillCommand::Extensions => super::rendered_outcome(
            crate::run_extensions_command(context.client.endpoint().to_owned()).await,
        ),
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: SkillCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

pub(crate) async fn dispatch_local_skill_eval(
    profile_dir: &Path,
    command: SkillCommand,
) -> CommandResult {
    let SkillCommand::Eval {
        target,
        dataset,
        predictions,
        baseline,
        live_model,
        provider,
        model,
        max_cases,
        write_report,
        fail_on_regression,
        json: _,
    } = command
    else {
        unreachable!("dispatch_local_skill_eval only handles skill eval");
    };
    if live_model && predictions.is_some() {
        return Err(CliError::usage(
            "SKILL_EVAL_ARGUMENT_CONFLICT",
            "--live-model cannot be combined with --predictions",
        ));
    }
    let package_dir = resolve_skill_eval_target(&target, profile_dir)?;
    let report = if live_model {
        let resolved =
            resolve_live_eval_model(profile_dir, provider.as_deref(), model.as_deref()).await?;
        let options = zen_agent_app::LiveSkillEvalOptions {
            max_cases: max_cases.map(|value| value as usize),
            provider: resolved.provider_label.clone(),
            model: resolved.model_label.clone(),
            timeout_secs: Some(resolved.timeout_secs),
        };
        zen_agent_app::run_skill_eval_live_with_model(
            &package_dir,
            dataset.as_deref().map(Path::new),
            baseline.as_deref().map(Path::new),
            resolved.model.as_ref(),
            &options,
        )
        .await
        .map_err(map_skill_eval_error)?
    } else {
        zen_agent_adapters::skill_eval::evaluate_skill_package_offline(
            &package_dir,
            dataset.as_deref().map(Path::new),
            predictions.as_deref().map(Path::new),
            baseline.as_deref().map(Path::new),
        )
        .await
        .map_err(map_skill_eval_error)?
    };
    let data = serde_json::to_value(&report).map_err(|_| CliError::output_write_failed())?;
    if let Some(path) = write_report.as_deref() {
        write_eval_report_file(Path::new(path), &data)?;
    }
    let rendered = crate::output::format_skill_eval_report(&report);
    if eval_gate_triggered(&report, fail_on_regression) {
        let failed_cases = report
            .cases
            .iter()
            .filter(|case| !case.passed)
            .map(|case| {
                serde_json::json!({
                    "name": case.name,
                    "failure_reasons": case.failure_reasons,
                })
            })
            .collect::<Vec<_>>();
        let regressed_cases = report
            .baseline_diff
            .as_ref()
            .map(|diff| diff.regressed_cases.clone())
            .unwrap_or_default();
        let details = serde_json::json!({
            "schema_version": report.schema_version,
            "summary": &report.summary,
            "failed_cases": failed_cases,
            "regressed_cases": regressed_cases,
            "baseline_diff": &report.baseline_diff,
        });
        return Err(CliError::rejected(
            "SKILL_EVAL_FAILED",
            format!(
                "skill eval gate failed: failed_cases={} regressed_cases={} missing_cases={}",
                report.summary.failed_cases,
                regressed_cases.len(),
                report
                    .baseline_diff
                    .as_ref()
                    .map_or(0, |diff| diff.missing_cases.len())
            ),
        )
        .with_details(details));
    }
    Ok(CommandOutcome::success(CommandPayload::text(
        data, rendered,
    )))
}

fn resolve_skill_eval_target(target: &str, profile_dir: &Path) -> Result<PathBuf, CliError> {
    let direct = PathBuf::from(target);
    if direct.is_dir() {
        return Ok(direct);
    }
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("skills").join(target));
        candidates.push(cwd.join(".zen-agent").join("skills").join(target));
        candidates.push(cwd.join(target));
    }
    candidates.push(profile_dir.join("skills").join(target));
    candidates.push(profile_dir.join(".zen-agent").join("skills").join(target));
    for candidate in candidates {
        if candidate.is_dir() {
            return Ok(candidate);
        }
    }
    Err(CliError::usage(
        "SKILL_EVAL_TARGET_NOT_FOUND",
        format!("skill eval target not found: {target}"),
    ))
}

fn map_skill_eval_error(error: zen_agent_adapters::skill_eval::SkillEvalError) -> CliError {
    match error.code {
        "skill.eval.package_blocked"
        | "skill.eval.budget_exceeded"
        | "skill.eval.remote_ref_denied" => {
            CliError::rejected(error.code, error.message)
        }
        _ => CliError::usage(error.code, error.message),
    }
}

struct ResolvedLiveEvalModel {
    model: Arc<dyn ChatModelPort>,
    provider_label: String,
    model_label: String,
    timeout_secs: u64,
}

struct EvalProviderSelection {
    provider_label: String,
    provider_id: String,
    api_format: zen_agent_domain::ProviderApiFormat,
    base_url: Option<String>,
    api_version: Option<String>,
    model_name: String,
    api_key_env: Option<String>,
    timeout_secs: u64,
    supports_tools: bool,
    supports_streaming: bool,
    max_context_units: Option<u32>,
}

fn parse_eval_provider_api_format(value: &str) -> Option<zen_agent_domain::ProviderApiFormat> {
    use zen_agent_domain::ProviderApiFormat;
    match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "stub" => Some(ProviderApiFormat::Stub),
        "openai_compatible" | "openai" => Some(ProviderApiFormat::OpenAiCompatible),
        "anthropic_compatible" | "anthropic" => Some(ProviderApiFormat::AnthropicCompatible),
        _ => None,
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct LocalServiceProfileConfig {
    chat_model: Option<LocalChatModelProfileConfig>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct LocalChatModelProfileConfig {
    provider: String,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

fn load_local_chat_model_profile(
    path: &Path,
) -> Result<Option<LocalChatModelProfileConfig>, CliError> {
    match std::fs::read_to_string(path) {
        Ok(raw) if raw.trim().is_empty() => Ok(None),
        Ok(raw) => {
            let profile: LocalServiceProfileConfig = serde_json::from_str(&raw).map_err(|_| {
                CliError::config(
                    "SKILL_EVAL_PROVIDER_CONFIG_INVALID",
                    "service profile provider configuration is invalid",
                )
            })?;
            profile.chat_model.map(Some).ok_or_else(|| {
                CliError::config(
                    "SKILL_EVAL_PROVIDER_CONFIG_INVALID",
                    "service profile provider configuration is invalid",
                )
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(CliError::config(
            "SKILL_EVAL_PROVIDER_CONFIG_INVALID",
            "service profile provider configuration is unreadable",
        )),
    }
}

async fn resolve_live_eval_model(
    profile_dir: &Path,
    provider_override: Option<&str>,
    model_override: Option<&str>,
) -> Result<ResolvedLiveEvalModel, CliError> {
    let layout = zen_agent_client::LocalProfileLayout::from_profile_dir(profile_dir);
    let chat_model = load_local_chat_model_profile(&layout.service_config_path)?;
    let chat_model = chat_model.as_ref();
    let timeout_secs = resolve_eval_timeout_secs(chat_model)?;
    let saved_profiles = zen_agent_adapters::read_provider_profiles_readonly(
        &layout.database_url(),
    )
    .await
    .map_err(|_| {
        CliError::config(
            "SKILL_EVAL_PROVIDER_CONFIG_INVALID",
            "provider profile store is unreadable",
        )
    })?;
    let active_profile = zen_agent_adapters::read_active_provider_profile_readonly(
        &layout.database_url(),
    )
    .await
    .map_err(|_| {
        CliError::config(
            "SKILL_EVAL_PROVIDER_CONFIG_INVALID",
            "provider profile store is unreadable",
        )
    })?;
    let bootstrap_provider = env_non_blank("ZEN_AGENT_MODEL_PROVIDER")
        .or_else(|| chat_model.map(|config| config.provider.clone()));
    let bootstrap_api_key_env = env_non_blank("ZEN_AGENT_MODEL_API_KEY_ENV")
        .or_else(|| chat_model.and_then(|config| config.api_key_env.clone()));
    let bootstrap_model = model_override
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| env_non_blank("ZEN_AGENT_MODEL_NAME"))
        .or_else(|| chat_model.and_then(|config| config.model.clone()));
    let bootstrap_base_url = env_non_blank("ZEN_AGENT_MODEL_BASE_URL")
        .or_else(|| chat_model.and_then(|config| config.base_url.clone()));
    let bootstrap_api_version = env_non_blank("ZEN_AGENT_MODEL_API_VERSION");

    let selected_profile = match provider_override {
        Some(requested) => saved_profiles.iter().find(|profile| {
            profile.profile_name.as_str() == requested || profile.provider == requested
        }),
        None => active_profile.as_ref(),
    };
    let selection = match selected_profile {
        Some(profile) => {
            let active_model = model_override
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| profile.active_model.clone());
            let credential_env = profile.credential_ref.as_ref().map(|credential| {
                let reference = credential.as_str();
                if reference == "provider.openai-compatible.default" {
                    bootstrap_api_key_env
                        .clone()
                        .unwrap_or_else(|| reference.to_owned())
                } else {
                    reference.to_owned()
                }
            });
            EvalProviderSelection {
                provider_label: profile.provider.clone(),
                provider_id: profile.provider.clone(),
                api_format: profile.api_format,
                base_url: profile.base_url.clone(),
                api_version: profile.api_version.clone(),
                model_name: active_model,
                api_key_env: credential_env,
                timeout_secs,
                supports_tools: profile.tool_calls_state == "supported",
                supports_streaming: profile.streaming_state == "supported",
                max_context_units: Some(profile.max_context_units),
            }
        }
        None => {
            use zen_agent_domain::ProviderApiFormat;
            let format_label = provider_override
                .or(bootstrap_provider.as_deref())
                .ok_or_else(|| {
                    CliError::config(
                        "SKILL_EVAL_PROVIDER_NOT_CONFIGURED",
                        "no chat model provider is configured; pass --provider stub for offline replay",
                    )
                })?;
            let api_format = parse_eval_provider_api_format(format_label).ok_or_else(|| {
                CliError::config(
                    "SKILL_EVAL_PROVIDER_UNSUPPORTED",
                    format!("unsupported chat model provider: {format_label}"),
                )
            })?;
            let provider_label = match api_format {
                ProviderApiFormat::Stub => "stub",
                ProviderApiFormat::OpenAiCompatible => "openai-compatible",
                ProviderApiFormat::AnthropicCompatible => "anthropic-compatible",
            };
            EvalProviderSelection {
                provider_label: provider_label.to_owned(),
                provider_id: format_label.to_owned(),
                api_format,
                base_url: bootstrap_base_url.clone(),
                api_version: bootstrap_api_version.clone(),
                model_name: bootstrap_model.clone().unwrap_or_else(|| "stub".to_owned()),
                api_key_env: bootstrap_api_key_env.clone(),
                timeout_secs,
                supports_tools: false,
                supports_streaming: false,
                max_context_units: None,
            }
        }
    };
    build_live_eval_model(selection)
}

fn resolve_eval_timeout_secs(
    chat_model: Option<&LocalChatModelProfileConfig>,
) -> Result<u64, CliError> {
    let value = match env_non_blank("ZEN_AGENT_MODEL_TIMEOUT_SECS") {
        Some(raw) => raw.parse::<u64>().map_err(|_| {
            CliError::config(
                "SKILL_EVAL_PROVIDER_CONFIG_INVALID",
                "invalid ZEN_AGENT_MODEL_TIMEOUT_SECS",
            )
        })?,
        None => chat_model.and_then(|config| config.timeout_secs).unwrap_or(30),
    };
    Ok(value.max(1))
}

fn resolve_eval_provider_impl() -> Result<bool, CliError> {
    match std::env::var("ZEN_AGENT_LLM_PROVIDER_IMPL")
        .unwrap_or_else(|_| "taiyi".to_owned())
        .to_ascii_lowercase()
        .as_str()
    {
        "taiyi" => Ok(true),
        "legacy" | "" => Ok(false),
        other => Err(CliError::config(
            "SKILL_EVAL_PROVIDER_INVALID",
            format!("unsupported ZEN_AGENT_LLM_PROVIDER_IMPL `{other}`"),
        )),
    }
}

fn build_live_eval_model(
    selection: EvalProviderSelection,
) -> Result<ResolvedLiveEvalModel, CliError> {
    use zen_agent_domain::ProviderApiFormat;
    if selection.api_format == ProviderApiFormat::Stub {
        let model_label = if selection.model_name.trim().is_empty() {
            "stub".to_owned()
        } else {
            selection.model_name
        };
        return Ok(ResolvedLiveEvalModel {
            model: Arc::new(zen_agent_adapters::StubChatModel),
            provider_label: selection.provider_label,
            model_label,
            timeout_secs: selection.timeout_secs,
        });
    }
    if selection.model_name.trim().is_empty() {
        return Err(CliError::config(
            "SKILL_EVAL_PROVIDER_NOT_CONFIGURED",
            "chat model is not configured",
        ));
    }
    let api_key_env = selection
        .api_key_env
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            CliError::config(
                "SKILL_EVAL_PROVIDER_NOT_CONFIGURED",
                "chat model api_key_env is not configured",
            )
        })?;
    if resolve_eval_provider_impl()? {
        let _ = resolve_provider_api_key(&api_key_env)?;
        let projection = zen_agent_llm_bridge::config::provider_status_to_runtime_config(
            &zen_agent_llm_bridge::config::ZenAgentProviderStatusInput {
                profile_id: selection.provider_id.clone(),
                provider_id: selection.provider_id.clone(),
                api_format: selection.api_format,
                base_url: selection.base_url.clone(),
                api_version: selection.api_version.clone(),
                credential_ref: Some(api_key_env.clone()),
                credential_env_names: vec![api_key_env],
                active_model: selection.model_name.clone(),
                supports_tools: selection.supports_tools,
                supports_streaming: selection.supports_streaming,
                max_context_units: selection.max_context_units,
                readiness_state: "ready".to_owned(),
                trust_state: "trusted".to_owned(),
                fallback_routes: Vec::new(),
            },
        )
        .map_err(|_| {
            CliError::config(
                "SKILL_EVAL_PROVIDER_INVALID",
                "chat model provider configuration is invalid",
            )
        })?;
        let metadata = zen_agent_llm_bridge::model::TaiyiChatModelMetadata::new(
            selection.provider_id.clone(),
            selection.model_name.clone(),
        )
        .with_tools(selection.supports_tools, None)
        .with_streaming(selection.supports_streaming, None)
        .with_max_context_units(selection.max_context_units)
        .with_provider_profile(Some(selection.provider_id.clone()));
        let model = zen_agent_llm_bridge::TaiyiChatModel::from_runtime_projection_with_timeout(
            projection,
            metadata,
            selection.timeout_secs.saturating_mul(1_000).max(1),
        )
        .map_err(|_| {
            CliError::config(
                "SKILL_EVAL_PROVIDER_INVALID",
                "chat model provider configuration is invalid",
            )
        })?;
        return Ok(ResolvedLiveEvalModel {
            model: Arc::new(model),
            provider_label: selection.provider_label,
            model_label: selection.model_name,
            timeout_secs: selection.timeout_secs,
        });
    }
    let api_key = resolve_provider_api_key(&api_key_env)?;
    let timeout = std::time::Duration::from_secs(selection.timeout_secs);
    match selection.api_format {
        ProviderApiFormat::OpenAiCompatible => {
            let base_url = selection
                .base_url
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    CliError::config(
                        "SKILL_EVAL_PROVIDER_NOT_CONFIGURED",
                        "chat model provider base_url is not configured",
                    )
                })?;
            let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
                base_url,
                selection.model_name.clone(),
                api_key,
                timeout,
            )
            .map_err(|_| {
                CliError::config(
                    "SKILL_EVAL_PROVIDER_INVALID",
                    "chat model provider configuration is invalid",
                )
            })?;
            Ok(ResolvedLiveEvalModel {
                model: Arc::new(model),
                provider_label: selection.provider_label,
                model_label: selection.model_name,
                timeout_secs: selection.timeout_secs,
            })
        }
        ProviderApiFormat::AnthropicCompatible => {
            let base_url = selection
                .base_url
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "https://api.anthropic.com".to_owned());
            let api_version = selection
                .api_version
                .unwrap_or_else(|| "2023-06-01".to_owned());
            let model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
                base_url,
                selection.model_name.clone(),
                api_key,
                api_version,
                timeout,
            )
            .map_err(|_| {
                CliError::config(
                    "SKILL_EVAL_PROVIDER_INVALID",
                    "chat model provider configuration is invalid",
                )
            })?;
            Ok(ResolvedLiveEvalModel {
                model: Arc::new(model),
                provider_label: selection.provider_label,
                model_label: selection.model_name,
                timeout_secs: selection.timeout_secs,
            })
        }
        ProviderApiFormat::Stub => unreachable!("stub handled above"),
    }
}

fn env_non_blank(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn resolve_provider_api_key(api_key_env: &str) -> Result<String, CliError> {
    let env_key = api_key_env.trim();
    std::env::var(env_key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            CliError::config(
                "SKILL_EVAL_PROVIDER_AUTH_MISSING",
                format!("missing api key env value for {env_key}"),
            )
        })
}

fn eval_gate_triggered(
    report: &zen_agent_domain::SkillEvalReport,
    fail_on_regression: bool,
) -> bool {
    if report.summary.failed_cases > 0 {
        return true;
    }
    let Some(diff) = &report.baseline_diff else {
        return false;
    };
    if !diff.regressed_cases.is_empty() || !diff.missing_cases.is_empty() {
        return true;
    }
    fail_on_regression
        && (diff.manifest_changed || diff.pass_rate_delta_bps < 0 || diff.token_delta > 0)
}

fn write_eval_report_file(path: &Path, data: &serde_json::Value) -> Result<(), CliError> {
    let write_failed = || {
        CliError::usage(
            "SKILL_EVAL_REPORT_WRITE_FAILED",
            "cannot write the skill eval report file",
        )
    };
    let bytes = serde_json::to_vec_pretty(data).map_err(|_| write_failed())?;
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|_| write_failed())?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(write_failed)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path = path.with_file_name(format!(
        ".{file_name}.tmp-{}-{nonce}",
        std::process::id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .map_err(|_| write_failed())?;
    use std::io::Write as _;
    if file.write_all(&bytes).is_err() {
        drop(file);
        let _ = std::fs::remove_file(&temp_path);
        return Err(write_failed());
    }
    drop(file);
    if std::fs::rename(&temp_path, path).is_err() {
        let _ = std::fs::remove_file(&temp_path);
        return Err(write_failed());
    }
    Ok(())
}

fn stage_update_outcome(snapshot: client::SessionSkillMutationSnapshot) -> CommandResult {
    let data = serde_json::to_value(&snapshot).map_err(|_| CliError::output_write_failed())?;
    if !matches!(
        snapshot.posture,
        client::SessionSkillMutationPostureSnapshot::Updated
    ) {
        return Err(
            CliError::rejected(snapshot.reason_code, snapshot.human_summary).with_details(data),
        );
    }
    let rendered = crate::output::format_skill_stage_update(&snapshot);
    Ok(CommandOutcome::success(CommandPayload::text(data, rendered)))
}

async fn dispatch_skill_stage(
    context: &CommandContext,
    command: SkillStageCommand,
) -> CommandResult {
    let skills = context.client.skills();
    match command {
        SkillStageCommand::Status { session_id, json: _ } => {
            let snapshot = skills
                .get_session_skill_state(session_id)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::output::format_skill_stage_status(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(data, rendered)))
        }
        SkillStageCommand::Set {
            stage,
            session_id,
            expected_revision,
            json: _,
        } => {
            let revision = match expected_revision {
                Some(revision) => revision,
                None => skills
                    .get_session_skill_state(session_id.clone())
                    .await
                    .map_err(|error| CliError::from_client(&error))?
                    .revision,
            };
            let snapshot = skills
                .set_session_skill_stage(
                    session_id,
                    Some(stage),
                    revision,
                    "operator_cli".to_owned(),
                )
                .await
                .map_err(|error| CliError::from_client(&error))?;
            stage_update_outcome(snapshot)
        }
        SkillStageCommand::Clear {
            session_id,
            expected_revision,
            json: _,
        } => {
            let revision = match expected_revision {
                Some(revision) => revision,
                None => skills
                    .get_session_skill_state(session_id.clone())
                    .await
                    .map_err(|error| CliError::from_client(&error))?
                    .revision,
            };
            let snapshot = skills
                .set_session_skill_stage(session_id, None, revision, "operator_cli".to_owned())
                .await
                .map_err(|error| CliError::from_client(&error))?;
            stage_update_outcome(snapshot)
        }
    }
}

async fn dispatch_catalog(context: &CommandContext, command: SkillsCommand) -> CommandResult {
    let skills = context.client.skills();
    match command {
        SkillsCommand::List {
            refresh,
            workspace_id,
        } => {
            let snapshot = skills
                .list_skill_catalog(refresh, workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_skill_catalog_list(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillsCommand::Explain {
            skill_name,
            refresh,
            workspace_id,
        } => {
            let snapshot = skills
                .explain_skill_catalog(skill_name, refresh, workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_skill_catalog_explain(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillsCommand::Recommend {
            prompt,
            active_skills,
            limit,
            workspace_id,
        } => {
            let snapshot = skills
                .recommend_skills(
                    crate::client::RecommendSkillsRequest {
                        prompt_preview: prompt,
                        session_id: None,
                        active_skill_names: active_skills,
                        limit,
                    },
                    workspace_id,
                )
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_recommendation_summary(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillsCommand::Create {
            name,
            description,
            category,
            tags,
        } => {
            let snapshot = skills
                .create_skill_package(client::CreateSkillPackageRequest {
                    workspace_id: "default".into(),
                    name,
                    description,
                    category,
                    tags,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &snapshot,
                crate::format_skill_authoring_create(&snapshot),
                None,
            )
        }
        SkillsCommand::Check { name } => {
            let snapshot = skills
                .check_skill_package(client::CheckSkillPackageRequest {
                    workspace_id: "default".into(),
                    name,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &snapshot,
                crate::format_skill_authoring_check(&snapshot),
                None,
            )
        }
        SkillsCommand::DryRun { name, prompt } => {
            let snapshot = skills
                .dry_run_skill_package(client::DryRunSkillPackageRequest {
                    workspace_id: "default".into(),
                    name,
                    fixture_prompt: prompt,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &crate::output::skill_authoring_dry_run_data(&snapshot),
                crate::format_skill_authoring_dry_run(&snapshot),
                None,
            )
        }
        SkillsCommand::FeedbackSummary { name } => {
            let snapshot = skills
                .get_skill_effectiveness_feedback(client::GetSkillEffectivenessFeedbackRequest {
                    workspace_id: "default".into(),
                    stable_skill_name: name,
                    lifecycle_version_id: None,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &crate::SkillEffectivenessFeedbackView::from(&snapshot),
                crate::format_skill_effectiveness_feedback(&snapshot),
                None,
            )
        }
        SkillsCommand::Feedback { name, choice } => {
            let request = crate::build_explicit_skill_feedback_request(name, None, choice.choice())
                .map_err(super::map_anyhow_error)?;
            let snapshot = skills
                .record_explicit_skill_feedback(request)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let data = crate::skill_feedback::record_skill_feedback_json(&snapshot)
                .map_err(super::map_anyhow_error)?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data,
                crate::skill_feedback::format_record_skill_feedback(&snapshot),
            )))
        }
    }
}

async fn dispatch_packages(
    context: &CommandContext,
    command: SkillPackageCommand,
) -> CommandResult {
    let skills = context.client.skills();
    match command {
        SkillPackageCommand::List { workspace_id } => {
            let packages = skills
                .list_skill_packages(workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_package_list(&packages);
            let data = serde_json::json!(packages
                .iter()
                .map(|p| serde_json::json!({
                    "name": p.name,
                    "runtime_state": p.runtime_state,
                    "source": p.source,
                    "scan_verdict": p.scan_verdict,
                    "readiness_state": p.readiness_state,
                    "reason_code": p.reason_code,
                    "attach_decision": p.attach_decision,
                    "is_attachable": p.is_attachable,
                }))
                .collect::<Vec<_>>());
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Inspect { skill_name } => {
            let package = skills
                .inspect_skill_package(skill_name)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::commands::format_skill_package_inspect(&package);
            let data = skill_package_inspect_data(&package);
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::View {
            skill_name,
            relative_path,
        } => {
            let view = skills
                .view_skill_package_file(skill_name, relative_path)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::commands::format_skill_package_view(&view);
            let data = serde_json::json!({
                "skill_name": view.skill_name,
                "relative_path": view.relative_path,
                "size_bytes": view.size_bytes,
                "truncated": view.truncated,
                "content": view.content,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Disable {
            skill_name,
            reason,
            workspace_id,
        } => {
            let state = skills
                .set_skill_package_state(skill_name, "disabled".to_owned(), reason, workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_package_state_line(&state);
            let data = serde_json::json!({
                "skill_name": state.skill_name,
                "runtime_state": state.runtime_state,
                "disabled_reason": state.disabled_reason,
                "updated_at": state.updated_at,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Enable {
            skill_name,
            workspace_id,
        } => {
            let state = skills
                .set_skill_package_state(
                    skill_name,
                    "enabled".to_owned(),
                    String::new(),
                    workspace_id,
                )
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_package_state_line(&state);
            let data = serde_json::json!({
                "skill_name": state.skill_name,
                "runtime_state": state.runtime_state,
                "disabled_reason": state.disabled_reason,
                "updated_at": state.updated_at,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Explain { skill_name } => {
            let explanation = skills
                .explain_skill_package(skill_name)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::commands::format_skill_package_explain(&explanation);
            let data = serde_json::json!({
                "skill_name": explanation.skill_name,
                "runtime_state": explanation.runtime_state,
                "attach_decision": explanation.attach_decision,
                "reason_code": explanation.reason_code,
                "reason": explanation.reason,
                "scan_verdict": explanation.scan_verdict,
                "disabled_reason": explanation.disabled_reason,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
    }
}

fn skill_package_inspect_data(package: &client::SkillPackageInspectSnapshot) -> serde_json::Value {
    let linked_files = package
        .linked_files
        .iter()
        .map(|file| {
            serde_json::json!({
                "relative_path": file.relative_path,
                "kind": file.kind,
                "size_bytes": file.size_bytes,
            })
        })
        .collect::<Vec<_>>();
    let authoring_diagnostics = package.authoring_diagnostics.as_ref().map(|diagnostics| {
        let issues = diagnostics
            .issues
            .iter()
            .map(|issue| {
                serde_json::json!({
                    "reason_code": issue.reason_code,
                    "severity": issue.severity,
                    "source": issue.source,
                    "next_action": issue.next_action,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "status": diagnostics.status,
            "issue_count": diagnostics.issue_count,
            "issues": issues,
        })
    });
    serde_json::json!({
        "name": package.name,
        "description": package.description,
        "version": package.version,
        "category": package.category,
        "runtime_state": package.runtime_state,
        "source": package.source,
        "format": package.format,
        "scan_verdict": package.scan_verdict,
        "reason_code": package.reason_code,
        "attach_decision": package.attach_decision,
        "is_attachable": package.is_attachable,
        "script_warning_count": package.script_warning_count,
        "unsafe_linked_file_count": package.unsafe_linked_file_count,
        "oversized_linked_file_count": package.oversized_linked_file_count,
        "redaction_marker": package.redaction_marker,
        "scan_reasons": package.scan_reasons,
        "requires_toolsets": package.requires_toolsets,
        "required_environment_variables": package.required_environment_variables,
        "required_config_keys": package.required_config_keys,
        "linked_files": linked_files,
        "disabled_reason": package.disabled_reason,
        "authoring_diagnostics": authoring_diagnostics,
    })
}

fn format_skill_recommendation_summary(
    snapshot: &crate::client::SkillRecommendationSnapshot,
) -> String {
    if snapshot.entries.is_empty() {
        return format!("recommendations: 0 ({})", snapshot.human_summary);
    }
    snapshot
        .entries
        .iter()
        .map(|entry| {
            format!(
                "{} | score={} | posture={} | {}",
                entry.identity.stable_name,
                entry.final_score,
                entry.posture.as_str(),
                entry.human_summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_skill_package_list(packages: &[crate::client::SkillPackageSummarySnapshot]) -> String {
    packages
        .iter()
        .map(|package| {
            format!(
                "skill_package: {}\n  state: {}\n  source: {}\n  scan_verdict: {}\n  readiness: {}",
                package.name,
                package.runtime_state,
                package.source,
                package.scan_verdict,
                package.readiness_state
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_skill_package_state_line(state: &crate::client::SkillPackageStateSnapshot) -> String {
    format!(
        "skill_package: {}\n  state: {}\n  disabled_reason: {}\n  updated_at: {}",
        state.skill_name, state.runtime_state, state.disabled_reason, state.updated_at
    )
}

async fn dispatch_candidates(endpoint: String, command: SkillCandidateCommand) -> CommandResult {
    let result = match command {
        SkillCandidateCommand::List { state, limit } => {
            crate::run_skill_candidate_list_command(endpoint, state, limit as usize).await
        }
        SkillCandidateCommand::Inspect { skill_candidate_id } => {
            crate::run_skill_candidate_get_command(endpoint, skill_candidate_id).await
        }
        SkillCandidateCommand::Accept {
            skill_candidate_id,
            note,
        } => {
            crate::run_skill_candidate_review_command(
                endpoint,
                skill_candidate_id,
                "ACCEPTED".to_owned(),
                note,
            )
            .await
        }
        SkillCandidateCommand::Reject {
            skill_candidate_id,
            note,
        } => {
            crate::run_skill_candidate_review_command(
                endpoint,
                skill_candidate_id,
                "REJECTED".to_owned(),
                note,
            )
            .await
        }
        SkillCandidateCommand::Archive {
            skill_candidate_id,
            note,
        } => {
            crate::run_skill_candidate_review_command(
                endpoint,
                skill_candidate_id,
                "ARCHIVED".to_owned(),
                note,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}

async fn dispatch_learning_intents(
    endpoint: String,
    command: LearningIntentCommand,
) -> CommandResult {
    let result = match command {
        LearningIntentCommand::List { state, limit } => {
            crate::run_learning_intent_list_command(endpoint, state, limit as usize).await
        }
        LearningIntentCommand::Approve {
            learning_intent_id,
            reviewed_by,
            note,
        } => {
            crate::run_learning_intent_review_command(
                endpoint,
                learning_intent_id,
                "APPROVED".to_owned(),
                reviewed_by,
                note,
            )
            .await
        }
        LearningIntentCommand::Reject {
            learning_intent_id,
            reviewed_by,
            note,
        } => {
            crate::run_learning_intent_review_command(
                endpoint,
                learning_intent_id,
                "REJECTED".to_owned(),
                reviewed_by,
                note,
            )
            .await
        }
        LearningIntentCommand::Route {
            learning_intent_id,
            operator_id,
            note,
        } => {
            crate::run_learning_intent_route_command(
                endpoint,
                learning_intent_id,
                operator_id,
                note,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}

async fn dispatch_lifecycle(endpoint: String, command: SkillLifecycleCommand) -> CommandResult {
    let result = match command {
        SkillLifecycleCommand::Import {
            skill_candidate_id,
            note,
        } => crate::run_skill_lifecycle_import_command(endpoint, skill_candidate_id, note).await,
        SkillLifecycleCommand::ImportPackage { skill_name, note } => {
            crate::run_skill_lifecycle_import_package_command(endpoint, skill_name, note).await
        }
        SkillLifecycleCommand::ExportPackage {
            skill_registry_entry_id,
            target,
            overwrite,
            note,
        } => {
            crate::run_skill_lifecycle_export_package_command(
                endpoint,
                skill_registry_entry_id,
                target,
                overwrite,
                note,
            )
            .await
        }
        SkillLifecycleCommand::List { state, limit } => {
            crate::run_skill_lifecycle_list_command(endpoint, state, limit as usize).await
        }
        SkillLifecycleCommand::Activate {
            skill_registry_entry_id,
            skill_version_id,
        } => {
            crate::run_skill_lifecycle_activate_command(
                endpoint,
                skill_registry_entry_id,
                skill_version_id,
            )
            .await
        }
        SkillLifecycleCommand::Disable {
            skill_registry_entry_id,
        } => crate::run_skill_lifecycle_disable_command(endpoint, skill_registry_entry_id).await,
        SkillLifecycleCommand::Retire {
            skill_registry_entry_id,
        } => crate::run_skill_lifecycle_retire_command(endpoint, skill_registry_entry_id).await,
        SkillLifecycleCommand::Rollback {
            skill_registry_entry_id,
            target_skill_version_id,
        } => {
            crate::run_skill_lifecycle_rollback_command(
                endpoint,
                skill_registry_entry_id,
                target_skill_version_id,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn stage_regression_revision_conflict_fails_the_command() {
        use zen_agent_client::{
            SessionSkillMutationPostureSnapshot as Posture, SessionSkillMutationSnapshot,
            SessionSkillNextActionSnapshot, SessionSkillStateSnapshot,
        };
        let mut snapshot = SessionSkillMutationSnapshot {
            posture: Posture::RevisionConflict,
            reason_code: "skill.session.revision_conflict".into(),
            next_action: SessionSkillNextActionSnapshot::RetryWithLatestRevision,
            human_summary: "revision changed".into(),
            state: SessionSkillStateSnapshot {
                session_id: "session".into(),
                revision: 2,
                active: vec![],
                pending: vec![],
                active_stage: Some("review".into()),
                updated_at_unix_secs: 0,
            },
            proposal: None,
        };
        let error = stage_update_outcome(snapshot.clone()).expect_err("stale revision");
        assert_eq!(error.category.exit_code(), 6);
        assert_eq!(error.code, "skill.session.revision_conflict");
        assert_eq!(error.details.unwrap()["state"]["revision"], 2);
        snapshot.posture = Posture::Updated;
        assert!(stage_update_outcome(snapshot).is_ok());
    }

    fn write_eval_skill(dir: &Path, dir_name: &str, examples: &str) -> PathBuf {
        let package = dir.join("skills").join(dir_name);
        std::fs::create_dir_all(&package).expect("create package");
        std::fs::write(
            package.join("SKILL.md"),
            format!(
                "---\nname: skill.{dir_name}\ndescription: CLI eval fixture.\nversion: 1.0.0\ncategory: workflow\n---\nReturn strict JSON.\n"
            ),
        )
        .expect("write skill");
        std::fs::write(
            package.join("input.schema.json"),
            r#"{"type":"object","properties":{"topic":{"type":"string"}},"required":["topic"],"additionalProperties":false}"#,
        )
        .expect("input schema");
        std::fs::write(
            package.join("output.schema.json"),
            r#"{"type":"object","properties":{"status":{"type":"string"}},"required":["status"],"additionalProperties":false}"#,
        )
        .expect("output schema");
        std::fs::write(package.join("examples.json"), examples).expect("examples");
        package
    }

    fn eval_command(target: &Path) -> SkillCommand {
        SkillCommand::Eval {
            target: target.to_string_lossy().into_owned(),
            dataset: None,
            predictions: None,
            baseline: None,
            live_model: false,
            provider: None,
            model: None,
            max_cases: None,
            write_report: None,
            fail_on_regression: false,
            json: true,
        }
    }

    #[tokio::test]
    async fn dispatch_local_skill_eval_succeeds_offline_and_writes_report_file() {
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_eval_skill(
            temp.path(),
            "sample-eval",
            r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]}]"#,
        );
        let report_path = temp.path().join("reports").join("eval-report.json");
        let mut command = eval_command(&package);
        if let SkillCommand::Eval { write_report, .. } = &mut command {
            *write_report = Some(report_path.to_string_lossy().into_owned());
        }
        let outcome = dispatch_local_skill_eval(temp.path(), command)
            .await
            .expect("offline eval should succeed");
        assert_eq!(outcome.payload.data["schema_version"], "zen.skill.eval/v1");
        assert_eq!(outcome.payload.data["summary"]["passed_cases"], 1);
        let written = serde_json::from_str::<serde_json::Value>(
            &std::fs::read_to_string(&report_path).expect("report file"),
        )
        .expect("report json");
        assert_eq!(written["schema_version"], "zen.skill.eval/v1");
        assert_eq!(written["summary"]["total_cases"], 1);
    }

    #[tokio::test]
    async fn dispatch_local_skill_eval_live_model_uses_local_provider_path() {
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_eval_skill(temp.path(), "live-empty", "[]");
        let mut command = eval_command(&package);
        if let SkillCommand::Eval {
            live_model,
            provider,
            ..
        } = &mut command
        {
            *live_model = true;
            *provider = Some("stub".to_owned());
        }
        let outcome = dispatch_local_skill_eval(temp.path(), command)
            .await
            .expect("empty live eval with stub provider should succeed offline");
        assert_eq!(outcome.payload.data["mode"], "live_model");
        assert_eq!(outcome.payload.data["model"]["provider"], "stub");
        assert_eq!(outcome.payload.data["summary"]["total_cases"], 0);
    }

    #[tokio::test]
    async fn dispatch_local_skill_eval_live_model_requires_configured_provider() {
        if std::env::var("ZEN_AGENT_MODEL_PROVIDER").is_ok() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_eval_skill(temp.path(), "live-unconfigured", "[]");
        let mut command = eval_command(&package);
        if let SkillCommand::Eval { live_model, .. } = &mut command {
            *live_model = true;
        }
        let error = dispatch_local_skill_eval(temp.path(), command)
            .await
            .expect_err("unconfigured provider must fail closed");
        assert_eq!(error.code, "SKILL_EVAL_PROVIDER_NOT_CONFIGURED");
    }

    #[tokio::test]
    async fn dispatch_local_skill_eval_live_model_reports_non_json_model_output() {
        let temp = tempfile::tempdir().expect("tempdir");
        let package = write_eval_skill(
            temp.path(),
            "live-non-json",
            r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]}]"#,
        );
        let mut command = eval_command(&package);
        if let SkillCommand::Eval {
            live_model,
            provider,
            ..
        } = &mut command
        {
            *live_model = true;
            *provider = Some("stub".to_owned());
        }
        let error = dispatch_local_skill_eval(temp.path(), command)
            .await
            .expect_err("stub non-JSON output must fail the gate");
        assert_eq!(error.category.exit_code(), 6);
        assert_eq!(error.code, "SKILL_EVAL_FAILED");
        let details = error.details.expect("details");
        assert_eq!(details["summary"]["total_cases"], 1);
        assert_eq!(details["failed_cases"][0]["name"], "case_1");
    }

    #[tokio::test]
    async fn missing_baseline_case_fails_even_when_remaining_cases_pass() {
        let temp = tempfile::tempdir().unwrap();
        let package = write_eval_skill(
            temp.path(),
            "coverage",
            r#"[{"name":"a","input":{"topic":"x"}},{"name":"b","input":{"topic":"y"}}]"#,
        );
        let path = temp.path().join("base.json").to_string_lossy().into_owned();
        let mut command = eval_command(&package);
        if let SkillCommand::Eval { write_report, .. } = &mut command {
            *write_report = Some(path.clone());
        }
        dispatch_local_skill_eval(temp.path(), command).await.unwrap();
        std::fs::write(
            package.join("examples.json"),
            r#"[{"name":"a","input":{"topic":"x"}}]"#,
        )
        .unwrap();
        let mut command = eval_command(&package);
        if let SkillCommand::Eval { baseline, .. } = &mut command {
            *baseline = Some(path);
        }
        let err = dispatch_local_skill_eval(temp.path(), command).await.unwrap_err();
        assert_eq!(err.category.exit_code(), 6);
        assert_eq!(err.details.unwrap()["baseline_diff"]["missing_cases"][0], "b");
    }

    #[tokio::test]
    async fn dispatch_local_skill_eval_returns_exit_6_on_case_failure_or_baseline_regression() {
        let temp = tempfile::tempdir().expect("tempdir");
        let bad_package = write_eval_skill(
            temp.path(),
            "bad-case",
            r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":42}}]"#,
        );
        let error = dispatch_local_skill_eval(temp.path(), eval_command(&bad_package))
            .await
            .expect_err("failing case must be rejected");
        assert_eq!(error.category.exit_code(), 6);
        assert_eq!(error.code, "SKILL_EVAL_FAILED");
        let details = error.details.expect("details");
        assert_eq!(details["summary"]["failed_cases"], 1);
        assert_eq!(details["failed_cases"][0]["name"], "case_1");

        let good_package = write_eval_skill(
            temp.path(),
            "good-case",
            r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"},"assertions":[{"kind":"equals","pointer":"/status","expected":"reviewed"}]}]"#,
        );
        let baseline_path = temp.path().join("baseline.json");
        let reference = temp.path().join("reference.json");
        std::fs::write(
            &reference,
            r#"[{"name":"case_1","output":{"status":"reviewed"}}]"#,
        )
        .expect("write reference predictions");
        let mut baseline_command = eval_command(&good_package);
        if let SkillCommand::Eval { predictions, .. } = &mut baseline_command {
            *predictions = Some(reference.to_string_lossy().into_owned());
        }
        if let SkillCommand::Eval { write_report, .. } = &mut baseline_command {
            *write_report = Some(baseline_path.to_string_lossy().into_owned());
        }
        dispatch_local_skill_eval(temp.path(), baseline_command)
            .await
            .expect("baseline run should pass");

        let predictions_path = temp.path().join("predictions.json");
        std::fs::write(
            &predictions_path,
            r#"[{"name":"case_1","output":{"status":"rejected"}}]"#,
        )
        .expect("write predictions");
        let mut regression_command = eval_command(&good_package);
        if let SkillCommand::Eval {
            predictions,
            baseline,
            fail_on_regression,
            ..
        } = &mut regression_command
        {
            *predictions = Some(predictions_path.to_string_lossy().into_owned());
            *baseline = Some(baseline_path.to_string_lossy().into_owned());
            *fail_on_regression = true;
        }
        let error = dispatch_local_skill_eval(temp.path(), regression_command)
            .await
            .expect_err("regression must be rejected");
        assert_eq!(error.category.exit_code(), 6);
        assert_eq!(error.code, "SKILL_EVAL_FAILED");
        let details = error.details.expect("details");
        assert_eq!(
            details["baseline_diff"]["regressed_cases"],
            serde_json::json!(["case_1"])
        );
    }
}
