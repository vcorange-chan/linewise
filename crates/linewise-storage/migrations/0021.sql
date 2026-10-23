-- Listening decisions are immutable receipts independent of course publication.
-- A new UUID appends an explicit change; the original UUID never expires here.
CREATE TABLE sentence_timing_confirmations(
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 command_request_id TEXT NOT NULL UNIQUE,
 fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
 source_request_id TEXT NOT NULL,
 report_sha256 TEXT NOT NULL CHECK(length(report_sha256)=64),
 sentence_index INTEGER NOT NULL CHECK(sentence_index>=0),
 record BLOB NOT NULL,
 record_hash TEXT NOT NULL CHECK(length(record_hash)=64)
);
CREATE INDEX sentence_timing_confirmation_history
 ON sentence_timing_confirmations(source_request_id,seq);
