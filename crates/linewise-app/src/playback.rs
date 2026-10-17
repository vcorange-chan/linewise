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
    pub source_path: Option<String>,
    pub material_id: String,
    pub sentence_id: String,
    pub sentence_index: usize,
    pub text: String,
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
impl App {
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
        self.playback
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?
            .remove(id);
        Ok(())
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
        if !sessions.contains_key(material_id) {
            let course = self.course(material_id)?;
            if course.sentences.is_empty() {
                return Err(AppError::Invalid("course has no sentences".into()));
            }
            let assets = self.stores.materials.media_assets(material_id)?;
            let mut state = linewise_core::playback::PlaybackState::new();
            state.position_ms = course.sentences[0].start_ms;
            let bounds = course
                .sentences
                .iter()
                .map(|s| (s.start_ms, s.end_ms))
                .collect();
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
                },
            );
        }
        let session = sessions
            .get_mut(material_id)
            .ok_or_else(|| AppError::Invalid("playback session missing".into()))?;
        let state = &mut session.state;
        let course = &session.course;
        let assets = &session.assets;
        let current = &course.sentences[state.sentence_index.min(course.sentences.len() - 1)];
        let mut seek = None;
        match intent {
            PlaybackIntent::Snapshot {} => {}
            PlaybackIntent::Select { sentence_id } => {
                let index = course
                    .sentences
                    .iter()
                    .position(|s| s.sentence_id == sentence_id)
                    .ok_or_else(|| AppError::Invalid("sentence not in course".into()))?;
                state.select(index, course.sentences[index].start_ms);
                seek = Some(state.position_ms);
            }
            PlaybackIntent::Mode { mode } => state.set_mode(mode, current.start_ms, current.end_ms),
            PlaybackIntent::Play {} => {
                if assets.is_none() {
                    return Err(AppError::Invalid("choose a media file to play".into()));
                }
                if state.position_ms >= current.end_ms {
                    state.position_ms = current.start_ms;
                    seek = Some(current.start_ms);
                }
                state.playing = true;
            }
            PlaybackIntent::Pause {} => state.playing = false,
            PlaybackIntent::Tick { position_ms } => {
                seek = state.tick(position_ms, &session.bounds);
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
                    .set_loop(range, current.start_ms, current.end_ms)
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
        let text = match track {
            AudioTrack::Raw => sentence.raw_text.clone(),
            AudioTrack::Clean => sentence.clean_text.clone(),
        };
        Ok(PlaybackView {
            source_path,
            material_id: material_id.into(),
            sentence_id: sentence.sentence_id.clone(),
            sentence_index: state.sentence_index,
            text,
            audio_path: path,
            audio_track: track,
            mode: state.mode,
            pending_mode: state.pending_mode,
            playing: state.playing,
            position_ms: state.position_ms,
            start_ms: sentence.start_ms,
            end_ms: sentence.end_ms,
            rate: state.rate,
            seek_ms: seek,
        })
    }
}
