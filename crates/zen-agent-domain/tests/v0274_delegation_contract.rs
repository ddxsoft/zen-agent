use zen_agent_domain::{
    DelegatedCredentialState, DelegationRootState, ResearchBudget, ResumeRequestState,
    SubagentPreset, SUBAGENT_WEB_RESEARCH_TOOLS,
};

#[test]
fn research_preset_and_tools_are_distinct_from_readonly() {
    assert_eq!(serde_json::to_string(&SubagentPreset::WebResearch).unwrap(), r#""web_research""#);
    assert_eq!(serde_json::from_str::<SubagentPreset>(r#""web_research""#).unwrap(), SubagentPreset::WebResearch);
    assert_eq!(SubagentPreset::default(), SubagentPreset::Legacy);
    assert_eq!(SUBAGENT_WEB_RESEARCH_TOOLS, ["native.web.search", "native.web.fetch"]);
}

#[test]
fn research_budget_has_independent_child_and_parent_shares() {
    let p = ResearchBudget::PARENT;
    let c = ResearchBudget::CHILD;
    let r = ResearchBudget::ROOT;
    assert_eq!((r.model_steps, r.web_units, r.search_batches, r.extract_batches, r.continuations), (20, 8, 3, 3, 4));
    assert_eq!((p.model_steps, p.web_units, p.search_batches, p.extract_batches, p.continuations), (8, 2, 1, 1, 0));
    assert_eq!((c.model_steps, c.web_units, c.search_batches, c.extract_batches, c.continuations), (6, 3, 1, 1, 2));
    for ((pd, pv), ((cd, cv), (rd, rv))) in p.dimensions().into_iter().zip(c.dimensions().into_iter().zip(r.dimensions())) {
        assert_eq!(pd, cd);
        assert_eq!(cd, rd);
        assert_eq!(pv + cv * 2, rv);
    }
}

#[test]
fn root_and_recovery_transitions_are_monotone_except_explicit_retry() {
    use DelegationRootState::*;
    assert!(Open.can_transition_to(Sealed));
    assert!(Sealed.can_transition_to(Merging));
    assert!(Merging.can_transition_to(Closed));
    assert!(Open.can_transition_to(Closed));
    assert!(!Closed.can_transition_to(Open));
    assert!(!Open.can_transition_to(Merging));
    assert_eq!(serde_json::to_string(&Sealed).unwrap(), r#""SEALED""#);
    assert!(DelegatedCredentialState::Active.can_transition_to(DelegatedCredentialState::Revoked));
    assert!(!DelegatedCredentialState::Revoked.can_transition_to(DelegatedCredentialState::Active));
    assert!(ResumeRequestState::Started.can_transition_to(ResumeRequestState::Pending));
    assert!(!ResumeRequestState::Completed.can_transition_to(ResumeRequestState::Started));
}
