CREATE TABLE dispatch_attempt_audit (
    task_id TEXT NOT NULL REFERENCES task_dispatch(task_id),
    ordinal INTEGER NOT NULL CHECK(ordinal >= 0),
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    request_hash TEXT NOT NULL,
    json TEXT NOT NULL,
    PRIMARY KEY(task_id, ordinal)
);
