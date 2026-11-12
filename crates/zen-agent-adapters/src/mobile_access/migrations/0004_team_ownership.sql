-- Legacy hashes and bodies remain untouched. NULL is deliberately inaccessible.
ALTER TABLE artifacts ADD COLUMN user_id TEXT;
ALTER TABLE outputs ADD COLUMN user_id TEXT;
ALTER TABLE document_exports ADD COLUMN user_id TEXT;
CREATE INDEX artifacts_user ON artifacts(user_id,id);
CREATE INDEX outputs_user ON outputs(user_id,output_id);
CREATE INDEX document_exports_user ON document_exports(user_id,export_id);
PRAGMA user_version=4;
