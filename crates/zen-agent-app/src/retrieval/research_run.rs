use std::sync::Arc;

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_domain::{RetrievalError, SessionRecord, TaskRecord};
use zen_agent_ports::{ResearchRunCall, ResearchRunKey, ResearchRunStorePort, ResearchRunUsage};

use crate::session::workflow::skill_attachment::SkillAttachmentResolution;

pub(crate) const SKILL_NAME: &str = "web-research";
const SKILL_PACKAGE: &str = include_str!("../../../../examples/skills/web-research/SKILL.md");

pub(crate) fn allowed_tool(name: &str) -> bool {
    matches!(name, "native.web.search" | "native.web.fetch")
}

pub(crate) fn explicitly_selected(
    names: &[String],
    resolution: &SkillAttachmentResolution,
) -> bool {
    let body = SKILL_PACKAGE
        .split_once("\n---")
        .map(|(_, body)| body.replace("\r\n", "\n"))
        .expect("bundled skill frontmatter");
    let digest = Sha256::digest(body.trim().as_bytes());
    names.iter().any(|name| name == SKILL_NAME)
        && resolution.attached.iter().any(|attachment| {
            attachment.skill_name == SKILL_NAME
                && matches!(
                    attachment.package_source_kind,
                    Some(
                        zen_agent_domain::SkillPackageSourceKind::Workspace
                            | zen_agent_domain::SkillPackageSourceKind::Profile
                    )
                )
                && attachment.version.as_deref() == Some("0.1.0")
                && matches!(attachment.blocks.as_slice(), [block]
                    if block.title == SKILL_NAME
                    && Sha256::digest(block.content.trim().as_bytes()) == digest)
        })
}

pub(crate) fn run_key(session: &SessionRecord, task: &TaskRecord) -> ResearchRunKey {
    ResearchRunKey {
        workspace_id: session.workspace_id.clone(),
        owner_id: session.owner_id.0.to_string(),
        session_id: session.session_id.0.to_string(),
        task_id: task.task_id.0.to_string(),
        turn_id: task.turn_id.clone(),
    }
}

pub(crate) fn store_error(error: anyhow::Error) -> RetrievalError {
    error
        .downcast::<RetrievalError>()
        .unwrap_or_else(|_| RetrievalError::new("research.state_unavailable"))
}

pub(crate) struct ResearchRun {
    pub(crate) store: Arc<dyn ResearchRunStorePort>,
    pub(crate) key: ResearchRunKey,
    pub(crate) usage: ResearchRunUsage,
}

impl ResearchRun {
    pub(crate) async fn load(
        store: Option<&Arc<dyn ResearchRunStorePort>>,
        key: ResearchRunKey,
    ) -> Result<Option<Self>, RetrievalError> {
        let Some(store) = store else { return Ok(None) };
        let usage = store.get_research_run(&key).await.map_err(store_error)?;
        Ok(usage.map(|usage| Self {
            store: store.clone(),
            key,
            usage,
        }))
    }

    pub(super) async fn reserve(
        &self,
        call_id: &str,
        kind: ResearchRunCall,
        estimates: &[u32],
    ) -> Result<(), RetrievalError> {
        self.store
            .reserve_research_run_call(
                &self.key,
                call_id,
                &kind,
                estimates,
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(store_error)
    }

    pub(super) async fn commit_part(
        &self,
        call_id: &str,
        part: u8,
        deadline: OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(), RetrievalError> {
        let check = || {
            super::guard::ensure_active(deadline, cancel)?;
            Ok(OffsetDateTime::now_utc())
        };
        if !self
            .store
            .commit_research_run_part(&self.key, call_id, part, &check)
            .await
            .map_err(store_error)?
        {
            return Err(RetrievalError::new("research.state_unavailable"));
        }
        Ok(())
    }
}
