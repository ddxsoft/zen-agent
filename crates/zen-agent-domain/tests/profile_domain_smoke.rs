use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope,
    ProfileFactState, UserId,
};

#[test]
fn profile_contract_names_are_stable() {
    assert_eq!(ProfileFactKind::Preference.as_str(), "PREFERENCE");
    assert_eq!(ProfileFactKind::Risk.as_str(), "RISK");
    assert_eq!(ProfileFactKind::Workspace.as_str(), "WORKSPACE");
    assert_eq!(ProfileFactScope::User.as_str(), "USER");
    assert_eq!(ProfileFactScope::Workspace.as_str(), "WORKSPACE");
    assert_eq!(ProfileFactState::Candidate.as_str(), "CANDIDATE");
    assert_eq!(ProfileFactState::Active.as_str(), "ACTIVE");
    assert_eq!(ProfileFactState::Disabled.as_str(), "DISABLED");
    assert_eq!(ProfileFactState::Reset.as_str(), "RESET");
}

#[test]
fn profile_fact_validates_confidence_scope_and_explanation() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let fact = ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
        owner_id: UserId::local_single_user(),
        profile_key: "preference.output.concise_plans".to_owned(),
        workspace_id: None,
        kind: ProfileFactKind::Preference,
        scope: ProfileFactScope::User,
        state: ProfileFactState::Active,
        value: "Prefer concise implementation plans.".to_owned(),
        explanation: "Observed in repeated successful planning tasks.".to_owned(),
        confidence: 80,
        stable_evidence_count: 2,
        source_experience_ids: vec![ExperienceRecordId(Uuid::new_v4())],
        disabled_reason: None,
        reset_at: None,
        created_at: now,
        updated_at: now,
    };

    fact.validate().expect("valid profile fact");
}

#[test]
fn profile_fact_rejects_invalid_candidate() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let fact = ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
        owner_id: UserId::local_single_user(),
        profile_key: String::new(),
        workspace_id: Some("default".to_owned()),
        kind: ProfileFactKind::Risk,
        scope: ProfileFactScope::User,
        state: ProfileFactState::Active,
        value: String::new(),
        explanation: String::new(),
        confidence: 101,
        stable_evidence_count: 0,
        source_experience_ids: Vec::new(),
        disabled_reason: None,
        reset_at: None,
        created_at: now,
        updated_at: now,
    };

    assert!(fact.validate().is_err());
}
