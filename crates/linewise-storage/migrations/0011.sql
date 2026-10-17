-- New settings payload includes optional personal daily arrangements.
-- Admit each sentence once per local calendar day, in the learning transaction.
CREATE TABLE study_daily_usage(day_id INTEGER NOT NULL,sentence_id TEXT NOT NULL REFERENCES sentences(sentence_id),kind TEXT NOT NULL CHECK(kind IN ('new','review')),PRIMARY KEY(day_id,sentence_id));
