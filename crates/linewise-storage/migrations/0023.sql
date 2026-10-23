-- Optional source coverage belongs to the course, independently from its queue.
-- Reading drafts are intentionally not cascade parents of derived courses.
CREATE TABLE course_provenance(
 material_id TEXT PRIMARY KEY REFERENCES materials(material_id) ON DELETE CASCADE,
 json TEXT NOT NULL
);
