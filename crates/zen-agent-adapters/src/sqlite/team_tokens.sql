CREATE TABLE IF NOT EXISTS team_user_daily_tokens (
    user_id TEXT NOT NULL REFERENCES team_users(user_id),
    date_utc TEXT NOT NULL,
    reserved_tokens INTEGER NOT NULL DEFAULT 0 CHECK(reserved_tokens >= 0),
    settled_tokens INTEGER NOT NULL DEFAULT 0 CHECK(settled_tokens >= 0),
    PRIMARY KEY (user_id, date_utc)
);
CREATE TABLE IF NOT EXISTS team_token_attempts (
    attempt_id TEXT PRIMARY KEY,
    invocation_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES team_users(user_id),
    date_utc TEXT NOT NULL,
    reserved_tokens INTEGER NOT NULL CHECK(reserved_tokens > 0),
    settled_tokens INTEGER CHECK(settled_tokens >= 0),
    input_tokens INTEGER CHECK(input_tokens >= 0),
    output_tokens INTEGER CHECK(output_tokens >= 0),
    total_tokens INTEGER CHECK(total_tokens >= 0),
    state TEXT NOT NULL CHECK(state IN ('RESERVED','SETTLED','RELEASED','NEEDS_REVIEW')),
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_team_token_attempts_user_day
ON team_token_attempts(user_id,date_utc,state);
