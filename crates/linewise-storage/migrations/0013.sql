-- Processing service identity is independent of frozen business fingerprints.
-- NULL context is permitted only for a proven, immutable legacy completion;
-- it must never be interpreted as the identity of today's configured service.
CREATE TABLE processing_commands(
 request_id TEXT PRIMARY KEY,
 fingerprint TEXT NOT NULL,
 context_hash TEXT,
 result BLOB,
 CHECK(context_hash IS NOT NULL OR result IS NOT NULL),
 CHECK(context_hash IS NULL OR length(context_hash)=64)
);
