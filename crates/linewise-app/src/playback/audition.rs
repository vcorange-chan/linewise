//! A temporary listening view over saved evidence. No course or bookmark is
//! written; all range execution and callback fencing use ordinary playback.
use super::{
    apply_cached, next_generation, PlaybackIntent, PlaybackReader, PlaybackSession, PlaybackView,
};
use crate::{
    workspace::{CourseView, SentenceView},
    AppError,
};
use linewise_core::{
    execution::MediaAssets,
    mute::{MuteSpans, ProcessedAudioContract},
    playback::{PlaybackMode, PlaybackState},
    sentence_timing_confirmation::TimingReviewBinding,
    sentence_timing_review::{SentenceTimingReview, HISTORICAL_MIN_WORD_CONFIDENCE, REVIEW_RECIPE},
};

const AUDITION_PREFIX: &str = "alignment-audition:";
const MANUAL_PREFIX: &str = "alignment-audition:manual:";
pub(super) fn is_manual_boundary_audition(id: &str) -> bool {
    id.starts_with(MANUAL_PREFIX)
}
/// Bootstrap has already verified the actual PCM bytes against the saved report.
/// The app only checks this supplied geometry and never reads or hashes a file.
#[derive(Clone, Debug)]
pub struct AuditionMedia {
    pub path: String,
    pub sha256: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub frames: u64,
}
pub(super) fn is_alignment_audition(id: &str) -> bool {
    id.starts_with(AUDITION_PREFIX)
}
pub(super) fn validate_cached_intent(intent: &PlaybackIntent) -> Result<(), AppError> {
    if matches!(
        intent,
        PlaybackIntent::Snapshot {}
            | PlaybackIntent::Play {}
            | PlaybackIntent::Pause {}
            | PlaybackIntent::Clock { .. }
            | PlaybackIntent::Ended { .. }
    ) {
        Ok(())
    } else {
        Err(AppError::Invalid(
            "alignment audition supports only bounded listening controls".into(),
        ))
    }
}
impl PlaybackReader {
    /// User listening range on sealed full-source audio, without a fabricated
    /// CTC review/report. The existing temporary transport owns its lifecycle.
    pub(crate) fn open_manual_boundary_audition(
        &self,
        course: &CourseView,
        index: usize,
        range: linewise_core::acoustic_boundary::TimeRange,
        media: MediaAssets,
    ) -> Result<PlaybackView, AppError> {
        linewise_core::sentence_playback_bounds::validate_range(
            range,
            media.contract.source_duration_ms(),
        )
        .map_err(|e| AppError::Invalid(e.into()))?;
        let mut sentence = course
            .sentences
            .get(index)
            .cloned()
            .ok_or_else(|| AppError::Invalid("manual preview sentence missing".into()))?;
        let id = format!("{MANUAL_PREFIX}{}", next_generation());
        sentence.clean_text = sentence.raw_text.clone();
        sentence.clean_text_spans = sentence.raw_text_spans.clone();
        sentence.playback_bounds = Some(range);
        let sentence_id = sentence.sentence_id.clone();
        let mut preview = course.clone();
        preview.material_id = id.clone();
        preview.sentences = vec![sentence];
        let mut state = PlaybackState::new();
        state.set_mode(PlaybackMode::Intensive, range.start_ms, range.end_ms);
        let mut session = PlaybackSession {
            state,
            course: preview,
            assets: Some(media),
            bounds: vec![(range.start_ms, range.end_ms)],
            clean_ready: true,
            invalidated: false,
            generation: next_generation(),
            pending_seek_ms: None,
        };
        let view = apply_cached(&id, &mut session, PlaybackIntent::Select { sentence_id })?;
        self.sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?
            .insert(id, session);
        Ok(view)
    }
    pub fn open_alignment_audition(
        &self,
        binding: &TimingReviewBinding,
        review: &SentenceTimingReview,
        selected_index: usize,
        media: AuditionMedia,
    ) -> Result<PlaybackView, AppError> {
        binding
            .validate()
            .map_err(|e| AppError::Invalid(e.into()))?;
        if binding.review_recipe != review.recipe
            || review.recipe != REVIEW_RECIPE
            || review.historical_min_word_confidence != HISTORICAL_MIN_WORD_CONFIDENCE
            || media.sha256 != binding.pcm_sha256
            || media.path.trim().is_empty()
            || media.path.contains('\0')
            || media.sample_rate_hz == 0
            || media.channels == 0
            || media.frames == 0
        {
            return Err(AppError::Invalid(
                "alignment audition media or report binding mismatch".into(),
            ));
        }
        let contract = ProcessedAudioContract {
            source_pcm_samples: media.frames,
            rendered_pcm_samples: media.frames,
            sample_rate_hz: media.sample_rate_hz,
            mute_spans: MuteSpans::default(),
        };
        let duration = contract.source_duration_ms();
        if review.sentences.is_empty()
            || selected_index >= review.sentences.len()
            || review
                .sentences
                .iter()
                .enumerate()
                .any(|(index, candidate)| {
                    candidate.sentence_index != index
                        || candidate.start_ms >= candidate.end_ms
                        || candidate.end_ms > duration
                })
            || review
                .sentences
                .windows(2)
                .any(|pair| pair[0].end_ms > pair[1].start_ms)
        {
            return Err(AppError::Invalid(
                "alignment audition has invalid sentence ranges".into(),
            ));
        }
        let id = format!("{AUDITION_PREFIX}{}", next_generation());
        let mut session = audition_session(&id, review, media, contract);
        let sentence_id = session.course.sentences[selected_index].sentence_id.clone();
        // Reuse Select to produce an explicit native seek while keeping paused.
        let view = apply_cached(&id, &mut session, PlaybackIntent::Select { sentence_id })?;
        self.sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?
            .insert(id, session);
        Ok(view)
    }
    pub fn select_alignment_audition(
        &self,
        id: &str,
        index: usize,
    ) -> Result<PlaybackView, AppError> {
        if !is_alignment_audition(id) {
            return Err(AppError::Invalid("alignment audition id required".into()));
        }
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?;
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| AppError::Invalid("alignment audition is closed".into()))?;
        let sentence_id = session
            .course
            .sentences
            .get(index)
            .ok_or_else(|| {
                AppError::Invalid("alignment audition sentence index out of range".into())
            })?
            .sentence_id
            .clone();
        apply_cached(id, session, PlaybackIntent::Select { sentence_id })
    }
    pub fn close_alignment_audition(&self, id: &str) -> Result<(), AppError> {
        if !is_alignment_audition(id) {
            return Err(AppError::Invalid("alignment audition id required".into()));
        }
        self.sessions
            .lock()
            .map_err(|_| AppError::Invalid("playback state unavailable".into()))?
            .remove(id);
        Ok(())
    }
}
fn audition_session(
    id: &str,
    review: &SentenceTimingReview,
    media: AuditionMedia,
    contract: ProcessedAudioContract,
) -> PlaybackSession {
    let bounds = review
        .sentences
        .iter()
        .map(|sentence| (sentence.start_ms, sentence.end_ms))
        .collect::<Vec<_>>();
    let mut state = PlaybackState::new();
    state.set_mode(PlaybackMode::Intensive, bounds[0].0, bounds[0].1);
    let sentences = review
        .sentences
        .iter()
        .map(|candidate| SentenceView {
            restored: false,
            adopted_ungrounded: false,
            has_ungrounded: false,
            playback_bounds: None,
            review_reason: None,
            information: Some("alignment listening preview; word timing remains unverified".into()),
            fallback_reason: Some(
                "alignment listening candidate; word timing remains unverified".into(),
            ),
            diff: vec![],
            sentence_id: format!("{id}:candidate:{}", candidate.sentence_index),
            start_ms: Some(candidate.start_ms),
            end_ms: Some(candidate.end_ms),
            raw_text: candidate.text.clone(),
            clean_text: candidate.text.clone(),
            raw_text_spans: vec![],
            clean_text_spans: vec![],
            translation: None,
        })
        .collect();
    PlaybackSession {
        state,
        course: CourseView {
            source_coverage: None,
            display_name: "Alignment listening preview".into(),
            reading_only: false,
            reading_notice: Some(
                "Temporary evidence preview; no course or learning progress is saved".into(),
            ),
            material_id: id.into(),
            language: "en".into(),
            sentences,
        },
        assets: Some(MediaAssets {
            acoustic_media_identity: None,
            acoustic_boundaries: None,
            source_media_path: None,
            material_id: id.into(),
            raw_audio_path: media.path.clone(),
            clean_audio_path: media.path,
            rendered_sha256: media.sha256,
            contract,
        }),
        bounds,
        clean_ready: true,
        invalidated: false,
        generation: next_generation(),
        pending_seek_ms: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{playback::SavePlaybackRequest, App};
    use linewise_core::{
        offline_sentences::SentenceEnding,
        ports::IdemBegin,
        sentence_timing_review::{self, ReviewSentence, ReviewWord},
    };
    use linewise_providers::{transport::RawProvider, ProviderError};
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };
    fn fixture() -> (TimingReviewBinding, SentenceTimingReview, AuditionMedia) {
        let binding = TimingReviewBinding {
            source_request_id: "019a0000-0000-7000-8000-000000000071".into(),
            report_sha256: "a".repeat(64),
            pcm_sha256: "b".repeat(64),
            sentences_sha256: "c".repeat(64),
            review_recipe: REVIEW_RECIPE.into(),
        };
        let review = sentence_timing_review::evaluate(
            &[
                ReviewSentence {
                    source_sentence_index: 0,
                    source_start: 0,
                    source_end: 6,
                    text: "First!".into(),
                    ending: SentenceEnding::TerminalPunctuation,
                    word_start: 0,
                    word_end: 1,
                },
                ReviewSentence {
                    source_sentence_index: 1,
                    source_start: 0,
                    source_end: 7,
                    text: "Second!".into(),
                    ending: SentenceEnding::TerminalPunctuation,
                    word_start: 1,
                    word_end: 2,
                },
            ],
            &[
                ReviewWord {
                    word_index: 0,
                    start_ms: 100,
                    end_ms: 400,
                    confidence: 0.1,
                },
                ReviewWord {
                    word_index: 1,
                    start_ms: 600,
                    end_ms: 900,
                    confidence: 0.9,
                },
            ],
            1000,
        )
        .unwrap();
        let media = AuditionMedia {
            path: "verified.wav".into(),
            sha256: binding.pcm_sha256.clone(),
            sample_rate_hz: 16000,
            channels: 1,
            frames: 16000,
        };
        (binding, review, media)
    }
    fn reader() -> PlaybackReader {
        PlaybackReader {
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
    #[test]
    fn opens_all_candidates_with_exact_ranges_paused_even_when_ineligible_and_without_word_highlighting(
    ) {
        let (binding, review, media) = fixture();
        let reader = reader();
        assert!(!review.sentences[0].eligible_for_listening_confirmation);
        let view = reader
            .open_alignment_audition(&binding, &review, 1, media)
            .unwrap();
        assert!(view.material_id.starts_with(AUDITION_PREFIX));
        assert!(!view.playing);
        assert_eq!(view.mode, PlaybackMode::Intensive);
        assert_eq!(
            (view.start_ms, view.end_ms, view.position_ms, view.seek_ms),
            (600, 900, 600, Some(600))
        );
        assert!(view.text_spans.is_empty());
        assert!(!view.progress_dirty);
        assert_eq!(view.audio_path.as_deref(), Some("verified.wav"));
        let first = reader
            .select_alignment_audition(&view.material_id, 0)
            .unwrap();
        assert_eq!(
            (first.start_ms, first.end_ms, first.position_ms),
            (100, 400, 100)
        );
        assert!(!first.progress_dirty);
        let sessions = reader.sessions.lock().unwrap();
        let assets = sessions[&view.material_id].assets.as_ref().unwrap();
        assert_eq!(assets.raw_audio_path, assets.clean_audio_path);
        assert!(assets.contract.verify_length_unchanged());
        assert!(assets.contract.mute_spans.spans.is_empty());
    }
    #[test]
    fn native_end_stops_once_and_late_clocks_do_not_restart_or_advance_to_other_candidates() {
        let (binding, review, media) = fixture();
        let reader = reader();
        let id = reader
            .open_alignment_audition(&binding, &review, 0, media)
            .unwrap()
            .material_id;
        let playing = reader
            .command_if_cached(&id, PlaybackIntent::Play {})
            .unwrap()
            .unwrap();
        assert!(playing.playing);
        assert_eq!(playing.play_until_ms, Some(400));
        assert!(!playing.progress_dirty);
        let stopped = reader
            .command_if_cached(
                &id,
                PlaybackIntent::Ended {
                    generation: playing.generation,
                    play_until_ms: 400,
                },
            )
            .unwrap()
            .unwrap();
        assert!(!stopped.playing);
        assert_eq!(stopped.position_ms, 400);
        assert!(!stopped.loop_active);
        assert!(!stopped.progress_dirty);
        for intent in [
            PlaybackIntent::Ended {
                generation: playing.generation,
                play_until_ms: 400,
            },
            PlaybackIntent::Clock {
                generation: playing.generation,
                position_ms: 700,
            },
        ] {
            let late = reader.command_if_cached(&id, intent).unwrap().unwrap();
            assert!(!late.playing);
            assert_eq!(late.sentence_index, 0);
            assert_eq!(late.position_ms, 400);
            assert_eq!(late.generation, stopped.generation);
            assert!(!late.progress_dirty);
        }
    }
    #[test]
    fn dedicated_selection_and_close_preserve_real_course_and_closed_callbacks_cannot_reopen() {
        let (binding, review, media) = fixture();
        let reader = reader();
        let contract = ProcessedAudioContract {
            source_pcm_samples: media.frames,
            rendered_pcm_samples: media.frames,
            sample_rate_hz: media.sample_rate_hz,
            mute_spans: MuteSpans::default(),
        };
        reader.sessions.lock().unwrap().insert(
            "real-course".into(),
            audition_session("real-course", &review, media.clone(), contract),
        );
        let main_before = reader
            .command_if_cached("real-course", PlaybackIntent::Play {})
            .unwrap()
            .unwrap();
        let opened = reader
            .open_alignment_audition(&binding, &review, 0, media)
            .unwrap();
        let playing = reader
            .command_if_cached(&opened.material_id, PlaybackIntent::Play {})
            .unwrap()
            .unwrap();
        let selected = reader
            .select_alignment_audition(&opened.material_id, 1)
            .unwrap();
        assert!(!selected.playing);
        assert!(!selected.progress_dirty);
        let late = reader
            .command_if_cached(
                &opened.material_id,
                PlaybackIntent::Clock {
                    generation: playing.generation,
                    position_ms: 800,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(late.position_ms, 600);
        assert!(!late.playing);
        assert!(reader.close_alignment_audition("real-course").is_err());
        reader
            .close_alignment_audition(&opened.material_id)
            .unwrap();
        reader
            .close_alignment_audition(&opened.material_id)
            .unwrap();
        assert!(reader
            .command_if_cached(
                &opened.material_id,
                PlaybackIntent::Ended {
                    generation: playing.generation,
                    play_until_ms: 400
                }
            )
            .unwrap()
            .is_none());
        assert!(reader
            .select_alignment_audition(&opened.material_id, 0)
            .is_err());
        let main_after = reader
            .command_if_cached("real-course", PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert_eq!(main_before.generation, main_after.generation);
        assert!(main_after.playing);
        assert_eq!(main_after.position_ms, main_before.position_ms);
        assert_eq!(reader.sessions.lock().unwrap().len(), 1);
    }
    #[test]
    fn preview_rejects_mode_loop_tick_rate_and_generic_sentence_selection() {
        let (binding, review, media) = fixture();
        let reader = reader();
        let id = reader
            .open_alignment_audition(&binding, &review, 0, media)
            .unwrap()
            .material_id;
        for intent in [
            PlaybackIntent::Mode {
                mode: PlaybackMode::Continuous,
            },
            PlaybackIntent::Loop {
                start_ms: Some(100),
                end_ms: Some(400),
            },
            PlaybackIntent::Tick { position_ms: 400 },
            PlaybackIntent::Select {
                sentence_id: "other".into(),
            },
            PlaybackIntent::PreviousSentence {},
            PlaybackIntent::NextSentence {},
            PlaybackIntent::Rate { rate: 2.0 },
        ] {
            assert!(reader.command_if_cached(&id, intent).is_err());
        }
        let view = reader
            .command_if_cached(&id, PlaybackIntent::Snapshot {})
            .unwrap()
            .unwrap();
        assert!(!view.playing);
        assert_eq!(view.mode, PlaybackMode::Intensive);
    }
    #[test]
    fn invalid_binding_geometry_or_ranges_do_not_create_sessions_or_clamp_candidates() {
        let (binding, review, media) = fixture();
        let reader = reader();
        let mut wrong = media.clone();
        wrong.sha256 = "d".repeat(64);
        assert!(reader
            .open_alignment_audition(&binding, &review, 0, wrong)
            .is_err());
        wrong = media.clone();
        wrong.frames = 100;
        assert!(reader
            .open_alignment_audition(&binding, &review, 0, wrong)
            .is_err());
        let mut bad = review.clone();
        bad.sentences[0].end_ms = 700;
        assert!(reader
            .open_alignment_audition(&binding, &bad, 0, media.clone())
            .is_err());
        assert!(reader
            .open_alignment_audition(&binding, &review, 2, media)
            .is_err());
        assert!(reader.sessions.lock().unwrap().is_empty());
    }
    struct NeverProvider;
    #[async_trait::async_trait]
    impl RawProvider for NeverProvider {
        fn identity(&self) -> &str {
            "audition-no-requests"
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            panic!("audition must never call provider")
        }
    }
    #[test]
    fn app_entry_does_not_reopen_closed_preview_or_write_course_bookmark_or_idempotency() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let idem = stores.idempotency.clone();
        let app = App::new(stores, Arc::new(NeverProvider));
        let (binding, review, media) = fixture();
        let reader = app.playback_reader();
        let opened = reader
            .open_alignment_audition(&binding, &review, 0, media)
            .unwrap();
        assert!(app.library().unwrap().is_empty());
        let request = SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000000072".into(),
            material_id: opened.material_id.clone(),
            sentence_id: opened.sentence_id.clone(),
            position_ms: 100,
            mode: PlaybackMode::Intensive,
            pending_mode: None,
            rate: 1.0,
            now_ms: 1,
        };
        assert!(app.save_playback(request.clone()).is_err());
        assert!(matches!(
            idem.begin(&request.request_id, "a wholly different fingerprint", 1)
                .unwrap(),
            IdemBegin::Fresh
        ));
        assert!(app
            .playback(
                &opened.material_id,
                PlaybackIntent::Mode {
                    mode: PlaybackMode::Continuous
                }
            )
            .is_err());
        reader
            .close_alignment_audition(&opened.material_id)
            .unwrap();
        assert!(app
            .playback(
                &opened.material_id,
                PlaybackIntent::Clock {
                    generation: opened.generation,
                    position_ms: 200
                }
            )
            .is_err());
        assert!(reader.sessions.lock().unwrap().is_empty());
        assert!(app.library().unwrap().is_empty());
    }
}
