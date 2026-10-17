-- 初版迁移不可修改；后续 schema 仅追加新迁移。
CREATE TABLE materials(material_id TEXT PRIMARY KEY, source_hash TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE sentences(sentence_id TEXT PRIMARY KEY, material_id TEXT NOT NULL REFERENCES materials(material_id), json TEXT NOT NULL);
CREATE TABLE tasks(task_id TEXT PRIMARY KEY, request_hash TEXT NOT NULL);
CREATE TABLE task_dispatch(task_id TEXT PRIMARY KEY REFERENCES tasks(task_id), request_hash TEXT NOT NULL);
CREATE TABLE checkpoints(task_id TEXT NOT NULL REFERENCES tasks(task_id), ordinal INTEGER NOT NULL, json TEXT NOT NULL, PRIMARY KEY(task_id, ordinal));
CREATE TABLE raw_responses(task_id TEXT PRIMARY KEY REFERENCES tasks(task_id), hash TEXT NOT NULL, bytes BLOB NOT NULL);
CREATE TABLE idempotency_keys(key TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, expires_at INTEGER NOT NULL, result BLOB);
CREATE TABLE ledger(id INTEGER PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(task_id), billable_ms INTEGER, usage_proof TEXT);
CREATE TABLE practice_events(event_id TEXT PRIMARY KEY, material_id TEXT NOT NULL, sentence_id TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE srs_records(sentence_id TEXT PRIMARY KEY REFERENCES sentences(sentence_id), stability REAL NOT NULL, difficulty REAL NOT NULL, lapses INTEGER NOT NULL, reps INTEGER NOT NULL, last_review_at INTEGER NOT NULL, due_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE wrong_words(sentence_id TEXT NOT NULL REFERENCES sentences(sentence_id), word TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY(sentence_id, word));
