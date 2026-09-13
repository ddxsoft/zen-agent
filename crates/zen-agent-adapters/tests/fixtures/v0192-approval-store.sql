CREATE TABLE sessions (
    session_id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE tasks (
    task_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    input_text TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(session_id) REFERENCES sessions(session_id)
);

CREATE TABLE remembered_approval_decisions (
    remembered_approval_id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    pattern_key TEXT NOT NULL,
    decision TEXT NOT NULL,
    note TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE approval_requests (
    approval_request_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    requested_action TEXT NOT NULL,
    reason TEXT NOT NULL,
    approval_state TEXT NOT NULL,
    resolution_note TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    resolved_at TEXT,
    safety_context_json TEXT,
    approval_pattern_key TEXT,
    operator_explanation TEXT,
    tool_call_id TEXT,
    approval_source TEXT,
    expires_at TEXT,
    mcp_approval_binding_digest TEXT,
    mcp_approval_expires_at TEXT,
    mcp_approval_consumed_at TEXT,
    mcp_mutation INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY(task_id) REFERENCES tasks(task_id),
    FOREIGN KEY(session_id) REFERENCES sessions(session_id)
);

INSERT INTO sessions VALUES (
    '00000000-0000-0000-0000-000000000192', 'fixture-workspace', 'ACTIVE',
    '2026-09-01T00:00:00Z', '2026-09-01T00:00:00Z'
);

INSERT INTO tasks VALUES (
    '10000000-0000-0000-0000-000000000192',
    '00000000-0000-0000-0000-000000000192', 'fixture-workspace',
    'secret-free migration fixture', 'WAITING_APPROVAL',
    '2026-09-01T00:00:00Z', '2026-09-01T00:00:00Z'
);

INSERT INTO remembered_approval_decisions VALUES
    ('remembered-approve', 'local', 'tool:read-only', 'approve', 'fixture allow', '2026-09-01T00:00:01Z'),
    ('remembered-deny', 'local', 'tool:host-write', 'deny', 'fixture deny', '2026-09-01T00:00:02Z');

INSERT INTO approval_requests (
    approval_request_id, task_id, session_id, requested_action, reason,
    approval_state, resolution_note, created_at, updated_at, resolved_at,
    tool_call_id, approval_source, expires_at, mcp_approval_binding_digest,
    mcp_approval_expires_at, mcp_approval_consumed_at, mcp_mutation
) VALUES
    ('20000000-0000-0000-0000-000000000192',
     '10000000-0000-0000-0000-000000000192',
     '00000000-0000-0000-0000-000000000192',
     '{"tool":"filesystem.read"}', 'fixture pending request', 'PENDING', NULL,
     '2026-09-01T00:00:03Z', '2026-09-01T00:00:03Z', NULL,
     'fixture-call-pending', 'EXISTING_CLIENT', '2026-09-01T00:10:03Z',
     NULL, NULL, NULL, 0),
    ('30000000-0000-0000-0000-000000000192',
     '10000000-0000-0000-0000-000000000192',
     '00000000-0000-0000-0000-000000000192',
     '{"mcp_mutation":true,"server":"fixture","tool":"set_flag"}',
     'fixture approved MCP mutation', 'APPROVED', 'fixture approval',
     '2026-09-01T00:00:04Z', '2026-09-01T00:00:05Z', '2026-09-01T00:00:05Z',
     'fixture-call-mcp', 'EXISTING_CLIENT', '2026-09-01T00:10:04Z',
     'fixture-binding-digest', '2026-09-01T00:10:04Z', NULL, 1);
