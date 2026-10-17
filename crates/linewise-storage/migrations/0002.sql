-- 学习事件的命令结果与指纹，同事件和派生快照在一个事务提交。
CREATE TABLE learning_results(event_id TEXT PRIMARY KEY REFERENCES practice_events(event_id), fingerprint TEXT NOT NULL, result BLOB NOT NULL);
CREATE INDEX practice_by_sentence ON practice_events(material_id, sentence_id);
CREATE INDEX srs_due ON srs_records(due_at, sentence_id);
