#[test]
fn successful_output_is_collected_before_runtime_termination_without_adapter_downcast() {
    let coordinator = include_str!("../src/sandbox_execution/coordinator.rs");
    let collect = coordinator
        .find("collect_successful_output_candidate(&mut lease)")
        .expect("coordinator must collect typed output evidence");
    let terminate = coordinator[collect..]
        .find("terminate_proven(&mut lease)")
        .map(|offset| collect + offset)
        .expect("coordinator must terminate after collection");
    assert!(collect < terminate);
    assert!(!coordinator.contains("downcast"));

    let contracts = include_str!("../src/sandbox_execution/contracts.rs");
    assert!(contracts.contains("pub output_candidate: Option<BrokeredOutputCandidateEvidence>"));
}

#[test]
fn docker_returns_none_for_unrequested_or_empty_output_and_removes_lease_ownership() {
    let docker = include_str!("../../zen-agent-adapters/src/sandbox/docker.rs");
    assert!(docker.contains("if !prepared.output_requested()"));
    assert!(docker.contains("preview_tree_files(candidate.root(), candidate.max_entries())"));
    assert!(docker.contains("WorkspaceOutputApplyPort::discard(&broker, &evidence)"));
    assert!(docker.contains("candidate.discard()"));
    assert!(docker.contains("brokered output candidate cleanup failed after collection"));
    assert!(docker.contains("self.prepared.lock().await.remove(&key)"));
}
