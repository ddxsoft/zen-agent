use super::*;
use crate::session::{cancellation::TurnExecutionContext, context_service::PromptContextSnapshot};
use zen_agent_domain::SkillContextAttachedPayload;

impl RuntimeArchitecture {
    pub(super) async fn require_approved_channel(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> anyhow::Result<()> {
        self.approved_channel(session, task)
            .await?
            .ok_or_else(|| anyhow::anyhow!("approval.channel_binding_missing"))?;
        Ok(())
    }

    async fn approved_channel(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> anyhow::Result<Option<ChannelPromptEvidenceSnapshot>> {
        // Channel evidence precedes UserPromptSubmitted, so bind it by task.
        let events = self
            .repos
            .core
            .runtime_events
            .list_session_events_by_kinds(&session.session_id, &["ChannelPromptEvidenceRecorded"])
            .await?;
        let evidence = crate::task::diagnostics::latest_channel_prompt_evidence(
            &events,
            Some(&task.task_id.0.to_string()),
        );
        if let Some(channel) = &evidence {
            self.channel_service()
                .authorize_approval_channel(session, channel)
                .await?;
        }
        Ok(evidence)
    }

    pub(super) async fn build_approved_tool_prompt_snapshot(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        prompt_context: SessionPromptContext,
        turn_context: &TurnExecutionContext,
    ) -> anyhow::Result<PromptContextSnapshot> {
        turn_context.checkpoint()?;
        let rebuild = async {
            self.revalidate_replay_history(
                session,
                turn_context,
                prompt_context.latest_sequence_no,
            )
            .await?;
            let channel = self.approved_channel(session, task).await?;
            let skill_blocks = self.approved_skill_blocks(session, task).await?;
            let mut sources = self
                .services
                .prompt_context
                .load_for_approval(session, &task.input_text, turn_context.cancellation_token())
                .await?;
            anyhow::ensure!(
                sources.knowledge.required_blocker.is_none(),
                "knowledge.required_backend_unavailable"
            );
            self.restrict_approval_evidence(session, task, &mut sources)
                .await?;
            turn_context.checkpoint()?;
            let pressure = self.prompt_pressure_input(
                session,
                &prompt_context.replay_events,
                prompt_context.through_sequence_no,
            );
            // Only the pre-turn history enters assembly. The live tool batch is
            // appended by the continuation, outside historical reduction.
            self.assemble_prompt_context_snapshot(
                session,
                prompt_context,
                &task.input_text,
                Some(skill_blocks),
                channel,
                pressure,
                Ok(sources),
                super::prompt_execution_helpers::PromptAssemblyMode::ReadOnly,
            )
            .await
        };
        tokio::select! {
            biased;
            _ = turn_context.cancelled() => Err(anyhow::anyhow!("turn.cancelled")),
            result = rebuild => {
                turn_context.checkpoint()?;
                result
            }
        }
    }

    async fn approved_skill_blocks(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> anyhow::Result<Vec<Vec<SkillContextBlock>>> {
        let store = &self.repos.core.runtime_events;
        let turn = store
            .get_latest_submitted_skill_turn(&session.session_id)
            .await?
            .filter(|turn| turn.turn_id == task.turn_id)
            .ok_or_else(|| anyhow::anyhow!("approval.correlation.mismatch"))?;
        let page = store
            .read_skill_turn_evidence(&zen_agent_ports::SkillTurnEvidenceQuery {
                session_id: session.session_id.clone(),
                after_sequence_no: turn.prompt_sequence_no,
                through_sequence_no: turn.through_sequence_no,
                limit: 4096,
            })
            .await?;
        anyhow::ensure!(
            !page.has_more && !page.payload_unavailable,
            "approval.skill_binding_invalid"
        );
        let task_id = task.task_id.0.to_string();
        let mut recorded = Vec::new();
        for event in page
            .events
            .iter()
            .filter(|event| event.event_kind == RuntimeEventKind::SkillContextAttached)
        {
            let binding: SkillContextAttachedPayload = serde_json::from_str(&event.payload_json)
                .map_err(|_| anyhow::anyhow!("approval.skill_binding_invalid"))?;
            anyhow::ensure!(
                event.session_id == session.session_id && binding.task_id == task_id,
                "approval.skill_binding_invalid"
            );
            if !recorded.contains(&binding) {
                recorded.push(binding);
            }
        }
        if recorded.is_empty() {
            return Ok(Vec::new());
        }
        // Replaying a confirmed pin as an explicit request would silently
        // restore a detached skill. Re-evaluate each original source instead.
        let explicit = recorded
            .iter()
            .filter(|binding| binding.source.as_deref() == Some("legacy_explicit"))
            .map(|binding| binding.skill_name.clone())
            .collect::<Vec<_>>();
        let mut resolved = self
            .services
            .extensions
            .resolve_effective_turn_skill_attachments(session, &explicit)
            .await?;
        // Keep the original attachment order and full version boundaries.
        let mut blocks = Vec::with_capacity(recorded.len());
        for binding in recorded {
            let index = resolved
                .attached
                .iter()
                .position(|candidate| {
                    PromptExecutionWorkflow::skill_context_attached_payload(
                        task_id.to_owned(),
                        candidate,
                    ) == binding
                })
                .ok_or_else(|| anyhow::anyhow!("approval.skill_binding_changed"))?;
            blocks.push(resolved.attached.swap_remove(index).blocks);
        }
        Ok(blocks)
    }

    async fn restrict_approval_evidence(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        sources: &mut PromptContextSourceData,
    ) -> anyhow::Result<()> {
        // Evidence has no owner column. Check any additional task reference
        // against the authorized session before rendering its content.
        let mut checked = Vec::with_capacity(sources.memory_evidence.len());
        for chunk in std::mem::take(&mut sources.memory_evidence) {
            if chunk.workspace_id != session.workspace_id
                || chunk.provenance.source_session_id.as_ref() != Some(&session.session_id)
            {
                continue;
            }
            if let Some(id) = chunk
                .provenance
                .source_task_id
                .as_ref()
                .filter(|id| **id != task.task_id)
            {
                let source = if session.owner_id == zen_agent_domain::UserId::local_single_user() {
                    self.task_store().get_task(id).await?
                } else {
                    self.task_store()
                        .get_task_for_owner(&session.owner_id, id)
                        .await?
                };
                if !source.is_some_and(|source| {
                    source.session_id == session.session_id
                        && source.workspace_id == session.workspace_id
                }) {
                    continue;
                }
            }
            if self
                .replay_evidence_allowed(session, &chunk.provenance)
                .await?
            {
                checked.push(chunk);
            }
        }
        sources.memory_evidence = checked;
        Ok(())
    }
}
