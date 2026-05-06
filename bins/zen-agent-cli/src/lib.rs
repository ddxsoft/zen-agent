pub mod client;
pub mod config;

use anyhow::Result;
use std::path::PathBuf;

pub async fn run_status_command(endpoint: String) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(format!(
        concat!(
            "service: {service}\n",
            "status: {status}\n",
            "phase: {phase}\n",
            "protocol: {protocol}\n",
            "crate_version: {crate_version}\n",
            "session_store_ready: {session_store_ready}\n",
            "supported_rpcs: {supported_rpcs}\n"
        ),
        service = snapshot.service_name,
        status = snapshot.status,
        phase = snapshot.phase,
        protocol = snapshot.protocol_version,
        crate_version = snapshot.crate_version,
        session_store_ready = snapshot.session_store_ready,
        supported_rpcs = snapshot.supported_rpcs.join(","),
    ))
}

pub async fn run_extensions_command(endpoint: String) -> Result<String> {
    let snapshot = client::list_extensions(endpoint).await?;
    let gateways = snapshot
        .gateways
        .into_iter()
        .map(|gateway| format!("gateway: {}\n  description: {}", gateway.name, gateway.description))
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
                "skill: {}\n  context_titles: {}",
                skill.name,
                skill.context_titles.join(",")
            )
        })
        .collect::<Vec<_>>();

    Ok([gateways, plugins, skills]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n"))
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

pub async fn run_prompt_command_with_skills(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<String> {
    let snapshot = client::submit_prompt_with_skills(endpoint, session_id, prompt_text, skill_names)
        .await?;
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

pub async fn run_prompt_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_prompt_command_with_skills(endpoint, session_id, prompt_text, skill_names).await
}

pub async fn run_approve_command(
    endpoint: String,
    approval_request_id: String,
    note: String,
) -> Result<String> {
    run_approval_command(endpoint, approval_request_id, "approve".to_owned(), note).await
}

pub async fn run_deny_command(
    endpoint: String,
    approval_request_id: String,
    note: String,
) -> Result<String> {
    run_approval_command(endpoint, approval_request_id, "deny".to_owned(), note).await
}

async fn run_approval_command(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
) -> Result<String> {
    let snapshot =
        client::respond_approval(endpoint, approval_request_id, decision, note).await?;
    Ok(format!(
        concat!(
            "approval_request_id: {approval_request_id}\n",
            "approval_state: {approval_state}\n",
            "task_id: {task_id}\n",
            "task_state: {task_state}\n"
        ),
        approval_request_id = snapshot.approval_request_id,
        approval_state = snapshot.approval_state,
        task_id = snapshot.task_id,
        task_state = snapshot.task_lifecycle_state,
    ))
}

pub async fn run_status_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_status_command(endpoint).await
}

pub async fn run_extensions_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_extensions_command(endpoint).await
}

pub async fn run_compatibility_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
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
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_transcript_command(endpoint, session_id).await
}

pub async fn run_watch_events_command(
    endpoint: String,
    session_id: String,
    limit: usize,
) -> Result<String> {
    let events = client::watch_session_events_until(endpoint, session_id, 1, limit).await?;
    let lines = events
        .into_iter()
        .map(|event| {
            format!(
                "{} {} {}",
                event.sequence_no, event.event_type, event.payload_json
            )
        })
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
            "latest_background_job_id: {latest_background_job_id}\n",
            "latest_background_job_state: {latest_background_state}\n",
            "consumed_tool_units: {consumed_tool_units}\n",
            "max_tool_units: {max_tool_units}\n",
            "runtime_events:\n{runtime_events}\n"
        ),
        session_id = snapshot.session.session_id,
        state = snapshot.session.lifecycle_state,
        latest_task_id = latest_task_id,
        latest_task_state = latest_task_state,
        latest_approval_id = latest_approval_id,
        latest_approval_state = latest_approval_state,
        latest_approval_note = latest_approval_note,
        latest_background_job_id = latest_background_job_id,
        latest_background_state = latest_background_state,
        consumed_tool_units = snapshot.budget_usage.consumed_tool_units,
        max_tool_units = snapshot.budget_usage.max_tool_units,
        runtime_events = runtime_events,
    ))
}

pub async fn run_inspect_session_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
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
    Ok(tasks
        .into_iter()
        .map(|task| {
            format!(
                "task_id: {}\nsession_id: {}\nstate: {}\ninput: {}\nlatest_approval_request_state: {}\nlatest_background_job_state: {}",
                task.task_id,
                task.session_id,
                task.lifecycle_state,
                task.input_text,
                task.latest_approval_request_state,
                task.latest_background_job_state
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n"))
}

pub async fn run_task_command(endpoint: String, task_id: String) -> Result<String> {
    let task = client::get_task(endpoint, task_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("task not found"))?;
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
    let snapshot = client::get_task_diagnostics(endpoint, task_id, after_sequence_no, limit).await?;
    let latest_approval_state = snapshot
        .latest_approval
        .as_ref()
        .map(|approval| approval.approval_state.as_str())
        .unwrap_or("");
    let background_jobs = snapshot
        .background_jobs
        .into_iter()
        .map(|job| format!("- {} {}", job.job_type, job.lifecycle_state))
        .collect::<Vec<_>>()
        .join("\n");
    let tool_calls = snapshot
        .tool_calls
        .into_iter()
        .map(|call| format!("- {} {}", call.tool_name, call.lifecycle_state))
        .collect::<Vec<_>>()
        .join("\n");
    let task_events = snapshot
        .task_events
        .into_iter()
        .map(|event| format!("{} {}", event.sequence_no, event.event_type))
        .collect::<Vec<_>>()
        .join("\n");

    Ok(format!(
        concat!(
            "task_id: {task_id}\n",
            "session_id: {session_id}\n",
            "state: {state}\n",
            "latest_approval_state: {latest_approval_state}\n",
            "background_jobs:\n{background_jobs}\n",
            "tool_calls:\n{tool_calls}\n",
            "task_events:\n{task_events}\n"
        ),
        task_id = snapshot.task.task_id,
        session_id = snapshot.task.session_id,
        state = snapshot.task.lifecycle_state,
        latest_approval_state = latest_approval_state,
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
    Ok(format!(
        concat!(
            "task_id: {task_id}\n",
            "state: {state}\n",
            "latest_background_job_state: {background_state}\n"
        ),
        task_id = task.task_id,
        state = task.lifecycle_state,
        background_state = task.latest_background_job_state,
    ))
}

pub async fn run_watch_task_command(
    endpoint: String,
    task_id: String,
    limit: usize,
) -> Result<String> {
    let events = client::watch_task_events_until(endpoint, task_id, 1, limit).await?;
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
