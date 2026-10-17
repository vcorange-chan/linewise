-- Queue payload v1 now also supports the text_memory operation and the text
-- command variant. Earlier binaries must reject this version rather than
-- attempting to decode an unknown operation.
-- Small status columns avoid reading the potentially large command BLOB on
-- every overview. Admission writes these alongside the canonical command.
ALTER TABLE processing_jobs ADD COLUMN operation TEXT NOT NULL DEFAULT 'subtitle';
ALTER TABLE processing_jobs ADD COLUMN created_at_ms INTEGER NOT NULL DEFAULT 0;
UPDATE processing_jobs SET
 operation=json_extract(CAST(command AS TEXT),'$.operation'),
 created_at_ms=json_extract(CAST(command AS TEXT),'$.created_at_ms');
