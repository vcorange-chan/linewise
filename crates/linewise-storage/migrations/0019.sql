-- Display-only metadata. Frozen command identity and evidence remain untouched.
CREATE TABLE course_metadata(
 material_id TEXT PRIMARY KEY,
 display_name TEXT NOT NULL,
 explicit_name INTEGER NOT NULL DEFAULT 0 CHECK(explicit_name IN (0,1))
);
CREATE TABLE processing_job_metadata(
 request_id TEXT PRIMARY KEY REFERENCES processing_jobs(request_id),
 display_name TEXT,
 renamed INTEGER NOT NULL DEFAULT 0 CHECK(renamed IN (0,1)),
 material_id TEXT,
 hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0,1))
);
INSERT INTO processing_job_metadata(request_id) SELECT request_id FROM processing_jobs;
