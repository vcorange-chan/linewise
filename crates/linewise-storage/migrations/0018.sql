-- New native TXT/Align payloads must not be opened by an older binary.
-- Model weights remain in their explicitly selected immutable version; only
-- their identity is admitted here, never a duplicate model copy or exit proof.
CREATE TABLE native_alignment_models(
 request_id TEXT PRIMARY KEY REFERENCES file_commands(request_id),
 envelope TEXT NOT NULL,
 binding BLOB,
 binding_hash TEXT,
 unavailable_reason TEXT,
 CHECK((binding IS NOT NULL AND binding_hash IS NOT NULL AND unavailable_reason IS NULL)
    OR (binding IS NULL AND binding_hash IS NULL AND unavailable_reason IS NOT NULL))
);
ALTER TABLE processing_jobs ADD COLUMN requires_native_runtime INTEGER NOT NULL DEFAULT 0
 CHECK(requires_native_runtime IN (0,1));
