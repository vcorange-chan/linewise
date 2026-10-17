-- 无时间证据的阅读稿独立承载，不用零/均分时间戳冒充可播放课程。
CREATE TABLE reading_drafts(material_id TEXT PRIMARY KEY,source_hash TEXT NOT NULL,json TEXT NOT NULL);
