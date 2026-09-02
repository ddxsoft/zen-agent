CREATE TABLE sessions (
    session_id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    authorization_root TEXT,
    working_directory TEXT
);

CREATE TABLE runtime_events (
    event_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    sequence_no INTEGER NOT NULL,
    event_kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    FOREIGN KEY(session_id) REFERENCES sessions(session_id),
    UNIQUE(session_id, sequence_no)
);

INSERT INTO sessions VALUES (
    '00000000-0000-0000-0000-000000000019', 'legacy-workspace', 'IDLE',
    '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '.', '.'
);

INSERT INTO runtime_events VALUES (
    '10000000-0000-0000-0000-000000000019', '00000000-0000-0000-0000-000000000019', 1,
    'ContextSignalEmitted',
    '{"task_id":"task-legacy","pressure_state":"OK","used_context_units":700,"current_estimated_input_units":640,"estimator_revision":1,"max_context_units":8000,"note":"legacy bounded context evidence","pressure_source":"planner_estimate","calibration_source":"cold","context_policy_source":"release_default","memory_recall_candidate_count":5,"memory_recall_scored_count":4,"memory_recall_post_min_score_count":3,"memory_recall_selected_count":2,"reduction_outcome":"no_op","reduction_stage":"none","reduction_bytes_freed":0,"reduction_invocation":"submit_prompt","reduction_apply_mode":"no_apply"}',
    '2026-01-01T00:00:01Z'
);

INSERT INTO runtime_events VALUES (
    '20000000-0000-0000-0000-000000000019', '00000000-0000-0000-0000-000000000019', 2,
    'ModelCallStarted',
    '{"task_id":"task-legacy","provider":"provider-a","model":"model-a","context_request_source":"planned","context_policy_source":"release_default","global_planner_candidate_count":5,"global_planner_selected_candidate_count":3,"global_planner_dropped_candidate_count":2,"calibration_configured_mode":"release_default","calibration_production_path":"calibrated","calibration_reason":"release_default","calibration_raw_estimated_input_units":640,"calibration_effective_estimated_input_units":810}',
    '2026-01-01T00:00:02Z'
);

INSERT INTO runtime_events VALUES (
    '30000000-0000-0000-0000-000000000019', '00000000-0000-0000-0000-000000000019', 3,
    'ContextFinalGuardEvaluated',
    '{"task_id":"task-legacy","model_call_id":"call-legacy","attempt_id":"attempt-legacy","provider":"provider-a","model":"model-a","state":"safe","reason":"within_hard_limit","estimated_input_units":810,"hard_input_limit_units":6278,"remaining_reducible_stage_count":0,"degraded_stage_count":0,"provider_call_allowed":true}',
    '2026-01-01T00:00:03Z'
);
