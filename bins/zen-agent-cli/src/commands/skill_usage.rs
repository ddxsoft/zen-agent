use std::future::Future;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::time::Duration;
use zen_agent_client::*;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(untagged)]
pub enum SkillUseCommandSnapshot {
    Review(SkillUseReviewSnapshot),
    Mutation(SkillUseMutationSnapshot),
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SkillRemoveCommandSnapshot {
    pub mutation: SessionSkillMutationSnapshot,
    pub usage: SessionSkillUsageSnapshot,
}

pub fn should_prompt_skill_use(
    stdin_tty: bool,
    stdout_tty: bool,
    machine_output: bool,
    explicit_confirm: bool,
) -> bool {
    stdin_tty && stdout_tty && !machine_output && !explicit_confirm
}

pub async fn skill_confirmation_or_default<F>(input: F, deadline: Duration) -> bool
where
    F: Future<Output = Option<String>>,
{
    matches!(tokio::time::timeout(deadline, input).await, Ok(Some(value))
        if value.trim().eq_ignore_ascii_case("y") || value.trim().eq_ignore_ascii_case("yes"))
}

/// The input callback is never called for machine output, pipes, explicit IDs,
/// or a review which does not permit confirmation.
pub async fn request_skill_use_with_confirmation<F, Fut>(
    endpoint: String,
    session_id: String,
    skill_name: String,
    confirm: Option<String>,
    interactive: bool,
    input: F,
) -> Result<SkillUseCommandSnapshot, ClientError>
where
    F: FnOnce(SkillUseReviewSnapshot) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    if let Some(proposal_id) = confirm {
        let state = get_session_skill_state(endpoint.clone(), session_id.clone()).await?;
        return confirm_skill_use(
            endpoint,
            ConfirmSkillUseRequest {
                session_id,
                skill_name,
                proposal_id,
                expected_revision: state.revision,
                operator_source: "operator_cli".into(),
            },
        )
        .await
        .map(SkillUseCommandSnapshot::Mutation);
    }
    let review = prepare_skill_use(
        endpoint.clone(),
        PrepareSkillUseRequest {
            session_id,
            skill_name,
            operator_source: "operator_cli".into(),
        },
    )
    .await?;
    if interactive
        && review.confirmation_available()
        && skill_confirmation_or_default(input(review.clone()), Duration::from_secs(30)).await
    {
        return confirm_skill_use(
            endpoint,
            ConfirmSkillUseRequest {
                session_id: review.session_id,
                skill_name: review.skill_name,
                proposal_id: review.proposal_id.expect("validated review binding"),
                expected_revision: review.expected_revision,
                operator_source: "operator_cli".into(),
            },
        )
        .await
        .map(SkillUseCommandSnapshot::Mutation);
    }
    Ok(SkillUseCommandSnapshot::Review(review))
}

pub async fn request_skill_remove(
    endpoint: String,
    session_id: String,
    skill_name: String,
) -> Result<SkillRemoveCommandSnapshot, ClientError> {
    let state = get_session_skill_state(endpoint.clone(), session_id.clone()).await?;
    let mutation = detach_session_skill(
        endpoint.clone(),
        DetachSessionSkillRequest {
            session_id: session_id.clone(),
            skill_name,
            expected_revision: state.revision,
            operator_source: "operator_cli".into(),
        },
    )
    .await?;
    let usage = get_session_skill_usage(
        endpoint,
        GetSessionSkillUsageRequest {
            session_id,
            page_size: 100,
            page_token: None,
            refresh: false,
        },
    )
    .await?;
    Ok(SkillRemoveCommandSnapshot { mutation, usage })
}

pub fn format_skill_use_review(review: &SkillUseReviewSnapshot) -> String {
    let mut lines = vec![
        format!("Skill: {}", review.skill_name),
        format!("Purpose: {}", review.purpose),
        format!("Source: {}", review.source),
        format!(
            "Version: {}",
            review.version.as_deref().unwrap_or("unavailable")
        ),
        "Scope: this session, starting with the next submitted turn.".into(),
        format!("Outcome: {}", review.outcome.as_str()),
    ];
    for warning in &review.warnings {
        lines.push(format!("Warning: {warning}"));
    }
    for missing in &review.missing_requirement_names {
        lines.push(format!("Needs setup: {missing}"));
    }
    for reason in &review.reason_codes {
        lines.push(format!("Reason: {reason}"));
    }
    if review.truncated {
        lines.push(format!("Some details omitted: {}", review.omitted_count));
    }
    if review.confirmation_available() {
        lines.push(format!(
            "Waiting for confirmation: zen skill use {} --session-id {} --confirm {}",
            review.skill_name,
            review.session_id,
            review.proposal_id.as_deref().unwrap()
        ));
    }
    lines.join("\n")
}

pub fn format_skill_usage_status(usage: &SessionSkillUsageSnapshot) -> String {
    let mut lines = vec![
        format!("Session: {}", usage.session_id),
        format!(
            "Revision: {}",
            usage
                .revision
                .map_or("unavailable".into(), |v| v.to_string())
        ),
    ];
    for item in &usage.items {
        lines.push(format!(
            "{}: admission={}, selection={}, last_turn={}",
            item.skill_name,
            item.admission.as_str(),
            item.selection.as_str(),
            item.last_turn.as_str()
        ));
        for source in &item.sources {
            lines.push(format!(
                "  Source: {} / {} ({})",
                source.kind.as_str(),
                source.scope.as_str(),
                source.stable_name
            ));
        }
        for reason in &item.last_turn_reason_codes {
            lines.push(format!("  Turn reason: {reason}"));
        }
    }
    if let Some(token) = &usage.next_page_token {
        lines.push(format!("More skills: --page-token {token}"));
    }
    if usage.truncated {
        lines.push(format!("Some details omitted: {}", usage.omitted_count));
    }
    lines.join("\n")
}

async fn terminal_skill_confirmation(review: SkillUseReviewSnapshot) -> Option<String> {
    {
        let mut out = std::io::stdout().lock();
        writeln!(
            out,
            "{}\nUse this skill for this session? [y/N]",
            format_skill_use_review(&review)
        )
        .ok()?;
        out.flush().ok()?;
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    // A detached reader permits the deadline to return without waiting for a
    // blocking stdin worker. A late answer has no receiver and cannot confirm.
    std::thread::Builder::new()
        .name("skill-confirmation-input".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = std::io::stdin()
                .lock()
                .take(32)
                .read_until(b'\n', &mut bytes);
            let answer = match result {
                Ok(count) if count > 0 && count < 32 => String::from_utf8(bytes).ok(),
                _ => None,
            };
            let _ = sender.send(answer);
        })
        .ok()?;
    receiver.await.ok().flatten()
}

pub(crate) async fn dispatch_skill_use(
    context: &crate::dispatch::CommandContext,
    session_id: String,
    skill_name: String,
    confirm: Option<String>,
) -> crate::dispatch::CommandResult {
    let interactive = should_prompt_skill_use(
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
        !matches!(context.output, crate::output::OutputMode::Human),
        confirm.is_some(),
    );
    let result = request_skill_use_with_confirmation(
        context.client.endpoint().into(),
        session_id,
        skill_name,
        confirm,
        interactive,
        terminal_skill_confirmation,
    )
    .await
    .map_err(|error| crate::output::CliError::from_client(&error))?;
    let human = match &result {
        SkillUseCommandSnapshot::Review(review)
            if interactive && review.confirmation_available() =>
        {
            "Not selected; waiting for explicit confirmation. The review will expire automatically."
                .into()
        }
        SkillUseCommandSnapshot::Review(review) => format_skill_use_review(review),
        SkillUseCommandSnapshot::Mutation(mutation) => format!(
            "{}: {}\n{}",
            mutation.skill_name,
            mutation.outcome.as_str(),
            mutation.human_summary
        ),
    };
    let data =
        serde_json::to_value(result).map_err(|_| crate::output::CliError::output_write_failed())?;
    Ok(crate::dispatch::CommandOutcome::success(
        crate::dispatch::CommandPayload::text(data, human),
    ))
}
