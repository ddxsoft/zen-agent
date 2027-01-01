use std::time::Duration;

use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use time::OffsetDateTime;
use zen_agent_domain::{
    ModelMessage, ModelToolCall, SessionRecord, SubagentPreset, SubagentResourceLimit, TaskId,
    TaskRecord, SUBAGENT_READONLY_TOOLS,
};
use zen_agent_ports::{
    CreateDelegatedPlan, DelegatedExecutionLimits, DelegatedPlanReceipt, DelegationParent,
    ResearchResultEvidenceRequest,
};

use crate::{
    app::{
        composition::RuntimeArchitecture,
        core_types::{RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome},
    },
    session::cancellation::TurnExecutionContext,
};

// Bound the isolated context as well as the provider's effective context window.
const MAX_CHILD_INPUT_TOKENS_PER_STEP: u64 = 32_768;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spawn {
    title: String,
    task: String,
    #[serde(default)]
    context: String,
    preset: SubagentPreset,
    #[serde(default)]
    include_domains: Vec<String>,
    #[serde(default)]
    exclude_domains: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WaitMode {
    #[default]
    Changes,
    AllTerminal,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wait {
    #[serde(default)]
    mode: WaitMode,
    #[serde(default)]
    child_ids: Vec<TaskId>,
    #[serde(default, deserialize_with = "present_cursor")]
    after_cursor: Option<i64>,
    timeout_ms: Option<u64>,
}

// An explicit zero is still a cursor. Preserve the old rejection of JSON null.
fn present_cursor<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    i64::deserialize(d).map(Some)
}

impl Wait {
    async fn execute_until_cancelled(
        &self,
        store: &dyn zen_agent_ports::SubagentRunStorePort,
        parent: &DelegationParent,
        hold: Duration,
        canceled: tokio_util::sync::CancellationToken,
    ) -> Result<Value> {
        let started = std::time::Instant::now();
        let response = tokio::select! {
            biased;
            _ = canceled.cancelled() => {
                tracing::info!(target: "zen_agent::subagents", observation = "subagent_wait_seconds",
                    outcome = "canceled", seconds = started.elapsed().as_secs_f64());
                anyhow::bail!("turn.cancelled");
            }
            result = self.execute(store, parent, hold) => result?,
        };
        tracing::info!(target: "zen_agent::subagents", observation = "subagent_wait_seconds",
            outcome = if response["timed_out"] == true { "timeout" } else { "changed" },
            seconds = started.elapsed().as_secs_f64());
        Ok(response)
    }

    async fn execute(
        &self,
        store: &dyn zen_agent_ports::SubagentRunStorePort,
        parent: &DelegationParent,
        hold: Duration,
    ) -> Result<Value> {
        use zen_agent_domain::SubagentState::{Canceled, Completed, Failed, Unknown};

        if matches!(self.mode, WaitMode::Changes) {
            let after = self.after_cursor.unwrap_or_default();
            let changes = store
                .wait_subagents(parent, &self.child_ids, after, hold)
                .await?;
            let next = changes.last().map_or(after, |change| change.cursor);
            return Ok(
                json!({"timed_out":changes.is_empty(), "changes":changes, "next_cursor":next}),
            );
        }

        let ids = &self.child_ids;
        ensure!(
            self.after_cursor.is_none()
                && (1..=4).contains(&ids.len())
                && ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id)),
            "subagent.invalid_arguments"
        );
        let deadline = tokio::time::Instant::now() + hold;
        loop {
            // The snapshot and cursor share one transaction. A change between
            // this read and the wait is replayed by the existing event store.
            let list = store.list_subagents(parent).await?;
            let mut children = Vec::with_capacity(ids.len());
            for id in ids {
                let child = list
                    .children
                    .iter()
                    .find(|c| &c.child_id == id)
                    .context("subagent.not_found_or_forbidden")?;
                children.push(child);
            }
            let done = children
                .iter()
                .all(|c| matches!(c.state, Completed | Failed | Canceled | Unknown));
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if done || left.is_zero() {
                return Ok(json!({"all_terminal":done, "timed_out":!done, "children":children}));
            }
            store
                .wait_subagents(parent, ids, list.next_cursor, left)
                .await?;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultPage {
    child_id: TaskId,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
    #[serde(default)]
    evidence_offset: usize,
    evidence_limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    child_id: TaskId,
}

struct SubagentScope {
    parent: DelegationParent,
    evidence_parent: DelegationParent,
    preset: SubagentPreset,
    deadline: OffsetDateTime,
}

fn parse<T: serde::de::DeserializeOwned>(input: &str) -> Result<T> {
    ensure!(input.len() <= 80 * 1024, "subagent.invalid_arguments");
    serde_json::from_str(input).context("subagent.invalid_arguments")
}

fn parse_spawn(input: &str) -> Result<Spawn> {
    // An escaped supplementary scalar uses 12 bytes. Allow full-size text fields
    // plus both domain lists, while still rejecting unbounded raw JSON.
    ensure!(input.len() <= 256 * 1024, "subagent.invalid_arguments");
    let spawn: Spawn = serde_json::from_str(input).context("subagent.invalid_arguments")?;
    ensure!(
        spawn.title.chars().count() <= SubagentPreset::MAX_TITLE_CHARS
            && spawn.task.chars().count() <= SubagentPreset::MAX_TASK_CHARS
            && spawn.context.chars().count() <= SubagentPreset::MAX_CONTEXT_CHARS,
        "subagent.invalid_plan"
    );
    Ok(spawn)
}

fn approved_spawn(
    child_id: &TaskId,
    next_cursor: i64,
    snapshot: Option<&zen_agent_ports::SubagentList>,
) -> Value {
    match snapshot.and_then(|list| {
        list.children
            .iter()
            .find(|child| &child.child_id == child_id)
    }) {
        Some(child) => json!({"child_id":child_id, "state":child.state, "next_cursor":next_cursor}),
        // UNKNOWN is a durable terminal state. A failed poll cannot establish one.
        None => json!({
            "child_id":child_id, "state":null, "next_cursor":next_cursor,
            "reason_code":"subagent.snapshot_unavailable", "retry_tool":"native.agent.list"
        }),
    }
}

impl RuntimeArchitecture {
    pub(crate) async fn execute_subagent_model_tool(
        &self,
        session: &SessionRecord,
        task: TaskRecord,
        turn: &TurnExecutionContext,
        call: ModelToolCall,
        sequence: i64,
        visible_names: &[String],
    ) -> Result<RegisteredToolCallAppOutcome> {
        let response = self
            .call_subagent_tool(session, &task, turn, &call, visible_names)
            .await;
        turn.checkpoint()?;
        let output = Self::subagent_message(&task, call, response);
        Ok(RegisteredToolCallAppOutcome::Executed(
            RegisteredToolExecutionOutcome {
                task,
                local_tool_call_id: None,
                tool_result_message: output,
                next_sequence_no: sequence,
                pending_task_transitions: Vec::new(),
                recommended_task_transition: None,
                is_unknown_or_invisible_reject: false,
            },
        ))
    }

    fn subagent_message(
        task: &TaskRecord,
        call: ModelToolCall,
        response: Result<Value>,
    ) -> ModelMessage {
        let response = response.unwrap_or_else(|error| {
            let reason = error.to_string();
            if reason.len() <= 64
                && reason.starts_with("subagent.")
                && reason
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || b"._".contains(&byte))
            {
                json!({"reason_code": reason})
            } else {
                tracing::warn!(task_id = %task.task_id.0, "subagent tool failed");
                json!({"reason_code": "subagent.unavailable"})
            }
        });
        ModelMessage::tool(
            call.tool_call_id,
            Some(call.tool_name),
            response.to_string(),
        )
    }

    async fn authorize_subagent_tool(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        call: &ModelToolCall,
        visible_names: &[String],
    ) -> Result<SubagentScope> {
        ensure!(
            visible_names.contains(&call.tool_name),
            "subagent.not_found_or_forbidden"
        );
        let (parent, evidence_parent, preset) = if let Some(lease) = turn.research_resume() {
            ensure!(
                crate::task::subagent::resume::resume_tool(&call.tool_name),
                "subagent.not_found_or_forbidden"
            );
            let key = crate::retrieval::research_run::run_key_for_turn(session, task, Some(turn));
            self.check_research_resume(&key).await?;
            let original = self.research_resume_parent(lease, session).await?;
            let recipient = DelegationParent {
                task_id: task.task_id.clone(),
                session_id: session.session_id.clone(),
                turn_id: lease.turn_id,
                owner_id: session.owner_id.0,
            };
            (original, recipient, SubagentPreset::WebResearch)
        } else {
            let parent = self
                .active_subagent_parent(session, turn)
                .await?
                .filter(|parent| parent.task_id == task.task_id)
                .context("subagent.not_found_or_forbidden")?;
            let preset = self
                .task_graph_store()
                .active_subagent_parent_preset(&parent, OffsetDateTime::now_utc())
                .await?
                .context("subagent.not_found_or_forbidden")?;
            (parent.clone(), parent, preset)
        };
        ensure!(
            self.permits_subagent_tool(session, task, &call.tool_name)
                .await?,
            "subagent.not_found_or_forbidden"
        );
        let config = &self.options().subagents;
        let deadline = if preset == SubagentPreset::WebResearch {
            task.created_at + time::Duration::minutes(30)
        } else {
            task.created_at + time::Duration::seconds(config.child_wall_clock_secs as i64)
        };
        ensure!(
            deadline > OffsetDateTime::now_utc(),
            "subagent.parent_deadline"
        );
        Ok(SubagentScope {
            parent,
            evidence_parent,
            preset,
            deadline,
        })
    }

    pub(crate) async fn execute_subagent_spawns(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        calls: Vec<ModelToolCall>,
        visible_names: &[String],
    ) -> Result<Vec<ModelMessage>> {
        // Persist drafts in provider order so competing calls keep deterministic
        // quota admission. Each draft still needs its own operator decision.
        let mut drafts = Vec::with_capacity(calls.len());
        for call in calls {
            turn.checkpoint()?;
            let draft = async {
                ensure!(
                    call.tool_name == "native.agent.spawn",
                    "subagent.not_found_or_forbidden"
                );
                let scope = self
                    .authorize_subagent_tool(session, task, turn, &call, visible_names)
                    .await?;
                let input = parse_spawn(&call.arguments_json)?;
                ensure!(input.preset == scope.preset, "subagent.invalid_preset");
                let pending = self
                    .begin_spawn(
                        scope.parent.clone(),
                        scope.deadline,
                        input,
                        &call,
                        turn,
                        visible_names,
                    )
                    .await?;
                Ok((scope, pending))
            }
            .await;
            drafts.push((call, draft));
        }
        let mut decisions = Vec::with_capacity(drafts.len());
        let mut approved_parent = None;
        for (call, draft) in drafts {
            let decision = match draft {
                Ok((scope, pending)) => {
                    let result = self.finish_spawn(&scope, pending, turn).await;
                    if result.as_ref().is_ok_and(|r| r.child_id.is_some()) {
                        approved_parent = Some(scope.parent);
                    }
                    result
                }
                Err(error) => Err(error),
            };
            turn.checkpoint()?;
            decisions.push((call, decision));
        }
        // Earlier approvals may already be running while later ones await review.
        // Refresh once for this turn, retaining each approval's original cursor.
        let snapshot = if let Some(parent) = approved_parent {
            let store = self
                .options()
                .subagent_runs
                .as_ref()
                .context("subagent.unavailable")?;
            let list = store.list_subagents(&parent).await;
            turn.checkpoint()?;
            list.ok()
        } else {
            None
        };
        Ok(decisions
            .into_iter()
            .map(|(call, decision)| {
                let response = decision.map(|receipt| {
                if let Some(child_id) = receipt.child_id {
                    approved_spawn(&child_id, receipt.next_cursor, snapshot.as_ref())
                } else {
                    json!({"reason_code":receipt.reason_code, "next_cursor":receipt.next_cursor})
                }
            });
                Self::subagent_message(task, call, response)
            })
            .collect())
    }

    async fn call_subagent_tool(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        call: &ModelToolCall,
        visible_names: &[String],
    ) -> Result<Value> {
        let SubagentScope {
            parent,
            evidence_parent,
            deadline,
            ..
        } = self
            .authorize_subagent_tool(session, task, turn, call, visible_names)
            .await?;
        let store = self
            .options()
            .subagent_runs
            .as_ref()
            .context("subagent.unavailable")?;
        let config = &self.options().subagents;
        let remaining =
            Duration::try_from(deadline - OffsetDateTime::now_utc()).unwrap_or_default();

        Ok(match call.tool_name.as_str() {
            "native.agent.list" => {
                let _: List = parse(&call.arguments_json)?;
                let list = store.list_subagents(&parent).await?;
                json!({"children":list.children, "used_slots":list.used_slots,
                    "max_children":config.max_children, "next_cursor":list.next_cursor})
            }
            "native.agent.wait" => {
                let input: Wait = parse(&call.arguments_json)?;
                let hold_ms = config.wait_hold_secs * 1000;
                let timeout = input.timeout_ms.unwrap_or(hold_ms).min(hold_ms);
                let response = input
                    .execute_until_cancelled(
                        store.as_ref(),
                        &parent,
                        remaining.min(Duration::from_millis(timeout)),
                        turn.cancellation_token(),
                    )
                    .await?;
                #[cfg(feature = "test-support")]
                tracing::info!(target: "zen_agent::subagents", event = "subagent.wait.test",
                    parent_id = %parent.task_id.0, arguments = %call.arguments_json,
                    done = response["all_terminal"] == true);
                response
            }
            "native.agent.result" => {
                let input: ResultPage = parse(&call.arguments_json)?;
                let page = store
                    .read_subagent_result(
                        &parent,
                        &input.child_id,
                        input.offset,
                        input.limit.unwrap_or(16_384),
                    )
                    .await?;
                tracing::info!(target: "zen_agent::subagents", event = "subagent.result.projected",
                    parent_id = %parent.task_id.0, child_id = %input.child_id.0, offset = page.offset);
                if page.result.preset == SubagentPreset::WebResearch {
                    let evidence = store
                        .project_research_result_evidence(
                            &evidence_parent,
                            &input.child_id,
                            ResearchResultEvidenceRequest {
                                offset: input.evidence_offset,
                                limit: input.evidence_limit.unwrap_or(1),
                                result_tool_call_id: &call.tool_call_id,
                                now: OffsetDateTime::now_utc(),
                            },
                        )
                        .await?;
                    json!({"untrusted_result": page, "pages": evidence.pages,
                        "child_id": evidence.child_id, "generation": evidence.generation,
                        "result_ref": evidence.result_ref, "next_evidence_offset": evidence.next_evidence_offset})
                } else {
                    json!({"untrusted_result": page})
                }
            }
            "native.agent.cancel" => {
                let input: Cancel = parse(&call.arguments_json)?;
                let state = store
                    .cancel_subagent(&parent, &input.child_id, OffsetDateTime::now_utc())
                    .await?;
                json!({"child_id":input.child_id, "state":state})
            }
            _ => anyhow::bail!("subagent.not_found_or_forbidden"),
        })
    }

    async fn begin_spawn(
        &self,
        parent: DelegationParent,
        deadline: OffsetDateTime,
        input: Spawn,
        call: &ModelToolCall,
        turn: &TurnExecutionContext,
        visible_names: &[String],
    ) -> Result<DelegatedPlanReceipt> {
        let now = OffsetDateTime::now_utc();
        let route = turn
            .interaction_model_route()
            .context("subagent.model_route_unavailable")?;
        let window = route
            .max_context_units
            .filter(|cap| *cap > 0)
            .context("subagent.model_limit_unavailable")?;
        let input_tokens = u64::from(window);
        ensure!(
            route.supports_tools && self.chat_model().supports_bounded_attempts(),
            "subagent.model_limit_unavailable"
        );
        let child_input_tokens = input_tokens.min(MAX_CHILD_INPUT_TOKENS_PER_STEP);
        let config = &self.options().subagents;
        let is_research = input.preset == SubagentPreset::WebResearch;
        let parent_steps: u32 = if is_research {
            zen_agent_domain::ResearchBudget::PARENT.model_steps
        } else {
            self.options()
                .max_model_tool_turns
                .unwrap_or(8)
                .max(1)
                .try_into()?
        };
        let child_steps = if is_research {
            zen_agent_domain::ResearchBudget::CHILD.model_steps
        } else {
            config.child_model_steps.min(parent_steps)
        };
        let model = self.chat_model();
        model.validate_resume_route().await?;
        let fallback = if route == model.primary_route() {
            None
        } else {
            ensure!(!is_research, "subagent.model_route_unavailable");
            Some(
                model
                    .fallback_routes()
                    .iter()
                    .position(|entry| *entry == route)
                    .context("subagent.model_route_unavailable")?,
            )
        };
        let fingerprint = model.delegated_route_fingerprint(fallback)?;
        turn.check_spawn_route(&route, fingerprint.as_deref())?;
        let output_tokens = u64::from(self.delegated_output_limit(fallback, window)?);
        let mut model_route = serde_json::to_value(&route)?;
        if let Some(value) = &fingerprint {
            model_route["approved_route_fingerprint"] = json!(value);
        }
        if let Some(scope) = zen_agent_ports::current_model_route_scope() {
            model_route["delegated_scope"] = serde_json::to_value(scope)?;
        }
        let allowed: &[&str] = if is_research {
            &zen_agent_domain::SUBAGENT_WEB_RESEARCH_TOOLS
        } else {
            &SUBAGENT_READONLY_TOOLS
        };
        let allowed_tools = allowed
            .iter()
            .copied()
            .filter(|name| visible_names.iter().any(|visible| visible == name))
            .map(str::to_owned)
            .collect();
        let deadline_us = (deadline.unix_timestamp_nanos() / 1000).try_into()?;
        let expires = deadline.min(now + time::Duration::seconds(300));
        let research = if is_research {
            ensure!(
                route == self.chat_model().primary_route(),
                "subagent.model_route_unavailable"
            );
            let mut scope = self
                .parallel_scope_for_route(&route, fingerprint.as_deref())
                .await?;
            scope.include_domains = input.include_domains;
            scope.exclude_domains = input.exclude_domains;
            Some(scope.normalized()?)
        } else {
            ensure!(
                input.include_domains.is_empty() && input.exclude_domains.is_empty(),
                "subagent.invalid_arguments"
            );
            None
        };
        let request = CreateDelegatedPlan {
            parent,
            tool_call_id: call.tool_call_id.clone(),
            title: input.title,
            task: input.task,
            context: input.context,
            allowed_tools,
            execution: DelegatedExecutionLimits {
                model_route_json: model_route.to_string(),
                policy_digest: self.subagent_policy_revision().to_owned(),
                parent_deadline_us: deadline_us,
                parent_limit: SubagentResourceLimit {
                    model_steps: parent_steps,
                    input_tokens: input_tokens * u64::from(parent_steps),
                    output_tokens: output_tokens * u64::from(parent_steps),
                },
                child_limit: SubagentResourceLimit {
                    model_steps: child_steps,
                    input_tokens: child_input_tokens * u64::from(child_steps),
                    output_tokens: output_tokens * u64::from(child_steps),
                },
                root_limit: None,
                child_wall_clock_secs: config.child_wall_clock_secs.try_into()?,
            },
            now,
            expires_at_us: (expires.unix_timestamp_nanos() / 1000).try_into()?,
            max_children: config.max_children,
            research,
        };
        turn.checkpoint()?;
        self.task_graph_store()
            .create_delegated_plan_atomically(request)
            .await
    }

    async fn finish_spawn(
        &self,
        scope: &SubagentScope,
        pending: DelegatedPlanReceipt,
        turn: &TurnExecutionContext,
    ) -> Result<DelegatedPlanReceipt> {
        let receipt = super::coordinator::await_spawn_receipt(
            self.task_graph_store(),
            &scope.parent,
            pending,
            turn.cancellation_token(),
        )
        .await?;
        let preset = match scope.preset {
            SubagentPreset::Readonly => "readonly",
            SubagentPreset::WebResearch => "web_research",
            SubagentPreset::Legacy => "legacy",
        };
        tracing::info!(target: "zen_agent::subagents", observation = "subagent_spawn_total",
            preset, result = receipt.reason_code.as_deref().unwrap_or("subagent.unavailable"));
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::SubagentState;
    use zen_agent_ports::{SubagentList, SubagentSnapshot};

    mod fixture {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../zen-agent-adapters/tests/support/v0273_subagents.rs"
        ));
    }

    #[tokio::test]
    async fn wait_modes_preserve_cursor_and_reject_invalid_selections() -> Result<()> {
        use zen_agent_ports::SubagentRunStorePort;
        let (_temp, store, mut db, create) = fixture::active_parent().await?;
        fixture::approve_children(&store, &create, 1).await?;
        let parent = &create.parent;
        let list = store.list_subagents(parent).await?;
        let id = &list.children[0].child_id;
        for args in [
            json!({"after_cursor":list.next_cursor}),
            json!({"mode":"changes","after_cursor":list.next_cursor}),
        ] {
            let response = parse::<Wait>(&args.to_string())?
                .execute(&store, parent, Duration::ZERO)
                .await?;
            assert_eq!(
                response,
                json!({"changes":[],"next_cursor":list.next_cursor,"timed_out":true})
            );
        }
        assert!(parse::<Wait>(r#"{"after_cursor":null}"#).is_err());
        assert!(parse::<Wait>(r#"{"mode":"unknown"}"#).is_err());
        for args in [
            json!({"mode":"all_terminal"}),
            json!({"mode":"all_terminal","child_ids":[id,id]}),
            json!({"mode":"all_terminal","child_ids":(0..5).map(|_| uuid::Uuid::new_v4()).collect::<Vec<_>>()}),
            json!({"mode":"all_terminal","child_ids":[id],"after_cursor":0}),
        ] {
            let err = parse::<Wait>(&args.to_string())?
                .execute(&store, parent, Duration::ZERO)
                .await
                .unwrap_err();
            assert_eq!(err.to_string(), "subagent.invalid_arguments");
        }
        let foreign = fixture::seed_parent(&mut db, create.now).await?;
        let input = parse::<Wait>(&json!({"mode":"all_terminal","child_ids":[id]}).to_string())?;
        let err = input
            .execute(&store, &foreign.parent, Duration::ZERO)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "subagent.not_found_or_forbidden");
        Ok(())
    }

    #[tokio::test]
    async fn wait_all_returns_ordered_snapshots_and_ignores_unselected_children() -> Result<()> {
        use zen_agent_ports::{ChildTerminal, ClaimChild, SubagentRunStorePort};
        let (_temp, store, _db, create) = fixture::active_parent().await?;
        fixture::approve_children(&store, &create, 2).await?;
        let claim = || ClaimChild {
            worker: uuid::Uuid::new_v4(),
            now: create.now,
            max_running: 2,
            lease_secs: 30,
        };
        let first = store.claim_child(claim()).await?.context("first child")?;
        let second = store.claim_child(claim()).await?.context("second child")?;
        let parent = &create.parent;
        let input = parse::<Wait>(
            &json!({
                "mode":"all_terminal","child_ids":[second.child_id,first.child_id]
            })
            .to_string(),
        )?;
        let finish = async {
            store
                .finish_child(&first, ChildTerminal::Failed, create.now)
                .await?;
            let subset = parse::<Wait>(
                &json!({
                    "mode":"all_terminal","child_ids":[first.child_id]
                })
                .to_string(),
            )?;
            let one = subset.execute(&store, parent, Duration::ZERO).await?;
            assert_eq!(one["all_terminal"], true);
            assert_eq!(one["children"].as_array().unwrap().len(), 1);
            let partial = input.execute(&store, parent, Duration::ZERO).await?;
            assert_eq!(partial["timed_out"], true);
            assert_eq!(partial["children"][1]["state"], "FAILED");
            assert_eq!(partial["children"][0]["state"], "RUNNING");
            assert_eq!(partial["all_terminal"], false);
            let expired = input
                .execute(&store, parent, Duration::from_millis(30))
                .await?;
            assert_eq!(expired, partial);
            store
                .finish_child(
                    &second,
                    ChildTerminal::Completed {
                        summary: "done".into(),
                        body: "report".into(),
                        sources: vec![],
                        gaps: vec![],
                    },
                    create.now,
                )
                .await?;
            Ok::<_, anyhow::Error>(())
        };
        let (done, ()) = tokio::try_join!(
            input.execute(&store, parent, Duration::from_secs(5)),
            finish
        )?;
        assert_eq!(done["all_terminal"], true);
        assert_eq!(done["timed_out"], false);
        assert_eq!(done["children"].as_array().unwrap().len(), 2);
        assert_eq!(done["children"][0]["child_id"], json!(second.child_id));
        assert_eq!(done["children"][0]["result_available"], true);
        assert_eq!(done["children"][1]["state"], "FAILED");
        assert!(done.get("next_cursor").is_none());
        assert_eq!(input.execute(&store, parent, Duration::ZERO).await?, done);
        Ok(())
    }

    #[tokio::test]
    async fn wait_replays_changes_and_collects_unknown_and_canceled_once() -> Result<()> {
        use zen_agent_ports::{ClaimChild, DispatchIntent, SubagentRunStorePort};
        let (_temp, store, _db, create) = fixture::active_parent().await?;
        fixture::approve_children(&store, &create, 2).await?;
        let parent = &create.parent;
        let claim = ClaimChild {
            worker: uuid::Uuid::new_v4(),
            now: create.now,
            max_running: 2,
            lease_secs: 30,
        };
        let first = store.claim_child(claim.clone()).await?.context("first")?;
        let second = store.claim_child(claim).await?.context("second")?;
        store
            .commit_dispatch(DispatchIntent {
                lease: first.clone(),
                step: 1,
                now: create.now,
                resources: SubagentResourceLimit {
                    model_steps: 1,
                    input_tokens: 1000,
                    output_tokens: 250,
                },
            })
            .await?;
        let ids = [first.child_id.clone(), second.child_id.clone()];
        let all = parse::<Wait>(&json!({"mode":"all_terminal","child_ids":ids}).to_string())?;
        let before = store.list_subagents(parent).await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        let pending =
            all.execute_until_cancelled(&store, parent, Duration::from_secs(60), cancel.clone());
        tokio::pin!(pending);
        assert!(futures::poll!(&mut pending).is_pending());
        cancel.cancel();
        assert_eq!(pending.await.unwrap_err().to_string(), "turn.cancelled");
        let timeout = all
            .execute(&store, parent, Duration::from_millis(30))
            .await?;
        assert_eq!(timeout["timed_out"], true);
        assert_eq!(timeout["children"].as_array().unwrap().len(), 2);
        let events = async {
            // Commit before subscribing: the snapshot cursor must replay this event.
            store
                .cancel_subagent(parent, &second.child_id, create.now)
                .await?;
            let changes = |after: i64| Wait {
                mode: WaitMode::Changes,
                child_ids: ids.to_vec(),
                after_cursor: Some(after),
                timeout_ms: None,
            };
            let partial = changes(before.next_cursor)
                .execute(&store, parent, Duration::ZERO)
                .await?;
            assert_eq!(partial["changes"][0]["state"], "CANCELLING");
            let cursor = partial["next_cursor"].as_i64().context("cursor")?;
            store
                .reconcile_children(create.now + time::Duration::seconds(1), true, false, true)
                .await?;
            let end = changes(cursor)
                .execute(&store, parent, Duration::ZERO)
                .await?;
            assert_eq!(end["changes"].as_array().unwrap().len(), 2);
            Ok::<_, anyhow::Error>(())
        };
        let (end, ()) =
            tokio::try_join!(all.execute(&store, parent, Duration::from_secs(5)), events)?;
        assert_eq!(end["all_terminal"], true);
        assert_eq!(end["children"][0]["state"], "UNKNOWN");
        assert_eq!(end["children"][1]["state"], "CANCELED");
        assert_eq!(
            store.list_subagents(parent).await?.used_slots,
            before.used_slots
        );
        Ok(())
    }

    #[test]
    fn spawn_accepts_both_encodings_of_the_same_maximum_context() {
        let text = "\u{1f980}".repeat(SubagentPreset::MAX_CONTEXT_CHARS);
        let raw = json!({
            "preset":"readonly", "title":"review", "task":"inspect", "context":text,
        })
        .to_string();
        let escaped = raw.replace('\u{1f980}', r"\uD83E\uDD80");
        assert_eq!(parse_spawn(&raw).unwrap().context, text);
        assert_eq!(parse_spawn(&escaped).unwrap().context, text);
        assert!(parse_spawn(&raw.replace(&text, &format!("{text}x"))).is_err());
        assert!(parse_spawn(&format!("{}{}", " ".repeat(256 * 1024), raw)).is_err());
    }

    #[test]
    fn snapshot_unavailable_does_not_imply_terminal_unknown() {
        let id = TaskId(uuid::Uuid::new_v4());
        let mut list = SubagentList {
            children: vec![],
            used_slots: 1,
            next_cursor: 10,
        };
        for snapshot in [None, Some(&list)] {
            let output = approved_spawn(&id, 7, snapshot);
            assert_eq!(output["child_id"], json!(id));
            assert_eq!(output["next_cursor"], 7);
            assert!(output["state"].is_null());
            assert_eq!(output["reason_code"], "subagent.snapshot_unavailable");
        }
        list.children.push(SubagentSnapshot {
            child_id: id.clone(),
            state: SubagentState::Unknown,
            reason_code: None,
            result_available: false,
        });
        let output = approved_spawn(&id, 7, Some(&list));
        assert_eq!(output["state"], "UNKNOWN");
        assert!(output.get("reason_code").is_none());
    }
}
