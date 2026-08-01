use zen_agent_client::{
    SessionSkillAttachedBySnapshot, SessionSkillMutationPostureSnapshot,
    SessionSkillNextActionSnapshot, SessionSkillProposalStatusSnapshot,
};

#[test]
fn session_skill_wire_enums_preserve_unknown_values() {
    assert_eq!(
        SessionSkillMutationPostureSnapshot::from_wire("future_posture".to_owned()).as_str(),
        "future_posture"
    );
    assert_eq!(
        SessionSkillNextActionSnapshot::from_wire("future_action".to_owned()).as_str(),
        "future_action"
    );
    assert_eq!(
        SessionSkillProposalStatusSnapshot::from_wire("future_status".to_owned()).as_str(),
        "future_status"
    );
    assert_eq!(
        SessionSkillAttachedBySnapshot::from_wire("future_actor".to_owned()).as_str(),
        "future_actor"
    );
}

#[test]
fn session_skill_wire_enums_map_known_values() {
    assert_eq!(
        SessionSkillMutationPostureSnapshot::from_wire("attached".to_owned()),
        SessionSkillMutationPostureSnapshot::Attached
    );
    assert_eq!(
        SessionSkillNextActionSnapshot::from_wire("retry_with_latest_revision".to_owned()),
        SessionSkillNextActionSnapshot::RetryWithLatestRevision
    );
    assert_eq!(
        SessionSkillProposalStatusSnapshot::from_wire("pending".to_owned()),
        SessionSkillProposalStatusSnapshot::Pending
    );
    assert_eq!(
        SessionSkillAttachedBySnapshot::from_wire("operator_cli".to_owned()),
        SessionSkillAttachedBySnapshot::OperatorCli
    );
}
