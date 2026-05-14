use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExperienceRecordId, SkillCandidate, SkillCandidateContentBlock, SkillCandidateId,
    SkillCandidateRiskLabel, SkillCandidateSourceLink, SkillCandidateState,
};
use zen_agent_ports::SkillCandidateStorePort;

#[tokio::test]
async fn sqlite_skill_candidate_store_upserts_lists_and_reviews_candidate() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("skill-candidate")).await?;
    let now = OffsetDateTime::now_utc();
    let candidate = SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
        dedupe_key: "skill-candidate:task_pattern:concise-plan:LOW".to_owned(),
        title: "Concise plan workflow".to_owned(),
        rationale: "Repeated successful concise plan tasks.".to_owned(),
        proposed_blocks: vec![SkillCandidateContentBlock {
            title: "Workflow".to_owned(),
            content: "Write focused implementation plans with verification commands.".to_owned(),
        }],
        source_links: vec![SkillCandidateSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        risk_label: SkillCandidateRiskLabel::Low,
        state: SkillCandidateState::NeedsReview,
        confidence: 75,
        review_decision: None,
        created_at: now,
        updated_at: now,
    };

    let inserted = store.upsert_skill_candidate(candidate.clone()).await?;
    assert_eq!(inserted.dedupe_key, candidate.dedupe_key);

    let by_key = store
        .get_skill_candidate_by_dedupe_key(&candidate.dedupe_key)
        .await?
        .expect("candidate by key");
    assert_eq!(by_key.skill_candidate_id, candidate.skill_candidate_id);

    let queued = store
        .list_skill_candidates(Some(SkillCandidateState::NeedsReview), 20)
        .await?;
    assert_eq!(queued.len(), 1);

    let accepted = store
        .review_skill_candidate(
            &candidate.skill_candidate_id,
            SkillCandidateState::Accepted,
            "Looks reusable; keep inactive until M4 lifecycle.".to_owned(),
        )
        .await?
        .expect("accepted candidate");
    assert_eq!(accepted.state, SkillCandidateState::Accepted);
    assert!(accepted.review_decision.is_some());
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
