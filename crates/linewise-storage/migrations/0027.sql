-- Manual structure revisions are one visible course; historical data remains
-- addressable until the user deletes the current revision and its ancestors.
CREATE TABLE manual_structure_revisions(
 parent_material_id TEXT PRIMARY KEY REFERENCES materials(material_id),
 material_id TEXT NOT NULL UNIQUE REFERENCES materials(material_id)
);
