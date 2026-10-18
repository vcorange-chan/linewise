use crate::{App, AppError};
use linewise_core::{
    execution::MediaAssets,
    mute::{plan_mute, MuteSpans},
    playback::{AudioTrack, PlaybackMode},
};
use serde::{Deserialize, Serialize};
pub(crate) struct PlaybackSession {
    state: linewise_core::playback::PlaybackState,
    course: crate::workspace::CourseView,
    assets: Option<MediaAssets>,
    bounds: Vec<(u64, u64)>,
    clean_ready: bool,
    invalidated: bool,
    generation: u64,
}
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
/// Cached playback commands remain available while a long-running import owns App.
/// All intents use the same state transition function as the regular workspace entry.
#[derive(Clone)]
pub struct PlaybackReader {
    sessions: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, PlaybackSession>>>,
}
impl PlaybackReader {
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
    pub text: String,
    #[serde(default)]
    pub text_spans: Vec<linewise_core::playback_text::PlaybackTextSpan>,
    pub audio_path: Option<String>,
    pub audio_track: AudioTrack,
    pub mode: PlaybackMode,
    pub pending_mode: Option<PlaybackMode>,
    pub playing: bool,
    pub position_ms: u64,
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
        bookmark.position_ms = state.position_ms;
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
                        plan_mute(sentence, &script, 50)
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
            let bounds = course
                .sentences
                .iter()
                .map(|s| {
                    s.start_ms.zip(s.end_ms).ok_or_else(|| {
                        AppError::Invalid("sentence has no verified timeline".into())
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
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
                },
            );
        }
        let session = sessions
            .get_mut(material_id)
            .ok_or_else(|| AppError::Invalid("playback session missing".into()))?;
        apply_cached(material_id, session, intent)
    }
}
fn apply_cached(
    material_id: &str,
    session: &mut PlaybackSession,
    intent: PlaybackIntent,
) -> Result<PlaybackView, AppError> {
    let state = &mut session.state;
    let course = &session.course;
    let assets = &session.assets;
    let (current_start, current_end) = session.bounds[state.sentence_index];
    let mut seek = None;
    let prior_sentence = state.sentence_index;
    let was_playing = state.playing;
    let previous_track = state.track();
    let previous_limit = state.play_until_ms(&session.bounds);
    let explicit_progress = !matches!(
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
            state.select(index, session.bounds[index].0);
            seek = Some(state.position_ms);
        }
        PlaybackIntent::Mode { mode } => state.set_mode(mode, current_start, current_end),
        PlaybackIntent::Play {} => {
            if assets.is_none() {
                return Err(AppError::Invalid("choose a media file to play".into()));
            }
            if state.position_ms >= current_end {
                state.position_ms = current_start;
                seek = Some(current_start);
            }
            state.playing = true;
        }
        PlaybackIntent::Pause {} => state.playing = false,
        PlaybackIntent::Tick { position_ms } => {
            seek = state.tick(position_ms, &session.bounds);
        }
        PlaybackIntent::Clock {
            generation,
            position_ms,
        } => {
            if generation == session.generation && state.playing {
                seek = state.tick(position_ms, &session.bounds);
            }
        }
        PlaybackIntent::Ended {
            generation,
            play_until_ms,
        } => {
            if generation == session.generation
                && state.playing
                && state.play_until_ms(&session.bounds) == Some(play_until_ms)
            {
                seek = state.tick(play_until_ms, &session.bounds);
                if state.playing && seek.is_none() {
                    // Clear native EOF explicitly when a pending mode resolves
                    // to continuous playback, including a gap before next cue.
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
    let track = state.track();
    let source_path = assets.as_ref().and_then(|a| a.source_media_path.clone());
    let path = assets
        .as_ref()
        .filter(|_| track == AudioTrack::Raw || session.clean_ready)
        .map(|a| match track {
            AudioTrack::Raw => a.raw_audio_path.clone(),
            AudioTrack::Clean => a.clean_audio_path.clone(),
        });
    if path.is_none() {
        state.playing = false;
    }
    if explicit_progress
        || completed
        || seek.is_some()
        || previous_track != state.track()
        || previous_limit != state.play_until_ms(&session.bounds)
        || was_playing != state.playing
    {
        session.generation = next_generation();
    }
    let text = match track {
        AudioTrack::Raw => sentence.raw_text.clone(),
        AudioTrack::Clean => sentence.clean_text.clone(),
    };
    Ok(PlaybackView {
        generation: session.generation,
        play_until_ms: path
            .as_ref()
            .and_then(|_| state.play_until_ms(&session.bounds)),
        progress_dirty: explicit_progress
            || prior_sentence != state.sentence_index
            || (was_playing && !state.playing),
        source_path,
        material_id: material_id.into(),
        sentence_id: sentence.sentence_id.clone(),
        sentence_index: state.sentence_index,
        text,
        text_spans: linewise_core::playback_text::at_position(
            match track {
                AudioTrack::Raw => &sentence.raw_text_spans,
                AudioTrack::Clean => &sentence.clean_text_spans,
            },
            state.position_ms,
        ),
        audio_path: path,
        audio_track: track,
        mode: state.mode,
        pending_mode: state.pending_mode,
        playing: state.playing,
        position_ms: state.position_ms,
        start_ms: session.bounds[state.sentence_index].0,
        end_ms: session.bounds[state.sentence_index].1,
        rate: state.rate,
        seek_ms: seek,
    })
}
