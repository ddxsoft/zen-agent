pub mod client;
pub mod config;

use anyhow::Result;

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

pub async fn run_interrupt_session_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::interrupt_session(endpoint, session_id).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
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
            "latest_approval_request_state: {approval_state}\n",
            "latest_background_job_state: {background_state}\n"
        ),
        task_id = task.task_id,
        session_id = task.session_id,
        state = task.lifecycle_state,
        input = task.input_text,
        last_event_type = task.last_event_type,
        approval_state = task.latest_approval_request_state,
        background_state = task.latest_background_job_state,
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
