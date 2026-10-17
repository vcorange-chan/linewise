CREATE TABLE sentence_analysis(sentence_id TEXT PRIMARY KEY REFERENCES sentences(sentence_id), json TEXT NOT NULL);
