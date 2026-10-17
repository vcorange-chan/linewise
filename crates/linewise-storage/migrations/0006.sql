-- v6也作为LocalCancelled派发审计载荷的读取版本门，旧v5明确拒绝。
CREATE TABLE sentence_choices(sentence_id TEXT PRIMARY KEY REFERENCES sentences(sentence_id),json TEXT NOT NULL);
CREATE TABLE translation_cache_local(cache_key TEXT PRIMARY KEY,translation TEXT NOT NULL);
