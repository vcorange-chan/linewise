-- Local ASR chunk receipts are execution artifacts, never sealed original input.
CREATE TABLE asr_plans(
 plan_id TEXT PRIMARY KEY,
 request_id TEXT NOT NULL UNIQUE REFERENCES processing_jobs(request_id),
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
CREATE TABLE asr_chunks(
 plan_id TEXT NOT NULL REFERENCES asr_plans(plan_id),
 chunk_index INTEGER NOT NULL CHECK(chunk_index>=0),
 receipt BLOB NOT NULL,
 receipt_hash TEXT NOT NULL,
 raw BLOB NOT NULL,
 raw_hash TEXT NOT NULL,
 accepted INTEGER NOT NULL DEFAULT 0 CHECK(accepted IN (0,1)),
 PRIMARY KEY(plan_id,chunk_index)
);
-- Raw receipt and bytes cannot be replaced; only validation acceptance changes.
CREATE TRIGGER asr_chunk_immutable BEFORE UPDATE OF plan_id,chunk_index,receipt,receipt_hash,raw,raw_hash ON asr_chunks
 BEGIN SELECT RAISE(ABORT,'ASR chunk raw receipt is immutable'); END;
CREATE TRIGGER asr_chunk_no_delete BEFORE DELETE ON asr_chunks
 BEGIN SELECT RAISE(ABORT,'ASR chunk raw receipt is immutable'); END;
CREATE TRIGGER asr_plan_identity_immutable BEFORE UPDATE OF plan_id,request_id,parent_task_id,plan,plan_hash ON asr_plans
 BEGIN SELECT RAISE(ABORT,'ASR chunk plan is immutable'); END;
CREATE TABLE native_execution_processes(
 request_id TEXT NOT NULL,
 stage_id TEXT NOT NULL,
 attempt INTEGER NOT NULL,
 binding BLOB NOT NULL,
 binding_hash TEXT NOT NULL,
 PRIMARY KEY(request_id,stage_id,attempt),
 FOREIGN KEY(request_id,stage_id,attempt) REFERENCES native_stages(request_id,stage_id,attempt)
);
CREATE TRIGGER native_process_binding_immutable BEFORE UPDATE ON native_execution_processes
 BEGIN SELECT RAISE(ABORT,'native execution process binding is immutable'); END;
CREATE TRIGGER native_process_binding_no_delete BEFORE DELETE ON native_execution_processes
 BEGIN SELECT RAISE(ABORT,'native execution process binding is immutable'); END;
CREATE TABLE native_process_deaths(
 request_id TEXT NOT NULL,
 stage_id TEXT NOT NULL,
 attempt INTEGER NOT NULL,
 receipt BLOB NOT NULL,
 receipt_hash TEXT NOT NULL,
 PRIMARY KEY(request_id,stage_id,attempt),
 FOREIGN KEY(request_id,stage_id,attempt) REFERENCES native_execution_processes(request_id,stage_id,attempt)
);
CREATE TRIGGER native_process_death_immutable BEFORE UPDATE ON native_process_deaths
 BEGIN SELECT RAISE(ABORT,'native process death receipt is immutable'); END;
CREATE TRIGGER native_process_death_no_delete BEFORE DELETE ON native_process_deaths
 BEGIN SELECT RAISE(ABORT,'native process death receipt is immutable'); END;
