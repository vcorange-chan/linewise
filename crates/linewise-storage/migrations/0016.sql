-- Native artifacts/permits never extend a sealed original-input manifest.
CREATE TABLE native_stages(
 request_id TEXT NOT NULL REFERENCES processing_jobs(request_id),
 stage_id TEXT NOT NULL,
 attempt INTEGER NOT NULL CHECK(attempt>0),
 generation INTEGER NOT NULL CHECK(generation>0),
 owner_id TEXT NOT NULL,
 owner_term INTEGER NOT NULL CHECK(owner_term>0),
 state TEXT NOT NULL CHECK(state IN ('permitted','running','cancelling','artifact_persisted','stopped','interrupted')),
 revision INTEGER NOT NULL CHECK(revision>=0),
 record BLOB NOT NULL,
 record_hash TEXT NOT NULL,
 output_path TEXT NOT NULL UNIQUE,
 raw BLOB,
 raw_hash TEXT,
 PRIMARY KEY(request_id,stage_id,attempt),
 CHECK((raw IS NULL)=(raw_hash IS NULL))
);
-- At most one possibly executing native invocation, across all generations.
CREATE UNIQUE INDEX native_single_execution_slot ON native_stages((1)) WHERE state!='stopped';
-- A complete artifact alone is not proof the native Future exited. Recovery
-- may mark a job Interrupted, but it must not free the queue for later work.
CREATE TRIGGER native_guard_job_release BEFORE UPDATE OF state ON processing_jobs
 WHEN NEW.state IN ('completed','cancelled','awaiting_retry','needs_manual')
  AND EXISTS(SELECT 1 FROM native_stages WHERE request_id=OLD.request_id AND state!='stopped')
 BEGIN SELECT RAISE(ABORT,'native execution stop not confirmed'); END;
CREATE TRIGGER native_guard_job_claim BEFORE UPDATE OF state,generation ON processing_jobs
 WHEN NEW.state IN ('active','restoring')
  AND (OLD.generation!=NEW.generation OR OLD.state NOT IN ('active','restoring','cancelling'))
  AND EXISTS(SELECT 1 FROM native_stages WHERE state!='stopped')
 BEGIN SELECT RAISE(ABORT,'native execution stop not confirmed'); END;
