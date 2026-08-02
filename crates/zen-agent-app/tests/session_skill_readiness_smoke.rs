use zen_agent_app::{build_session_skill_readiness_check, SessionSkillReadinessInput};
use zen_agent_ports::SessionSkillStoreCounts;

fn counts() -> SessionSkillStoreCounts {
    SessionSkillStoreCounts {
        proposal_count: 0,
        pending_count: 0,
        expired_pending_count: 0,
        accepted_count: 0,
        rejected_count: 0,
        expired_count: 0,
        stale_count: 0,
        superseded_count: 0,
        session_state_count: 0,
        active_attachment_count: 0,
    }
}

fn ready_input() -> SessionSkillReadinessInput {
    SessionSkillReadinessInput {
        proposal_store_configured: true,
        state_store_configured: true,
        operations_store_configured: true,
        store_counts: Some(counts()),
        store_error: false,
        discovery_tools_enabled: true,
        recommend_tool_registered: true,
        preview_tool_registered: true,
        recommend_tool_visible: true,
        preview_tool_visible: true,
        proposal_creation_enabled: true,
        prompt_inheritance_enabled: true,
        cleanup_enabled: true,
        metrics: None,
    }
}

#[test]
fn readiness_classifies_store_and_discovery_states_stably() {
    let cases = [
        (
            SessionSkillReadinessInput {
                proposal_store_configured: false,
                ..ready_input()
            },
            "blocked",
            "skill.readiness.store_unconfigured",
        ),
        (
            SessionSkillReadinessInput {
                store_counts: None,
                store_error: true,
                ..ready_input()
            },
            "blocked",
            "skill.readiness.store_unavailable",
        ),
        (
            SessionSkillReadinessInput {
                preview_tool_registered: false,
                ..ready_input()
            },
            "blocked",
            "skill.readiness.discovery_unregistered",
        ),
        (
            SessionSkillReadinessInput {
                preview_tool_visible: false,
                ..ready_input()
            },
            "warning",
            "skill.readiness.discovery_hidden",
        ),
        (ready_input(), "ready", "skill.readiness.ready"),
    ];

    for (input, state, reason) in cases {
        let check = build_session_skill_readiness_check(input);
        assert_eq!(check.check_id, "session_skills");
        assert_eq!(check.category, "diagnostics");
        assert_eq!(check.state, state);
        assert_eq!(check.reason_code, reason);
        assert!(!check.evidence_json.contains("session_id"));
        assert!(!check.evidence_json.contains("proposal_id"));
    }
}

#[test]
fn readiness_warns_for_flags_and_cleanup_backlog() {
    let cases = [
        (
            SessionSkillReadinessInput {
                proposal_creation_enabled: false,
                ..ready_input()
            },
            "skill.readiness.proposals_disabled",
        ),
        (
            SessionSkillReadinessInput {
                prompt_inheritance_enabled: false,
                ..ready_input()
            },
            "skill.readiness.inheritance_disabled",
        ),
        (
            SessionSkillReadinessInput {
                store_counts: Some(SessionSkillStoreCounts {
                    pending_count: 5,
                    ..counts()
                }),
                ..ready_input()
            },
            "skill.readiness.cleanup_backlog",
        ),
        (
            SessionSkillReadinessInput {
                store_counts: Some(SessionSkillStoreCounts {
                    expired_pending_count: 1,
                    ..counts()
                }),
                ..ready_input()
            },
            "skill.readiness.cleanup_backlog",
        ),
    ];

    for (input, reason) in cases {
        let check = build_session_skill_readiness_check(input);
        assert_eq!(check.state, "warning");
        assert_eq!(check.reason_code, reason);
        assert!(check.next_action.is_some());
    }
}
