use super::*;
use linewise_core::{
    learning::{SentenceCard, WrongWordRecord},
    ports::{LearningMutation, LearningRepo},
};

fn card(connection: &Connection, id: &str) -> Result<Option<SentenceCard>, StorageError> {
    connection.query_row("SELECT sentence_id,due_at,stability,difficulty,reps,lapses,last_review_at,updated_at FROM srs_records WHERE sentence_id=?1", [id], |r| Ok(SentenceCard {
        sentence_id:r.get(0)?,due_at:r.get(1)?,stability:r.get(2)?,difficulty:r.get(3)?,reps:r.get(4)?,lapses:r.get(5)?,last_review_at:r.get(6)?,updated_at:r.get(7)?
    })).optional().map_err(io)
}
fn result(
    connection: &Connection,
    id: &str,
    fingerprint: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    let old: Option<(String, Vec<u8>)> = connection
        .query_row(
            "SELECT fingerprint,result FROM learning_results WHERE event_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    match old {
        Some((hash, bytes)) if hash == fingerprint => Ok(Some(bytes)),
        Some(_) => Err(StorageError::Conflict(
            "learning UUID reused with different input".into(),
        )),
        None => Ok(None),
    }
}
impl LearningRepo for SqliteStores {
    fn result(&self, id: &str, fingerprint: &str) -> Result<Option<Vec<u8>>, StorageError> {
        result(&*self.lock()?, id, fingerprint)
    }
    fn card(&self, id: &str) -> Result<Option<SentenceCard>, StorageError> {
        card(&*self.lock()?, id)
    }
    fn cards(&self) -> Result<Vec<SentenceCard>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT sentence_id FROM srs_records ORDER BY due_at,sentence_id")
            .map_err(io)?;
        let ids = statement
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(io)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(io)?;
        ids.iter()
            .map(|id| card(&connection, id)?.ok_or_else(|| corrupt("missing card")))
            .collect()
    }
    fn wrong_words(&self, id: &str) -> Result<Vec<WrongWordRecord>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT json FROM wrong_words WHERE sentence_id=?1 ORDER BY word")
            .map_err(io)?;
        let rows = statement
            .query_map([id], |r| r.get::<_, String>(0))
            .map_err(io)?;
        rows.map(|r| serde_json::from_str(&r.map_err(io)?).map_err(corrupt))
            .collect()
    }
    fn commit(&self, m: &LearningMutation, fingerprint: &str) -> Result<Vec<u8>, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        if let Some(bytes) = result(&tx, &m.event.event_id, fingerprint)? {
            return Ok(bytes);
        }
        let owner: Option<String> = tx
            .query_row(
                "SELECT material_id FROM sentences WHERE sentence_id=?1",
                [&m.event.sentence_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if owner.as_deref() != Some(&m.event.material_id) {
            return Err(StorageError::Conflict("sentence ownership mismatch".into()));
        }
        if card(&tx, &m.event.sentence_id)? != m.expected_card {
            return Err(StorageError::Conflict(
                "learning snapshot changed; retry command".into(),
            ));
        }
        tx.execute("INSERT INTO practice_events(event_id,material_id,sentence_id,json) VALUES(?1,?2,?3,?4)", params![m.event.event_id,m.event.material_id,m.event.sentence_id,serde_json::to_string(&m.event).map_err(corrupt)?]).map_err(io)?;
        if let Some(c) = &m.next_card {
            if c.sentence_id != m.event.sentence_id
                || !c.stability.is_finite()
                || !c.difficulty.is_finite()
                || c.stability < 0.0
            {
                return Err(corrupt("invalid derived card"));
            }
            tx.execute("INSERT INTO srs_records(sentence_id,due_at,stability,difficulty,reps,lapses,last_review_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(sentence_id) DO UPDATE SET due_at=excluded.due_at,stability=excluded.stability,difficulty=excluded.difficulty,reps=excluded.reps,lapses=excluded.lapses,last_review_at=excluded.last_review_at,updated_at=excluded.updated_at", params![c.sentence_id,c.due_at,c.stability,c.difficulty,c.reps,c.lapses,c.last_review_at,c.updated_at]).map_err(io)?;
        }
        for w in &m.wrong_words {
            if w.sentence_id != m.event.sentence_id {
                return Err(corrupt("wrong word ownership mismatch"));
            }
            tx.execute("INSERT INTO wrong_words(sentence_id,word,json) VALUES(?1,?2,?3) ON CONFLICT(sentence_id,word) DO UPDATE SET json=excluded.json", params![w.sentence_id,w.word,serde_json::to_string(w).map_err(corrupt)?]).map_err(io)?;
        }
        tx.execute(
            "INSERT INTO learning_results(event_id,fingerprint,result) VALUES(?1,?2,?3)",
            params![m.event.event_id, fingerprint, m.result],
        )
        .map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(m.result.clone())
    }
}
