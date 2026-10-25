//! Automatic V2 adoption. Shared text ingress and local-response journal remain
//! authoritative; no human listening decision is created by this module.
use crate::{
    contract::{CommandResult, Event},
    text_import::{
        LocalAlignmentRequest, OfflineTextPolicy, ProcessTextRequest, SentenceAlignmentV2Response,
        SentenceBoundaryMedia, TextAlignmentResponse, TextAlignmentStatus,
        OFFLINE_TEXT_BOUNDARIES_RECIPE,
    },
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{
        Material, MediaAssets, NativeSentenceCourseProvenance, NativeSentenceUnitCoverage,
        ReadingDraft, ReadingReason, SentenceAnalysis,
    },
    mute::{MuteSpans, ProcessedAudioContract},
    ports::NativeSentenceCourseMutation,
    sentence_boundary_v2::{BoundaryIssueV2, BoundaryKindV2, SENTENCE_BOUNDARY_RECIPE_V2},
    SplitFidelity, Stage,
};
use linewise_providers::transport::RawProvider;
use serde::Deserialize;
use std::sync::Arc;

pub(crate) struct NativeTextExecution {
    pub request: ProcessTextRequest,
    pub source_hash: String,
    pub fingerprint: String,
    pub raw_text: String,
    pub alignment: Option<Arc<dyn RawProvider>>,
    pub media: Option<SentenceBoundaryMedia>,
    pub policy: OfflineTextPolicy,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum NativeReply {
    Sentence(SentenceAlignmentV2Response),
    Strict(TextAlignmentResponse),
}

impl App {
    pub(crate) async fn process_sentence_boundaries_v2(
        &mut self,
        input: NativeTextExecution,
    ) -> Result<CommandResult, AppError> {
        self.emit(Event::ImportStarted)?;
        let local = input.policy.sentence_plan(&input.raw_text);
        if local.sentences.is_empty() || local.sentences.concat() != input.raw_text {
            return Err(AppError::Invalid(
                "native sentence source coverage differs".into(),
            ));
        }
        let mut reading = ReadingDraft {
            material_id: content_hash(
                format!(
                    "{}\0{}\0{}\0full-source",
                    input.policy.recipe(),
                    input.source_hash,
                    input.fingerprint
                )
                .as_bytes(),
            ),
            source_hash: input.source_hash.clone(),
            processing_fingerprint: input.fingerprint.clone(),
            language: input.request.language.clone(),
            raw_text: input.raw_text,
            sentences: local.sentences.clone(),
            reason: ReadingReason::AlignmentFailed,
        };
        self.emit(Event::TaskStageChanged {
            stage: Stage::Segment,
            percent: 100,
        })?;
        let report = if input.request.audio_path.is_none() {
            reading.reason = ReadingReason::MissingAudio;
            None
        } else if let Some(provider) = input.alignment.as_ref() {
            let bytes = serde_json::to_vec(&LocalAlignmentRequest {
                operation: "align_text".into(),
                audio_path: input.request.audio_path.clone().unwrap_or_default(),
                source_hash: input.request.audio_hash.clone().unwrap_or_default(),
                language: input.request.language.clone(),
                sentences: local.sentences,
                semantic_window: None,
            })
            .map_err(|e| AppError::Invalid(e.to_string()))?;
            self.emit(Event::TaskStageChanged {
                stage: Stage::Refill,
                percent: 0,
            })?;
            self.check_cancelled()?;
            let response: NativeReply = crate::local_provider::execute_local(
                &*self.stores.checkpoints,
                &**provider,
                &bytes,
            )
            .await?;
            self.check_cancelled()?;
            match response {
                NativeReply::Sentence(value) => Some(value),
                NativeReply::Strict(value)
                    if value.status != TextAlignmentStatus::Aligned && value.subtitle.is_none() =>
                {
                    reading.reason = if value.status == TextAlignmentStatus::Unsupported {
                        ReadingReason::AlignmentUnavailable
                    } else {
                        ReadingReason::AlignmentFailed
                    };
                    None
                }
                _ => {
                    return Err(AppError::Invalid(
                        "V2 cannot adopt a legacy word alignment response".into(),
                    ))
                }
            }
        } else {
            reading.reason = ReadingReason::AlignmentUnavailable;
            None
        };
        let content = match report {
            Some(report) => Some(build_content(
                &input.request,
                input.policy,
                &reading,
                &report,
                input
                    .media
                    .as_ref()
                    .ok_or_else(|| AppError::Invalid("V2 PCM media missing".into()))?,
            )?),
            None => None,
        };
        let content = content.filter(|content| !content.course.sentences.is_empty());
        let result = match &content {
            Some(content) => {
                reading.reason = ReadingReason::SentenceSource;
                CommandResult {
                    material_id: content.course.material_id.clone(),
                    sentence_count: content.course.sentences.len(),
                }
            }
            None => CommandResult {
                material_id: reading.material_id.clone(),
                sentence_count: reading.sentences.len(),
            },
        };
        let (course, analyses, media, provenance) = match content {
            Some(c) => (
                Some(c.course),
                c.analyses,
                Some(c.media),
                Some(c.provenance),
            ),
            None => (None, vec![], None, None),
        };
        let bytes = serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?;
        self.check_cancelled()?;
        let saved =
            self.stores
                .materials
                .commit_native_sentence_course(&NativeSentenceCourseMutation {
                    request_id: input.request.idempotency_key,
                    fingerprint: input.fingerprint,
                    service_identity: input.policy.processing_identity(),
                    reading,
                    course,
                    analyses,
                    media,
                    provenance,
                    result: bytes,
                })?;
        let result: CommandResult =
            serde_json::from_slice(&saved).map_err(|e| AppError::Invalid(e.to_string()))?;
        // The atomic port has already completed the existing request; never
        // invoke the historical finish()/completion callback a second time.
        self.emit(Event::TaskStageChanged {
            stage: Stage::Refill,
            percent: 100,
        })?;
        self.emit(Event::MaterialReady {
            material_id: result.material_id.clone(),
        })?;
        Ok(result)
    }
}

struct NativeContent {
    course: Material,
    analyses: Vec<SentenceAnalysis>,
    media: MediaAssets,
    provenance: NativeSentenceCourseProvenance,
}
fn build_content(
    request: &ProcessTextRequest,
    policy: OfflineTextPolicy,
    reading: &ReadingDraft,
    reply: &SentenceAlignmentV2Response,
    audio: &SentenceBoundaryMedia,
) -> Result<NativeContent, AppError> {
    let bad = || AppError::Invalid("native sentence report identity or coverage differs".into());
    let OfflineTextPolicy::EnglishSentenceBoundariesV2 { policy } = policy else {
        return Err(bad());
    };
    let hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let plan = &reply.plan;
    let pcm = &audio.pcm;
    if reply.recipe != OFFLINE_TEXT_BOUNDARIES_RECIPE
        || !hash(&reply.report_sha256)
        || reply.sentences != reading.sentences
        || reply.language != reading.language
        || reply.sentences_sha256
            != content_hash(&serde_json::to_vec(&reading.sentences).map_err(|_| bad())?)
        || request.audio_hash.as_deref() != Some(reply.pcm_sha256.as_str())
        || request.audio_duration_ms != Some(reply.duration_ms)
        || reply.pcm_sha256 != pcm.sha256
        || !hash(&pcm.sha256)
        || pcm.path.is_empty()
        || pcm.frames == 0
        || pcm.channels == 0
        || pcm.sample_rate_hz == 0
        || plan.recipe != SENTENCE_BOUNDARY_RECIPE_V2
        || plan.policy != policy
        || plan.source_sentence_count != reading.sentences.len()
        || plan.word_count == 0
    {
        return Err(bad());
    }
    let mut original_units = Vec::new();

    let mut units = Vec::with_capacity(plan.units.len());
    let mut covered = 0;
    for unit in &plan.units {
        if unit.sentence_start != covered
            || unit.sentence_end <= covered
            || unit.sentence_end > reading.sentences.len()
            || unit.word_timing_verified
            || unit.ctc_evidence.start_ms >= unit.ctc_evidence.end_ms
            || unit.ctc_evidence.end_ms > reply.duration_ms
        {
            return Err(bad());
        }
        let index = if let Some(range) = unit.playback {
            let index = original_units.len();
            let text = reading.sentences[unit.sentence_start..unit.sentence_end].concat();
            let coarse = unit.sentence_end - unit.sentence_start > 1
                || !matches!(
                    unit.kind,
                    BoundaryKindV2::Acoustic | BoundaryKindV2::ReliableCtc
                )
                || unit.issues.contains(&BoundaryIssueV2::UnpunctuatedTail);
            original_units.push(crate::timing_course::OriginalSentenceUnit {
                text,
                start_ms: range.start_ms,
                end_ms: range.end_ms,
                fidelity: if coarse {
                    SplitFidelity::Degraded
                } else {
                    SplitFidelity::Evidenced
                },
            });
            Some(index)
        } else {
            None
        };
        units.push(NativeSentenceUnitCoverage {
            sentence_start: unit.sentence_start,
            sentence_end: unit.sentence_end,
            course_sentence_index: index,
            kind: unit.kind,
            playback: unit.playback,
            issues: unit.issues.clone(),
        });
        covered = unit.sentence_end;
    }
    let playable = units
        .iter()
        .filter(|u| u.playback.is_some())
        .map(|u| u.sentence_end - u.sentence_start)
        .sum();
    let provenance = NativeSentenceCourseProvenance {
        recipe: plan.recipe.clone(),
        source_request_id: request.idempotency_key.clone(),
        source_reading_id: reading.material_id.clone(),
        source_hash: reading.source_hash.clone(),
        report_sha256: reply.report_sha256.clone(),
        pcm_sha256: reply.pcm_sha256.clone(),
        sentences_sha256: reply.sentences_sha256.clone(),
        duration_ms: reply.duration_ms,
        source_sentence_count: reading.sentences.len(),
        playable_source_sentence_count: playable,
        complete_source_coverage: playable == reading.sentences.len(),
        units,
        word_timing_verified: false,
    };
    provenance.validate().map_err(|_| bad())?;
    let identity = content_hash(
        &serde_json::to_vec(&(OFFLINE_TEXT_BOUNDARIES_RECIPE, &provenance)).map_err(|_| bad())?,
    );
    let content = crate::timing_course::original_content(
        &identity,
        &reading.processing_fingerprint,
        reading,
        original_units,
        "按已保存句级证据播放原声；逐词时间未核定，不提供逐词高亮或精确声音清洗。",
    )?;
    let course = content.material;
    let analyses = content.analyses;
    let media = MediaAssets {
        material_id: identity,
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: audio.source_media_path.clone(),
        raw_audio_path: pcm.path.clone(),
        clean_audio_path: pcm.path.clone(),
        rendered_sha256: pcm.sha256.clone(),
        contract: ProcessedAudioContract {
            source_pcm_samples: pcm.frames,
            rendered_pcm_samples: pcm.frames,
            sample_rate_hz: pcm.sample_rate_hz,
            mute_spans: MuteSpans::default(),
        },
    };
    Ok(NativeContent {
        course,
        analyses,
        media,
        provenance,
    })
}
