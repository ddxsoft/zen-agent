-- Exact affected-table DDL from 5c72a0ec9e6f54302b139c78f4a7cc63bb047133
-- crates/zen-agent-adapters/src/sqlite/schema.rs; unpublished development baseline.
CREATE TABLE IF NOT EXISTS maintenance_jobs (
            maintenance_job_id TEXT PRIMARY KEY,
            job_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            due_at TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            output_json TEXT,
            last_error TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            started_at TEXT,
            finished_at TEXT
        );
