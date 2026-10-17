CREATE TABLE playback_bookmarks(material_id TEXT PRIMARY KEY REFERENCES materials(material_id),json TEXT NOT NULL);
