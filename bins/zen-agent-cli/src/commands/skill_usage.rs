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
    pub usage: Option<SessionSkillUsageSnapshot>,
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

pub fn parse_confirm_binding(
    confirm: &str,
    expected_revision: Option<u64>,
) -> Result<(String, u64), ClientError> {
    let trimmed = confirm.trim();
    if let Some((proposal_part, rev_part)) = trimmed.rsplit_once('@') {
        let proposal_id = proposal_part.trim();
        let parsed_rev = rev_part
            .trim()
            .parse::<u64>()
            .map_err(|_| ClientError::RpcFailed {
                code: "INVALID_ARGUMENT".to_owned(),
                message: "invalid --confirm revision token; expected <proposal_id>@<revision>"
                    .to_owned(),
            })?;
        if proposal_id.is_empty() {
            return Err(ClientError::RpcFailed {
                code: "INVALID_ARGUMENT".to_owned(),
                message: "proposal id must not be empty".to_owned(),
            });
        }
        if let Some(explicit) = expected_revision {
            if explicit != parsed_rev {
                return Err(ClientError::RpcFailed {
                    code: "INVALID_ARGUMENT".to_owned(),
                    message:
                        "conflicting revisions between --confirm token and --expected-revision"
                            .to_owned(),
                });
            }
        }
        return Ok((proposal_id.to_owned(), parsed_rev));
    }
    let Some(revision) = expected_revision else {
        return Err(ClientError::RpcFailed {
            code: "INVALID_ARGUMENT".to_owned(),
            message: "missing expected revision: pass --expected-revision <rev> or --confirm <proposal_id>@<rev>"
                .to_owned(),
        });
    };
    if trimmed.is_empty() {
        return Err(ClientError::RpcFailed {
            code: "INVALID_ARGUMENT".to_owned(),
            message: "proposal id must not be empty".to_owned(),
        });
    }
    Ok((trimmed.to_owned(), revision))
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
    request_skill_use_with_confirmation_revision(
        endpoint,
        session_id,
        skill_name,
        confirm,
        None,
        interactive,
        input,
    )
    .await
}

pub async fn request_skill_use_with_confirmation_revision<F, Fut>(
    endpoint: String,
    session_id: String,
    skill_name: String,
    confirm: Option<String>,
    expected_revision: Option<u64>,
    interactive: bool,
    input: F,
) -> Result<SkillUseCommandSnapshot, ClientError>
where
    F: FnOnce(SkillUseReviewSnapshot) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    let skills = ZenAgentClient::connect_lazy(endpoint)?.skills();
    request_skill_use_on_client(
        &skills,
        session_id,
        skill_name,
        confirm,
        expected_revision,
        interactive,
        input,
    )
    .await
}

async fn request_skill_use_on_client<F, Fut>(
    skills: &SkillClient,
    session_id: String,
    skill_name: String,
    confirm: Option<String>,
    expected_revision: Option<u64>,
    interactive: bool,
    input: F,
) -> Result<SkillUseCommandSnapshot, ClientError>
where
    F: FnOnce(SkillUseReviewSnapshot) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    if let Some(confirm_token) = confirm {
        let (proposal_id, revision) = parse_confirm_binding(&confirm_token, expected_revision)?;
        return skills
            .confirm_skill_use(ConfirmSkillUseRequest {
                session_id,
                skill_name,
                proposal_id,
                expected_revision: revision,
                operator_source: "operator_cli".into(),
            })
            .await
            .map(SkillUseCommandSnapshot::Mutation);
    }
    let review = skills
        .prepare_skill_use(PrepareSkillUseRequest {
            session_id,
            skill_name,
            operator_source: "operator_cli".into(),
        })
        .await?;
    if interactive
        && review.confirmation_available()
        && skill_confirmation_or_default(input(review.clone()), Duration::from_secs(30)).await
    {
        return skills
            .confirm_skill_use(ConfirmSkillUseRequest {
                session_id: review.session_id,
                skill_name: review.skill_name,
                proposal_id: review.proposal_id.expect("validated review binding"),
                expected_revision: review.expected_revision,
                operator_source: "operator_cli".into(),
            })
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
    let skills = SkillClient::connect(&endpoint).await?;
    request_skill_remove_on_client(&skills, session_id, skill_name).await
}

pub(crate) async fn request_skill_remove_on_client(
    skills: &SkillClient,
    session_id: String,
    skill_name: String,
) -> Result<SkillRemoveCommandSnapshot, ClientError> {
    request_skill_remove_using(skills, session_id, skill_name, |request| {
        skills.get_skill_usage(GetSkillUsageRequest {
            session_id: Some(request.session_id),
            workspace_id: None,
            page_size: request.page_size,
            page_token: request.page_token,
            refresh: request.refresh,
        })
    })
    .await
}

/// The status reader is separate from the already-authoritative detach result.
pub async fn request_skill_remove_with_usage<F, Fut>(
    endpoint: String,
    session_id: String,
    skill_name: String,
    read_usage: F,
) -> Result<SkillRemoveCommandSnapshot, ClientError>
where
    F: FnOnce(String, GetSessionSkillUsageRequest) -> Fut,
    Fut: Future<Output = Result<SessionSkillUsageSnapshot, ClientError>>,
{
    let skills = SkillClient::connect(&endpoint).await?;
    request_skill_remove_using(&skills, session_id, skill_name, |request| {
        read_usage(endpoint, request)
    })
    .await
}

async fn request_skill_remove_using<F, Fut>(
    skills: &SkillClient,
    session_id: String,
    skill_name: String,
    read_usage: F,
) -> Result<SkillRemoveCommandSnapshot, ClientError>
where
    F: FnOnce(GetSessionSkillUsageRequest) -> Fut,
    Fut: Future<Output = Result<SessionSkillUsageSnapshot, ClientError>>,
{
    let state = skills.get_session_skill_state(session_id.clone()).await?;
    let mutation = skills
        .detach_session_skill(DetachSessionSkillRequest {
            session_id: session_id.clone(),
            skill_name,
            expected_revision: state.revision,
            operator_source: "operator_cli".into(),
        })
        .await?;
    let usage = read_usage(GetSessionSkillUsageRequest {
        session_id,
        page_size: 100,
        page_token: None,
        refresh: false,
    })
    .await
    .ok()
    .map(|usage| zen_agent_presentation::operator_safe_skill_usage(&usage));
    Ok(SkillRemoveCommandSnapshot { mutation, usage })
}

pub fn format_skill_remove(reply: &SkillRemoveCommandSnapshot) -> String {
    let status = reply
        .usage
        .as_ref()
        .map(format_skill_usage_status)
        .unwrap_or_else(|| {
            "Usage status unavailable; refresh with zen skill status to check remaining sources."
                .into()
        });
    format!(
        "{}\n{}",
        zen_agent_presentation::safe_skill_metadata(&reply.mutation.human_summary),
        status
    )
}

pub fn format_skill_use_review(review: &SkillUseReviewSnapshot) -> String {
    let mut session = zen_agent_presentation::ProjectionSession::new("cli:review");
    let document = zen_agent_presentation::project_skill_use_review(review, &mut session);
    let mut text = zen_agent_presentation::format_skill_operator_document(&document);
    if review.confirmation_available() {
        text.push_str(&format!(
            "\nWaiting for confirmation: zen skill use {} --session-id {} --confirm {}@{}",
            review.skill_name,
            review.session_id,
            review.proposal_id.as_deref().unwrap(),
            review.expected_revision
        ));
    }
    text
}
pub fn format_skill_usage_status(usage: &SessionSkillUsageSnapshot) -> String {
    let mut session = zen_agent_presentation::ProjectionSession::new("cli:usage");
    zen_agent_presentation::format_skill_operator_document(
        &zen_agent_presentation::project_skill_usage(usage, &mut session),
    )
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
    expected_revision: Option<u64>,
) -> crate::dispatch::CommandResult {
    let interactive = should_prompt_skill_use(
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
        !matches!(context.output, crate::output::OutputMode::Human),
        confirm.is_some(),
    );
    let mut result = request_skill_use_on_client(
        &context.client.skills(),
        session_id,
        skill_name,
        confirm,
        expected_revision,
        interactive,
        terminal_skill_confirmation,
    )
    .await
    .map_err(|error| crate::output::CliError::from_client(&error))?;
    if let SkillUseCommandSnapshot::Review(review) = &mut result {
        *review = zen_agent_presentation::operator_safe_skill_review(review);
    }
    let (outcome, failure_summary) = match &result {
        SkillUseCommandSnapshot::Review(review) => {
            (review.outcome, format_skill_use_review(review))
        }
        SkillUseCommandSnapshot::Mutation(mutation) => {
            (mutation.outcome, mutation.human_summary.clone())
        }
    };
    if let Some(error) = skill_use_outcome_error(outcome, failure_summary) {
        return Err(error);
    }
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

fn skill_use_outcome_error(
    outcome: SkillUseOutcome,
    summary: String,
) -> Option<crate::output::CliError> {
    use crate::output::CliError;
    let code = format!("SKILL_USE_{}", outcome.as_str().to_ascii_uppercase());
    match outcome {
        SkillUseOutcome::ConfirmationRequired
        | SkillUseOutcome::Attached
        | SkillUseOutcome::AlreadyAttached => None,
        SkillUseOutcome::SetupRequired | SkillUseOutcome::FeatureDisabled => {
            Some(CliError::config(code, summary))
        }
        SkillUseOutcome::Blocked
        | SkillUseOutcome::Conflict
        | SkillUseOutcome::Expired
        | SkillUseOutcome::Stale => Some(CliError::rejected(code, summary)),
        SkillUseOutcome::Unavailable => Some(CliError::protocol(code, summary)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_skill_business_results_only_allow_completed_or_pending_success() {
        for outcome in [
            SkillUseOutcome::ConfirmationRequired,
            SkillUseOutcome::Attached,
            SkillUseOutcome::AlreadyAttached,
        ] {
            assert!(skill_use_outcome_error(outcome, "summary".into()).is_none());
        }
        for outcome in [
            SkillUseOutcome::SetupRequired,
            SkillUseOutcome::FeatureDisabled,
            SkillUseOutcome::Blocked,
            SkillUseOutcome::Conflict,
            SkillUseOutcome::Expired,
            SkillUseOutcome::Stale,
            SkillUseOutcome::Unavailable,
        ] {
            let error =
                skill_use_outcome_error(outcome, "summary".into()).expect("business failure");
            assert_ne!(error.exit_code(), 0, "{outcome:?}");
            assert_eq!(
                error.code,
                format!("SKILL_USE_{}", outcome.as_str().to_ascii_uppercase())
            );
        }
    }
}
