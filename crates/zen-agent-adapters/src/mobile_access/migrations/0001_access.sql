CREATE TABLE access_metadata (key TEXT PRIMARY KEY, value BLOB NOT NULL);
CREATE TABLE receipts (
 seq INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT NOT NULL, id TEXT NOT NULL UNIQUE,
 binding_id TEXT NOT NULL, binding_revision TEXT NOT NULL, request_id TEXT NOT NULL,
 input_digest TEXT NOT NULL, kind TEXT NOT NULL, body TEXT,
 expires_at INTEGER NOT NULL, retire_at INTEGER NOT NULL,
 UNIQUE(owner,binding_id,request_id)
);
CREATE INDEX receipts_expiry ON receipts(owner,expires_at,retire_at);
CREATE TABLE artifacts (
 seq INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT NOT NULL, id TEXT NOT NULL UNIQUE,
 source_result_id TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL,
 UNIQUE(owner,source_result_id)
);
CREATE INDEX artifacts_page ON artifacts(owner,kind,seq DESC);
CREATE TABLE session_owners (
 seq INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT NOT NULL, session_id TEXT NOT NULL UNIQUE,
 body TEXT NOT NULL, UNIQUE(owner,session_id)
);
CREATE INDEX sessions_page ON session_owners(owner,seq DESC);
CREATE TABLE message_admissions (
 seq INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT NOT NULL, session_id TEXT NOT NULL,
 client_message_id TEXT NOT NULL, turn_id TEXT NOT NULL UNIQUE, input_digest TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('queued','running','awaiting_approval','cancelling','succeeded','failed','cancelled','interrupted')),
 revision INTEGER NOT NULL, owner_epoch TEXT NOT NULL,
 execution_blocked INTEGER NOT NULL CHECK(execution_blocked IN (0,1)),
 body TEXT NOT NULL, command_json TEXT NOT NULL, stop_confirmation_reason TEXT,
 UNIQUE(owner,session_id,client_message_id),
 FOREIGN KEY(owner,session_id) REFERENCES session_owners(owner,session_id),
 CHECK(status NOT IN ('queued','running','awaiting_approval','cancelling') OR execution_blocked=1)
);
CREATE UNIQUE INDEX one_active_session ON message_admissions(owner,session_id) WHERE execution_blocked=1;
CREATE INDEX admissions_page ON message_admissions(owner,session_id,seq DESC);
PRAGMA user_version=1;
