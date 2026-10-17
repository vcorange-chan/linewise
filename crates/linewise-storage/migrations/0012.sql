-- File acceptance survives the short UUID debounce TTL. The inner fingerprint
-- is bound by IdempotencyStore::begin, never guessed from a returned result.
CREATE TABLE file_commands(
 request_id TEXT PRIMARY KEY,
 envelope_hash TEXT NOT NULL,
 inner_fingerprint TEXT,
 legacy_fingerprint TEXT,
 manifest BLOB,
 manifest_hash TEXT,
 result BLOB,
 created_at INTEGER NOT NULL,
 CHECK((manifest IS NULL)=(manifest_hash IS NULL))
);
