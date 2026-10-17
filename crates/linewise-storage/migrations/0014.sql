-- User operations are distinct from provider-level tasks/checkpoints.
CREATE TABLE processing_jobs(
 enqueue_seq INTEGER PRIMARY KEY AUTOINCREMENT,
 request_id TEXT NOT NULL UNIQUE,
 command BLOB NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('queued','active','awaiting_retry','needs_manual','cancelling','interrupted','restoring','completed','cancelled')),
 stage TEXT,
 revision INTEGER NOT NULL DEFAULT 0 CHECK(revision>=0),
 generation INTEGER NOT NULL DEFAULT 0 CHECK(generation>=0),
 owner_id TEXT,
 owner_term INTEGER,
 cancel_requested INTEGER NOT NULL DEFAULT 0 CHECK(cancel_requested IN (0,1)),
 result BLOB,
 failure BLOB,
 CHECK((owner_id IS NULL)=(owner_term IS NULL)),
 CHECK((state='completed')=(result IS NOT NULL)),
 CHECK(state NOT IN ('active','restoring','cancelling') OR owner_id IS NOT NULL)
);
CREATE UNIQUE INDEX processing_single_execution_slot ON processing_jobs((1))
 WHERE state IN ('active','restoring','cancelling');
CREATE TABLE processing_worker(singleton INTEGER PRIMARY KEY CHECK(singleton=1),owner_id TEXT NOT NULL,term INTEGER NOT NULL CHECK(term>0));
