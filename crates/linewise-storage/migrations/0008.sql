-- Learned baselines remain immutable; explicit review creates a parallel revision.
CREATE TABLE course_revisions(material_id TEXT PRIMARY KEY REFERENCES materials(material_id),parent_material_id TEXT NOT NULL REFERENCES materials(material_id),request_id TEXT NOT NULL UNIQUE,created_at INTEGER NOT NULL);
