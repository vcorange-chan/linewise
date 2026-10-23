//! Automatic sentence publication; the current processing UUID is completed once.
use super::*;
use linewise_core::{
    execution::NativeSentenceCourseProvenance, ports::NativeSentenceCourseMutation,
};

pub(super) fn provenance(
    connection: &Connection,
    id: &str,
) -> Result<Option<NativeSentenceCourseProvenance>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM course_provenance WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    json.map(|json| {
        let value: NativeSentenceCourseProvenance = serde_json::from_str(&json).map_err(corrupt)?;
        value.validate().map_err(corrupt)?;
        Ok(value)
    })
    .transpose()
}

fn validate(m: &NativeSentenceCourseMutation) -> Result<(), StorageError> {
    let bad = || corrupt("invalid automatic sentence course publication");
    let hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let reading = &m.reading;
    if !linewise_core::execution::valid_request_id(&m.request_id)
        || !hash(&m.fingerprint)
        || !m
            .service_identity
            .starts_with("offline-text-english-sentence-boundaries-v2:")
        || !hash(&reading.material_id)
        || !hash(&reading.source_hash)
        || reading.processing_fingerprint != m.fingerprint
        || reading.sentences.is_empty()
        || reading.sentences.iter().any(String::is_empty)
        || reading.sentences.concat() != reading.raw_text
    {
        return Err(bad());
    }
    let (id, count) = match (&m.course, &m.media, &m.provenance) {
        (None, None, None) if m.analyses.is_empty() => {
            (&reading.material_id, reading.sentences.len())
        }
        (Some(course), Some(media), Some(provenance)) => {
            provenance.validate().map_err(corrupt)?;
            validate_media_assets(media)?;
            if course.material_id == reading.material_id
                || !hash(&course.material_id)
                || course.processing_fingerprint != m.fingerprint
                || course.source_hash != reading.source_hash
                || course.raw != course.linear
                || course.raw.lang != reading.language
                || course.sentences.is_empty()
                || course.sentences.len() != course.raw.cues.len()
                || course.sentences.len() != m.analyses.len()
                || provenance.source_request_id != m.request_id
                || provenance.source_reading_id != reading.material_id
                || provenance.source_hash != reading.source_hash
                || provenance.source_sentence_count != reading.sentences.len()
                || provenance.sentences_sha256
                    != content_hash(&serde_json::to_vec(&reading.sentences).map_err(corrupt)?)
                || provenance.summary().playable_unit_count != course.sentences.len()
                || media.material_id != course.material_id
                || media.raw_audio_path.is_empty()
                || media.raw_audio_path != media.clean_audio_path
                || media.rendered_sha256 != provenance.pcm_sha256
                || !media.contract.mute_spans.spans.is_empty()
                || media.acoustic_boundaries.is_some()
                || media.acoustic_media_identity.is_some()
            {
                return Err(bad());
            }
            linewise_core::validate_subtitle(&course.raw).map_err(|e| corrupt(format!("{e:?}")))?;
            for unit in &provenance.units {
                let Some(index) = unit.course_sentence_index else {
                    continue;
                };
                let range = unit.playback.ok_or_else(bad)?;
                let cue = course.raw.cues.get(index).ok_or_else(bad)?;
                let sentence = course.sentences.get(index).ok_or_else(bad)?;
                let text = reading.sentences[unit.sentence_start..unit.sentence_end].concat();
                let coarse = unit.sentence_end - unit.sentence_start > 1
                    || !matches!(
                        unit.kind,
                        linewise_core::sentence_boundary_v2::BoundaryKindV2::Acoustic
                            | linewise_core::sentence_boundary_v2::BoundaryKindV2::ReliableCtc
                    )
                    || unit.issues.contains(
                        &linewise_core::sentence_boundary_v2::BoundaryIssueV2::UnpunctuatedTail,
                    );
                if cue.id != index as u64
                    || cue.start_ms != range.start_ms
                    || cue.end_ms != range.end_ms
                    || cue.text != text
                    || cue.end_estimated
                    || !cue.words.is_empty()
                    || sentence.id != index as u64
                    || sentence.first_cue_index as usize != index
                    || sentence.last_cue_index as usize != index
                    || sentence.start_ms != range.start_ms
                    || sentence.end_ms != range.end_ms
                    || sentence.raw_text != text
                    || !sentence.words.is_empty()
                    || sentence.fidelity
                        != if coarse {
                            linewise_core::SplitFidelity::Degraded
                        } else {
                            linewise_core::SplitFidelity::Evidenced
                        }
                {
                    return Err(bad());
                }
            }
            for (id, analysis) in course.sentence_ids().iter().zip(&m.analyses) {
                if analysis.sentence_id != *id
                    || analysis.script.is_some()
                    || !analysis.translation.is_empty()
                    || !analysis.target_language.is_empty()
                    || analysis.translation_source_hash.is_some()
                    || analysis
                        .fallback_reason
                        .as_ref()
                        .is_none_or(String::is_empty)
                {
                    return Err(bad());
                }
            }
            (&course.material_id, course.sentences.len())
        }
        _ => return Err(bad()),
    };
    let expected = serde_json::json!({"material_id": id, "sentence_count": count});
    if serde_json::to_vec(&expected).map_err(corrupt)? != m.result {
        return Err(bad());
    }
    Ok(())
}

pub(super) fn commit(
    connection: &mut Connection,
    m: &NativeSentenceCourseMutation,
) -> Result<Vec<u8>, StorageError> {
    if !linewise_core::execution::valid_request_id(&m.request_id)
        || !m
            .service_identity
            .starts_with("offline-text-english-sentence-boundaries-v2:")
    {
        return Err(StorageError::Conflict(
            "publication requires its explicit V2 processing identity".into(),
        ));
    }
    let tx = connection.transaction().map_err(io)?;
    // Completed receipt is historical; replay never depends on today's source.
    let receipt = super::processing_commands::read_processing(
        &tx,
        &m.request_id,
        &m.fingerprint,
        Some(&m.service_identity),
    )?
    .ok_or_else(|| {
        StorageError::Conflict("automatic sentence processing was not accepted".into())
    })?;
    if let Some(bytes) = receipt.result {
        if bytes != m.result {
            return Err(StorageError::Conflict(
                "automatic sentence result changed".into(),
            ));
        }
        return Ok(bytes);
    }
    validate(m)?;
    let json = serde_json::to_string(&m.reading).map_err(corrupt)?;
    let old: Option<String> = tx
        .query_row(
            "SELECT json FROM reading_drafts WHERE material_id=?1",
            [&m.reading.material_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    if old.as_ref().is_some_and(|old| *old != json) {
        return Err(StorageError::Conflict(
            "cannot replace the full source reading draft".into(),
        ));
    }
    let material_collision: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM materials WHERE material_id=?1)",
            [&m.reading.material_id],
            |r| r.get(0),
        )
        .map_err(io)?;
    if material_collision {
        return Err(StorageError::Conflict(
            "full source identity belongs to a course".into(),
        ));
    }
    tx.execute("INSERT INTO reading_drafts(material_id,source_hash,json) VALUES(?1,?2,?3) ON CONFLICT(material_id) DO NOTHING", params![m.reading.material_id,m.reading.source_hash,json]).map_err(io)?;
    if let (Some(course), Some(media), Some(value)) = (&m.course, &m.media, &m.provenance) {
        super::confirmed_timing_course::save_content_immutable(&tx, course, &m.analyses, media)?;
        let json = serde_json::to_string(value).map_err(corrupt)?;
        let old: Option<String> = tx
            .query_row(
                "SELECT json FROM course_provenance WHERE material_id=?1",
                [&course.material_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if old.as_ref().is_some_and(|old| *old != json) {
            return Err(StorageError::Conflict(
                "automatic sentence source coverage changed".into(),
            ));
        }
        tx.execute("INSERT INTO course_provenance(material_id,json) VALUES(?1,?2) ON CONFLICT(material_id) DO NOTHING", params![course.material_id,json]).map_err(io)?;
    }
    super::file_commands::finish_in_transaction(&tx, &m.request_id, &m.fingerprint, &m.result)?;
    tx.commit().map_err(io)?;
    Ok(m.result.clone())
}
