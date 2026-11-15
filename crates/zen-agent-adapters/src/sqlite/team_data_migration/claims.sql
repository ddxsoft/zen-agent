CREATE TABLE IF NOT EXISTS team_data_migration_issues (
    source_item_id TEXT PRIMARY KEY,
    source_database TEXT NOT NULL,
    source_table TEXT NOT NULL,
    source_row_id TEXT NOT NULL,
    source_sha256 TEXT NOT NULL CHECK(length(source_sha256)=64),
    source_after_sha256 TEXT,
    aggregate_id TEXT NOT NULL,
    aggregate_sha256 TEXT NOT NULL CHECK(length(aggregate_sha256)=64),
    reason TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('quarantined','proven','proposed','confirmed','applying','complete')),
    claim_id TEXT,
    target_user_id TEXT REFERENCES team_users(user_id),
    proposed_by TEXT NOT NULL REFERENCES team_users(user_id),
    expires_at INTEGER,
    confirmed_by TEXT REFERENCES team_users(user_id),
    confirmed_at INTEGER,
    result_code TEXT,
    UNIQUE(source_database,source_table,source_row_id),
    CHECK(state!='confirmed' OR (confirmed_by=target_user_id AND confirmed_at IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS team_data_claim_target
    ON team_data_migration_issues(target_user_id,claim_id,state);
CREATE INDEX IF NOT EXISTS team_data_claim_aggregate
    ON team_data_migration_issues(aggregate_id,state);
CREATE TABLE IF NOT EXISTS team_data_migration_control (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    active INTEGER NOT NULL CHECK(active IN (0,1))
);
