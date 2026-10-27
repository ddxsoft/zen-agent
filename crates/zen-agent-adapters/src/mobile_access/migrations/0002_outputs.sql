CREATE TABLE outputs (
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 owner TEXT NOT NULL, output_id TEXT NOT NULL UNIQUE,
 session_id TEXT NOT NULL, client_output_id TEXT NOT NULL, turn_id TEXT NOT NULL UNIQUE,
 intent_digest TEXT NOT NULL, record_revision INTEGER NOT NULL,
 phase TEXT NOT NULL CHECK(phase IN ('queued','generating','validating','ready','failed','cancelled','interrupted')),
 body TEXT NOT NULL,
 UNIQUE(owner,session_id,client_output_id),
 FOREIGN KEY(owner,session_id) REFERENCES session_owners(owner,session_id),
 FOREIGN KEY(turn_id) REFERENCES message_admissions(turn_id)
);
CREATE INDEX outputs_page ON outputs(owner,seq DESC);
PRAGMA user_version=2;
