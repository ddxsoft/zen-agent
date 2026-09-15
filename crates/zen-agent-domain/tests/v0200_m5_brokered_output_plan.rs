use anyhow::Result;
use zen_agent_domain::{
    BackendGeneration, BackendKind, BrokeredOutputApplyPlan, BrokeredOutputApplyPlanInput,
    BrokeredOutputCandidateEvidence, BrokeredOutputMutation, ExecutionIdentity, LeaseNonce,
    LeaseOwnerToken, PreparedEvidenceRecord, ResourceBinding, ResourceIdentity, RiskClass,
    SandboxArtifactIdentity, SecurityDigest,
};

fn digest(character: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", character.to_string().repeat(64))).unwrap()
}

fn plan(mutations: Vec<BrokeredOutputMutation>) -> Result<BrokeredOutputApplyPlan> {
    BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: ExecutionIdentity::parse("550e8400-e29b-41d4-a716-446655440000")?,
        candidate_digest: digest('a'),
        candidate_evidence_digest: digest('b'),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: ResourceBinding::new(
            "/workspace",
            ResourceIdentity::linux(1, 1, 1, 1, None)?,
        )?,
        mutations,
        max_files: 2,
        max_total_bytes: 1024,
    })
}

#[test]
fn plan_digest_binds_create_source_and_fixed_writeback_semantics() -> Result<()> {
    let first = plan(vec![BrokeredOutputMutation::Create {
        relative_path: "nested/result.txt".to_owned(),
        source_digest: digest('c'),
        max_bytes: 64,
    }])?;
    let changed = plan(vec![BrokeredOutputMutation::Create {
        relative_path: "nested/result.txt".to_owned(),
        source_digest: digest('d'),
        max_bytes: 64,
    }])?;

    assert_ne!(
        first.execution_plan_digest(),
        changed.execution_plan_digest()
    );
    assert_eq!(first.risk_class(), RiskClass::WorkspaceWrite);
    assert_eq!(first.backend(), BackendKind::BrokeredInProcess);
    assert!(first.brokered_writeback());
    Ok(())
}

#[test]
fn plan_rejects_untrusted_relative_paths_and_limits() -> Result<()> {
    for path in [
        "",
        "../escape",
        "a/../escape",
        "a//b",
        "a/./b",
        "/absolute",
        "a\\b",
        "C:drive",
        "CON",
        "nul.txt",
        "name.",
        "name ",
    ] {
        assert!(
            plan(vec![BrokeredOutputMutation::Create {
                relative_path: path.to_owned(),
                source_digest: digest('c'),
                max_bytes: 64,
            }])
            .is_err(),
            "accepted unsafe path {path:?}"
        );
    }
    assert!(plan(vec![]).is_err());
    assert!(plan(vec![BrokeredOutputMutation::Create {
        relative_path: "result.txt".to_owned(),
        source_digest: digest('c'),
        max_bytes: 2048,
    }])
    .is_err());
    Ok(())
}

#[test]
fn candidate_evidence_is_opaque_bounded_and_digest_bound() -> Result<()> {
    let execution = ExecutionIdentity::parse("550e8400-e29b-41d4-a716-446655440000")?;
    let locator = SandboxArtifactIdentity::parse(format!("docker-output-v1:{execution}"))?;
    let first = BrokeredOutputCandidateEvidence::new(
        execution.clone(),
        digest('a'),
        locator.clone(),
        digest('b'),
        BackendGeneration::new(1)?,
        2,
        1024,
    )?;
    let changed = BrokeredOutputCandidateEvidence::new(
        execution,
        digest('c'),
        locator,
        digest('b'),
        BackendGeneration::new(1)?,
        2,
        1024,
    )?;

    assert_ne!(first.evidence_digest(), changed.evidence_digest());
    assert!(!format!("{first:?}").contains("/workspace"));
    assert!(BrokeredOutputCandidateEvidence::new(
        ExecutionIdentity::new(),
        digest('a'),
        SandboxArtifactIdentity::parse("C:\\private\\output")?,
        digest('b'),
        BackendGeneration::new(1)?,
        2,
        1024,
    )
    .is_err());
    Ok(())
}

#[test]
fn candidate_persistence_is_bound_to_output_execution_plan_and_owner() -> Result<()> {
    let source = ExecutionIdentity::new();
    let output = ExecutionIdentity::new();
    let candidate = BrokeredOutputCandidateEvidence::new(
        source.clone(),
        digest('a'),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{source}"))?,
        digest('b'),
        BackendGeneration::new(3)?,
        2,
        1024,
    )?;
    let plan_digest = digest('c');
    let nonce = LeaseNonce::parse("1".repeat(32)).unwrap();
    let owner = LeaseOwnerToken::parse("2".repeat(32)).unwrap();
    let record = candidate.persistence_record(&output, &plan_digest, &nonce, &owner)?;

    assert_eq!(
        BrokeredOutputCandidateEvidence::restore_persistence_record(
            &record,
            &output,
            &plan_digest,
            &nonce,
            &owner,
        )?,
        candidate
    );
    assert!(BrokeredOutputCandidateEvidence::restore_persistence_record(
        &record,
        &ExecutionIdentity::new(),
        &plan_digest,
        &nonce,
        &owner,
    )
    .is_err());
    let mut changed = record.bytes().to_vec();
    changed.push(b' ');
    assert!(
        PreparedEvidenceRecord::from_persisted_parts(changed, record.persistence_digest()).is_err()
    );
    Ok(())
}
