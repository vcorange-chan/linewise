use crate::{App, AppError};
use linewise_core::{
    execution::MediaAssets,
    mute::MuteSpans,
    playback::{AudioTrack, PlaybackMode},
};
use serde::{Deserialize, Serialize};
mod audition;
pub use audition::AuditionMedia;
pub(crate) struct PlaybackSession {
    state: linewise_core::playback::PlaybackState,
    course: crate::workspace::CourseView,
    assets: Option<MediaAssets>,
    bounds: Vec<(u64, u64)>,
    clean_ready: bool,
    invalidated: bool,
    generation: u64,
    pending_seek_ms: Option<u64>,
}
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
fn prepared_course_compatible(
    session: &PlaybackSession,
    course: &crate::workspace::CourseView,
    bounds: &[(u64, u64)],
) -> bool {
    course.language == session.course.language
        && course.sentences.len() >= session.course.sentences.len()
        && bounds.starts_with(&session.bounds)
        && course
            .sentences
            .iter()
            .zip(&session.course.sentences)
            .all(|(next, old)| {
                next.sentence_id == old.sentence_id
                    && next.raw_text == old.raw_text
                    && next.start_ms == old.start_ms
                    && next.end_ms == old.end_ms
            })
}
// The caller supplies this snapshot only after the shared core proves that
// publication changed no source/text/word evidence, just optional seam padding.
fn seam_snapshot_matches(
    session: &PlaybackSession,
    previous: Option<&crate::workspace::CourseView>,
) -> bool {
    previous.is_some_and(|previous| {
        !session.invalidated
            && previous.material_id == session.course.material_id
            && previous.sentences.len() == session.course.sentences.len()
            && course_bounds(previous, &session.assets)
                .is_ok_and(|bounds| prepared_course_compatible(session, previous, &bounds))
    })
}
fn refresh_active_range(session: &mut PlaybackSession, bounds: &[(u64, u64)]) -> bool {
    let index = session.state.sentence_index;
    let changed = session.bounds.get(index) != bounds.get(index);
    if changed {
        let (start, end) = bounds[index];
        if session
            .state
            .loop_ab
            .is_some_and(|(a, b)| a < start || b > end)
        {
            session.state.loop_ab = None;
        }
        if session.state.mode == PlaybackMode::Intensive
            && session.state.playing
            && session.state.position_ms >= end
        {
            session.state.position_ms = end;
            session.state.playing = false;
        }
    }
    changed
}
fn replace_prepared_session(
    session: &mut PlaybackSession,
    mut course: crate::workspace::CourseView,
    assets: MediaAssets,
    bounds: Vec<(u64, u64)>,
) {
    let index = session.state.sentence_index;
    let text_changed = session.course.sentences[index].clean_text
        != course.sentences[index].clean_text
        || session.course.sentences[index].clean_text_spans
            != course.sentences[index].clean_text_spans;
    let source_changed = !session.clean_ready
        || session.assets.as_ref().is_none_or(|old| {
            old.clean_audio_path != assets.clean_audio_path
                || old.rendered_sha256 != assets.rendered_sha256
                || old.source_media_path != assets.source_media_path
        });
    let range_changed = refresh_active_range(session, &bounds);
    course.display_name = session.course.display_name.clone();
    course.source_coverage = session.course.source_coverage.clone();
    session.state.extend_sentence_evidence(&bounds);
    session.course = course;
    session.assets = Some(assets);
    session.bounds = bounds;
    session.clean_ready = true;
    session.invalidated = false;
    if source_changed || text_changed || range_changed {
        session.generation = next_generation();
        session.pending_seek_ms = Some(session.state.position_ms);
    }
}
/// Cached playback commands remain available while a long-running import owns App.
/// All intents use the same state transition function as the regular workspace entry.
#[derive(Clone)]
pub struct PlaybackReader {
    sessions: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, PlaybackSession>>>,
}
impl PlaybackReader {
    /// A range-only user choice never rewrites learning/text or starts playback.
    /// Keep lock ordering identical to publication: cache then short storage CAS.
    pub(crate) fn commit_manual_boundary(
        &self,
        material_id: &str,
        commit: impl FnOnce() -> Result<crate::workspace::CourseView, AppError>,
    ) -> Result<crate::workspace::CourseView, AppError> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        let course = commit()?;
        if let Some(session) = sessions.get_mut(material_id) {
            if let Ok(bounds) = course_bounds(&course, &session.assets) {
                let old_id = session
                    .course
                    .sentences
                    .get(session.state.sentence_index)
                    .map(|s| s.sentence_id.clone());
                if let Some(index) =
                    old_id.and_then(|id| course.sentences.iter().position(|s| s.sentence_id == id))
                {
                    session.state.sentence_index = index;
                    let (start, end) = bounds[index];
                    if session
                        .state
                        .loop_ab
                        .is_some_and(|(a, b)| a < start || b > end)
                    {
                        session.state.loop_ab = None;
                    }
                    if session.state.mode == PlaybackMode::Intensive
                        && session.state.playing
                        && session.state.position_ms >= end
                    {
                        session.state.position_ms = end;
                        session.state.playing = false;
                    }
                    session.state.extend_sentence_evidence(&bounds);
                    session.bounds = bounds;
                    session.course = course.clone();
                    session.generation = next_generation();
                    session.pending_seek_ms = Some(session.state.position_ms);
                }
            }
        }
        Ok(course)
    }
    /// Text-only adoption has no native media command. A stale sounding cache
    /// is left alone; only an already media-less projection may be refreshed.
    pub(crate) fn commit_prepared_text(
        &self,
        mut course: crate::workspace::CourseView,
        commit: impl FnOnce() -> Result<(), AppError>,
    ) -> Result<(), AppError> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        commit()?;
        if let Some(session) = sessions.get_mut(&course.material_id) {
            if session.assets.is_none()
                && session.course.language == course.language
                && session.course.sentences.len() == course.sentences.len()
                && session
                    .course
                    .sentences
                    .iter()
                    .zip(&course.sentences)
                    .all(|(old, next)| {
                        old.sentence_id == next.sentence_id
                            && old.raw_text == next.raw_text
                            && old.start_ms == next.start_ms
                            && old.end_ms == next.end_ms
                    })
            {
                course.display_name = session.course.display_name.clone();
                course.source_coverage = session.course.source_coverage.clone();
                session.course = course;
            }
        }
        Ok(())
    }
    pub(crate) fn commit_prepared_course(
        &self,
        course: crate::workspace::CourseView,
        assets: MediaAssets,
        commit: impl FnOnce() -> Result<(), AppError>,
    ) -> Result<(), AppError> {
        let bounds = course_bounds(&course, &Some(assets.clone()))?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        if let Some(session) = sessions.get(&course.material_id) {
            let compatible = prepared_course_compatible(session, &course, &bounds);
            if !compatible {
                return Err(AppError::Storage(
                    linewise_core::ports::StorageError::Conflict(
                        "prepared_course.snapshot_changed".into(),
                    ),
                ));
            }
        }
        // Same short lock ordering as removal: session -> storage. Native file
        // opening/rendering belongs to the platform and never occurs here.
        commit()?;
        if let Some(session) = sessions.get_mut(&course.material_id) {
            replace_prepared_session(session, course, assets, bounds);
        }
        Ok(())
    }
    /// The append receipt decides whether this is a new publication. An old
    /// batch replay never rewinds the newer persisted or cached prefix.
    pub(crate) fn commit_prepared_batch(
        &self,
        course: crate::workspace::CourseView,
        assets: MediaAssets,
        previous: Option<&crate::workspace::CourseView>,
        commit: impl FnOnce() -> Result<
            linewise_core::course_batch_publication::CourseBatchAppendOutcome,
            AppError,
        >,
    ) -> Result<linewise_core::course_batch_publication::CourseBatchAppendOutcome, AppError> {
        let bounds = course_bounds(&course, &Some(assets.clone()))?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        let outcome = commit()?;
        if !outcome.replayed {
            if let Some(session) = sessions.get_mut(&course.material_id) {
                if prepared_course_compatible(session, &course, &bounds)
                    || seam_snapshot_matches(session, previous)
                {
                    replace_prepared_session(session, course, assets, bounds);
                }
            }
        }
        Ok(outcome)
    }
    /// Extend a live course after an authoritative append. A projection miss is
    /// harmless: it must never roll back publication or restart native media.
    #[cfg(test)]
    pub(crate) fn extend_course_prefix(
        &self,
        course: crate::workspace::CourseView,
        assets: Option<MediaAssets>,
    ) {
        self.extend_course_prefix_from(course, assets, None)
    }
    pub(crate) fn extend_course_prefix_from(
        &self,
        course: crate::workspace::CourseView,
        assets: Option<MediaAssets>,
        previous: Option<&crate::workspace::CourseView>,
    ) {
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get_mut(&course.material_id) else {
            return;
        };
        let old = &session.course;
        if session.invalidated
            || course.reading_only
            || old.reading_only
            || course.language != old.language
            || assets != session.assets
            || course.sentences.len() <= old.sentences.len()
            || (!seam_snapshot_matches(session, previous)
                && !course.sentences[..old.sentences.len()]
                    .iter()
                    .zip(&old.sentences)
                    .all(|(next, old)| {
                        next.sentence_id == old.sentence_id
                            && next.start_ms == old.start_ms
                            && next.end_ms == old.end_ms
                            && next.raw_text == old.raw_text
                            && next.clean_text == old.clean_text
                            && next.raw_text_spans == old.raw_text_spans
                            && next.clean_text_spans == old.clean_text_spans
                            && next.restored == old.restored
                            && next.adopted_ungrounded == old.adopted_ungrounded
                            && next.has_ungrounded == old.has_ungrounded
                            && next.diff == old.diff
                    }))
        {
            return;
        }
        let bounds = course_bounds(&course, &assets).ok();
        let Some(bounds) = bounds else { return };
        if !bounds.starts_with(&session.bounds) && !seam_snapshot_matches(session, previous) {
            return;
        }
        // An active seam change fences old native EOF; an unchanged prefix
        // still emits no seek or playback intent.
        if refresh_active_range(session, &bounds) {
            session.generation = next_generation();
            session.pending_seek_ms = Some(session.state.position_ms);
        }
        session.course = course;
        session.state.extend_sentence_evidence(&bounds);
        session.bounds = bounds;
    }

    pub(crate) fn commit_course_removal(
        &self,
        material_id: &str,
        commit: impl FnOnce() -> Result<linewise_core::course_deletion::CourseRemovalOutcome, AppError>,
    ) -> Result<linewise_core::course_deletion::CourseRemovalOutcome, AppError> {
        // The established lock order is playback session, then storage. No
        // asynchronous or native call runs while this short guard is held.
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        let result = commit()?;
        if !result.replayed {
            if let Some(session) = sessions.get_mut(material_id) {
                session.invalidated = true;
                session.state.playing = false;
                session.pending_seek_ms = None;
                session.generation = next_generation();
            }
        }
        Ok(result)
    }
    pub fn command_if_cached(
        &self,
        material_id: &str,
        intent: PlaybackIntent,
    ) -> Result<Option<PlaybackView>, AppError> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        let Some(session) = sessions.get_mut(material_id) else {
            return Ok(None);
        };
        if audition::is_alignment_audition(material_id) {
            audition::validate_cached_intent(&intent)?;
        }
        if session.invalidated {
            if !matches!(
                intent,
                PlaybackIntent::Tick { .. }
                    | PlaybackIntent::Clock { .. }
                    | PlaybackIntent::Ended { .. }
                    | PlaybackIntent::Pause {}
            ) {
                return Ok(None);
            }
            session.state.playing = false;
            return apply_cached(material_id, session, PlaybackIntent::Pause {}).map(Some);
        }
        apply_cached(material_id, session, intent).map(Some)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum PlaybackIntent {
    Snapshot {},
    Select {
        sentence_id: String,
    },
    Seek {
        position_ms: u64,
    },
    PreviousSentence {},
    NextSentence {},
    Mode {
        mode: PlaybackMode,
    },
    Play {},
    Pause {},
    Tick {
        position_ms: u64,
    },
    /// Device clocks carry the generation captured before asynchronous IO.
    Clock {
        generation: u64,
        position_ms: u64,
    },
    /// A native range reached EOF. This is a declared range, not a measured
    /// audio/output timestamp; the latter remains separate acceptance evidence.
    Ended {
        generation: u64,
        play_until_ms: u64,
    },
    Rate {
        rate: f64,
    },
    Loop {
        start_ms: Option<u64>,
        end_ms: Option<u64>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackView {
    pub generation: u64,
    pub play_until_ms: Option<u64>,
    pub progress_dirty: bool,
    pub source_path: Option<String>,
    pub material_id: String,
    pub sentence_id: String,
    pub sentence_index: usize,
    pub can_previous_sentence: bool,
    pub can_next_sentence: bool,
    pub loop_active: bool,
    pub loop_start_ms: Option<u64>,
    pub loop_end_ms: Option<u64>,
    pub text: String,
    #[serde(default)]
    pub text_spans: Vec<linewise_core::playback_text::PlaybackTextSpan>,
    pub audio_path: Option<String>,
    pub audio_track: AudioTrack,
    pub mode: PlaybackMode,
    pub pending_mode: Option<PlaybackMode>,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub position_in_sentence: bool,
    pub start_ms: u64,
    pub end_ms: u64,
    pub rate: f64,
    pub seek_ms: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavePlaybackRequest {
    pub request_id: String,
    pub material_id: String,
    pub sentence_id: String,
    pub position_ms: u64,
    pub mode: PlaybackMode,
    pub pending_mode: Option<PlaybackMode>,
    pub rate: f64,
    pub now_ms: i64,
}
impl App {
    pub fn save_playback(
        &self,
        request: SavePlaybackRequest,
    ) -> Result<linewise_core::playback::PlaybackBookmark, AppError> {
        if audition::is_alignment_audition(&request.material_id) {
            return Err(AppError::Invalid(
                "alignment audition has no saved learning progress".into(),
            ));
        }
        crate::workspace::valid_command(&request.request_id, request.now_ms)?;
        let fingerprint = linewise_core::cachekey::content_hash(
            &serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?,
        );
        if let linewise_core::ports::IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, request.now_ms)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let course = self.course(&request.material_id)?;
        let index = course
            .sentences
            .iter()
            .position(|s| s.sentence_id == request.sentence_id)
            .ok_or_else(|| AppError::Invalid("bookmark sentence not in course".into()))?;
        let (start, end) = course.sentences[index]
            .start_ms
            .zip(course.sentences[index].end_ms)
            .ok_or_else(|| AppError::Invalid("reading draft has no playback progress".into()))?;
        let evidence = linewise_core::acoustic_boundary::TimeRange {
            start_ms: start,
            end_ms: end,
        };
        let assets = self.stores.materials.media_assets(&request.material_id)?;
        let range = course.sentences[index].playback_bounds.unwrap_or_else(|| {
            assets
                .as_ref()
                .and_then(|assets| assets.acoustic_boundaries.as_ref())
                .map_or(evidence, |boundaries| boundaries.playback_for(evidence))
        });
        let (start, end) = (range.start_ms, range.end_ms);
        let mut bookmark = linewise_core::playback::PlaybackBookmark {
            material_id: request.material_id,
            sentence_id: request.sentence_id,
            position_ms: request.position_ms,
            mode: request.mode,
            pending_mode: request.pending_mode,
            rate: request.rate,
            updated_at: request.now_ms,
        };
        let mut state = linewise_core::playback::PlaybackState::new();
        state
            .restore(&bookmark, index, start, end)
            .map_err(|e| AppError::Invalid(e.into()))?;
        if let Some(assets) = &assets {
            state
                .seek(
                    bookmark.position_ms,
                    assets.contract.source_duration_ms(),
                    &course_bounds(&course, &Some(assets.clone()))?,
                )
                .map_err(|e| AppError::Invalid(e.into()))?;
            bookmark.sentence_id = course.sentences[state.sentence_index].sentence_id.clone();
        }
        bookmark.position_ms = state.position_ms;
        bookmark.mode = state.mode;
        bookmark.pending_mode = None;
        Ok(self
            .stores
            .learning
            .save_bookmark(&request.request_id, &fingerprint, &bookmark)?)
    }
    pub fn begin_media_command(
        &self,
        key: &str,
        fingerprint: &str,
        now: i64,
    ) -> Result<Option<MediaAssets>, AppError> {
        if !linewise_core::execution::valid_request_id(key) {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        match self.stores.idempotency.begin(key, fingerprint, now)? {
            linewise_core::ports::IdemBegin::Replayed(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()))?,
            )),
            _ => Ok(None),
        }
    }
    pub fn finish_media_command(
        &self,
        key: &str,
        fingerprint: &str,
        assets: &MediaAssets,
    ) -> Result<(), AppError> {
        Ok(self.stores.idempotency.finish(
            key,
            fingerprint,
            &serde_json::to_vec(assets).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?)
    }
    pub fn audio_plan(&self, id: &str) -> Result<MuteSpans, AppError> {
        let material = self
            .material(id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let course = self.course(id)?;
        let mut spans = vec![];
        for (sentence, view) in material.sentences.iter().zip(&course.sentences) {
            if view.restored {
                continue;
            }
            if let Some(analysis) = self.stores.materials.analysis(&view.sentence_id)? {
                if let Some(script) = analysis.script {
                    spans.extend(
                        linewise_core::mute::plan_mute_with_policy(
                            sentence,
                            &script,
                            50,
                            analysis.word_timing_policy.as_ref(),
                        )
                        .map_err(AppError::Invalid)?
                        .mute_spans
                        .spans,
                    );
                }
            }
        }
        spans.sort_by_key(|s| s.start_ms);
        if spans
            .windows(2)
            .any(|pair| pair[0].end_ms > pair[1].start_ms)
        {
            return Err(AppError::Invalid("overlapping mute evidence".into()));
        }
        Ok(MuteSpans { spans })
    }
    pub fn register_media(&self, assets: &MediaAssets) -> Result<(), AppError> {
        self.stores.materials.save_media_assets(assets)?;
        self.invalidate_playback(&assets.material_id)
    }
    pub fn invalidate_playback(&self, id: &str) -> Result<(), AppError> {
        if let Some(session) = self
            .playback
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?
            .get_mut(id)
        {
            session.invalidated = true;
            session.state.playing = false;
            session.pending_seek_ms = None;
            session.generation = next_generation();
        }
        Ok(())
    }
    pub fn playback_reader(&self) -> PlaybackReader {
        PlaybackReader {
            sessions: self.playback.clone(),
        }
    }
    pub fn media_assets(&self, id: &str) -> Result<Option<MediaAssets>, AppError> {
        Ok(self.stores.materials.media_assets(id)?)
    }
    pub fn playback(
        &self,
        material_id: &str,
        intent: PlaybackIntent,
    ) -> Result<PlaybackView, AppError> {
        if audition::is_alignment_audition(material_id) {
            return self
                .playback_reader()
                .command_if_cached(material_id, intent)?
                .ok_or_else(|| AppError::Invalid("alignment audition is closed".into()));
        }
        let mut sessions = self
            .playback
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        if sessions
            .get(material_id)
            .is_some_and(|session| session.invalidated)
        {
            sessions.remove(material_id);
        }
        if !sessions.contains_key(material_id) {
            let course = self.course(material_id)?;
            if course.reading_only {
                return Err(AppError::Invalid(
                    "reading draft has no verified audio timeline".into(),
                ));
            }
            if course.sentences.is_empty() {
                return Err(AppError::Invalid("course has no sentences".into()));
            }
            let assets = self.stores.materials.media_assets(material_id)?;
            let mut state = linewise_core::playback::PlaybackState::new();
            let bounds = course_bounds(&course, &assets)?;
            state.position_ms = bounds[0].0;
            if let Some(bookmark) = self.stores.learning.bookmark(material_id)? {
                if let Some(index) = course
                    .sentences
                    .iter()
                    .position(|s| s.sentence_id == bookmark.sentence_id)
                {
                    state
                        .restore(&bookmark, index, bounds[index].0, bounds[index].1)
                        .map_err(|e| AppError::Invalid(e.into()))?;
                    if let Some(assets) = &assets {
                        state
                            .seek(
                                bookmark.position_ms,
                                assets.contract.source_duration_ms(),
                                &bounds,
                            )
                            .map_err(|e| AppError::Invalid(e.into()))?;
                    }
                }
            }
            let clean_ready = assets.as_ref().is_some_and(|a| {
                self.audio_plan(material_id)
                    .is_ok_and(|plan| plan == a.contract.mute_spans)
            });
            sessions.insert(
                material_id.into(),
                PlaybackSession {
                    state,
                    course,
                    assets,
                    bounds,
                    clean_ready,
                    invalidated: false,
                    generation: next_generation(),
                    pending_seek_ms: None,
                },
            );
        }
        let session = sessions
            .get_mut(material_id)
            .ok_or_else(|| AppError::Invalid("playback session missing".into()))?;
        apply_cached(material_id, session, intent)
    }
}
fn course_bounds(
    course: &crate::workspace::CourseView,
    assets: &Option<MediaAssets>,
) -> Result<Vec<(u64, u64)>, AppError> {
    course
        .sentences
        .iter()
        .map(|s| {
            if let Some(range) = s.playback_bounds {
                let duration = assets
                    .as_ref()
                    .map_or(range.end_ms, |a| a.contract.source_duration_ms());
                linewise_core::sentence_playback_bounds::validate_range(range, duration)
                    .map_err(|e| AppError::Invalid(e.into()))?;
                return Ok((range.start_ms, range.end_ms));
            }
            s.start_ms
                .zip(s.end_ms)
                .map(|(start_ms, end_ms)| {
                    let evidence = linewise_core::acoustic_boundary::TimeRange { start_ms, end_ms };
                    let range = assets
                        .as_ref()
                        .and_then(|a| a.acoustic_boundaries.as_ref())
                        .map_or(evidence, |a| a.playback_for(evidence));
                    (range.start_ms, range.end_ms)
                })
                .ok_or_else(|| AppError::Invalid("sentence has no verified timeline".into()))
        })
        .collect::<Result<Vec<_>, _>>()
}
fn apply_cached(
    material_id: &str,
    session: &mut PlaybackSession,
    intent: PlaybackIntent,
) -> Result<PlaybackView, AppError> {
    let stale_device = matches!(&intent, PlaybackIntent::Clock { generation, .. } | PlaybackIntent::Ended { generation, .. } if *generation != session.generation);
    let publication_pending = session.pending_seek_ms.is_some();
    let publication_seek = if stale_device || matches!(&intent, PlaybackIntent::Tick { .. }) {
        None
    } else {
        session.pending_seek_ms
    };
    let state = &mut session.state;
    let course = &session.course;
    let assets = &session.assets;
    let (current_start, current_end) = session.bounds[state.sentence_index];
    let mut seek = publication_seek;
    let prior_sentence = state.sentence_index;
    let was_playing = state.playing;
    let previous_track = state.track();
    let duration_ms = assets
        .as_ref()
        .map(|a| a.contract.source_duration_ms())
        .unwrap_or_else(|| session.bounds.last().map_or(0, |b| b.1));
    let previous_limit = state.play_until_ms_with_duration(&session.bounds, duration_ms);
    let mut explicit_progress = !matches!(
        &intent,
        PlaybackIntent::Snapshot {}
            | PlaybackIntent::Tick { .. }
            | PlaybackIntent::Clock { .. }
            | PlaybackIntent::Ended { .. }
    );
    let mut completed = false;
    match intent {
        PlaybackIntent::Snapshot {} => {}
        PlaybackIntent::Select { sentence_id } => {
            let index = course
                .sentences
                .iter()
                .position(|s| s.sentence_id == sentence_id)
                .ok_or_else(|| AppError::Invalid("sentence not in course".into()))?;
            seek = Some(select_sentence(state, &session.bounds, index));
        }
        PlaybackIntent::Seek { position_ms } => {
            seek = Some(
                state
                    .seek(position_ms, duration_ms, &session.bounds)
                    .map_err(|e| AppError::Invalid(e.into()))?,
            );
        }
        PlaybackIntent::PreviousSentence {} => {
            if let Some(index) = state.sentence_index.checked_sub(1) {
                seek = Some(select_sentence(state, &session.bounds, index));
            } else {
                explicit_progress = false;
            }
        }
        PlaybackIntent::NextSentence {} => {
            let index = state.sentence_index + 1;
            if index < session.bounds.len() {
                seek = Some(select_sentence(state, &session.bounds, index));
            } else {
                explicit_progress = false;
            }
        }
        PlaybackIntent::Mode { mode } => state.set_mode(mode, current_start, current_end),
        PlaybackIntent::Play {} => {
            if assets.is_none() {
                return Err(AppError::Invalid("media.not_prepared".into()));
            }
            if state.position_ms >= current_end && !state.after_last_sentence() {
                let at_course_end = session
                    .bounds
                    .last()
                    .is_some_and(|(_, end)| state.position_ms >= *end);
                if state.mode == PlaybackMode::Intensive || at_course_end {
                    state.position_ms = current_start;
                }
                // Continuous resumes at B, including any gap before the next
                // sentence. Explicit seek also clears a completed native range.
                seek = Some(state.position_ms);
            }
            state.playing = true;
        }
        PlaybackIntent::Pause {} => state.playing = false,
        PlaybackIntent::Tick { position_ms } => {
            if !publication_pending {
                seek = state.tick_with_duration(position_ms, &session.bounds, duration_ms);
            }
        }
        PlaybackIntent::Clock {
            generation,
            position_ms,
        } => {
            if generation == session.generation && state.playing && !publication_pending {
                seek = state.tick_with_duration(position_ms, &session.bounds, duration_ms);
            }
        }
        PlaybackIntent::Ended {
            generation,
            play_until_ms,
        } => {
            if generation == session.generation
                && !publication_pending
                && state.playing
                && state.play_until_ms_with_duration(&session.bounds, duration_ms)
                    == Some(play_until_ms)
            {
                seek = state.tick_with_duration(play_until_ms, &session.bounds, duration_ms);
                if state.playing && seek.is_none() {
                    // A continuing accepted range must explicitly clear EOF
                    // without skipping gaps on the shared absolute timeline.
                    seek = Some(state.position_ms);
                }
                completed = true;
            }
        }
        PlaybackIntent::Rate { rate } => state
            .set_rate(rate)
            .map_err(|e| AppError::Invalid(e.into()))?,
        PlaybackIntent::Loop { start_ms, end_ms } => {
            let range = match (start_ms, end_ms) {
                (Some(a), Some(b)) => Some((a, b)),
                (None, None) => None,
                _ => return Err(AppError::Invalid("AB loop requires both endpoints".into())),
            };
            state
                .set_loop(range, current_start, current_end)
                .map_err(|e| AppError::Invalid(e.into()))?;
        }
    }
    let sentence = &course.sentences[state.sentence_index];
    let manual_preview = audition::is_manual_boundary_audition(material_id);
    let track = if manual_preview {
        AudioTrack::Raw
    } else {
        state.track()
    };
    let source_path = assets.as_ref().and_then(|a| a.source_media_path.clone());
    let path = assets.as_ref().filter(|_| session.clean_ready).map(|a| {
        if manual_preview {
            a.raw_audio_path.clone()
        } else {
            a.clean_audio_path.clone()
        }
    });
    if path.is_none() {
        state.playing = false;
    }
    if explicit_progress
        || completed
        || (seek.is_some() && publication_seek.is_none())
        || previous_track != state.track()
        || previous_limit != state.play_until_ms_with_duration(&session.bounds, duration_ms)
        || was_playing != state.playing
    {
        session.generation = next_generation();
    }
    let text = sentence.clean_text.clone();
    if publication_seek.is_some() {
        session.pending_seek_ms = None;
    }
    Ok(PlaybackView {
        generation: session.generation,
        play_until_ms: path
            .as_ref()
            .and_then(|_| state.play_until_ms_with_duration(&session.bounds, duration_ms)),
        progress_dirty: !audition::is_alignment_audition(material_id)
            && (explicit_progress
                || prior_sentence != state.sentence_index
                || (was_playing && !state.playing)),
        source_path,
        material_id: material_id.into(),
        sentence_id: sentence.sentence_id.clone(),
        sentence_index: state.sentence_index,
        can_previous_sentence: state.sentence_index > 0,
        can_next_sentence: state.sentence_index + 1 < session.bounds.len(),
        loop_active: state.loop_ab.is_some(),
        loop_start_ms: state.loop_ab.map(|(start, _)| start),
        loop_end_ms: state.loop_ab.map(|(_, end)| end),
        text,
        text_spans: linewise_core::playback_text::at_position(
            &sentence.clean_text_spans,
            state.position_ms,
        ),
        audio_path: path,
        audio_track: track,
        mode: state.mode,
        pending_mode: state.pending_mode,
        playing: state.playing,
        position_ms: state.position_ms,
        duration_ms,
        position_in_sentence: state.position_in_sentence(&session.bounds),
        start_ms: session.bounds[state.sentence_index].0,
        end_ms: session.bounds[state.sentence_index].1,
        rate: state.rate,
        seek_ms: seek,
    })
}

fn select_sentence(
    state: &mut linewise_core::playback::PlaybackState,
    bounds: &[(u64, u64)],
    index: usize,
) -> u64 {
    state.select(index, bounds[index].0);
    state.position_ms
}

#[cfg(test)]
mod mode_contract_tests {
    use super::*;
    use crate::workspace::{CourseView, SentenceView};
    use linewise_core::{
        mute::ProcessedAudioContract, playback::PlaybackState, playback_text::TimedTextSpan,
    };

    fn session(clean_ready: bool) -> PlaybackSession {
        let bounds = vec![(0, 1000), (1500, 2000)];
        let sentences = bounds
            .iter()
            .enumerate()
            .map(|(index, &(start, end))| {
                let raw = format!("raw {index}");
                let clean = format!("clean {index}");
                let spans = |text: String| {
                    vec![TimedTextSpan {
                        text,
                        start_ms: Some(start),
                        end_ms: Some(end),
                    }]
                };
                SentenceView {
                    restored: false,
                    adopted_ungrounded: false,
                    has_ungrounded: false,
                    fallback_reason: None,
                    playback_bounds: None,
                    review_reason: None,
                    information: None,
                    diff: vec![],
                    sentence_id: format!("sentence-{index}"),
                    start_ms: Some(start),
                    end_ms: Some(end),
                    raw_text: raw.clone(),
                    clean_text: clean.clone(),
                    raw_text_spans: spans(raw),
                    clean_text_spans: spans(clean),
                    translation: None,
                }
            })
            .collect();
        PlaybackSession {
            state: PlaybackState::new(),
            course: CourseView {
                source_coverage: None,
                display_name: "Fixture".into(),
                reading_only: false,
                reading_notice: None,
                material_id: "c".into(),
                language: "en".into(),
                sentences,
            },
            assets: Some(MediaAssets {
                acoustic_media_identity: None,
                acoustic_boundaries: None,
                source_media_path: None,
                material_id: "c".into(),
                raw_audio_path: "raw.wav".into(),
                clean_audio_path: "clean.wav".into(),
                rendered_sha256: "a".repeat(64),
                contract: ProcessedAudioContract {
                    source_pcm_samples: 32000,
                    rendered_pcm_samples: 32000,
                    sample_rate_hz: 16000,
                    mute_spans: MuteSpans { spans: vec![] },
                },
            }),
            bounds,
            clean_ready,
            invalidated: false,
            generation: next_generation(),
            pending_seek_ms: None,
        }
    }

    #[test]
    fn playing_mode_changes_only_the_end_on_one_clean_stream_and_text() {
        let mut session = session(true);
        let first = apply_cached("c", &mut session, PlaybackIntent::Play {}).unwrap();
        assert_eq!(first.audio_track, AudioTrack::Clean);
        assert_eq!(first.audio_path.as_deref(), Some("clean.wav"));
        let clock = apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Clock {
                generation: first.generation,
                position_ms: 200,
            },
        )
        .unwrap();
        for mode in [PlaybackMode::Intensive, PlaybackMode::Continuous] {
            let changed = apply_cached("c", &mut session, PlaybackIntent::Mode { mode }).unwrap();
            assert_eq!(changed.mode, mode);
            assert_eq!(changed.pending_mode, None);
            assert!(changed.playing);
            assert_eq!(changed.sentence_id, clock.sentence_id);
            assert_eq!(changed.position_ms, 200);
            assert_eq!(changed.seek_ms, None);
            assert_eq!(changed.source_path, first.source_path);
            assert_eq!(changed.audio_path, first.audio_path);
            assert_eq!(changed.audio_track, AudioTrack::Clean);
            assert_eq!(changed.text, "clean 0");
            assert_eq!(
                changed
                    .text_spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>(),
                "clean 0"
            );
            assert_eq!(
                changed.play_until_ms,
                Some(if mode == PlaybackMode::Intensive {
                    1000
                } else {
                    2000
                })
            );
            let stale = apply_cached(
                "c",
                &mut session,
                PlaybackIntent::Ended {
                    generation: first.generation,
                    play_until_ms: 2000,
                },
            )
            .unwrap();
            assert!(stale.playing);
            assert_eq!(stale.position_ms, 200);
        }
    }

    #[test]
    fn continuous_play_after_intensive_eof_keeps_b_and_the_gap_instead_of_replaying_a() {
        let mut session = session(true);
        apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Mode {
                mode: PlaybackMode::Intensive,
            },
        )
        .unwrap();
        let playing = apply_cached("c", &mut session, PlaybackIntent::Play {}).unwrap();
        let stopped = apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Ended {
                generation: playing.generation,
                play_until_ms: 1000,
            },
        )
        .unwrap();
        assert!(!stopped.playing);
        assert_eq!(stopped.position_ms, 1000);
        let continuous = apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Mode {
                mode: PlaybackMode::Continuous,
            },
        )
        .unwrap();
        assert!(!continuous.playing);
        assert_eq!(continuous.position_ms, 1000);
        assert_eq!(continuous.seek_ms, None);
        let resumed = apply_cached("c", &mut session, PlaybackIntent::Play {}).unwrap();
        assert!(resumed.playing);
        assert_eq!(resumed.position_ms, 1000);
        assert_eq!(resumed.seek_ms, Some(1000));
        assert_eq!(resumed.play_until_ms, Some(2000));
        let next = apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Clock {
                generation: resumed.generation,
                position_ms: 1600,
            },
        )
        .unwrap();
        assert_eq!(next.sentence_index, 1);
        assert_eq!(next.text, "clean 1");
        let intensive = apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Mode {
                mode: PlaybackMode::Intensive,
            },
        )
        .unwrap();
        assert_eq!(intensive.position_ms, 1600);
        assert!(intensive.playing);
        let final_end = apply_cached(
            "c",
            &mut session,
            PlaybackIntent::Ended {
                generation: intensive.generation,
                play_until_ms: 2000,
            },
        )
        .unwrap();
        assert!(!final_end.playing);
        let repeat = apply_cached("c", &mut session, PlaybackIntent::Play {}).unwrap();
        assert_eq!(repeat.position_ms, 1500);
        assert_eq!(repeat.seek_ms, Some(1500));
    }

    #[test]
    fn neither_mode_falls_back_to_raw_when_clean_audio_is_not_ready() {
        let mut session = session(false);
        for mode in [PlaybackMode::Continuous, PlaybackMode::Intensive] {
            apply_cached("c", &mut session, PlaybackIntent::Mode { mode }).unwrap();
            let view = apply_cached("c", &mut session, PlaybackIntent::Play {}).unwrap();
            assert_eq!(view.audio_track, AudioTrack::Clean);
            assert_eq!(view.audio_path, None);
            assert_eq!(view.play_until_ms, None);
            assert!(!view.playing);
        }
    }

    #[test]
    fn previous_and_next_share_select_stop_seek_and_stale_event_rules() {
        for (from, intent, target) in [
            (0, PlaybackIntent::NextSentence {}, 1),
            (1, PlaybackIntent::PreviousSentence {}, 0),
        ] {
            let mut navigated = session(true);
            let mut selected = session(true);
            for fixture in [&mut navigated, &mut selected] {
                // Identifiers deliberately have the opposite lexical order.
                fixture.course.sentences[0].sentence_id = "z-first".into();
                fixture.course.sentences[1].sentence_id = "a-second".into();
                fixture.state.select(from, fixture.bounds[from].0);
                fixture.state.position_ms += 100;
                fixture.state.playing = true;
                fixture.state.rate = 1.5;
                fixture.state.mode = PlaybackMode::Intensive;
                fixture.state.loop_ab = Some(fixture.bounds[from]);
            }
            let stale_generation = navigated.generation;
            let target_id = selected.course.sentences[target].sentence_id.clone();
            let actual = apply_cached("c", &mut navigated, intent).unwrap();
            let expected = apply_cached(
                "c",
                &mut selected,
                PlaybackIntent::Select {
                    sentence_id: target_id,
                },
            )
            .unwrap();
            assert_ne!(actual.generation, stale_generation);
            assert_eq!(actual.sentence_index, target);
            assert!(!actual.playing);
            assert!(!actual.loop_active);
            assert_eq!(actual.seek_ms, Some(navigated.bounds[target].0));
            let mut actual_json = serde_json::to_value(&actual).unwrap();
            let mut expected_json = serde_json::to_value(expected).unwrap();
            actual_json.as_object_mut().unwrap().remove("generation");
            expected_json.as_object_mut().unwrap().remove("generation");
            assert_eq!(actual_json, expected_json);
            let stale = apply_cached(
                "c",
                &mut navigated,
                PlaybackIntent::Clock {
                    generation: stale_generation,
                    position_ms: 900,
                },
            )
            .unwrap();
            assert_eq!(stale.sentence_id, actual.sentence_id);
            assert_eq!(stale.position_ms, actual.position_ms);
            assert!(!stale.playing);
            assert_eq!(stale.seek_ms, None);
        }
    }

    #[test]
    fn navigation_at_course_edges_does_not_wrap_restart_or_clear_loop() {
        for (index, intent) in [
            (0, PlaybackIntent::PreviousSentence {}),
            (1, PlaybackIntent::NextSentence {}),
        ] {
            let mut fixture = session(true);
            fixture.state.select(index, fixture.bounds[index].0);
            fixture.state.position_ms += 100;
            fixture.state.playing = true;
            fixture.state.loop_ab = Some(fixture.bounds[index]);
            let before = apply_cached("c", &mut fixture, PlaybackIntent::Snapshot {}).unwrap();
            let after = apply_cached("c", &mut fixture, intent).unwrap();
            assert_eq!(
                serde_json::to_value(before).unwrap(),
                serde_json::to_value(&after).unwrap()
            );
            assert_eq!(after.can_previous_sentence, index > 0);
            assert_eq!(after.can_next_sentence, index == 0);
            assert!(!after.progress_dirty);
        }
    }

    #[test]
    fn loop_projection_follows_shared_range_and_sentence_selection() {
        let mut fixture = session(true);
        let enabled = apply_cached(
            "c",
            &mut fixture,
            PlaybackIntent::Loop {
                start_ms: Some(100),
                end_ms: Some(800),
            },
        )
        .unwrap();
        assert!(enabled.loop_active);
        assert_eq!(enabled.loop_start_ms, Some(100));
        assert_eq!(enabled.loop_end_ms, Some(800));
        assert_eq!(enabled.play_until_ms, Some(800));
        let paused = apply_cached("c", &mut fixture, PlaybackIntent::Pause {}).unwrap();
        assert!(paused.loop_active);
        let disabled = apply_cached(
            "c",
            &mut fixture,
            PlaybackIntent::Loop {
                start_ms: None,
                end_ms: None,
            },
        )
        .unwrap();
        assert!(!disabled.loop_active);
        assert_eq!(disabled.loop_start_ms, None);
        assert_eq!(disabled.loop_end_ms, None);
        apply_cached(
            "c",
            &mut fixture,
            PlaybackIntent::Loop {
                start_ms: Some(0),
                end_ms: Some(1000),
            },
        )
        .unwrap();
        let next = apply_cached("c", &mut fixture, PlaybackIntent::NextSentence {}).unwrap();
        assert!(!next.loop_active);
        assert_eq!(next.loop_start_ms, None);
        assert_eq!(next.loop_end_ms, None);
    }

    #[test]
    fn navigation_wire_intents_use_shared_course_availability() {
        let mut fixture = session(true);
        let next: PlaybackIntent = serde_json::from_str(r#"{"next_sentence":{}}"#).unwrap();
        let last = apply_cached("c", &mut fixture, next).unwrap();
        let json = serde_json::to_value(last).unwrap();
        assert_eq!(json["can_previous_sentence"], true);
        assert_eq!(json["can_next_sentence"], false);
        assert_eq!(json["loop_active"], false);
        let previous: PlaybackIntent = serde_json::from_str(r#"{"previous_sentence":{}}"#).unwrap();
        let first = apply_cached("c", &mut fixture, previous).unwrap();
        assert_eq!(first.sentence_index, 0);
        assert!(!first.can_previous_sentence);
        assert!(first.can_next_sentence);
    }
    fn append_fixture() -> (PlaybackReader, CourseView, Option<MediaAssets>) {
        let mut cached = session(true);
        cached.assets.as_mut().unwrap().contract.source_pcm_samples = 64000;
        cached
            .assets
            .as_mut()
            .unwrap()
            .contract
            .rendered_pcm_samples = 64000;
        cached.state.playing = true;
        cached.state.position_ms = 321;
        cached.state.loop_ab = Some((0, 1000));
        let mut larger = cached.course.clone();
        let mut added = larger.sentences[1].clone();
        added.sentence_id = "sentence-2".into();
        added.start_ms = Some(2500);
        added.end_ms = Some(3000);
        added.raw_text = "New sentence".into();
        added.clean_text = "New sentence".into();
        added.raw_text_spans.clear();
        added.clean_text_spans.clear();
        larger.sentences.push(added);
        let assets = cached.assets.clone();
        let reader = PlaybackReader {
            sessions: std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::from(
                [("c".into(), cached)],
            ))),
        };
        (reader, larger, assets)
    }
    #[test]
    fn batch_cache_append_preserves_playback_generation_position_loop_and_native_media() {
        let (reader, larger, assets) = append_fixture();
        let (before_state, before_generation, before_assets) = {
            let cache = reader.sessions.lock().unwrap();
            let s = &cache["c"];
            (format!("{:?}", s.state), s.generation, s.assets.clone())
        };
        reader.extend_course_prefix(larger, assets);
        {
            let cache = reader.sessions.lock().unwrap();
            let s = &cache["c"];
            assert_eq!(s.course.sentences.len(), 3);
            assert_eq!(s.bounds, vec![(0, 1000), (1500, 2000), (2500, 3000)]);
            assert_eq!(format!("{:?}", s.state), before_state);
            assert_eq!(s.generation, before_generation);
            assert_eq!(s.assets, before_assets);
            assert!(s.clean_ready);
        }
        let selected = reader
            .command_if_cached(
                "c",
                PlaybackIntent::Select {
                    sentence_id: "sentence-2".into(),
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(selected.sentence_index, 2);
        assert_eq!(selected.position_ms, 2500);
    }
    #[test]
    fn batch_cache_rejects_changed_prefix_media_or_invalidated_session() {
        let (reader, mut larger, assets) = append_fixture();
        larger.sentences[0].clean_text = "Changed".into();
        reader.extend_course_prefix(larger, assets);
        assert_eq!(
            reader.sessions.lock().unwrap()["c"].course.sentences.len(),
            2
        );
        let (reader, larger, mut assets) = append_fixture();
        assets.as_mut().unwrap().clean_audio_path = "different.wav".into();
        reader.extend_course_prefix(larger, assets);
        assert_eq!(
            reader.sessions.lock().unwrap()["c"].course.sentences.len(),
            2
        );
        let (reader, larger, assets) = append_fixture();
        reader
            .sessions
            .lock()
            .unwrap()
            .get_mut("c")
            .unwrap()
            .invalidated = true;
        reader.extend_course_prefix(larger, assets);
        assert_eq!(
            reader.sessions.lock().unwrap()["c"].course.sentences.len(),
            2
        );
    }
    #[test]
    fn batch_cache_missing_or_invalid_timeline_does_not_create_or_reinitialize_session() {
        let (reader, mut larger, assets) = append_fixture();
        larger.sentences[2].start_ms = None;
        reader.extend_course_prefix(larger, assets);
        assert_eq!(
            reader.sessions.lock().unwrap()["c"].course.sentences.len(),
            2
        );
        let (reader, mut larger, assets) = append_fixture();
        larger.material_id = "not-cached".into();
        reader.extend_course_prefix(larger, assets);
        assert_eq!(reader.sessions.lock().unwrap().len(), 1);
    }
    #[test]
    fn explicit_seek_retains_mode_playing_and_exact_position_then_ignores_old_clock_and_eof() {
        let mut cached = session(true);
        cached.state.mode = PlaybackMode::Intensive;
        let original = apply_cached("c", &mut cached, PlaybackIntent::Play {}).unwrap();
        let seek =
            apply_cached("c", &mut cached, PlaybackIntent::Seek { position_ms: 1789 }).unwrap();
        assert!(seek.playing);
        assert_eq!(seek.mode, PlaybackMode::Intensive);
        assert_eq!(seek.position_ms, 1789);
        assert_eq!(seek.seek_ms, Some(1789));
        assert_eq!(seek.sentence_index, 1);
        assert!(seek.position_in_sentence);
        assert_eq!(seek.play_until_ms, Some(2000));
        assert_ne!(seek.generation, original.generation);
        for intent in [
            PlaybackIntent::Clock {
                generation: original.generation,
                position_ms: 333,
            },
            PlaybackIntent::Ended {
                generation: original.generation,
                play_until_ms: 1000,
            },
        ] {
            let late = apply_cached("c", &mut cached, intent).unwrap();
            assert_eq!(late.position_ms, 1789);
            assert_eq!(late.generation, seek.generation);
            assert!(late.playing);
            assert_eq!(late.seek_ms, None);
        }
        let second =
            apply_cached("c", &mut cached, PlaybackIntent::Seek { position_ms: 543 }).unwrap();
        let stale = apply_cached(
            "c",
            &mut cached,
            PlaybackIntent::Clock {
                generation: seek.generation,
                position_ms: 1900,
            },
        )
        .unwrap();
        assert_eq!(stale.position_ms, 543);
        assert_eq!(stale.generation, second.generation);
    }
    #[test]
    fn paused_seek_in_gap_does_not_snap_or_play_and_explicit_play_keeps_target() {
        let mut cached = session(true);
        cached.state.mode = PlaybackMode::Intensive;
        let seek: PlaybackIntent =
            serde_json::from_str(r#"{"seek":{"position_ms":1234}}"#).unwrap();
        let view = apply_cached("c", &mut cached, seek).unwrap();
        assert!(!view.playing);
        assert_eq!(view.position_ms, 1234);
        assert_eq!(view.seek_ms, Some(1234));
        assert_eq!(view.duration_ms, 2000);
        assert_eq!(view.sentence_index, 1);
        assert!(!view.position_in_sentence);
        assert_eq!(view.play_until_ms, Some(2000));
        let played = apply_cached("c", &mut cached, PlaybackIntent::Play {}).unwrap();
        assert!(played.playing);
        assert_eq!(played.position_ms, 1234);
    }
    #[test]
    fn seek_ab_ranges_are_kept_inside_and_cancelled_outside_without_changing_pause_state() {
        let mut cached = session(true);
        cached.state.loop_ab = Some((200, 800));
        let inside =
            apply_cached("c", &mut cached, PlaybackIntent::Seek { position_ms: 456 }).unwrap();
        assert!(inside.loop_active);
        assert!(!inside.playing);
        let outside =
            apply_cached("c", &mut cached, PlaybackIntent::Seek { position_ms: 1600 }).unwrap();
        assert!(!outside.loop_active);
        assert!(!outside.playing);
        assert_eq!(outside.sentence_index, 1);
    }
    #[test]
    fn media_duration_supports_tail_seek_and_continuous_tail_without_sentence_rewind() {
        let mut cached = session(true);
        let assets = cached.assets.as_mut().unwrap();
        assets.contract.source_pcm_samples = 48000;
        assets.contract.rendered_pcm_samples = 48000;
        cached.state.mode = PlaybackMode::Intensive;
        let tail =
            apply_cached("c", &mut cached, PlaybackIntent::Seek { position_ms: 2543 }).unwrap();
        assert_eq!(tail.duration_ms, 3000);
        assert_eq!(tail.position_ms, 2543);
        assert!(!tail.position_in_sentence);
        assert_eq!(tail.play_until_ms, Some(3000));
        let played = apply_cached("c", &mut cached, PlaybackIntent::Play {}).unwrap();
        assert_eq!(played.position_ms, 2543);
        assert!(played.playing);
        let ended = apply_cached(
            "c",
            &mut cached,
            PlaybackIntent::Ended {
                generation: played.generation,
                play_until_ms: 3000,
            },
        )
        .unwrap();
        assert_eq!(ended.position_ms, 3000);
        assert!(!ended.playing);
        let clamped = apply_cached(
            "c",
            &mut cached,
            PlaybackIntent::Seek {
                position_ms: u64::MAX,
            },
        )
        .unwrap();
        assert_eq!(clamped.position_ms, 3000);
        assert_eq!(clamped.seek_ms, Some(3000));
    }
    #[test]
    fn appended_sentence_can_refine_seeked_unpublished_tail_without_native_restart() {
        let (reader, larger, assets) = append_fixture();
        {
            let mut sessions = reader.sessions.lock().unwrap();
            let session = sessions.get_mut("c").unwrap();
            session.state.mode = PlaybackMode::Intensive;
            apply_cached("c", session, PlaybackIntent::Seek { position_ms: 2700 }).unwrap();
        }
        let before = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert_eq!(before.play_until_ms, Some(4000));
        assert!(!before.position_in_sentence);
        reader.extend_course_prefix(larger, assets);
        let after = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert_eq!(after.generation, before.generation);
        assert_eq!(after.position_ms, 2700);
        assert_eq!(after.sentence_index, 2);
        assert!(after.playing);
        assert_eq!(after.play_until_ms, Some(3000));
        assert!(after.position_in_sentence);
        assert_eq!(after.seek_ms, None);
        assert_eq!(after.audio_path, before.audio_path);
    }
    #[test]
    fn batch_cache_accepts_translation_and_diagnostic_updates_without_playback_reset() {
        let (reader, mut larger, assets) = append_fixture();
        let (state, generation, media) = {
            let cached = reader.sessions.lock().unwrap();
            let session = &cached["c"];
            (
                format!("{:?}", session.state),
                session.generation,
                session.assets.clone(),
            )
        };
        larger.sentences[0].translation = Some("A newly available translation".into());
        larger.sentences[0].fallback_reason = Some("Original audio retained".into());
        reader.extend_course_prefix(larger, assets);
        let cached = reader.sessions.lock().unwrap();
        let session = &cached["c"];
        assert_eq!(session.course.sentences.len(), 3);
        assert_eq!(
            session.course.sentences[0].translation.as_deref(),
            Some("A newly available translation")
        );
        assert_eq!(
            session.course.sentences[0].fallback_reason.as_deref(),
            Some("Original audio retained")
        );
        assert_eq!(format!("{:?}", session.state), state);
        assert_eq!(session.generation, generation);
        assert_eq!(session.assets, media);
        assert!(session.clean_ready);
    }
    #[test]
    fn batch_cache_display_change_does_not_hide_changed_sentence_identity_time_or_text() {
        for variant in 0..6 {
            let (reader, mut larger, assets) = append_fixture();
            larger.sentences[0].translation = Some("New translation".into());
            larger.sentences[0].fallback_reason = Some("New diagnostic".into());
            match variant {
                0 => larger.sentences[0].sentence_id = "different-sentence".into(),
                1 => larger.sentences[0].raw_text = "Changed original".into(),
                2 => larger.sentences[0].end_ms = Some(999),
                3 => larger.sentences[0].raw_text_spans.push(
                    linewise_core::playback_text::TimedTextSpan {
                        text: "Changed evidence".into(),
                        start_ms: Some(10),
                        end_ms: Some(50),
                    },
                ),
                4 => larger.sentences[0].restored = true,
                _ => larger.sentences[0].clean_text = "Changed selected text".into(),
            }
            reader.extend_course_prefix(larger, assets);
            assert_eq!(
                reader.sessions.lock().unwrap()["c"].course.sentences.len(),
                2
            );
        }
    }
    fn prepared_cache_fixture() -> (PlaybackReader, CourseView, MediaAssets) {
        let mut cached = session(true);
        cached.state.playing = true;
        cached.state.sentence_index = 1;
        cached.state.position_ms = 1789;
        cached.state.mode = PlaybackMode::Intensive;
        cached.state.rate = 1.5;
        cached.state.loop_ab = Some((1500, 1950));
        let mut next = cached.course.clone();
        next.sentences[1].clean_text = "Prepared selected text".into();
        next.sentences[1].clean_text_spans = vec![TimedTextSpan {
            text: "Prepared selected text".into(),
            start_ms: Some(1500),
            end_ms: Some(2000),
        }];
        let mut media = cached.assets.clone().unwrap();
        media.clean_audio_path = "new-sealed-clean.wav".into();
        media.rendered_sha256 = "b".repeat(64);
        (
            PlaybackReader {
                sessions: std::sync::Arc::new(std::sync::Mutex::new(
                    std::collections::BTreeMap::from([("c".into(), cached)]),
                )),
            },
            next,
            media,
        )
    }
    #[test]
    fn prepared_cache_publish_retains_state_and_old_events_cannot_consume_once_only_seek() {
        let (reader, next, media) = prepared_cache_fixture();
        let before = {
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            (format!("{:?}", s.state), s.generation)
        };
        reader
            .commit_prepared_course(next, media.clone(), || Ok(()))
            .unwrap();
        let new_generation = {
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            assert_eq!(format!("{:?}", s.state), before.0);
            assert_ne!(s.generation, before.1);
            assert_eq!(s.pending_seek_ms, Some(1789));
            assert_eq!(s.assets, Some(media));
            s.generation
        };
        for stale in [
            PlaybackIntent::Clock {
                generation: before.1,
                position_ms: 0,
            },
            PlaybackIntent::Ended {
                generation: before.1,
                play_until_ms: 1950,
            },
            PlaybackIntent::Tick { position_ms: 0 },
        ] {
            let view = reader.command_if_cached("c", stale).unwrap().unwrap();
            assert_eq!(view.position_ms, 1789);
            assert!(view.playing);
            assert_eq!(view.generation, new_generation);
            assert_eq!(view.seek_ms, None);
        }
        let projected = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert_eq!(projected.seek_ms, Some(1789));
        assert_eq!(projected.generation, new_generation);
        assert_eq!(projected.sentence_id, "sentence-1");
        assert_eq!(projected.text, "Prepared selected text");
        assert_eq!(projected.rate, 1.5);
        assert_eq!(projected.loop_start_ms, Some(1500));
        assert_eq!(projected.loop_end_ms, Some(1950));
        assert_eq!(
            projected.audio_path.as_deref(),
            Some("new-sealed-clean.wav")
        );
        let again = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert_eq!(again.seek_ms, None);
        assert_eq!(again.generation, new_generation);
    }
    #[test]
    fn prepared_cache_failed_commit_or_failed_intent_keeps_current_version_and_pending_seek() {
        let (reader, next, media) = prepared_cache_fixture();
        let before = {
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            (
                format!("{:?}", s.state),
                s.generation,
                s.assets.clone(),
                s.course.sentences[1].clean_text.clone(),
            )
        };
        assert!(reader
            .commit_prepared_course(next.clone(), media.clone(), || Err(AppError::Storage(
                linewise_core::ports::StorageError::Conflict(
                    "prepared_course.snapshot_changed".into()
                )
            )))
            .is_err());
        {
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            assert_eq!(format!("{:?}", s.state), before.0);
            assert_eq!(s.generation, before.1);
            assert_eq!(s.assets, before.2);
            assert_eq!(s.course.sentences[1].clean_text, before.3);
            assert_eq!(s.pending_seek_ms, None);
        }
        reader
            .commit_prepared_course(next, media, || Ok(()))
            .unwrap();
        assert!(reader
            .command_if_cached("c", PlaybackIntent::Rate { rate: 0.0 })
            .is_err());
        assert_eq!(
            reader
                .command_if_cached("c", PlaybackIntent::Snapshot {})
                .unwrap()
                .unwrap()
                .seek_ms,
            Some(1789)
        );
    }
    #[test]
    fn prepared_cache_display_only_update_keeps_generation_and_paused_adoption_stays_paused() {
        let (reader, _, _) = prepared_cache_fixture();
        let (mut next, media, generation) = {
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            (s.course.clone(), s.assets.clone().unwrap(), s.generation)
        };
        next.sentences[1].translation = Some("New translation".into());
        next.sentences[1].fallback_reason = Some("Diagnostic".into());
        reader
            .commit_prepared_course(next, media, || Ok(()))
            .unwrap();
        let view = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert_eq!(view.generation, generation);
        assert_eq!(view.seek_ms, None);
        let (reader, next, media) = prepared_cache_fixture();
        reader
            .command_if_cached("c", PlaybackIntent::Pause {})
            .unwrap();
        reader
            .commit_prepared_course(next, media, || Ok(()))
            .unwrap();
        let view = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert!(!view.playing);
        assert_eq!(view.position_ms, 1789);
        assert_eq!(view.seek_ms, Some(1789));
    }
    fn prepared_batch_outcome(
        replayed: bool,
    ) -> linewise_core::course_batch_publication::CourseBatchAppendOutcome {
        linewise_core::course_batch_publication::CourseBatchAppendOutcome {
            replayed,
            receipt: linewise_core::course_batch_publication::CourseBatchAppendReceipt {
                parent_request_id: "019a0000-0000-7000-8000-000000009601".into(),
                plan_id: "plan".into(),
                batch_id: "batch".into(),
                batch_index: 1,
                material_id: "c".into(),
                published_batches: 2,
                total_batches: 2,
                sentence_count: 3,
                published_until_ms: 3000,
                source_duration_ms: 4000,
                prefix_hash: "prefix".into(),
            },
        }
    }
    #[test]
    fn prepared_batch_cache_append_retains_state_and_issues_one_native_seek_for_new_source() {
        let (reader, next, media) = append_fixture();
        let mut media = media.unwrap();
        let (before, generation) = {
            let sessions = reader.sessions.lock().unwrap();
            (
                format!("{:?}", sessions["c"].state),
                sessions["c"].generation,
            )
        };
        media.clean_audio_path = "prepared-batch-next.wav".into();
        media.rendered_sha256 = "c".repeat(64);
        reader
            .commit_prepared_batch(next, media.clone(), None, || {
                Ok(prepared_batch_outcome(false))
            })
            .unwrap();
        let sessions = reader.sessions.lock().unwrap();
        let s = &sessions["c"];
        assert_eq!(format!("{:?}", s.state), before);
        assert_ne!(s.generation, generation);
        assert_eq!(s.pending_seek_ms, Some(s.state.position_ms));
        assert_eq!(s.course.sentences.len(), 3);
        assert_eq!(s.assets.as_ref(), Some(&media));
        drop(sessions);
        let projected = reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert!(projected.seek_ms.is_some());
        assert!(reader
            .command_if_cached("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap()
            .seek_ms
            .is_none());
    }
    #[test]
    fn prepared_batch_cache_receipt_replay_or_storage_failure_never_rewinds_live_version() {
        let (reader, next, media) = prepared_cache_fixture();
        let before = {
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            (
                format!("{:?}", s.state),
                s.generation,
                s.assets.clone(),
                s.course.sentences[1].clean_text.clone(),
            )
        };
        reader
            .commit_prepared_batch(next.clone(), media.clone(), None, || {
                Ok(prepared_batch_outcome(true))
            })
            .unwrap();
        assert!(reader
            .commit_prepared_batch(next, media, None, || Err(AppError::Invalid(
                "fixture append rejected".into()
            )))
            .is_err());
        let sessions = reader.sessions.lock().unwrap();
        let s = &sessions["c"];
        assert_eq!(
            (
                format!("{:?}", s.state),
                s.generation,
                s.assets.clone(),
                s.course.sentences[1].clean_text.clone()
            ),
            before
        );
        assert_eq!(s.pending_seek_ms, None);
    }
    #[test]
    fn prepared_text_cache_refreshes_only_medialess_session_without_native_reset() {
        for sounding in [true, false] {
            let (reader, mut next, _) = prepared_cache_fixture();
            let (before, generation) = {
                let mut sessions = reader.sessions.lock().unwrap();
                let s = sessions.get_mut("c").unwrap();
                if !sounding {
                    s.assets = None;
                }
                (s.course.sentences[1].clean_text.clone(), s.generation)
            };
            next.sentences[1].translation = Some("new display translation".into());
            reader.commit_prepared_text(next, || Ok(())).unwrap();
            let sessions = reader.sessions.lock().unwrap();
            let s = &sessions["c"];
            assert_eq!(s.generation, generation);
            assert_eq!(s.pending_seek_ms, None);
            if sounding {
                assert_eq!(s.course.sentences[1].clean_text, before);
            } else {
                assert_eq!(
                    s.course.sentences[1].translation.as_deref(),
                    Some("new display translation")
                );
            }
        }
    }
}
