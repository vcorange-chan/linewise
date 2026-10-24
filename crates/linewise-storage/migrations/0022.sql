-- Queue retention is independent from immutable reusable execution evidence.
-- This registry contains only UUID and deletion status, never a command/result.
CREATE TABLE processing_request_identities(
 request_id TEXT PRIMARY KEY,
 deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1))
);
INSERT INTO processing_request_identities(request_id) SELECT request_id FROM processing_jobs;
CREATE TABLE job_purge_cleanup(
 request_id TEXT NOT NULL REFERENCES processing_request_identities(request_id),
 path TEXT NOT NULL,
 owned_root TEXT NOT NULL,
 PRIMARY KEY(request_id,path)
);
-- Rebuild cache ownership FKs with foreign_keys still ON. All raw bytes, hashes,
-- cursor values, stop receipts and immutability triggers survive this migration.
CREATE TABLE native_stages_v22(
 request_id TEXT NOT NULL REFERENCES processing_request_identities(request_id),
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

CREATE TABLE asr_plans_v22(
 plan_id TEXT PRIMARY KEY,
 request_id TEXT NOT NULL UNIQUE REFERENCES processing_request_identities(request_id),
 parent_task_id TEXT NOT NULL UNIQUE,
 plan BLOB NOT NULL,
 plan_hash TEXT NOT NULL,
 next_index INTEGER NOT NULL DEFAULT 0 CHECK(next_index>=0),
 next_frame INTEGER NOT NULL DEFAULT 0 CHECK(next_frame>=0),
 chain_hash TEXT NOT NULL,
 revision INTEGER NOT NULL DEFAULT 0 CHECK(revision>=0),
 manifest BLOB,
 manifest_hash TEXT,
 CHECK((manifest IS NULL)=(manifest_hash IS NULL))
);

CREATE TABLE asr_chunks_v22(
 plan_id TEXT NOT NULL REFERENCES asr_plans_v22(plan_id),
 chunk_index INTEGER NOT NULL CHECK(chunk_index>=0),
 receipt BLOB NOT NULL,
 receipt_hash TEXT NOT NULL,
 raw BLOB NOT NULL,
 raw_hash TEXT NOT NULL,
 accepted INTEGER NOT NULL DEFAULT 0 CHECK(accepted IN (0,1)),
 PRIMARY KEY(plan_id,chunk_index)
);

CREATE TABLE native_execution_processes_v22(
 request_id TEXT NOT NULL,
 stage_id TEXT NOT NULL,
 attempt INTEGER NOT NULL,
 binding BLOB NOT NULL,
 binding_hash TEXT NOT NULL,
 PRIMARY KEY(request_id,stage_id,attempt),
 FOREIGN KEY(request_id,stage_id,attempt) REFERENCES native_stages_v22(request_id,stage_id,attempt)
);

CREATE TABLE native_process_deaths_v22(
 request_id TEXT NOT NULL,
 stage_id TEXT NOT NULL,
 attempt INTEGER NOT NULL,
 receipt BLOB NOT NULL,
 receipt_hash TEXT NOT NULL,
 PRIMARY KEY(request_id,stage_id,attempt),
 FOREIGN KEY(request_id,stage_id,attempt) REFERENCES native_execution_processes_v22(request_id,stage_id,attempt)
);
INSERT INTO native_stages_v22 SELECT * FROM native_stages;
INSERT INTO asr_plans_v22 SELECT * FROM asr_plans;
INSERT INTO asr_chunks_v22 SELECT * FROM asr_chunks;
INSERT INTO native_execution_processes_v22 SELECT * FROM native_execution_processes;
INSERT INTO native_process_deaths_v22 SELECT * FROM native_process_deaths;
DROP TRIGGER native_guard_job_release;
DROP TRIGGER native_guard_job_claim;
DROP TABLE native_process_deaths;
DROP TABLE native_execution_processes;
DROP TABLE asr_chunks;
DROP TABLE asr_plans;
DROP TABLE native_stages;
ALTER TABLE native_stages_v22 RENAME TO native_stages;
ALTER TABLE asr_plans_v22 RENAME TO asr_plans;
ALTER TABLE asr_chunks_v22 RENAME TO asr_chunks;
ALTER TABLE native_execution_processes_v22 RENAME TO native_execution_processes;
ALTER TABLE native_process_deaths_v22 RENAME TO native_process_deaths;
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

CREATE TRIGGER asr_chunk_immutable BEFORE UPDATE OF plan_id,chunk_index,receipt,receipt_hash,raw,raw_hash ON asr_chunks
 BEGIN SELECT RAISE(ABORT,'ASR chunk raw receipt is immutable'); END;
CREATE TRIGGER asr_chunk_no_delete BEFORE DELETE ON asr_chunks
 BEGIN SELECT RAISE(ABORT,'ASR chunk raw receipt is immutable'); END;
CREATE TRIGGER asr_plan_identity_immutable BEFORE UPDATE OF plan_id,request_id,parent_task_id,plan,plan_hash ON asr_plans
 BEGIN SELECT RAISE(ABORT,'ASR chunk plan is immutable'); END;

CREATE TRIGGER native_process_binding_immutable BEFORE UPDATE ON native_execution_processes
 BEGIN SELECT RAISE(ABORT,'native execution process binding is immutable'); END;
CREATE TRIGGER native_process_binding_no_delete BEFORE DELETE ON native_execution_processes
 BEGIN SELECT RAISE(ABORT,'native execution process binding is immutable'); END;

CREATE TRIGGER native_process_death_immutable BEFORE UPDATE ON native_process_deaths
 BEGIN SELECT RAISE(ABORT,'native process death receipt is immutable'); END;
CREATE TRIGGER native_process_death_no_delete BEFORE DELETE ON native_process_deaths
 BEGIN SELECT RAISE(ABORT,'native process death receipt is immutable'); END;

-- Tombstones never expire. They stop stale outboxes at every write boundary.
CREATE TRIGGER processing_job_reject_deleted BEFORE INSERT ON processing_jobs
 WHEN EXISTS(SELECT 1 FROM processing_request_identities WHERE request_id=NEW.request_id AND deleted=1)
 BEGIN SELECT RAISE(ABORT,'metadata.job_deleted'); END;
CREATE TRIGGER processing_job_register_identity AFTER INSERT ON processing_jobs
 BEGIN INSERT OR IGNORE INTO processing_request_identities(request_id) VALUES(NEW.request_id); END;
CREATE TRIGGER file_command_reject_deleted BEFORE INSERT ON file_commands
 WHEN EXISTS(SELECT 1 FROM processing_request_identities WHERE request_id=NEW.request_id AND deleted=1)
 BEGIN SELECT RAISE(ABORT,'metadata.job_deleted'); END;
CREATE TRIGGER processing_command_reject_deleted BEFORE INSERT ON processing_commands
 WHEN EXISTS(SELECT 1 FROM processing_request_identities WHERE request_id=NEW.request_id AND deleted=1)
 BEGIN SELECT RAISE(ABORT,'metadata.job_deleted'); END;
CREATE TRIGGER idempotency_reject_deleted BEFORE INSERT ON idempotency_keys
 WHEN EXISTS(SELECT 1 FROM processing_request_identities WHERE request_id=NEW.key AND deleted=1)
 BEGIN SELECT RAISE(ABORT,'metadata.job_deleted'); END;
CREATE TRIGGER deleted_request_identity_no_revive BEFORE UPDATE ON processing_request_identities
 WHEN OLD.deleted=1 OR NEW.request_id!=OLD.request_id
 BEGIN SELECT RAISE(ABORT,'deleted UUID identity is immutable'); END;
CREATE TRIGGER deleted_request_identity_no_delete BEFORE DELETE ON processing_request_identities
 WHEN OLD.deleted=1
 BEGIN SELECT RAISE(ABORT,'deleted UUID identity is immutable'); END;
