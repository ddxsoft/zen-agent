use anyhow::Result;
use std::path::Path;
use uuid::Uuid;
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionPolicy,
    MemoryDepositionSource, MemoryDepositionState, MemoryId, MemoryImportanceSignal,
    MemoryScope,
};
use time::OffsetDateTime;

fn accepted_deposition_candidate(
    workspace_id: &str,
    memory_id: &str,
    kind: MemoryDepositionKind,
    signal: MemoryImportanceSignal,
) -> MemoryDepositionCandidate {
    let mut candidate = MemoryDepositionCandidate::new(
        workspace_id.to_owned(),
        MemoryScope::Workspace,
        kind,
        MemoryDepositionSource::ToolOutcome,
        format!("tool:native.diagnostics:{memory_id}"),
        format!("Accepted candidate for {memory_id}."),
        format!("Accepted content for {memory_id}."),
        "high".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid accepted candidate");
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(
        Uuid::parse_str(memory_id).expect("memory id should be a uuid"),
    ));
    candidate.importance_signal = Some(signal);
    candidate
}

pub async fn seed_bounded_recall_session(
    database_url: &str,
    workspace_root: &Path,
) -> Result<String> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root.to_path_buf())
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let important = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "alpha-important".to_owned(),
            "alpha important recall target".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(accepted_deposition_candidate(
            &started.workspace_id,
            &important.memory_id,
            MemoryDepositionKind::Decision,
            MemoryImportanceSignal::ExplicitUserEdict,
        ))
        .await?;
    let rule = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "tool-rule".to_owned(),
            "tool-rule-grpc-secret should only appear in prompt, not diagnostics".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(accepted_deposition_candidate(
            &started.workspace_id,
            &rule.memory_id,
            MemoryDepositionKind::ToolRule,
            MemoryImportanceSignal::RepeatedToolFailure,
        ))
        .await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "alpha important".to_owned())
        .await?;
    Ok(started.session_id)
}
