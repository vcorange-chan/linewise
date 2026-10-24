-- Observational metadata only. Immutable jobs, request identities, response
-- journals and business completion receipts are deliberately unchanged.
ALTER TABLE processing_job_metadata ADD COLUMN progress_json TEXT;
