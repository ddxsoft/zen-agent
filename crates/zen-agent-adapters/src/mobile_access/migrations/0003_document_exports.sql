CREATE UNIQUE INDEX outputs_owner_identity ON outputs(owner,output_id);
CREATE TABLE document_exports (
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 export_id TEXT NOT NULL UNIQUE, owner TEXT NOT NULL,
 output_id TEXT NOT NULL, client_export_id TEXT NOT NULL,
 phase TEXT NOT NULL CHECK(phase IN ('queued','awaiting_approval','exporting','rendering','ready','failed','cancelled','interrupted')),
 record_revision INTEGER NOT NULL CHECK(record_revision>=0),
 reserved_bytes INTEGER NOT NULL CHECK(reserved_bytes BETWEEN 0 AND 16777216),
 execution_blocked INTEGER NOT NULL CHECK(execution_blocked IN (0,1)),
 updated_at INTEGER NOT NULL, body TEXT NOT NULL,
 UNIQUE(owner,client_export_id),
 FOREIGN KEY(owner,output_id) REFERENCES outputs(owner,output_id),
 CHECK(phase!='ready' OR (reserved_bytes=0 AND execution_blocked=0))
);
CREATE TABLE document_export_blobs (
 export_id TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('pdf','page_png')),
 page_no INTEGER NOT NULL,
 sha256 TEXT NOT NULL CHECK(length(sha256)=64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
 bytes BLOB NOT NULL,
 PRIMARY KEY(export_id,kind,page_no),
 FOREIGN KEY(export_id) REFERENCES document_exports(export_id) ON DELETE CASCADE,
 CHECK((kind='pdf' AND page_no=0 AND length(bytes) BETWEEN 1 AND 8388608)
    OR (kind='page_png' AND page_no BETWEEN 1 AND 20 AND length(bytes) BETWEEN 1 AND 1048576))
);
CREATE INDEX document_exports_page ON document_exports(owner,output_id,seq DESC);
CREATE INDEX document_exports_cleanup ON document_exports(owner,phase,updated_at);
PRAGMA user_version=3;
