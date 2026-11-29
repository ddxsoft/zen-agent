//! Command runners (run_*). Formatting stays in crate root until Task 4.
mod auth;
pub use auth::run_auth_command;
mod call;
mod channels;
mod chat;
mod config;
mod knowledge;
pub(crate) use knowledge::format_usage;
mod mcp;
mod ops;
mod scheduler;
pub(crate) mod session;
pub mod skill_usage;
mod skills;
mod task;

use crate::client;
use anyhow::Result;
use std::path::PathBuf;
use zen_agent_client::SkillClient;

pub async fn run_scheduler_status_command(endpoint: String, json: bool) -> Result<String> {
    let status = client::get_scheduler_status(endpoint).await?;
    if json {
        crate::format_scheduler_status_json(&status)
    } else {
        Ok(crate::format_scheduler_status(&status))
    }
}

pub async fn run_scheduler_queue_command(
    endpoint: String,
    query: client::SchedulerQueueQuery,
    json: bool,
) -> Result<String> {
    let items = client::list_scheduler_queue(endpoint, query).await?;
    if json {
        crate::format_scheduler_queue_json(&items)
    } else {
        Ok(crate::format_scheduler_queue(&items))
    }
}

pub async fn run_scheduler_inspect_command(
    endpoint: String,
    work: client::SchedulerWorkRef,
    json: bool,
) -> Result<String> {
    let detail = client::inspect_scheduler_work(endpoint, work).await?;
    if json {
        crate::format_scheduler_work_detail_json(&detail)
    } else {
        Ok(crate::format_scheduler_work_detail(&detail))
    }
}

pub async fn run_scheduler_retry_command(
    endpoint: String,
    request: client::SchedulerMutationRequest,
    json: bool,
) -> Result<String> {
    let operation = client::retry_scheduler_work(endpoint, request).await?;
    if json {
        crate::format_scheduler_operation_json(&operation)
    } else {
        Ok(crate::format_scheduler_operation(&operation))
    }
}

pub async fn run_scheduler_cancel_command(
    endpoint: String,
    request: client::SchedulerMutationRequest,
    json: bool,
) -> Result<String> {
    let operation = client::cancel_scheduler_work(endpoint, request).await?;
    if json {
        crate::format_scheduler_operation_json(&operation)
    } else {
        Ok(crate::format_scheduler_operation(&operation))
    }
}

pub async fn run_scheduler_recover_stale_preview_command(
    endpoint: String,
    kind: Option<String>,
    limit: usize,
    json: bool,
) -> Result<String> {
    let previews = client::preview_recover_stale_scheduler_work(endpoint, kind, limit).await?;
    if json {
        crate::format_scheduler_recovery_previews_json(&previews)
    } else {
        Ok(crate::format_scheduler_recovery_previews(&previews))
    }
}

pub async fn run_scheduler_recover_stale_apply_command(
    endpoint: String,
    preview_token: String,
    reason: String,
    json: bool,
) -> Result<String> {
    let operation =
        client::apply_recover_stale_scheduler_work(endpoint, preview_token, reason).await?;
    if json {
        crate::format_scheduler_operation_json(&operation)
    } else {
        Ok(crate::format_scheduler_operation(&operation))
    }
}

pub async fn run_knowledge_list_command(endpoint: String, json: bool) -> Result<String> {
    let snapshot = crate::sanitize_knowledge_list(client::list_knowledge_backends(endpoint).await?);
    if json {
        crate::format_knowledge_list_json(&snapshot)
    } else {
        Ok(crate::format_knowledge_list(&snapshot))
    }
}

pub async fn run_knowledge_inspect_command(
    endpoint: String,
    backend_id: String,
    json: bool,
) -> Result<String> {
    let snapshot = crate::sanitize_knowledge_backend(
        client::inspect_knowledge_backend(endpoint, backend_id).await?,
    );
    if json {
        crate::format_knowledge_inspect_json(&snapshot)
    } else {
        Ok(crate::format_knowledge_inspect(&snapshot))
    }
}

pub async fn run_knowledge_check_command(
    endpoint: String,
    backend_id: String,
    json: bool,
) -> Result<String> {
    let mut snapshot = client::check_knowledge_backend(endpoint, backend_id).await?;
    crate::sanitize_knowledge_check(&mut snapshot);
    if json {
        crate::format_knowledge_check_json(&snapshot)
    } else {
        Ok(crate::format_knowledge_check(&snapshot))
    }
}

pub async fn run_knowledge_search_command(
    endpoint: String,
    request: client::KnowledgeSearchCommand,
    json: bool,
) -> Result<String> {
    let snapshot =
        crate::sanitize_knowledge_search(client::search_knowledge(endpoint, request).await?);
    if json {
        crate::format_knowledge_search_json(&snapshot)
    } else {
        Ok(crate::format_knowledge_search(&snapshot))
    }
}

pub async fn run_status_command(endpoint: String) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    let mut session = zen_agent_presentation::ProjectionSession::new("cli:status");
    let document = zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
    crate::output::presentation::format_control_plane_status(&document).map_err(anyhow::Error::msg)
}

pub async fn run_runtime_list_command(endpoint: String) -> Result<String> {
    let snapshots = client::fetch_managed_runtime_statuses(endpoint).await?;
    Ok(crate::format_managed_runtime_statuses(&snapshots))
}

pub async fn run_runtime_bootstrap_command(
    endpoint: String,
    runtime_kind: String,
    download_source: String,
    checksum: String,
    cache_dir: Option<String>,
) -> Result<String> {
    let (evidence_json, resolved_evidence_json) = client::bootstrap_managed_runtime(
        endpoint,
        runtime_kind,
        download_source,
        checksum,
        cache_dir,
    )
    .await?;
    Ok(crate::format_managed_runtime_bootstrap_result(
        &evidence_json,
        &resolved_evidence_json,
    ))
}

pub async fn run_runtime_source_policy_list_command(endpoint: String) -> Result<String> {
    let policies = client::fetch_runtime_source_policies(endpoint).await?;
    Ok(crate::format_runtime_source_policies(&policies))
}

pub async fn run_runtime_cache_list_command(
    endpoint: String,
    cache_dir: Option<String>,
) -> Result<String> {
    let entries = client::list_runtime_cache_entries(endpoint, cache_dir).await?;
    Ok(crate::format_runtime_cache_entries(&entries))
}

pub async fn run_runtime_cache_inspect_command(
    endpoint: String,
    cache_dir: Option<String>,
    cache_key: String,
) -> Result<String> {
    let entry = client::inspect_runtime_cache_entry(endpoint, cache_dir, cache_key).await?;
    Ok(crate::format_runtime_cache_entries(&[entry]))
}

pub async fn run_runtime_cache_verify_command(
    endpoint: String,
    cache_dir: Option<String>,
    cache_key: String,
) -> Result<String> {
    let entry = client::verify_runtime_cache_entry(endpoint, cache_dir, cache_key).await?;
    Ok(crate::format_runtime_cache_entries(&[entry]))
}

pub async fn run_runtime_cache_prune_command(
    endpoint: String,
    cache_dir: Option<String>,
) -> Result<String> {
    let proposal = client::create_runtime_cache_prune_proposal(endpoint, cache_dir).await?;
    Ok(crate::format_runtime_cache_prune_proposal(&proposal))
}

pub async fn run_runtime_cache_cleanup_command(
    endpoint: String,
    cache_dir: Option<String>,
    apply: bool,
) -> Result<String> {
    let proposal =
        client::create_runtime_cache_prune_proposal(endpoint.clone(), cache_dir.clone()).await?;
    let evidence =
        client::apply_runtime_cache_cleanup(endpoint, cache_dir, apply, proposal).await?;
    Ok(crate::format_runtime_cache_cleanup_evidence(&evidence))
}

pub async fn run_dependency_inspect_command(
    endpoint: String,
    manager: String,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<String> {
    let snapshot = client::inspect_dependency_preparation(
        endpoint,
        manager,
        manifest_path_label,
        lockfile_path_label,
        dependency_root_label,
    )
    .await?;
    Ok(crate::format_dependency_preparation_status(&snapshot))
}

pub async fn run_dependency_prepare_command(
    endpoint: String,
    manager: String,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<String> {
    let proposal = client::create_dependency_preparation_proposal(
        endpoint,
        manager,
        manifest_path_label,
        lockfile_path_label,
        dependency_root_label,
    )
    .await?;
    Ok(crate::format_dependency_preparation_proposal(&proposal))
}

pub async fn run_dependency_review_command(
    endpoint: String,
    proposal_id: String,
    decision: String,
) -> Result<String> {
    let proposal =
        client::review_dependency_preparation_proposal(endpoint, proposal_id, decision).await?;
    Ok(crate::format_dependency_preparation_proposal(&proposal))
}

pub async fn run_dependency_run_command(endpoint: String, proposal_id: String) -> Result<String> {
    let result = client::run_dependency_preparation_proposal(endpoint, proposal_id).await?;
    Ok(crate::format_dependency_preparation_run_result(&result))
}

pub async fn run_extensions_command(endpoint: String) -> Result<String> {
    let snapshot = client::list_extensions(endpoint).await?;
    let gateways = snapshot
        .gateways
        .into_iter()
        .map(|gateway| {
            format!(
                "gateway: {}\n  description: {}",
                gateway.name, gateway.description
            )
        })
        .collect::<Vec<_>>();
    let plugins = snapshot
        .plugins
        .into_iter()
        .map(|plugin| {
            format!(
                "plugin: {}\n  allowed_rpcs: {}",
                plugin.name,
                plugin.allowed_rpcs.join(",")
            )
        })
        .collect::<Vec<_>>();
    let skills = snapshot
        .skills
        .into_iter()
        .map(|skill| {
            format!(
                "skill: {}\n  context_titles: {}\n  source: {}\n  format: {}\n  scan_verdict: {}\n  is_attachable: {}\n  linked_file_count: {}\n  required_environment_variables: {}\n  required_config_keys: {}",
                skill.name,
                skill.context_titles.join(","),
                skill.source,
                skill.format,
                skill.scan_verdict,
                skill.is_attachable,
                skill.linked_file_count,
                skill.required_environment_variables.join(","),
                skill.required_config_keys.join(",")
            )
        })
        .collect::<Vec<_>>();

    Ok([gateways, plugins, skills]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n"))
}

pub async fn run_mcp_registry_apply_command(
    endpoint: String,
    workspace_id: String,
    candidate_id: String,
    draft_digest: String,
    expected_config_revision: Option<String>,
) -> Result<String> {
    let snapshot = client::apply_mcp_registry_draft(
        endpoint,
        workspace_id,
        candidate_id,
        draft_digest,
        expected_config_revision,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("mcp registry apply returned no snapshot"))?;
    Ok(crate::format_mcp_registry_apply(&snapshot))
}

pub async fn run_mcp_list_command(endpoint: String) -> Result<String> {
    let servers = client::list_mcp_servers(endpoint).await?;
    Ok(crate::format_mcp_server_list(&servers))
}

pub async fn run_mcp_inspect_command(endpoint: String, server_id: String) -> Result<String> {
    let server = client::inspect_mcp_server(endpoint, server_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp server not found"))?;
    Ok(crate::format_mcp_server_inspect(&server))
}

pub async fn run_mcp_set_enabled_command(
    endpoint: String,
    server_id: String,
    enabled: bool,
    reason: String,
) -> Result<String> {
    let server = client::set_mcp_server_enabled(endpoint, server_id, enabled, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp server not found"))?;
    Ok(crate::format_mcp_server_inspect(&server))
}

pub async fn run_mcp_check_command(endpoint: String, server_id: String) -> Result<String> {
    let evidence = client::check_mcp_server(endpoint, server_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp check evidence not recorded"))?;
    Ok(crate::format_mcp_check_evidence(&evidence))
}

pub async fn run_mcp_authorize_command(
    endpoint: String,
    server_id: String,
    pkce: bool,
) -> Result<String> {
    let authorization = client::start_mcp_authorization(endpoint, server_id, pkce)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp authorization start was not recorded"))?;
    Ok(crate::format_mcp_authorization_start(&authorization))
}

pub async fn run_mcp_authorization_status_command(
    endpoint: String,
    server_id: String,
) -> Result<String> {
    let authorization = client::get_mcp_authorization_status(endpoint, server_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp authorization status was not recorded"))?;
    Ok(crate::format_mcp_authorization_status(&authorization))
}

pub async fn run_mcp_revoke_authorization_command(
    endpoint: String,
    server_id: String,
) -> Result<String> {
    let authorization = client::revoke_mcp_authorization(endpoint, server_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp authorization revoke was not recorded"))?;
    Ok(crate::format_mcp_authorization_status(&authorization))
}

pub async fn run_registry_list_command(endpoint: String) -> Result<String> {
    let registries = client::list_remote_registries(endpoint).await?;
    Ok(crate::format_remote_registry_list(&registries))
}

pub async fn run_registry_inspect_command(endpoint: String, registry_id: String) -> Result<String> {
    let registry = client::inspect_remote_registry(endpoint, registry_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("remote registry not found"))?;
    Ok(crate::format_remote_registry_inspect(&registry))
}

pub async fn run_registry_refresh_command(endpoint: String, registry_id: String) -> Result<String> {
    let refresh = client::refresh_remote_registry(endpoint, registry_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("remote registry refresh not recorded"))?;
    Ok(crate::format_remote_registry_refresh(&refresh))
}

pub async fn run_registry_catalog_command(endpoint: String, registry_id: String) -> Result<String> {
    let entries = client::list_remote_catalog_entries(endpoint, registry_id).await?;
    Ok(crate::format_remote_catalog_entries(&entries))
}

pub async fn run_registry_entry_command(
    endpoint: String,
    registry_id: String,
    entry_id: String,
) -> Result<String> {
    let entry = client::inspect_remote_catalog_entry(endpoint, registry_id, entry_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("remote catalog entry not found"))?;
    Ok(crate::format_remote_catalog_entry_inspect(&entry))
}

pub async fn run_registry_review_command(
    endpoint: String,
    registry_id: String,
    entry_id: String,
) -> Result<String> {
    let review = client::review_remote_catalog_entry(endpoint, registry_id, entry_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("remote registry review not opened"))?;
    Ok(crate::format_remote_registry_install_review(&review))
}

pub async fn run_registry_approve_review_command(
    endpoint: String,
    review_id: String,
    reviewed_by: String,
    note: String,
) -> Result<String> {
    let review = client::approve_remote_registry_review(endpoint, review_id, reviewed_by, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("remote registry review not found"))?;
    Ok(crate::format_remote_registry_install_review(&review))
}

pub async fn run_registry_reject_review_command(
    endpoint: String,
    review_id: String,
    reviewed_by: String,
    note: String,
) -> Result<String> {
    let review = client::reject_remote_registry_review(endpoint, review_id, reviewed_by, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("remote registry review not found"))?;
    Ok(crate::format_remote_registry_install_review(&review))
}

pub async fn run_registry_proposals_command(endpoint: String) -> Result<String> {
    let proposals = client::list_remote_registry_staged_proposals(endpoint).await?;
    Ok(crate::format_remote_registry_staged_proposals(&proposals))
}

pub async fn run_executable_source_inspect_command(
    endpoint: String,
    source_kind: String,
    source_id: String,
) -> Result<String> {
    let source = client::inspect_executable_source_lifecycle(endpoint, source_kind, source_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("executable source not found"))?;
    Ok(crate::format_executable_source_lifecycle(&source))
}

pub async fn run_executable_source_lifecycle_command(
    endpoint: String,
    source_kind: String,
    source_id: String,
    action: String,
    reason: String,
    rollback_posture: String,
) -> Result<String> {
    let source = client::set_executable_source_lifecycle(
        endpoint,
        source_kind,
        source_id,
        action,
        reason,
        rollback_posture,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("executable source not found"))?;
    Ok(crate::format_executable_source_lifecycle(&source))
}

pub async fn run_skills_recommend_plan_command(
    endpoint: String,
    prompt: String,
    active_skill_names: Vec<String>,
    limit: u32,
) -> Result<client::SkillDailyPlanSnapshot> {
    crate::request_skill_daily_plan(endpoint, None, Some(prompt), active_skill_names, limit).await
}

pub async fn run_skills_recommend_command(
    endpoint: String,
    prompt: String,
    active_skill_names: Vec<String>,
    limit: u32,
) -> Result<String> {
    let snapshot =
        run_skills_recommend_plan_command(endpoint, prompt, active_skill_names, limit).await?;
    Ok(crate::format_skill_daily_plan(&snapshot))
}

pub async fn run_skills_recommend_json_command(
    endpoint: String,
    prompt: String,
    active_skill_names: Vec<String>,
    limit: u32,
) -> Result<String> {
    let snapshot =
        run_skills_recommend_plan_command(endpoint, prompt, active_skill_names, limit).await?;
    crate::format_skill_daily_plan_json(&snapshot)
}

pub async fn run_skills_focus_plan_command(
    endpoint: String,
    name: String,
) -> Result<client::SkillDailyPlanSnapshot> {
    crate::request_skill_daily_plan(endpoint, Some(name), None, Vec::new(), 1).await
}

pub async fn run_skills_list_command(endpoint: String, refresh: bool) -> Result<String> {
    let snapshot = client::list_skill_catalog(endpoint, refresh).await?;
    Ok(crate::format_skill_catalog_list(&snapshot))
}

pub async fn run_skills_explain_command(
    endpoint: String,
    skill_name: String,
    refresh: bool,
) -> Result<String> {
    let snapshot =
        client::explain_skill_catalog(endpoint.clone(), skill_name.clone(), refresh).await?;
    let daily_plan = run_skills_focus_plan_command(endpoint, skill_name).await?;
    Ok(format!(
        "{}daily_plan:\n{}",
        crate::format_skill_catalog_explain(&snapshot),
        crate::format_skill_daily_plan(&daily_plan),
    ))
}

pub async fn run_skills_list_json_command(endpoint: String, refresh: bool) -> Result<String> {
    let snapshot = client::list_skill_catalog(endpoint, refresh).await?;
    crate::output::success_envelope(serde_json::to_value(snapshot)?)
}

pub async fn run_skills_explain_json_command(
    endpoint: String,
    skill_name: String,
    refresh: bool,
) -> Result<String> {
    let snapshot =
        client::explain_skill_catalog(endpoint.clone(), skill_name.clone(), refresh).await?;
    let daily_plan = run_skills_focus_plan_command(endpoint, skill_name).await?;
    let mut value = serde_json::json!({
        "scope": snapshot.scope,
        "generated_at": snapshot.generated_at,
        "entry": snapshot.entry,
        "daily_plan": daily_plan,
    });
    crate::strip_skill_feedback_evidence_identifiers(&mut value);
    crate::output::success_envelope(value)
}

pub async fn run_skill_packages_list_command(endpoint: String) -> Result<String> {
    let packages = SkillClient::connect(&endpoint)
        .await?
        .list_skill_packages(None)
        .await?;
    Ok(packages
        .into_iter()
        .map(|package| {
            format!(
                "skill_package: {}\n  state: {}\n  source: {}\n  format: {}\n  scan_verdict: {}\n  readiness: {}\n  reason_code: {}\n  attach_decision: {}\n  script_warnings: {}\n  unsafe_linked_files: {}\n  oversized_linked_files: {}\n  authoring: {} issues={} errors={} warnings={}\n  redaction: {}\n  is_attachable: {}\n  linked_file_count: {}\n  disabled_reason: {}",
                package.name,
                package.runtime_state,
                package.source,
                package.format,
                package.scan_verdict,
                package.readiness_state,
                package.reason_code,
                package.attach_decision,
                package.script_warning_count,
                package.unsafe_linked_file_count,
                package.oversized_linked_file_count,
                package.authoring_status,
                package.authoring_issue_count,
                package.authoring_error_count,
                package.authoring_warning_count,
                package.redaction_marker,
                package.is_attachable,
                package.linked_file_count,
                package.disabled_reason,
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub async fn run_skill_packages_inspect_command(
    endpoint: String,
    skill_name: String,
) -> Result<String> {
    let skills = SkillClient::connect(&endpoint).await?;
    render_skill_package_inspect(&skills, skill_name).await
}

pub(crate) async fn render_skill_package_inspect(
    skills: &SkillClient,
    skill_name: String,
) -> Result<String> {
    let package = skills.inspect_skill_package(skill_name).await?;
    let linked_files = package
        .linked_files
        .iter()
        .map(|file| {
            format!(
                "{}:{}:{} bytes",
                file.relative_path, file.kind, file.size_bytes
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let authoring = package
        .authoring_diagnostics
        .as_ref()
        .map(|diagnostics| {
            let mut lines = vec![format!(
                "  authoring: {} issues={}",
                diagnostics.status, diagnostics.issue_count
            )];
            lines.extend(diagnostics.issues.iter().map(|issue| {
                format!(
                    "  authoring_issue: {} severity={} source={} next_action: {}",
                    issue.reason_code, issue.severity, issue.source, issue.next_action
                )
            }));
            lines.join("\n")
        })
        .unwrap_or_else(|| "  authoring: clean issues=0".to_owned());
    Ok(format!(
        concat!(
            "skill_package: {}\n",
            "  description: {}\n",
            "  version: {}\n",
            "  category: {}\n",
            "  state: {}\n",
            "  source: {}\n",
            "  format: {}\n",
            "  scan_verdict: {}\n",
            "  reason_code: {}\n",
            "  attach_decision: {}\n",
            "  script_warnings: {}\n",
            "  unsafe_linked_files: {}\n",
            "  oversized_linked_files: {}\n",
            "  redaction: {}\n",
            "  scan_reasons: {}\n",
            "  requires_toolsets: {}\n",
            "  required_environment_variables: {}\n",
            "  required_config_keys: {}\n",
            "  linked_files: {}\n",
            "  disabled_reason: {}\n",
            "{}"
        ),
        package.name,
        package.description,
        package.version,
        package.category,
        package.runtime_state,
        package.source,
        package.format,
        package.scan_verdict,
        package.reason_code,
        package.attach_decision,
        package.script_warning_count,
        package.unsafe_linked_file_count,
        package.oversized_linked_file_count,
        package.redaction_marker,
        package.scan_reasons.join(","),
        package.requires_toolsets.join(","),
        package.required_environment_variables.join(","),
        package.required_config_keys.join(","),
        linked_files,
        package.disabled_reason,
        authoring,
    ))
}

pub async fn run_skill_packages_view_command(
    endpoint: String,
    skill_name: String,
    relative_path: String,
) -> Result<String> {
    let skills = SkillClient::connect(&endpoint).await?;
    render_skill_package_view(&skills, skill_name, relative_path).await
}

pub(crate) async fn render_skill_package_view(
    skills: &SkillClient,
    skill_name: String,
    relative_path: String,
) -> Result<String> {
    let view = skills
        .view_skill_package_file(skill_name, relative_path)
        .await?;
    Ok(format!(
        "skill_package: {}\npath: {}\nsize_bytes: {}\ntruncated: {}\n{}",
        view.skill_name, view.relative_path, view.size_bytes, view.truncated, view.content
    ))
}

pub async fn run_skill_packages_disable_command(
    endpoint: String,
    skill_name: String,
    reason: String,
) -> Result<String> {
    let state = SkillClient::connect(&endpoint)
        .await?
        .set_skill_package_state(skill_name, "disabled".to_owned(), reason, None)
        .await?;
    Ok(format!(
        "skill_package: {}\nstate: {}\ndisabled_reason: {}\nupdated_at: {}\n",
        state.skill_name, state.runtime_state, state.disabled_reason, state.updated_at
    ))
}

pub async fn run_skill_packages_enable_command(
    endpoint: String,
    skill_name: String,
) -> Result<String> {
    let state = SkillClient::connect(&endpoint)
        .await?
        .set_skill_package_state(skill_name, "enabled".to_owned(), String::new(), None)
        .await?;
    Ok(format!(
        "skill_package: {}\nstate: {}\ndisabled_reason: {}\nupdated_at: {}\n",
        state.skill_name, state.runtime_state, state.disabled_reason, state.updated_at
    ))
}

pub async fn run_skill_packages_explain_command(
    endpoint: String,
    skill_name: String,
) -> Result<String> {
    let skills = SkillClient::connect(&endpoint).await?;
    render_skill_package_explain(&skills, skill_name).await
}

pub(crate) async fn render_skill_package_explain(
    skills: &SkillClient,
    skill_name: String,
) -> Result<String> {
    let explanation = skills.explain_skill_package(skill_name).await?;
    Ok(format!(
        concat!(
            "skill_package: {}\n",
            "state: {}\n",
            "attach_decision: {}\n",
            "reason_code: {}\n",
            "reason: {}\n",
            "scan_verdict: {}\n",
            "disabled_reason: {}\n"
        ),
        explanation.skill_name,
        explanation.runtime_state,
        explanation.attach_decision,
        explanation.reason_code,
        explanation.reason,
        explanation.scan_verdict,
        explanation.disabled_reason,
    ))
}

pub async fn run_compatibility_command(endpoint: String) -> Result<String> {
    let entries = client::list_compatibility(endpoint).await?;
    Ok(entries
        .into_iter()
        .map(|entry| {
            format!(
                concat!(
                    "entry_id: {entry_id}\n",
                    "legacy_surface: {legacy_surface}\n",
                    "replacement_surface: {replacement_surface}\n",
                    "status: {status}\n",
                    "operator_action: {operator_action}\n",
                    "evidence_ref: {evidence_ref}\n"
                ),
                entry_id = entry.entry_id,
                legacy_surface = entry.legacy_surface,
                replacement_surface = entry.replacement_surface,
                status = entry.status,
                operator_action = entry.operator_action,
                evidence_ref = entry.evidence_ref,
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub async fn run_channel_list_command(endpoint: String) -> Result<String> {
    let channels = client::list_channels(endpoint).await?;
    Ok(crate::format_channels(&channels))
}

pub async fn run_channel_set_enabled_command(
    endpoint: String,
    adapter_id: String,
    enabled: bool,
) -> Result<String> {
    let channel = client::set_channel_enabled(endpoint, adapter_id, enabled)
        .await?
        .ok_or_else(|| anyhow::anyhow!("channel not found"))?;
    Ok(crate::format_channels(&[channel]))
}

pub async fn run_channel_test_command(endpoint: String, adapter_id: String) -> Result<String> {
    let result = client::test_channel(endpoint, adapter_id).await?;
    Ok(crate::format_channel_test_result(&result))
}

pub async fn run_channel_transport_test_command(
    endpoint: String,
    adapter_id: String,
) -> Result<String> {
    let result = client::test_channel_transport(endpoint, adapter_id).await?;
    Ok(crate::format_channel_transport_test_result(&result))
}

pub async fn run_channel_submit_command(
    endpoint: String,
    adapter_id: String,
    external_message_id: String,
    external_thread_id: String,
    external_user_id: String,
    text: String,
) -> Result<String> {
    let result = client::submit_channel_ingress(
        endpoint,
        adapter_id,
        external_message_id,
        external_thread_id,
        external_user_id,
        text,
    )
    .await?;
    Ok(crate::format_channel_ingress_submit(&result))
}

pub async fn run_channel_threads_command(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<String> {
    let bindings = client::list_channel_thread_bindings(endpoint, adapter_id).await?;
    Ok(crate::format_channel_thread_bindings(&bindings))
}

pub async fn run_channel_bindings_command(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<String> {
    let bindings = client::list_channel_bindings(endpoint, adapter_id).await?;
    Ok(crate::format_channel_bindings(&bindings))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_channel_approve_command(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    workspace_id: String,
    session_id: Option<String>,
    reason: String,
    operator_id: String,
) -> Result<String> {
    let decision = client::approve_channel_binding(
        endpoint,
        adapter_id,
        external_user_id,
        external_thread_id,
        workspace_id,
        session_id,
        reason,
        operator_id,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("channel binding not approved"))?;
    Ok(crate::format_channel_binding_decisions(&[decision]))
}

pub async fn run_channel_reject_command(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<String> {
    let decision = client::reject_channel_binding(
        endpoint,
        adapter_id,
        external_user_id,
        external_thread_id,
        workspace_id,
        reason,
        operator_id,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("channel binding not rejected"))?;
    Ok(crate::format_channel_binding_decisions(&[decision]))
}

pub async fn run_channel_reset_command(
    endpoint: String,
    binding_kind: String,
    binding_id: String,
    reason: String,
    operator_id: String,
) -> Result<String> {
    let reset =
        client::reset_channel_binding(endpoint, binding_kind, binding_id, reason, operator_id)
            .await?;
    Ok(crate::format_channel_bindings(
        &client::ChannelBindingsSnapshot {
            identity_bindings: reset.identity_binding.into_iter().collect(),
            thread_bindings: reset.thread_binding.into_iter().collect(),
        },
    ))
}

pub async fn run_channel_rebind_command(
    endpoint: String,
    thread_binding_id: String,
    session_id: String,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<String> {
    let binding = client::rebind_channel_thread(
        endpoint,
        thread_binding_id,
        session_id,
        workspace_id,
        reason,
        operator_id,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("thread binding not rebound"))?;
    Ok(crate::format_channel_thread_bindings(&[binding]))
}

pub async fn run_channel_decisions_command(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<String> {
    let decisions = client::list_channel_binding_decisions(endpoint, adapter_id, limit).await?;
    Ok(crate::format_channel_binding_decisions(&decisions))
}

pub async fn run_channel_ingress_diagnostics_command(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<String> {
    let diagnostics = client::list_channel_ingress_diagnostics(endpoint, adapter_id, limit).await?;
    Ok(crate::format_channel_ingress_diagnostics(&diagnostics))
}

pub async fn run_channel_delivery_command(endpoint: String, limit: usize) -> Result<String> {
    let attempts = client::list_channel_delivery_attempts(endpoint, limit).await?;
    Ok(crate::format_channel_delivery_attempts(&attempts))
}

pub async fn run_channel_delivery_tick_command(endpoint: String, limit: usize) -> Result<String> {
    let snapshot = client::tick_channel_delivery(endpoint, limit).await?;
    Ok(crate::format_channel_delivery_tick_result(&snapshot))
}

pub async fn run_channel_transport_poll_command(
    endpoint: String,
    adapter_id: String,
    cursor: Option<String>,
    limit: usize,
) -> Result<String> {
    let snapshot = client::poll_channel_transport(endpoint, adapter_id, cursor, limit).await?;
    Ok(crate::format_channel_transport_poll_result(&snapshot))
}

pub async fn run_channel_transport_delivery_tick_command(
    endpoint: String,
    adapter_id: String,
    limit: usize,
) -> Result<String> {
    let snapshot = client::tick_channel_transport_delivery(endpoint, adapter_id, limit).await?;
    Ok(crate::format_channel_delivery_tick_result(&snapshot))
}

pub async fn run_feishu_check_command(endpoint: String, adapter_id: String) -> Result<String> {
    let snapshot = client::run_feishu_transport_check(endpoint, adapter_id).await?;
    Ok(crate::format_feishu_check(&snapshot))
}

pub async fn run_stewardship_goal_create_command(
    endpoint: String,
    title: String,
    success_criteria: String,
    stewardship_scope: String,
) -> Result<String> {
    let goal =
        client::create_stewardship_goal(endpoint, title, success_criteria, stewardship_scope)
            .await?
            .ok_or_else(|| anyhow::anyhow!("stewardship goal not created"))?;
    Ok(crate::format_stewardship_goals(&[goal]))
}

pub async fn run_stewardship_goal_list_command(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<String> {
    let goals = client::list_stewardship_goals(endpoint, state, limit).await?;
    Ok(crate::format_stewardship_goals(&goals))
}

pub async fn run_stewardship_goal_inspect_command(
    endpoint: String,
    goal_id: String,
) -> Result<String> {
    let goal = client::get_stewardship_goal(endpoint, goal_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("stewardship goal not found"))?;
    Ok(crate::format_stewardship_goals(&[goal]))
}

pub async fn run_stewardship_goal_close_command(
    endpoint: String,
    goal_id: String,
    reason: String,
) -> Result<String> {
    let goal = client::close_stewardship_goal(endpoint, goal_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("stewardship goal not found"))?;
    Ok(crate::format_stewardship_goals(&[goal]))
}

pub async fn run_follow_up_create_command(
    endpoint: String,
    goal_id: String,
    session_id: String,
    action_summary: String,
) -> Result<String> {
    let follow_up = client::create_follow_up(endpoint, goal_id, session_id, action_summary)
        .await?
        .ok_or_else(|| anyhow::anyhow!("follow-up not created"))?;
    Ok(crate::format_follow_ups(&[follow_up]))
}

pub async fn run_follow_up_list_command(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<String> {
    let follow_ups = client::list_follow_ups(endpoint, goal_id, limit).await?;
    Ok(crate::format_follow_ups(&follow_ups))
}

pub async fn run_follow_up_inspect_command(
    endpoint: String,
    follow_up_task_id: String,
) -> Result<String> {
    let follow_up = client::get_follow_up(endpoint, follow_up_task_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("follow-up not found"))?;
    Ok(crate::format_follow_ups(&[follow_up]))
}

pub async fn run_follow_up_cancel_command(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<String> {
    let follow_up = client::cancel_follow_up(endpoint, follow_up_task_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("follow-up not found"))?;
    Ok(crate::format_follow_ups(&[follow_up]))
}

pub async fn run_follow_up_explain_command(
    endpoint: String,
    follow_up_task_id: String,
) -> Result<String> {
    let explanation = client::explain_follow_up(endpoint, follow_up_task_id.clone()).await?;
    Ok(crate::format_follow_up_explanation(
        &follow_up_task_id,
        &explanation,
    ))
}

pub async fn run_trigger_create_time_command(
    endpoint: String,
    goal_id: String,
    follow_up_task_id: String,
    due_at: String,
) -> Result<String> {
    let trigger = client::create_watch_trigger(
        endpoint,
        goal_id,
        follow_up_task_id,
        "TIME".to_owned(),
        due_at,
        String::new(),
        String::new(),
        String::new(),
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("watch trigger not created"))?;
    Ok(crate::format_watch_triggers(&[trigger]))
}

pub async fn run_trigger_list_command(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<String> {
    let triggers = client::list_watch_triggers(endpoint, goal_id, limit).await?;
    Ok(crate::format_watch_triggers(&triggers))
}

pub async fn run_schedule_intent_create_command(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    natural_language: String,
    target_channel_id: Option<String>,
    allowed_tools: Vec<String>,
    required_autonomy_level: String,
) -> Result<String> {
    let intent = client::create_schedule_intent(
        endpoint,
        workspace_id,
        goal_id,
        natural_language,
        target_channel_id,
        allowed_tools,
        required_autonomy_level,
    )
    .await?;
    Ok(intent
        .map(|intent| crate::format_schedule_intents(&[intent]))
        .unwrap_or_default())
}

pub async fn run_schedule_intent_list_command(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<String> {
    let intents = client::list_schedule_intents(endpoint, workspace_id, state, limit).await?;
    Ok(crate::format_schedule_intents(&intents))
}

pub async fn run_schedule_intent_inspect_command(
    endpoint: String,
    schedule_intent_id: String,
) -> Result<String> {
    let intent = client::get_schedule_intent(endpoint, schedule_intent_id).await?;
    Ok(intent
        .map(|intent| crate::format_schedule_intents(&[intent]))
        .unwrap_or_default())
}

pub async fn run_schedule_intent_cancel_command(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<String> {
    let intent = client::cancel_schedule_intent(endpoint, schedule_intent_id, reason).await?;
    Ok(intent
        .map(|intent| crate::format_schedule_intents(&[intent]))
        .unwrap_or_default())
}

pub async fn run_schedule_preview_command(
    endpoint: String,
    schedule_intent_id: String,
    now: String,
) -> Result<String> {
    let preview = client::preview_schedule(endpoint, schedule_intent_id, now).await?;
    Ok(preview
        .map(|preview| crate::format_schedule_preview(&preview))
        .unwrap_or_default())
}

pub async fn run_schedule_upcoming_command(
    endpoint: String,
    workspace_id: String,
    now: String,
    limit: usize,
) -> Result<String> {
    let previews = client::list_upcoming_schedules(endpoint, workspace_id, now, limit).await?;
    Ok(crate::format_schedule_previews(&previews))
}

pub async fn run_schedule_approve_command(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<String> {
    let intent = client::approve_schedule_intent(endpoint, schedule_intent_id, reason).await?;
    Ok(intent
        .map(|intent| crate::format_schedule_intents(&[intent]))
        .unwrap_or_default())
}

pub async fn run_schedule_reject_command(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<String> {
    let intent = client::reject_schedule_intent(endpoint, schedule_intent_id, reason).await?;
    Ok(intent
        .map(|intent| crate::format_schedule_intents(&[intent]))
        .unwrap_or_default())
}

pub async fn run_schedule_activate_command(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<String> {
    let intent = client::activate_schedule_intent(endpoint, schedule_intent_id, reason).await?;
    Ok(intent
        .map(|intent| crate::format_schedule_intents(&[intent]))
        .unwrap_or_default())
}

pub async fn run_schedule_pause_command(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<String> {
    let trigger = client::pause_recurring_trigger(endpoint, watch_trigger_id, reason).await?;
    Ok(trigger
        .map(|trigger| crate::format_watch_triggers(&[trigger]))
        .unwrap_or_default())
}

pub async fn run_schedule_resume_command(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<String> {
    let trigger = client::resume_recurring_trigger(endpoint, watch_trigger_id, reason).await?;
    Ok(trigger
        .map(|trigger| crate::format_watch_triggers(&[trigger]))
        .unwrap_or_default())
}

pub async fn run_schedule_cancel_command(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<String> {
    let trigger = client::cancel_recurring_trigger(endpoint, watch_trigger_id, reason).await?;
    Ok(trigger
        .map(|trigger| crate::format_watch_triggers(&[trigger]))
        .unwrap_or_default())
}

pub async fn run_trigger_tick_command(endpoint: String, limit: usize) -> Result<String> {
    let evaluated = client::evaluate_follow_up_triggers(endpoint, limit).await?;
    Ok(format!(
        "fired_trigger_count: {}\nready_follow_up_count: {}\n",
        evaluated.fired_trigger_count, evaluated.ready_follow_up_count
    ))
}

pub async fn run_scheduled_automation_tick_command(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<String> {
    let snapshot = client::execute_scheduled_automation_runs(endpoint, workspace_id, limit).await?;
    Ok(crate::format_scheduled_automation_tick_result(&snapshot))
}

pub async fn run_scheduled_automation_list_command(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<String> {
    let runs = client::list_scheduled_automation_runs(endpoint, goal_id, limit).await?;
    Ok(crate::format_scheduled_automation_runs(&runs))
}

pub async fn run_trigger_resume_command(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<String> {
    let follow_up = client::manual_resume_follow_up(endpoint, follow_up_task_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("follow-up not found"))?;
    Ok(crate::format_follow_ups(&[follow_up]))
}

pub async fn run_follow_up_draft_resume_command(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<String> {
    let draft = client::draft_resume_follow_up(endpoint, follow_up_task_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("follow-up draft not created"))?;
    Ok(crate::format_draft_follow_up_resume(&draft))
}

pub async fn run_goal_memory_list_command(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<String> {
    let links = client::list_goal_memory_links(endpoint, goal_id, limit).await?;
    Ok(crate::format_goal_memory_links(&links))
}

pub async fn run_memory_evidence_list_command(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    limit: usize,
) -> Result<String> {
    let chunks =
        client::list_memory_evidence(endpoint, workspace_id, goal_id, session_id, scope, limit)
            .await?;
    Ok(crate::format_memory_evidence(&chunks))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_memory_recall_command(
    endpoint: String,
    workspace_id: String,
    session_id: Option<String>,
    query_text: String,
    scopes: Vec<String>,
    limit: usize,
    min_score: Option<u32>,
    char_budget: Option<usize>,
) -> Result<String> {
    run_memory_recall_command_with_options(
        endpoint,
        workspace_id,
        session_id,
        query_text,
        scopes,
        limit,
        min_score,
        char_budget,
        false,
    )
    .await
}

pub async fn run_memory_importance_list_command(
    endpoint: String,
    workspace_id: String,
    review_state: Option<String>,
    limit: usize,
) -> Result<String> {
    let records =
        client::list_memory_importance(endpoint, workspace_id, review_state, limit).await?;
    Ok(crate::format_memory_importance_records(&records))
}

pub async fn run_memory_quality_command(endpoint: String, workspace_id: String) -> Result<String> {
    let snapshot = client::get_memory_quality(endpoint, workspace_id).await?;
    Ok(crate::format_memory_quality_snapshot(&snapshot))
}

pub async fn run_memory_importance_commit_command(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    operator_note: String,
) -> Result<String> {
    let record =
        client::commit_memory_importance(endpoint, workspace_id, memory_id, operator_note).await?;
    Ok(crate::format_memory_importance_records(&[record]))
}

pub async fn run_memory_importance_override_command(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    tag: String,
    operator_note: String,
) -> Result<String> {
    let record =
        client::override_memory_importance(endpoint, workspace_id, memory_id, tag, operator_note)
            .await?;
    Ok(crate::format_memory_importance_records(&[record]))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_memory_recall_command_with_options(
    endpoint: String,
    workspace_id: String,
    session_id: Option<String>,
    query_text: String,
    scopes: Vec<String>,
    limit: usize,
    min_score: Option<u32>,
    char_budget: Option<usize>,
    verbose_breakdown: bool,
) -> Result<String> {
    let snapshot = client::recall_memory_on_demand(
        endpoint,
        workspace_id,
        session_id,
        query_text,
        scopes,
        limit,
        min_score,
        char_budget,
    )
    .await?;
    Ok(crate::format_memory_recall_on_demand_with_options(
        &snapshot,
        verbose_breakdown,
    ))
}

pub async fn run_aggregated_diagnostics_command(
    endpoint: String,
    session_id: Option<String>,
    goal_id: Option<String>,
    channel_adapter_id: Option<String>,
    limit: usize,
) -> Result<String> {
    let snapshot = client::fetch_aggregated_diagnostics(
        endpoint,
        session_id,
        goal_id,
        channel_adapter_id,
        limit,
    )
    .await?;
    Ok(crate::format_aggregated_diagnostics(&snapshot))
}

pub async fn run_reduction_metrics_command(
    endpoint: String,
    workspace_id: String,
    window_start_unix_secs: i64,
    window_end_unix_secs: i64,
) -> Result<String> {
    let rollups = client::fetch_workspace_reduction_metrics(
        endpoint,
        workspace_id,
        window_start_unix_secs,
        window_end_unix_secs,
    )
    .await?;
    Ok(crate::format_reduction_metrics_rollups(&rollups))
}

pub async fn run_canary_promotion_record_command(
    endpoint: String,
    input: client::RecordCanaryPromotionAssessmentInput,
) -> Result<String> {
    let record = client::record_canary_promotion_assessment(endpoint, input).await?;
    Ok(crate::format_canary_promotion_records(&[record]))
}

pub async fn run_canary_promotion_get_command(
    endpoint: String,
    record_id: String,
) -> Result<String> {
    let records = client::get_canary_promotion_assessment(endpoint, record_id)
        .await?
        .into_iter()
        .collect::<Vec<_>>();
    Ok(crate::format_canary_promotion_records(&records))
}

pub async fn run_canary_promotion_list_command(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<String> {
    let records = client::list_canary_promotion_assessments(endpoint, workspace_id, limit).await?;
    Ok(crate::format_canary_promotion_records(&records))
}

pub async fn run_readiness_command(
    endpoint: String,
    command: client::ReadinessCommand,
    json: bool,
) -> Result<String> {
    let snapshot = client::get_readiness(endpoint, command).await?;
    if json {
        crate::format_readiness_json(&snapshot)
    } else {
        Ok(crate::format_readiness(&snapshot))
    }
}

pub async fn run_autonomy_level_set_command(
    endpoint: String,
    workspace_id: String,
    level: String,
) -> Result<String> {
    let snapshot = client::set_autonomy_level(endpoint, workspace_id, level).await?;
    Ok(crate::format_autonomy_level(&snapshot))
}

pub async fn run_autonomy_level_get_command(
    endpoint: String,
    workspace_id: String,
) -> Result<String> {
    let snapshot = client::get_autonomy_level(endpoint, workspace_id).await?;
    Ok(crate::format_autonomy_level(&snapshot))
}

pub async fn run_delegation_grant_command(
    endpoint: String,
    request: client::GrantDelegationScopeCommand,
) -> Result<String> {
    let scope = client::grant_delegation_scope(endpoint, request).await?;
    Ok(crate::format_delegation_scopes(&[scope]))
}

pub async fn run_delegation_list_command(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<String> {
    let scopes = client::list_delegation_scopes(endpoint, workspace_id, state, limit).await?;
    Ok(crate::format_delegation_scopes(&scopes))
}

pub async fn run_delegation_revoke_command(
    endpoint: String,
    delegation_scope_id: String,
    reason: String,
) -> Result<String> {
    let scope = client::revoke_delegation_scope(endpoint, delegation_scope_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("delegation scope not found"))?;
    Ok(crate::format_delegation_scopes(&[scope]))
}

pub async fn run_autonomy_decide_command(
    endpoint: String,
    request: client::DecideAutonomyCommand,
) -> Result<String> {
    let decision = client::decide_autonomy(endpoint, request).await?;
    Ok(crate::format_autonomy_decision(&decision))
}

pub async fn run_autonomy_audit_list_command(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<String> {
    let events = client::list_autonomy_audit_events(endpoint, workspace_id, limit).await?;
    Ok(crate::format_autonomy_audit_events(&events))
}

pub async fn run_start_session_command(endpoint: String) -> Result<String> {
    let snapshot = client::start_session(endpoint).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "state: {state}\n",
            "workspace_id: {workspace_id}\n",
            "runtime_event_count: {runtime_event_count}\n",
            "last_event_type: {last_event_type}\n"
        ),
        session_id = snapshot.session_id,
        state = snapshot.lifecycle_state,
        workspace_id = snapshot.workspace_id,
        runtime_event_count = snapshot.runtime_event_count,
        last_event_type = snapshot.last_event_type,
    ))
}

pub async fn run_prompt_command(
    endpoint: String,
    session_id: String,
    prompt_text: String,
) -> Result<String> {
    run_prompt_command_with_skills(endpoint, session_id, prompt_text, Vec::new()).await
}

pub async fn run_provider_status_command(endpoint: String) -> Result<String> {
    let snapshot = client::get_provider_status(endpoint).await?;
    Ok(crate::format_provider_status(&snapshot))
}

pub async fn run_models_command(endpoint: String) -> Result<String> {
    let models = client::list_models(endpoint).await?;
    Ok(crate::format_models(&models))
}

pub async fn run_switch_model_command(endpoint: String, model: String) -> Result<String> {
    let snapshot = client::switch_model(endpoint, model).await?;
    Ok(crate::format_provider_status(&snapshot))
}

pub async fn run_provider_profiles_command(endpoint: String) -> Result<String> {
    let (active_profile_name, profiles) = client::list_provider_profiles(endpoint).await?;
    Ok(crate::format_provider_profiles(
        &active_profile_name,
        &profiles,
    ))
}

pub async fn run_external_source_trust_command(endpoint: String) -> Result<String> {
    let policies = client::list_external_source_trust_policies(endpoint).await?;
    Ok(crate::format_external_source_trust_policies(&policies))
}

pub async fn run_external_source_trust_upsert_command(
    endpoint: String,
    request: client::ExternalSourceTrustUpsertRequest,
) -> Result<String> {
    let policy = client::upsert_external_source_trust_policy(endpoint, request).await?;
    Ok(crate::format_external_source_trust_policies(&[policy]))
}

pub async fn run_switch_provider_profile_command(
    endpoint: String,
    profile_name: String,
) -> Result<String> {
    let snapshot = client::switch_provider_profile(endpoint, profile_name).await?;
    let active_profile_name = snapshot.profile_name.clone();
    Ok(crate::format_provider_profiles(
        &active_profile_name,
        &[snapshot],
    ))
}

pub async fn run_provider_check_command(
    endpoint: String,
    profile_name: Option<String>,
) -> Result<String> {
    let snapshot = client::check_provider_profile(endpoint, profile_name).await?;
    Ok(crate::format_provider_check(&snapshot))
}

pub async fn run_prompt_command_with_skills(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<String> {
    let snapshot =
        client::submit_prompt_with_skills(endpoint, session_id, prompt_text, skill_names).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "task_id: {task_id}\n",
            "task_state: {task_state}\n",
            "approval_request_id: {approval_request_id}\n",
            "approval_state: {approval_state}\n",
            "background_job_id: {background_job_id}\n",
            "background_state: {background_state}\n",
            "skills: {skills}\n",
            "assistant: {assistant}\n"
        ),
        session_id = snapshot.session_id,
        task_id = snapshot.task_id,
        task_state = snapshot.task_lifecycle_state,
        approval_request_id = snapshot.approval_request_id,
        approval_state = snapshot.approval_request_state,
        background_job_id = snapshot.background_job_id,
        background_state = snapshot.background_job_state,
        skills = snapshot.applied_skills.join(","),
        assistant = snapshot.assistant_text,
    ))
}

pub async fn run_streaming_prompt_command_with_skills(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
    stream_limit: usize,
) -> Result<String> {
    let context = crate::dispatch::CommandContext::from_endpoint(endpoint)?;
    let outcome = crate::dispatch::submit_streamed_prompt(
        &context,
        session_id,
        prompt_text,
        skill_names,
        zen_agent_client::ChatEventLoopConfig {
            batch_limit: stream_limit.clamp(1, 256),
            ..Default::default()
        },
    )
    .await
    .map_err(anyhow::Error::new)?;
    let mut lines = outcome
        .events
        .iter()
        .filter_map(|event| event.data["rendered"].as_str())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    lines.push(format!(
        "assistant: {}",
        outcome.payload.data["assistant_text"]
            .as_str()
            .unwrap_or_default()
    ));
    Ok(lines.join("\n"))
}

pub async fn run_prompt_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<String> {
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_prompt_command_with_skills(endpoint, session_id, prompt_text, skill_names).await
}

pub async fn run_approve_command(
    endpoint: String,
    approval_request_id: String,
    note: String,
) -> Result<String> {
    run_approve_command_with_scope(
        endpoint,
        approval_request_id,
        note,
        client::ApprovalScopeSnapshot::Once,
    )
    .await
}

pub async fn run_approve_command_with_scope(
    endpoint: String,
    approval_request_id: String,
    note: String,
    approval_scope: client::ApprovalScopeSnapshot,
) -> Result<String> {
    let snapshot = client::respond_approval_scoped(
        endpoint.clone(),
        client::ScopedApprovalResponseRequest {
            approval_request_id,
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "approve".to_owned(),
            note,
            approval_scope,
        },
    )
    .await?;
    format_approval_response(endpoint, snapshot).await
}

pub async fn run_approve_command_with_remember(
    endpoint: String,
    approval_request_id: String,
    note: String,
    remember: bool,
) -> Result<String> {
    crate::run_approval_command(
        endpoint,
        approval_request_id,
        "approve".to_owned(),
        note,
        remember,
    )
    .await
}

pub async fn run_deny_command(
    endpoint: String,
    approval_request_id: String,
    note: String,
) -> Result<String> {
    crate::run_approval_command(
        endpoint,
        approval_request_id,
        "deny".to_owned(),
        note,
        false,
    )
    .await
}

pub async fn run_status_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_status_command(endpoint).await
}

pub async fn run_extensions_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_extensions_command(endpoint).await
}

pub async fn run_compatibility_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_compatibility_command(endpoint).await
}

pub async fn run_gateway_send_command(
    endpoint: String,
    gateway_name: String,
    external_thread_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<String> {
    let snapshot = client::submit_gateway_prompt(
        endpoint,
        gateway_name.clone(),
        external_thread_id.clone(),
        prompt_text,
        skill_names,
    )
    .await?;

    Ok(format!(
        concat!(
            "gateway: {gateway}\n",
            "thread: {thread}\n",
            "session_id: {session_id}\n",
            "task_id: {task_id}\n",
            "created_session: {created_session}\n",
            "task_state: {task_state}\n",
            "skills: {skills}\n"
        ),
        gateway = gateway_name,
        thread = external_thread_id,
        session_id = snapshot.session_id,
        task_id = snapshot.task_id,
        created_session = snapshot.created_session,
        task_state = snapshot.task_lifecycle_state,
        skills = snapshot.applied_skills.join(","),
    ))
}

pub async fn run_transcript_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::fetch_session_transcript(endpoint, session_id).await?;
    let lines = snapshot
        .items
        .into_iter()
        .map(|item| format!("{}: {}", item.role, item.text))
        .collect::<Vec<_>>();
    Ok(lines.join("\n"))
}

pub async fn run_transcript_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
) -> Result<String> {
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_transcript_command(endpoint, session_id).await
}

pub async fn run_watch_events_command(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    replay_limit: u32,
    limit: usize,
) -> Result<String> {
    let events = client::watch_session_events_until(
        endpoint,
        session_id,
        after_sequence_no,
        replay_limit,
        limit,
    )
    .await?;
    let lines = events
        .iter()
        .map(crate::format_runtime_event_line)
        .collect::<Vec<_>>();
    Ok(lines.join("\n"))
}

pub async fn run_inspect_session_command(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let snapshot =
        client::get_session_diagnostics(endpoint, session_id, after_sequence_no, limit).await?;
    let latest_task_id = snapshot
        .latest_task
        .as_ref()
        .map(|task| task.task_id.as_str())
        .unwrap_or("");
    let latest_task_state = snapshot
        .latest_task
        .as_ref()
        .map(|task| task.lifecycle_state.as_str())
        .unwrap_or("");
    let latest_approval_id = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.approval_request_id.as_str())
        .unwrap_or("");
    let latest_approval_state = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.approval_state.as_str())
        .unwrap_or("");
    let latest_approval_command = snapshot
        .latest_approval
        .as_ref()
        .and_then(|approval| approval.command.as_deref())
        .unwrap_or("");
    let latest_approval_path = snapshot
        .latest_approval
        .as_ref()
        .and_then(|approval| approval.path.as_deref())
        .unwrap_or("");
    let latest_approval_workspace_root = snapshot
        .latest_approval
        .as_ref()
        .and_then(|approval| approval.workspace_root.as_deref())
        .unwrap_or("");
    let latest_approval_sandbox_profile = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.sandbox_profile_name.as_str())
        .unwrap_or("");
    let latest_approval_estimated_tool_units = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.estimated_tool_units)
        .unwrap_or_default();
    let latest_approval_risk_reason = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.risk_reason.as_str())
        .unwrap_or("");
    let latest_approval_pattern_key = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.pattern_key.as_str())
        .unwrap_or("");
    let latest_approval_operator_explanation = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.operator_explanation.as_str())
        .unwrap_or("");
    let latest_approval_remembered_decision_state = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.remembered_decision_state.as_str())
        .unwrap_or("");
    let latest_approval_note = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.resolution_note.as_str())
        .unwrap_or("");
    let latest_background_state = snapshot
        .latest_background_job
        .as_ref()
        .map(|job| job.lifecycle_state.as_str())
        .unwrap_or("");
    let latest_background_job_id = snapshot
        .latest_background_job
        .as_ref()
        .map(|job| job.background_job_id.as_str())
        .unwrap_or("");
    let diagnostics = crate::format_diagnostics(&snapshot);
    let runtime_events = snapshot
        .runtime_events
        .into_iter()
        .map(|event| format!("{} {}", event.sequence_no, event.event_type))
        .collect::<Vec<_>>()
        .join("\n");

    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "state: {state}\n",
            "latest_task_id: {latest_task_id}\n",
            "latest_task_state: {latest_task_state}\n",
            "latest_approval_id: {latest_approval_id}\n",
            "latest_approval_state: {latest_approval_state}\n",
            "latest_approval_note: {latest_approval_note}\n",
            "command: {latest_approval_command}\n",
            "path: {latest_approval_path}\n",
            "workspace_root: {latest_approval_workspace_root}\n",
            "sandbox_profile: {latest_approval_sandbox_profile}\n",
            "estimated_tool_units: {latest_approval_estimated_tool_units}\n",
            "risk_reason: {latest_approval_risk_reason}\n",
            "pattern_key: {latest_approval_pattern_key}\n",
            "operator_explanation: {latest_approval_operator_explanation}\n",
            "remembered_decision_state: {latest_approval_remembered_decision_state}\n",
            "latest_background_job_id: {latest_background_job_id}\n",
            "latest_background_job_state: {latest_background_state}\n",
            "consumed_tool_units: {consumed_tool_units}\n",
            "max_tool_units: {max_tool_units}\n",
            "{diagnostics}",
            "runtime_events:\n{runtime_events}\n"
        ),
        session_id = snapshot.session.session_id,
        state = snapshot.session.lifecycle_state,
        latest_task_id = latest_task_id,
        latest_task_state = latest_task_state,
        latest_approval_id = latest_approval_id,
        latest_approval_state = latest_approval_state,
        latest_approval_note = latest_approval_note,
        latest_approval_command = latest_approval_command,
        latest_approval_path = latest_approval_path,
        latest_approval_workspace_root = latest_approval_workspace_root,
        latest_approval_sandbox_profile = latest_approval_sandbox_profile,
        latest_approval_estimated_tool_units = latest_approval_estimated_tool_units,
        latest_approval_risk_reason = latest_approval_risk_reason,
        latest_approval_pattern_key = latest_approval_pattern_key,
        latest_approval_operator_explanation = latest_approval_operator_explanation,
        latest_approval_remembered_decision_state = latest_approval_remembered_decision_state,
        latest_background_job_id = latest_background_job_id,
        latest_background_state = latest_background_state,
        consumed_tool_units = snapshot.budget_usage.consumed_tool_units,
        max_tool_units = snapshot.budget_usage.max_tool_units,
        diagnostics = diagnostics,
        runtime_events = runtime_events,
    ))
}

pub async fn run_remembered_approvals_command(endpoint: String) -> Result<String> {
    let decisions = client::list_remembered_approvals(endpoint).await?;
    Ok(decisions
        .into_iter()
        .map(|decision| {
            format!(
                concat!(
                    "remembered_approval_id: {remembered_approval_id}\n",
                    "profile_id: {profile_id}\n",
                    "pattern_key: {pattern_key}\n",
                    "decision: {decision}\n",
                    "note: {note}\n",
                    "created_at: {created_at}\n"
                ),
                remembered_approval_id = decision.remembered_approval_id,
                profile_id = decision.profile_id,
                pattern_key = decision.pattern_key,
                decision = decision.decision,
                note = decision.note,
                created_at = decision.created_at,
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub async fn run_profile_list_command(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<String> {
    let facts = client::list_profile_facts(endpoint, state, limit).await?;
    Ok(crate::format_profile_facts(&facts))
}

pub async fn run_profile_get_command(endpoint: String, profile_fact_id: String) -> Result<String> {
    let fact = client::get_profile_fact(endpoint, profile_fact_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("profile fact not found"))?;
    Ok(crate::format_profile_facts(&[fact]))
}

pub async fn run_profile_explain_command(
    endpoint: String,
    profile_fact_id: String,
) -> Result<String> {
    let explanation = client::explain_profile_fact(endpoint, profile_fact_id).await?;
    Ok(crate::format_profile_explanation(
        &explanation.profile_fact_id,
        &explanation.explanation,
        &explanation.source_experience_ids,
    ))
}

pub async fn run_profile_disable_command(
    endpoint: String,
    profile_fact_id: String,
    reason: String,
) -> Result<String> {
    let fact = client::disable_profile_fact(endpoint, profile_fact_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("profile fact not found"))?;
    Ok(crate::format_profile_facts(&[fact]))
}

pub async fn run_profile_reset_command(endpoint: String) -> Result<String> {
    let reset_count = client::reset_profile_facts(endpoint).await?;
    Ok(format!("reset_count: {reset_count}\n"))
}

pub async fn run_skill_candidate_list_command(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<String> {
    let candidates = client::list_skill_candidates(endpoint, state, limit).await?;
    Ok(crate::format_skill_candidate_list(&candidates))
}

pub async fn run_skill_candidate_get_command(
    endpoint: String,
    skill_candidate_id: String,
) -> Result<String> {
    let candidate = client::get_skill_candidate(endpoint, skill_candidate_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill candidate not found"))?;
    Ok(crate::format_skill_candidate_list(&[candidate]))
}

pub async fn run_skill_candidate_review_command(
    endpoint: String,
    skill_candidate_id: String,
    decision: String,
    note: String,
) -> Result<String> {
    let candidate = client::review_skill_candidate(endpoint, skill_candidate_id, decision, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill candidate not found"))?;
    Ok(crate::format_skill_candidate_list(&[candidate]))
}

pub async fn run_learning_intent_list_command(
    endpoint: String,
    state_filter: Option<String>,
    limit: usize,
) -> Result<String> {
    let intents = client::list_learning_intents(endpoint, state_filter, limit).await?;
    Ok(crate::format_learning_intents(&intents))
}

pub async fn run_learning_intent_review_command(
    endpoint: String,
    learning_intent_id: String,
    decision: String,
    reviewed_by: String,
    review_note: String,
) -> Result<String> {
    let intent = client::review_learning_intent(
        endpoint,
        learning_intent_id,
        decision,
        reviewed_by,
        review_note,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("learning intent not found"))?;
    Ok(crate::format_learning_intents(&[intent]))
}

pub async fn run_learning_intent_route_command(
    endpoint: String,
    learning_intent_id: String,
    operator_id: String,
    route_note: String,
) -> Result<String> {
    let intent =
        client::route_learning_intent(endpoint, learning_intent_id, operator_id, route_note)
            .await?
            .ok_or_else(|| anyhow::anyhow!("learning intent not found"))?;
    Ok(crate::format_learning_intents(&[intent]))
}

pub async fn run_skill_lifecycle_import_command(
    endpoint: String,
    skill_candidate_id: String,
    note: String,
) -> Result<String> {
    let entry = client::import_skill_candidate(endpoint, skill_candidate_id, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill candidate not found"))?;
    Ok(crate::format_skill_registry_entries(&[entry]))
}

pub async fn run_skill_lifecycle_import_package_command(
    endpoint: String,
    skill_name: String,
    note: String,
) -> Result<String> {
    let entry = client::import_skill_package(endpoint, skill_name, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill package not found"))?;
    Ok(crate::format_skill_registry_entries(&[entry]))
}

pub async fn run_skill_lifecycle_export_package_command(
    endpoint: String,
    skill_registry_entry_id: String,
    target_package_dir: Option<String>,
    overwrite: bool,
    note: String,
) -> Result<String> {
    let export = client::export_skill_package(
        endpoint,
        skill_registry_entry_id,
        target_package_dir,
        overwrite,
        note,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("skill registry entry not found"))?;
    Ok(crate::format_skill_package_export(&export))
}

pub async fn run_skill_lifecycle_list_command(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<String> {
    let entries = client::list_skill_registry_entries(endpoint, state, limit).await?;
    Ok(crate::format_skill_registry_entries(&entries))
}

pub async fn run_skill_lifecycle_activate_command(
    endpoint: String,
    skill_registry_entry_id: String,
    skill_version_id: String,
) -> Result<String> {
    let entry = client::activate_skill_version(endpoint, skill_registry_entry_id, skill_version_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill registry entry not found"))?;
    Ok(crate::format_skill_registry_entries(&[entry]))
}

pub async fn run_skill_lifecycle_disable_command(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<String> {
    let entry = client::disable_skill_registry_entry(endpoint, skill_registry_entry_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill registry entry not found"))?;
    Ok(crate::format_skill_registry_entries(&[entry]))
}

pub async fn run_skill_lifecycle_retire_command(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<String> {
    let entry = client::retire_skill_registry_entry(endpoint, skill_registry_entry_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("skill registry entry not found"))?;
    Ok(crate::format_skill_registry_entries(&[entry]))
}

pub async fn run_skill_lifecycle_rollback_command(
    endpoint: String,
    skill_registry_entry_id: String,
    target_skill_version_id: String,
) -> Result<String> {
    let entry = client::rollback_skill_registry_entry(
        endpoint,
        skill_registry_entry_id,
        target_skill_version_id,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("skill registry entry not found"))?;
    Ok(crate::format_skill_registry_entries(&[entry]))
}

pub async fn run_revoke_remembered_approval_command(
    endpoint: String,
    remembered_approval_id: String,
) -> Result<String> {
    let revoked =
        client::revoke_remembered_approval(endpoint, remembered_approval_id.clone()).await?;
    Ok(format!(
        "remembered_approval_id: {remembered_approval_id}\nrevoked: {revoked}\n"
    ))
}

pub async fn run_inspect_session_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_inspect_session_command(endpoint, session_id, after_sequence_no, limit).await
}

pub async fn run_interrupt_session_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::interrupt_session(endpoint, session_id).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "state: {lifecycle_state}\n",
            "lifecycle_state: {lifecycle_state}\n",
            "last_event_type: {last_event_type}\n"
        ),
        session_id = snapshot.session_id,
        lifecycle_state = snapshot.lifecycle_state,
        last_event_type = snapshot.last_event_type,
    ))
}

pub async fn run_resume_session_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::resume_session(endpoint, session_id).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "state: {lifecycle_state}\n",
            "lifecycle_state: {lifecycle_state}\n",
            "last_event_type: {last_event_type}\n"
        ),
        session_id = snapshot.session_id,
        lifecycle_state = snapshot.lifecycle_state,
        last_event_type = snapshot.last_event_type,
    ))
}

pub async fn run_tasks_command(endpoint: String) -> Result<String> {
    let tasks = client::list_tasks(endpoint).await?;
    let mut session = zen_agent_presentation::ProjectionSession::new("cli:tasks");
    let document = zen_agent_presentation::project_tasks(&tasks, &mut session);
    crate::output::presentation::format_tasks(&document).map_err(anyhow::Error::msg)
}

pub async fn run_status_json_command(endpoint: String) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    crate::output::success_envelope(crate::status_json_value(snapshot))
}

pub async fn run_tasks_json_command(endpoint: String) -> Result<String> {
    let tasks = client::list_tasks(endpoint).await?;
    crate::output::success_envelope(crate::tasks_json_value(tasks))
}

pub async fn run_transcript_json_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::fetch_session_transcript(endpoint, session_id).await?;
    crate::output::success_envelope(crate::transcript_json_value(snapshot))
}

pub async fn run_inspect_session_json_command(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let snapshot =
        client::get_session_diagnostics(endpoint, session_id, after_sequence_no, limit).await?;
    crate::output::success_envelope(crate::session_diagnostics_json_value(snapshot))
}

pub async fn run_inspect_task_json_command(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let snapshot =
        client::get_task_diagnostics(endpoint, task_id, after_sequence_no, limit).await?;
    crate::output::success_envelope(crate::task_diagnostics_json_value(snapshot))
}

pub async fn run_task_graph_list_command(endpoint: String, limit: usize) -> Result<String> {
    let graphs = client::list_task_graphs(endpoint, limit).await?;
    Ok(graphs
        .iter()
        .map(crate::format_task_graph)
        .collect::<Vec<_>>()
        .join("\n\n"))
}

pub async fn run_task_graph_inspect_command(endpoint: String, task_id: String) -> Result<String> {
    let graph = client::get_task_graph(endpoint, task_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("task graph not found"))?;
    Ok(crate::format_task_graph(&graph))
}

pub async fn run_task_graph_plan_create_command(
    endpoint: String,
    command: client::CreateDelegatedTaskPlanCommand,
) -> Result<String> {
    let plan = client::create_delegated_task_plan(endpoint, command)
        .await?
        .ok_or_else(|| anyhow::anyhow!("delegated task plan not created"))?;
    Ok(crate::format_delegated_task_plan(&plan))
}

pub async fn run_task_graph_plan_review_command(
    endpoint: String,
    plan_id: String,
    decision: String,
    reason: String,
) -> Result<String> {
    let plan = client::review_delegated_task_plan(endpoint, plan_id, decision, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("delegated task plan not reviewed"))?;
    Ok(crate::format_delegated_task_plan(&plan))
}

pub async fn run_task_graph_cancel_child_command(
    endpoint: String,
    child_task_id: String,
    note: String,
) -> Result<String> {
    let graph = client::cancel_child_task_graph(endpoint, child_task_id, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("task graph not found"))?;
    Ok(crate::format_task_graph(&graph))
}

pub async fn run_task_graph_cancel_command(
    endpoint: String,
    root_task_id: String,
    note: String,
) -> Result<String> {
    let graph = client::cancel_task_graph(endpoint, root_task_id, note)
        .await?
        .ok_or_else(|| anyhow::anyhow!("task graph not found"))?;
    Ok(crate::format_task_graph(&graph))
}

pub async fn run_task_graph_resume_parent_command(
    endpoint: String,
    parent_task_id: String,
    reason: String,
) -> Result<String> {
    let projection = client::resume_parent_from_task_graph(endpoint, parent_task_id, reason)
        .await?
        .ok_or_else(|| anyhow::anyhow!("task graph resume projection not found"))?;
    Ok(crate::format_task_graph_resume_projection(&projection))
}

pub async fn run_task_command(endpoint: String, task_id: String) -> Result<String> {
    let task = client::get_task(endpoint, task_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("task not found"))?;
    format_task_snapshot(task)
}

pub(crate) fn format_task_snapshot(task: client::TaskSnapshot) -> Result<String> {
    Ok(format!(
        concat!(
            "task_id: {task_id}\n",
            "session_id: {session_id}\n",
            "state: {state}\n",
            "input: {input}\n",
            "last_event_type: {last_event_type}\n",
            "latest_approval_request_id: {approval_id}\n",
            "latest_approval_request_state: {approval_state}\n",
            "latest_background_job_id: {background_job_id}\n",
            "latest_background_job_state: {background_state}\n"
        ),
        task_id = task.task_id,
        session_id = task.session_id,
        state = task.lifecycle_state,
        input = task.input_text,
        last_event_type = task.last_event_type,
        approval_id = task.latest_approval_request_id,
        approval_state = task.latest_approval_request_state,
        background_job_id = task.latest_background_job_id,
        background_state = task.latest_background_job_state,
    ))
}

pub async fn run_inspect_task_command(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let snapshot =
        client::get_task_diagnostics(endpoint, task_id, after_sequence_no, limit).await?;
    format_task_diagnostics_snapshot(snapshot)
}

pub(crate) fn format_task_diagnostics_snapshot(
    snapshot: client::TaskDiagnosticsSnapshot,
) -> Result<String> {
    let latest_approval_state = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.approval_state.as_str())
        .unwrap_or("");
    let latest_approval_command = snapshot
        .latest_approval
        .as_ref()
        .and_then(|approval| approval.command.as_deref())
        .unwrap_or("");
    let latest_approval_path = snapshot
        .latest_approval
        .as_ref()
        .and_then(|approval| approval.path.as_deref())
        .unwrap_or("");
    let latest_approval_workspace_root = snapshot
        .latest_approval
        .as_ref()
        .and_then(|approval| approval.workspace_root.as_deref())
        .unwrap_or("");
    let latest_approval_sandbox_profile = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.sandbox_profile_name.as_str())
        .unwrap_or("");
    let latest_approval_estimated_tool_units = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.estimated_tool_units)
        .unwrap_or_default();
    let latest_approval_risk_reason = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.risk_reason.as_str())
        .unwrap_or("");
    let latest_approval_pattern_key = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.pattern_key.as_str())
        .unwrap_or("");
    let latest_approval_operator_explanation = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.operator_explanation.as_str())
        .unwrap_or("");
    let latest_approval_remembered_decision_state = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.remembered_decision_state.as_str())
        .unwrap_or("");
    let background_jobs = snapshot
        .background_jobs
        .into_iter()
        .map(|job| format!("- {} {}", job.job_type, job.lifecycle_state))
        .collect::<Vec<_>>()
        .join("\n");
    let mut tool_projection_session =
        zen_agent_presentation::ProjectionSession::new("cli:task-tool-calls");
    let tool_calls = snapshot
        .tool_calls
        .iter()
        .map(|call| {
            let document =
                zen_agent_presentation::project_tool_call(call, &mut tool_projection_session);
            crate::output::presentation::format_tool_call_list_item(&document)
                .expect("tool projector must emit a tool call block")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let task_events = snapshot
        .task_events
        .into_iter()
        .map(|event| format!("{} {}", event.sequence_no, event.event_type))
        .collect::<Vec<_>>()
        .join("\n");
    let channel_prompt_evidence = snapshot
        .channel_prompt_evidence
        .as_ref()
        .map(|evidence| {
            format!(
                concat!(
                    "channel_source.adapter_id: {}\n",
                    "channel_source.channel_kind: {}\n",
                    "channel_source.risk_class: {}\n",
                    "channel_source.external_message_id: {}\n",
                    "channel_source.external_thread_id: {}\n",
                    "channel_source.external_user_id: {}\n",
                    "channel_source.binding_state: {}\n",
                    "channel_source.identity_binding_id: {}\n",
                    "channel_source.thread_binding_id: {}\n",
                    "channel_source.attachment_skipped_reason: {}\n",
                    "channel_source.ingress_diagnostic_id: {}\n",
                    "channel_source.source_ingress_event_id: {}\n",
                    "channel_source.delivery_target: {}\n"
                ),
                evidence.adapter_id,
                evidence.channel_kind,
                evidence.risk_class,
                evidence.external_message_id,
                evidence.external_thread_id,
                evidence.external_user_id,
                evidence.binding_state,
                evidence.identity_binding_id,
                evidence.thread_binding_id,
                evidence.attachment_skipped_reason,
                evidence.ingress_diagnostic_id,
                evidence.source_ingress_event_id,
                evidence.delivery_target,
            )
        })
        .unwrap_or_default();
    let draft_follow_up_resume = snapshot
        .draft_follow_up_resume
        .as_ref()
        .map(|draft| {
            format!(
                concat!(
                    "draft_follow_up.follow_up_task_id: {}\n",
                    "draft_follow_up.goal_id: {}\n",
                    "draft_follow_up.source_session_id: {}\n",
                    "draft_follow_up.status: {}\n",
                    "draft_follow_up.autonomy_decision_kind: {}\n",
                    "draft_follow_up.draft_task_id: {}\n",
                    "draft_follow_up.blocked_reason: {}\n",
                    "draft_follow_up.delegation_scope_id: {}\n",
                    "draft_follow_up.channel_adapter_id: {}\n",
                    "draft_follow_up.external_thread_id: {}\n",
                    "draft_follow_up.source_channel_message_id: {}\n",
                    "draft_follow_up.trigger_evidence: {}\n"
                ),
                draft.follow_up_task_id,
                draft.goal_id,
                draft.source_session_id,
                draft.status,
                draft.autonomy_decision_kind,
                draft.draft_task_id,
                draft.blocked_reason,
                draft.delegation_scope_id,
                draft.channel_adapter_id,
                draft.external_thread_id,
                draft.source_channel_message_id,
                draft.trigger_evidence,
            )
        })
        .unwrap_or_default();

    Ok(format!(
        concat!(
            "task_id: {task_id}\n",
            "session_id: {session_id}\n",
            "state: {state}\n",
            "latest_approval_state: {latest_approval_state}\n",
            "command: {latest_approval_command}\n",
            "path: {latest_approval_path}\n",
            "workspace_root: {latest_approval_workspace_root}\n",
            "sandbox_profile: {latest_approval_sandbox_profile}\n",
            "estimated_tool_units: {latest_approval_estimated_tool_units}\n",
            "risk_reason: {latest_approval_risk_reason}\n",
            "pattern_key: {latest_approval_pattern_key}\n",
            "operator_explanation: {latest_approval_operator_explanation}\n",
            "remembered_decision_state: {latest_approval_remembered_decision_state}\n",
            "latest_failure_chain: {latest_failure_chain}\n",
            "latest_stuck_reason: {latest_stuck_reason}\n",
            "latest_recovery_path: {latest_recovery_path}\n",
            "latest_replay_rebuild_source: {latest_replay_rebuild_source}\n",
            "{channel_prompt_evidence}",
            "{draft_follow_up_resume}",
            "background_jobs:\n{background_jobs}\n",
            "tool_calls:\n{tool_calls}\n",
            "task_events:\n{task_events}\n"
        ),
        task_id = snapshot.task.task_id,
        session_id = snapshot.task.session_id,
        state = snapshot.task.lifecycle_state,
        latest_approval_state = latest_approval_state,
        latest_approval_command = latest_approval_command,
        latest_approval_path = latest_approval_path,
        latest_approval_workspace_root = latest_approval_workspace_root,
        latest_approval_sandbox_profile = latest_approval_sandbox_profile,
        latest_approval_estimated_tool_units = latest_approval_estimated_tool_units,
        latest_approval_risk_reason = latest_approval_risk_reason,
        latest_approval_pattern_key = latest_approval_pattern_key,
        latest_approval_operator_explanation = latest_approval_operator_explanation,
        latest_approval_remembered_decision_state = latest_approval_remembered_decision_state,
        latest_failure_chain = snapshot.latest_failure_chain,
        latest_stuck_reason = snapshot.latest_stuck_reason,
        latest_recovery_path = snapshot.latest_recovery_path,
        latest_replay_rebuild_source = snapshot.latest_replay_rebuild_source,
        channel_prompt_evidence = channel_prompt_evidence,
        draft_follow_up_resume = draft_follow_up_resume,
        background_jobs = background_jobs,
        tool_calls = tool_calls,
        task_events = task_events,
    ))
}

pub async fn run_cancel_task_command(
    endpoint: String,
    task_id: String,
    note: String,
) -> Result<String> {
    let task = client::cancel_task(endpoint, task_id, note).await?;
    format_cancelled_task_snapshot(task)
}

pub(crate) fn format_cancelled_task_snapshot(task: client::TaskSnapshot) -> Result<String> {
    Ok(format!(
        concat!(
            "task_id: {task_id}\n",
            "state: {state}\n",
            "latest_approval_request_state: {approval_state}\n",
            "latest_background_job_state: {background_state}\n"
        ),
        task_id = task.task_id,
        state = task.lifecycle_state,
        approval_state = task.latest_approval_request_state,
        background_state = task.latest_background_job_state,
    ))
}

pub async fn run_watch_task_command(
    endpoint: String,
    task_id: String,
    limit: usize,
) -> Result<String> {
    let events = client::watch_task_events_until(endpoint, task_id, 1, limit).await?;
    format_task_event_snapshots(events)
}

pub(crate) fn format_task_event_snapshots(
    events: Vec<client::TaskEventSnapshot>,
) -> Result<String> {
    Ok(events
        .into_iter()
        .map(|event| {
            format!(
                "{} {} {}",
                event.sequence_no, event.event_type, event.payload_json
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub async fn run_skills_create_command(
    endpoint: String,
    name: String,
    description: String,
    category: Option<String>,
    tags: Vec<String>,
) -> anyhow::Result<String> {
    let snapshot = client::create_skill_package(
        endpoint,
        client::CreateSkillPackageRequest {
            workspace_id: "default".into(),
            name,
            description,
            category,
            tags,
        },
    )
    .await?;
    Ok(crate::format_skill_authoring_create(&snapshot))
}

pub async fn run_skills_create_json_command(
    endpoint: String,
    name: String,
    description: String,
    category: Option<String>,
    tags: Vec<String>,
) -> anyhow::Result<String> {
    let snapshot = client::create_skill_package(
        endpoint,
        client::CreateSkillPackageRequest {
            workspace_id: "default".into(),
            name,
            description,
            category,
            tags,
        },
    )
    .await?;
    crate::output::success_envelope(serde_json::json!(snapshot))
}

pub async fn run_skills_check_command(endpoint: String, name: String) -> anyhow::Result<String> {
    let snapshot = client::check_skill_package(
        endpoint,
        client::CheckSkillPackageRequest {
            workspace_id: "default".into(),
            name,
        },
    )
    .await?;
    Ok(crate::format_skill_authoring_check(&snapshot))
}

pub async fn run_skills_check_json_command(
    endpoint: String,
    name: String,
) -> anyhow::Result<String> {
    let snapshot = client::check_skill_package(
        endpoint,
        client::CheckSkillPackageRequest {
            workspace_id: "default".into(),
            name,
        },
    )
    .await?;
    crate::output::success_envelope(serde_json::json!(snapshot))
}

pub async fn run_skills_dry_run_command(
    endpoint: String,
    name: String,
    prompt: String,
) -> anyhow::Result<String> {
    let snapshot = client::dry_run_skill_package(
        endpoint,
        client::DryRunSkillPackageRequest {
            workspace_id: "default".into(),
            name,
            fixture_prompt: prompt,
        },
    )
    .await?;
    Ok(crate::format_skill_authoring_dry_run(&snapshot))
}

pub async fn run_skills_dry_run_json_command(
    endpoint: String,
    name: String,
    prompt: String,
) -> anyhow::Result<String> {
    let snapshot = client::dry_run_skill_package(
        endpoint,
        client::DryRunSkillPackageRequest {
            workspace_id: "default".into(),
            name,
            fixture_prompt: prompt,
        },
    )
    .await?;
    crate::format_skill_authoring_dry_run_json(&snapshot)
}

pub async fn run_channel_pairing_list_command(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<String> {
    let rows = client::list_channel_pairing_challenges(endpoint, adapter_id, limit).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            format!(
                "{} {} {} {}\n",
                row.pairing_challenge_id, row.state, row.disposition, row.reason_code
            )
        })
        .collect())
}

pub async fn run_channel_pairing_submit_command(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    code: String,
    action: String,
) -> Result<String> {
    let row = client::submit_pairing_code(
        endpoint,
        adapter_id,
        external_user_id,
        external_thread_id,
        code,
        action,
    )
    .await?;
    Ok(format!(
        "{} {} {}\n",
        row.state, row.disposition, row.reason_code
    ))
}

pub async fn run_channel_binding_status_command(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
) -> Result<String> {
    let row = client::get_channel_binding_status(
        endpoint,
        adapter_id,
        external_user_id,
        external_thread_id,
    )
    .await?;
    Ok(format!(
        "identity={} thread={} decision={}\n",
        row.identity_binding
            .map(|value| value.state)
            .unwrap_or_else(|| "UNAVAILABLE".to_owned()),
        row.thread_binding
            .map(|value| value.state)
            .unwrap_or_else(|| "UNAVAILABLE".to_owned()),
        row.latest_decision
            .map(|value| value.decision_kind)
            .unwrap_or_else(|| "UNAVAILABLE".to_owned())
    ))
}

pub async fn run_channel_trace_inspect_command(
    endpoint: String,
    channel_trace_id: String,
) -> Result<String> {
    let row = client::inspect_channel_trace(endpoint, channel_trace_id).await?;
    Ok(format!(
        "trace={} ingress={} delivery={} governance={}\n",
        row.channel_trace_id
            .unwrap_or_else(|| "unavailable".to_owned()),
        row.ingress_disposition.unwrap_or_default(),
        row.delivery_state.unwrap_or_default(),
        row.governance_reason_code.unwrap_or_default()
    ))
}

pub async fn run_channel_trace_list_command(endpoint: String, limit: usize) -> Result<String> {
    let rows = client::list_channel_traces(endpoint, limit).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            format!(
                "{} {} {}\n",
                row.channel_trace_id,
                row.adapter_id,
                row.delivery_state.unwrap_or_default()
            )
        })
        .collect())
}

pub async fn run_session_skill_status_command(
    endpoint: String,
    session_id: String,
    json: bool,
) -> Result<String> {
    let state = zen_agent_client::get_session_skill_state(endpoint, session_id).await?;
    crate::format_session_skill_state_command(&state, json)
}

pub async fn run_session_skill_attach_command(
    endpoint: String,
    session_id: String,
    skill_name: String,
    json: bool,
) -> Result<String> {
    let state =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session_id.clone()).await?;
    let snapshot = zen_agent_client::attach_session_skill(
        endpoint,
        zen_agent_client::AttachSessionSkillRequest {
            session_id,
            skill_name,
            expected_revision: state.revision,
            operator_source: "operator_cli".to_owned(),
        },
    )
    .await?;
    if json {
        Ok(format!("{}\n", serde_json::to_string_pretty(&snapshot)?))
    } else {
        Ok(format!(
            "{}\n{}",
            snapshot.human_summary,
            crate::format_session_skill_state_text(&snapshot.state)
        ))
    }
}

pub async fn run_session_skill_detach_command(
    endpoint: String,
    session_id: String,
    skill_name: String,
    json: bool,
) -> Result<String> {
    let state =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session_id.clone()).await?;
    let snapshot = zen_agent_client::detach_session_skill(
        endpoint,
        zen_agent_client::DetachSessionSkillRequest {
            session_id,
            skill_name,
            expected_revision: state.revision,
            operator_source: "operator_cli".to_owned(),
        },
    )
    .await?;
    if json {
        Ok(format!("{}\n", serde_json::to_string_pretty(&snapshot)?))
    } else {
        Ok(format!(
            "{}\n{}",
            snapshot.human_summary,
            crate::format_session_skill_state_text(&snapshot.state)
        ))
    }
}

pub(crate) async fn request_skill_daily_plan(
    endpoint: String,
    focus_skill_name: Option<String>,
    prompt_preview: Option<String>,
    active_skill_names: Vec<String>,
    limit: u32,
) -> Result<client::SkillDailyPlanSnapshot> {
    Ok(client::preview_skill_daily_plan(
        endpoint,
        client::PreviewSkillDailyPlanRequest {
            workspace_id: "default".to_owned(),
            focus_skill_name,
            prompt_preview,
            active_skill_names,
            limit,
        },
    )
    .await?)
}

pub async fn fetch_channel_delivery_worker_status(
    endpoint: String,
) -> Result<client::ChannelDeliveryWorkerStatusSnapshot> {
    Ok(client::fetch_channel_delivery_worker_status(endpoint).await?)
}

pub(crate) async fn run_approval_command(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
    remember_for_profile: bool,
) -> Result<String> {
    let snapshot = client::respond_approval(
        endpoint.clone(),
        approval_request_id,
        decision,
        note,
        remember_for_profile,
    )
    .await?;

    format_approval_response(endpoint, snapshot).await
}

async fn format_approval_response(
    endpoint: String,
    snapshot: client::ApprovalResponseSnapshot,
) -> Result<String> {
    if snapshot.task_id.is_empty() {
        return Ok(format!(
            "approval {}: {}",
            snapshot.approval_request_id, snapshot.approval_state
        ));
    }
    let next_pending = if snapshot
        .task_lifecycle_state
        .eq_ignore_ascii_case("WAITING_APPROVAL")
    {
        match client::get_session_diagnostics(endpoint, snapshot.session_id.clone(), 0, 8).await {
            Ok(diagnostics) => diagnostics.latest_approval.and_then(|approval| {
                if approval.approval_state.eq_ignore_ascii_case("PENDING")
                    && !approval.approval_request_id.trim().is_empty()
                    && approval.approval_request_id != snapshot.approval_request_id
                {
                    Some((
                        approval.approval_request_id,
                        approval.command.filter(|value| !value.trim().is_empty()),
                    ))
                } else {
                    None
                }
            }),
            Err(_) => None,
        }
    } else {
        None
    };

    Ok(crate::format_approval_command_output(
        &snapshot,
        next_pending
            .as_ref()
            .map(|(id, command)| (id.as_str(), command.as_deref())),
    ))
}
