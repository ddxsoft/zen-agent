use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::{mobile_access::AccessStorePort, mobile_outputs::OutputStorePort};
async fn claim(s: &SqliteAccessStore, o: &OwnerKey) -> OutputRecord {
    let id = Uuid::new_v4().to_string();
    s.bind_session(o, &id, None).await.unwrap();
    let c = OutputCommand {
        client_output_id: Uuid::new_v4().to_string(),
        preset_id: "generic".into(),
        preset_revision: "1".into(),
        artifact_refs: vec![
            ArtifactRef {
                artifact_id: Uuid::new_v4().to_string(),
            },
            ArtifactRef {
                artifact_id: Uuid::new_v4().to_string(),
            },
        ],
        question: "fixed".into(),
    };
    let r = s
        .claim_output(
            o,
            &id,
            &c,
            &FrozenOutputContext::from_value(json!({"sources":[{"text":"fixed"}]})).unwrap(),
            "preset",
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
    let r = match r {
        OutputClaim::Created(r) => r,
        _ => panic!(),
    };
    let a = s
        .get_admission(o, &r.session_id, &r.turn_id)
        .await
        .unwrap()
        .unwrap();
    s.compare_and_set_turn(
        o,
        &a.turn_id,
        a.revision,
        &TurnUpdate {
            status: PublicTurnStatus::Running,
            owner_epoch: s.epoch(),
            execution_blocked: true,
            final_message_id: None,
            reason_code: None,
        },
    )
    .await
    .unwrap();
    s.cas_output(
        o,
        &r.output_id,
        0,
        &OutputUpdate::phase(OutputPhase::Generating),
    )
    .await
    .unwrap()
}
async fn generated(s: &SqliteAccessStore, o: &OwnerKey, r: OutputRecord) -> OutputRecord {
    let mut u = OutputUpdate::phase(OutputPhase::Validating);
    u.generation_result =
        Some(GenerationResult::new("{}".into(), None, "1".repeat(64), None).unwrap());
    s.cas_output(o, &r.output_id, r.record_revision, &u)
        .await
        .unwrap()
}
#[tokio::test]
async fn startup_recovery_preserves_ready_and_completed_facts_without_generation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("access.sqlite3");
    let s = Arc::new(SqliteAccessStore::connect(&path).await.unwrap());
    let owner = OwnerKey::new("https://issuer.test", "a", "instance").unwrap();
    let r = generated(&s, &owner, claim(&s, &owner).await).await;
    let g = r.generation_result.clone().unwrap();
    let v = ValidationResult {
        valid: true,
        context_sha256: r.frozen.sha256().into(),
        document_sha256: g.sha256(),
        validator_binding: "check".into(),
        validator_revision: "1".into(),
        payload: json!({"data":{"valid":true}}),
    };
    let proof=ValidatedOutput::new(&r.frozen,g,v,json!({"draft":{},"context":serde_json::from_str::<serde_json::Value>(r.frozen.json()).unwrap(),"provenance":{}})).unwrap();
    let ready = s
        .commit_ready(&owner, &r.output_id, r.record_revision, &proof)
        .await
        .unwrap();
    let a = s
        .get_admission(&owner, &r.session_id, &r.turn_id)
        .await
        .unwrap()
        .unwrap();
    s.compare_and_set_turn(
        &owner,
        &a.turn_id,
        a.revision,
        &TurnUpdate {
            status: PublicTurnStatus::Succeeded,
            owner_epoch: s.epoch(),
            execution_blocked: false,
            final_message_id: Some(Uuid::new_v4().to_string()),
            reason_code: None,
        },
    )
    .await
    .unwrap();
    let generating = claim(&s, &owner).await;
    let validating = generated(&s, &owner, claim(&s, &owner).await).await;
    s.close().await;
    let reopened = SqliteAccessStore::connect(&path).await.unwrap();
    zen_agent_service::mobile::recover_access_outputs(&reopened, &owner)
        .await
        .unwrap();
    let kept = reopened
        .get_output(&owner, &ready.output_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.phase, OutputPhase::Ready);
    assert_eq!(kept.document, ready.document);
    for original in [generating, validating] {
        let r = reopened
            .get_output(&owner, &original.output_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.phase, OutputPhase::Interrupted);
        assert_eq!(r.frozen.json(), original.frozen.json());
        assert_eq!(
            r.generation_result.is_some(),
            original.generation_result.is_some()
        );
        assert!(
            reopened
                .get_admission(&owner, &r.session_id, &r.turn_id)
                .await
                .unwrap()
                .unwrap()
                .execution_blocked
        );
    }
}
