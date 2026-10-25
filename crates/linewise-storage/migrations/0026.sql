-- Private partial transport evidence, never published course sentences.
-- Deleting the owning task deletes its stream records too.
CREATE TABLE processing_text_stream_parts (
 request_id TEXT NOT NULL REFERENCES processing_jobs(request_id) ON DELETE CASCADE,
 generation INTEGER NOT NULL,
 call_id TEXT NOT NULL,
 sequence INTEGER NOT NULL,
 raw BLOB NOT NULL,
 sentences_json TEXT NOT NULL,
 PRIMARY KEY(request_id,generation,call_id,sequence)
);
