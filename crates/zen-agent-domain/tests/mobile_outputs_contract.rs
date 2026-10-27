use serde_json::json;
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;

fn command() -> OutputCommand {
    serde_json::from_value(json!({"client_output_id":Uuid::new_v4().to_string(),"preset_id":"generic-preset","preset_revision":"1","artifact_refs":[{"artifact_id":Uuid::new_v4().to_string()},{"artifact_id":Uuid::new_v4().to_string()}],"question":"Research question"})).unwrap()
}
fn material() -> (OutputRecord, MessageAdmission) {
    let owner = OwnerKey::new("https://issuer.example", "a", "instance-a").unwrap();
    let record = OutputRecord::queued(
        owner.clone(),
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
        command(),
        FrozenOutputContext::from_value(json!({"sources":[{"text":"fixed 🌙"}]})).unwrap(),
        "a".repeat(64),
    )
    .unwrap();
    let admission = MessageAdmission {
        owner,
        session_id: record.session_id.clone(),
        client_message_id: record.client_output_id.clone(),
        turn_id: record.turn_id.clone(),
        input_digest: record.intent_digest.clone(),
        status: PublicTurnStatus::Running,
        revision: 0,
        owner_epoch: Uuid::new_v4(),
        execution_blocked: true,
        final_message_id: None,
        reason_code: None,
        created_at: record.created_at,
        updated_at: record.updated_at,
    };
    (record, admission)
}
#[test]
fn strict_command_rejects_client_authority_and_empty_selection() {
    let valid = serde_json::to_value(command()).unwrap();
    for key in ["owner", "passed", "ready", "document", "context_json"] {
        let mut bad = valid.clone();
        bad[key] = json!(true);
        assert!(serde_json::from_value::<OutputCommand>(bad).is_err());
    }
    let mut empty = command();
    empty.artifact_refs.clear();
    assert!(empty.validate().is_err());
}
#[test]
fn projection_preserves_generation_when_validation_fails_and_admission_blocks() {
    let (mut r, a) = material();
    r.generation_result =
        Some(GenerationResult::new("{}".into(), None, "b".repeat(64), None).unwrap());
    r.phase = OutputPhase::Failed;
    r.failure_stage = Some(OutputStage::Validation);
    let view = project_output(&r, &a).unwrap();
    assert_eq!(view.generation_status, OutputStageStatus::Succeeded);
    assert_eq!(view.validation_status, OutputStageStatus::Failed);
    assert!(view.execution_blocked);
    assert!(view.document.is_none());
}
#[test]
fn storage_failure_preserves_actual_validation_and_ready_requires_document() {
    let (mut r, a) = material();
    let generation = GenerationResult::new("{}".into(), None, "b".repeat(64), None).unwrap();
    r.validation_result = Some(ValidationResult {
        valid: true,
        context_sha256: r.frozen.sha256().into(),
        document_sha256: generation.sha256(),
        validator_binding: "plain-validator".into(),
        validator_revision: "1".into(),
        payload: json!({"data":{"valid":true}}),
    });
    r.generation_result = Some(generation);
    r.phase = OutputPhase::Failed;
    r.failure_stage = Some(OutputStage::Storage);
    let view = project_output(&r, &a).unwrap();
    assert_eq!(view.validation_status, OutputStageStatus::Succeeded);
    assert_eq!(view.storage_status, OutputStageStatus::Failed);
    r.phase = OutputPhase::Ready;
    r.failure_stage = None;
    assert!(project_output(&r, &a).is_err());
    r.document =
        Some(json!({"draft":{},"context":{"sources":[{"text":"fixed 🌙"}]},"provenance":{}}));
    let view = project_output(&r, &a).unwrap();
    assert_eq!(view.storage_status, OutputStageStatus::Succeeded);
    assert!(view.execution_blocked);
}
