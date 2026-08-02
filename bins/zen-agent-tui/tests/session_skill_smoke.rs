use zen_agent_tui::client::{
    SessionSkillAttachedBySnapshot, SessionSkillAttachmentSnapshot,
    SessionSkillMutationPostureSnapshot, SessionSkillMutationSnapshot,
    SessionSkillNextActionSnapshot, SessionSkillStateSnapshot,
};
use zen_agent_tui::dashboard::chat_tab::ChatTab;

fn state(session_id: &str, name: &str, revision: u64) -> SessionSkillStateSnapshot {
    SessionSkillStateSnapshot {
        session_id: session_id.to_owned(),
        revision,
        active: vec![SessionSkillAttachmentSnapshot {
            stable_skill_name: name.to_owned(),
            content_identity_digest: "sha256:identity".to_owned(),
            proposal_id: None,
            attached_by: SessionSkillAttachedBySnapshot::OperatorTui,
            attached_at_unix_secs: 1,
        }],
        pending: vec![],
        updated_at_unix_secs: 1,
    }
}

#[test]
fn revision_conflict_is_bounded_and_does_not_mutate_local_confirmed_state() {
    let mut panel = ChatTab::new_with_skills(Some("session-1".to_owned()), vec![]);
    panel.apply_session_skill_state(state("session-1", "skill.original", 4));
    let status = panel.apply_session_skill_mutation(SessionSkillMutationSnapshot {
        posture: SessionSkillMutationPostureSnapshot::RevisionConflict,
        reason_code: "skill.session.revision_conflict".to_owned(),
        next_action: SessionSkillNextActionSnapshot::RetryWithLatestRevision,
        human_summary: "SENTINEL_RAW_ERROR".to_owned(),
        state: state("session-1", "skill.remote", 5),
        proposal: None,
    });
    assert_eq!(panel.active_skill_names(), ["skill.original"]);
    assert!(status.contains("refresh and retry"));
    assert!(!status.contains("SENTINEL_RAW_ERROR"));
    assert!(status.len() <= 128);
}

#[test]
fn chat_projection_uses_service_state_and_ignores_other_sessions() {
    let mut panel = ChatTab::new_with_skills(
        Some("session-1".to_owned()),
        vec!["skill.legacy".to_owned()],
    );
    assert!(panel.active_skill_names().is_empty());

    panel.apply_session_skill_state(state("session-1", "skill.confirmed", 4));
    assert_eq!(panel.active_skill_names(), ["skill.confirmed"]);
    assert_eq!(panel.session_skill_state().expect("state").revision, 4);

    panel.apply_session_skill_state(state("session-2", "skill.other", 9));
    assert_eq!(panel.active_skill_names(), ["skill.confirmed"]);
}

#[test]
fn tui_source_routes_mutations_through_typed_client_calls() {
    let source = include_str!("../src/dashboard/mod.rs");
    assert!(source.contains("crate::client::get_session_skill_state"));
    assert!(source.contains("crate::client::attach_session_skill"));
    assert!(source.contains("crate::client::detach_session_skill"));
    assert!(source.contains("crate::client::preview_skill_for_session"));
    assert!(source.contains("crate::client::resolve_skill_attachment_proposal"));
    assert!(source.contains("operator_source: \"operator_tui\""));
    assert!(!source.contains("FilesystemSkillCatalog"));
    assert!(!source.contains("evaluate_skill_package_attachment"));
}
