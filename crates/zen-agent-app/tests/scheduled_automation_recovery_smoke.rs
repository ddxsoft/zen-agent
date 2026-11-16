#[test]
fn claim_first_dispatch_has_no_legacy_candidate_or_upsert_bypass() {
    let workflow = include_str!("../src/stewardship/workflow/schedules.rs");
    let service = include_str!("../src/app/services/stewardship.rs");

    for required in [
        "recover_expired_scheduled_automation_runs",
        "claim_scheduled_automation_runs",
        "begin_scheduled_automation_action",
        "complete_scheduled_automation_run",
        "fail_scheduled_automation_run",
    ] {
        assert!(
            workflow.contains(required),
            "missing claim-first stage: {required}"
        );
    }
    for forbidden in [
        "list_scheduled_automation_candidates",
        "get_scheduled_automation_run_by_dedupe_key",
    ] {
        assert!(
            !workflow.contains(forbidden),
            "legacy pre-reservation bypass remains: {forbidden}"
        );
    }
    assert!(
        !service.contains("upsert_scheduled_automation_run"),
        "service must not persist an outcome outside the fenced completion mutation"
    );
}

#[test]
fn action_identity_is_threaded_to_every_external_action_reconciliation() {
    let schedules = include_str!("../src/stewardship/workflow/schedules.rs");
    let composition = include_str!("../src/app/composition/channel_stewardship_scheduler.rs");
    let handoff = include_str!("../src/app/boundaries/stewardship_handoff.rs");
    let delivery = include_str!("../src/channel/workflow/delivery.rs");

    assert!(schedules.contains("struct ScheduledActionContext"));
    assert!(schedules.contains("claimed.execution.action_identity.clone()"));
    for component in ["approval-task", "approval-request", "delivery-attempt"] {
        assert!(
            composition.contains(component),
            "missing stable component {component}"
        );
    }
    assert!(handoff.contains("\"draft-task\""));
    assert!(delivery.contains("get_delivery_attempt(&reservation_id)"));
}

#[test]
fn started_tool_error_is_recovery_required_and_not_automatically_retried() {
    let schedules = include_str!("../src/stewardship/workflow/schedules.rs");
    assert!(schedules.contains("SchedulerRetryDisposition::RecoveryRequired"));
    assert!(schedules.contains("SchedulerFailureClass::OutcomeUnknown"));
    assert!(schedules.contains("tool action started without terminal evidence"));
}
