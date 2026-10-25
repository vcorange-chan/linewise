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
fn bookmark(
    connection: &Connection,
    id: &str,
) -> Result<Option<linewise_core::playback::PlaybackBookmark>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM playback_bookmarks WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    json.map(|s| serde_json::from_str(&s).map_err(corrupt))
        .transpose()
}
fn bookmark_preference(
    bookmark: &linewise_core::playback::PlaybackBookmark,
) -> Result<linewise_core::lww::PreferenceRecord, StorageError> {
    Ok(linewise_core::lww::PreferenceRecord {
        scope: bookmark.material_id.clone(),
        payload: serde_json::to_string(bookmark).map_err(corrupt)?,
        updated_at: bookmark.updated_at,
    })
}
fn result(
    connection: &Connection,
    id: &str,
    fingerprint: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    super::job_purge::assert_not_deleted(connection, id)?;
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
    fn daily_usage(
        &self,
        day_id: i64,
    ) -> Result<linewise_core::study::DailyStudyUsage, StorageError> {
        self.lock()?.query_row("SELECT COUNT(CASE WHEN kind='new' THEN 1 END),COUNT(CASE WHEN kind='review' THEN 1 END) FROM study_daily_usage WHERE day_id=?1",[day_id],|r|Ok(linewise_core::study::DailyStudyUsage {new_cards:r.get(0)?,review_cards:r.get(1)?})).map_err(io)
    }
    fn card_owners(&self) -> Result<std::collections::BTreeMap<String, String>, StorageError> {
        let connection = self.lock()?;
        let mut statement=connection.prepare("SELECT srs_records.sentence_id,sentences.material_id FROM srs_records JOIN sentences USING(sentence_id) ORDER BY sentence_id").map_err(io)?;
        let rows = statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(io)?;
        rows.collect::<Result<_, _>>().map_err(io)
    }
    fn bookmark(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::playback::PlaybackBookmark>, StorageError> {
        bookmark(&*self.lock()?, id)
    }
    fn save_bookmark(
        &self,
        request_id: &str,
        fingerprint: &str,
        next: &linewise_core::playback::PlaybackBookmark,
    ) -> Result<linewise_core::playback::PlaybackBookmark, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        super::job_purge::assert_not_deleted(&tx, request_id)?;
        let envelope: Option<(String, Option<Vec<u8>>)> = tx
            .query_row(
                "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
                [request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        let Some((hash, result)) = envelope else {
            return Err(StorageError::Conflict(
                "missing playback save envelope".into(),
            ));
        };
        if hash != fingerprint {
            return Err(StorageError::Conflict("playback UUID input changed".into()));
        }
        if let Some(result) = result {
            return serde_json::from_slice(&result).map_err(corrupt);
        }
        let owner: Option<(String, String)> = tx
            .query_row(
                "SELECT material_id,json FROM sentences WHERE sentence_id=?1",
                [&next.sentence_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        let Some((material_id, sentence)) = owner else {
            return Err(StorageError::Conflict("bookmark sentence missing".into()));
        };
        if material_id != next.material_id {
            return Err(StorageError::Conflict(
                "bookmark sentence ownership mismatch".into(),
            ));
        }
        let sentence: linewise_core::Sentence = serde_json::from_str(&sentence).map_err(corrupt)?;
        let media: Option<String> = tx
            .query_row(
                "SELECT json FROM material_media WHERE material_id=?1",
                [&material_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        let media: Option<linewise_core::execution::MediaAssets> = media
            .map(|json| serde_json::from_str(&json).map_err(corrupt))
            .transpose()?;
        let evidence = linewise_core::acoustic_boundary::TimeRange {
            start_ms: sentence.start_ms,
            end_ms: sentence.end_ms,
        };
        let range = media
            .as_ref()
            .and_then(|assets| assets.acoustic_boundaries.as_ref())
            .map_or(evidence, |boundaries| boundaries.playback_for(evidence));
        // A sentence ID anchors the course bookmark, not its legal navigation
        // range. Prepared media includes gaps, intro and tail without text.
        let valid_position = media.as_ref().map_or(
            range.start_ms <= next.position_ms && next.position_ms <= range.end_ms,
            |assets| next.position_ms <= assets.contract.source_duration_ms(),
        );
        if !valid_position || !(0..=253_402_214_400_000).contains(&next.updated_at) {
            return Err(corrupt("invalid bookmark position or clock"));
        }
        linewise_core::playback::PlaybackState::new()
            .set_rate(next.rate)
            .map_err(corrupt)?;
        let mut selected = next.clone();
        if let Some(old) = bookmark(&tx, &next.material_id)? {
            let old_record = bookmark_preference(&old)?;
            let next_record = bookmark_preference(next)?;
            if linewise_core::lww::lww_merge(&old_record, &next_record) == &old_record {
                selected = old;
            }
        }
        let json = serde_json::to_string(&selected).map_err(corrupt)?;
        tx.execute("INSERT INTO playback_bookmarks(material_id,json) VALUES(?1,?2) ON CONFLICT(material_id) DO UPDATE SET json=excluded.json",params![selected.material_id,json]).map_err(io)?;
        tx.execute(
            "UPDATE idempotency_keys SET result=?2 WHERE key=?1",
            params![request_id, json.as_bytes()],
        )
        .map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(selected)
    }
    fn settings(&self) -> Result<linewise_core::learning::LearningSettings, StorageError> {
        let json: Option<String> = self
            .lock()?
            .query_row("SELECT json FROM learning_settings WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(io)?;
        json.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
            .map(|v| v.unwrap_or_default())
    }
    fn save_settings(
        &self,
        request_id: &str,
        fingerprint: &str,
        settings: &linewise_core::learning::LearningSettings,
    ) -> Result<linewise_core::learning::LearningSettings, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        let envelope: Option<(String, Option<Vec<u8>>)> = tx
            .query_row(
                "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
                [request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        let Some((saved_hash, result)) = envelope else {
            return Err(StorageError::Conflict(
                "missing settings command envelope".into(),
            ));
        };
        if saved_hash != fingerprint {
            return Err(StorageError::Conflict("settings UUID input changed".into()));
        }
        if let Some(result) = result {
            return serde_json::from_slice(&result).map_err(corrupt);
        }
        let json = serde_json::to_string(settings).map_err(corrupt)?;
        tx.execute("INSERT INTO learning_settings(id,json) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET json=excluded.json",[&json]).map_err(io)?;
        tx.execute(
            "UPDATE idempotency_keys SET result=?2 WHERE key=?1",
            params![request_id, json.as_bytes()],
        )
        .map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(settings.clone())
    }
    fn result(&self, id: &str, fingerprint: &str) -> Result<Option<Vec<u8>>, StorageError> {
        result(&*self.lock()?, id, fingerprint)
    }
    fn card(&self, id: &str) -> Result<Option<SentenceCard>, StorageError> {
        card(&*self.lock()?, id)
    }
    fn cards(&self) -> Result<Vec<SentenceCard>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT s.sentence_id FROM srs_records s JOIN sentences USING(sentence_id) WHERE material_id NOT IN (SELECT parent_material_id FROM manual_structure_revisions) ORDER BY due_at,s.sentence_id")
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
        if let Some(study) = m.study {
            if m.event.kind != "srs_rating"
                || study.is_new != m.expected_card.as_ref().is_none_or(|c| c.reps == 0)
            {
                return Err(corrupt("invalid daily study admission"));
            }
            tx.execute("INSERT INTO study_daily_usage(day_id,sentence_id,kind) VALUES(?1,?2,?3) ON CONFLICT(day_id,sentence_id) DO NOTHING",params![study.day_id,m.event.sentence_id,if study.is_new {"new"} else {"review"}]).map_err(io)?;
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
