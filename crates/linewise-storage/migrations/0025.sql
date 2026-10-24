-- Course-owned prefix metadata survives task-list deletion. Deleting the
-- course removes these metadata/receipts by FK; retired parent UUIDs remain
-- in the existing registry and prevent late work from recreating the course.
CREATE TABLE course_batch_production(
 material_id TEXT PRIMARY KEY REFERENCES materials(material_id) ON DELETE CASCADE,
 parent_request_id TEXT NOT NULL UNIQUE,
 plan_id TEXT NOT NULL,
 plan_json TEXT NOT NULL,
 next_index INTEGER NOT NULL CHECK(next_index>0),
 published_until_ms INTEGER NOT NULL CHECK(published_until_ms>=0),
 sentence_count INTEGER NOT NULL CHECK(sentence_count>=0),
 prefix_hash TEXT NOT NULL
);
CREATE TABLE course_batch_publications(
 parent_request_id TEXT NOT NULL REFERENCES course_batch_production(parent_request_id) ON DELETE CASCADE,
 batch_index INTEGER NOT NULL CHECK(batch_index>=0),
 input_hash TEXT NOT NULL,
 receipt BLOB NOT NULL,
 receipt_hash TEXT NOT NULL,
 PRIMARY KEY(parent_request_id,batch_index)
);
