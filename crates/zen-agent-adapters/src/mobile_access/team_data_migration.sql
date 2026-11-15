CREATE TABLE IF NOT EXISTS team_data_migration_barrier (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    active INTEGER NOT NULL CHECK(active IN (0,1))
);
CREATE TABLE IF NOT EXISTS team_data_migration_progress (
    source_item_id TEXT PRIMARY KEY,
    aggregate_sha256 TEXT NOT NULL,
    target_user_id TEXT NOT NULL,
    source_after_sha256 TEXT NOT NULL
);
