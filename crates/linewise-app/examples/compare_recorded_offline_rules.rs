//! Developer-only replay of the production English offline rule entry points.
//! No ASR, CTC, network, live database or new application workflow.
use async_trait::async_trait;
use linewise_app::{
    offline_audio::{offline_sentence_readiness, OfflineSentenceReadiness},
    App,
};
use linewise_core::{cachekey::content_hash, execution::Material, Subtitle, SubtitleCue};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::json;
use std::{
    error::Error,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Instant,
};
use unicode_segmentation::UnicodeSegmentation;
struct NoDispatch(AtomicUsize);
#[async_trait]
impl RawProvider for NoDispatch {
    fn identity(&self) -> &str {
        "recorded-offline-rules-no-dispatch-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        panic!("offline comparison must not dispatch any service or model")
    }
}
fn canonical(source: &Subtitle) -> Result<String, Box<dyn Error>> {
    Ok(
        linewise_core::segment_cues(&source.cues, &[(0..source.cues.len()).collect()])?
            .remove(0)
            .raw_text,
    )
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.len() != 3 {
        return Err(
            "usage: compare_recorded_offline_rules INPUT_MATERIAL_JSON PRIVATE_OUTPUT_JSON".into(),
        );
    }
    let input = std::fs::read(&args[1])?;
    let source: Material = serde_json::from_slice(&input)?;
    let start = Instant::now();
    let strict = match offline_sentence_readiness(&source.raw)? {
        OfflineSentenceReadiness::Ready(plan) => {
            json!({"status":"ready_without_ctc","unit_count":plan.linear.cues.len(),"units":plan.linear.cues,"endings":plan.endings.iter().map(|e|format!("{e:?}")).collect::<Vec<_>>()})
        }
        OfflineSentenceReadiness::NeedsAlignment(need) => {
            json!({"status":"needs_alignment_for_precise_internal_boundaries","first_cue_id":need.cue_id,"candidate_count":need.sentences.len(),"no_ctc_was_run":true})
        }
    };
    let provider = Arc::new(NoDispatch(AtomicUsize::new(0)));
    let mut app = App::new(linewise_storage::SqliteStores::memory()?, provider.clone());
    let retained = app.build_retained_audio_material(
        &source.source_hash,
        &source.processing_fingerprint,
        source.raw.clone(),
        vec![],
    )?;
    assert_eq!(
        retained.raw, source.raw,
        "raw ASR evidence must remain byte-equivalent as a typed object"
    );
    let original = canonical(&source.raw)?;
    let projected = canonical(&Subtitle {
        lang: source.raw.lang.clone(),
        cues: retained
            .sentences
            .iter()
            .enumerate()
            .map(|(i, s)| SubtitleCue {
                id: i as u64,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                text: s.raw_text.clone(),
                words: s.words.clone(),
                end_estimated: false,
            })
            .collect(),
    })?;
    let source_tokens = original.unicode_words().collect::<Vec<_>>();
    let result_tokens = projected.unicode_words().collect::<Vec<_>>();
    assert_eq!(
        source_tokens, result_tokens,
        "no omitted/reordered lexical source tokens"
    );
    let source_nonspace = original
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    let result_nonspace = projected
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    assert_eq!(
        source_nonspace, result_nonspace,
        "source punctuation/content must not be lost"
    );
    let specs = [
        ("09+10", 9, 10),
        ("11+12+13-front", 11, 13),
        ("13-back+14", 13, 14),
        ("15+16-cross-90s", 15, 16),
        ("21+22-cross-120s", 21, 22),
        ("24+25", 24, 25),
    ];
    let cases=specs.iter().map(|(name,first,last)| {
        let base=&source.sentences[first-1..*last];
        let lo=base.iter().map(|s|s.start_ms).min().unwrap();
        let hi=base.iter().map(|s|s.end_ms).max().unwrap();
        let candidates=retained.sentences.iter().enumerate().filter(|(_,s)|s.start_ms<hi&&lo<s.end_ms).map(|(i,s)|json!({"unit":i+1,"start_ms":s.start_ms,"end_ms":s.end_ms,"coarse":s.fidelity==linewise_core::SplitFidelity::Degraded,"text":s.raw_text})).collect::<Vec<_>>();
        json!({"case":name,"baseline_units":base.iter().enumerate().map(|(i,s)|json!({"unit":first+i,"start_ms":s.start_ms,"end_ms":s.end_ms,"text":s.raw_text})).collect::<Vec<_>>(),"matching_local_units":candidates,"selection_note":"Matches existing baseline time ranges only. Partial unit13 has no invented split timestamp; read its text across both cases."})
    }).collect::<Vec<_>>();
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
    let result = json!({"entry_points":["offline_sentence_readiness","App::build_retained_audio_material"],"evidence_scope":"production English offline post-ASR rule/readiness and retained fallback only; not fresh native Whisper/CTC end-to-end acceptance","input_json_sha256":content_hash(&input),"raw_cues":source.raw.cues.len(),"baseline_units":source.sentences.len(),"local_units":retained.sentences.len(),"coarse_units":retained.sentences.iter().filter(|s|s.fidelity==linewise_core::SplitFidelity::Degraded).count(),"raw_unchanged":true,"lexical_coverage_equal":true,"nonwhitespace_content_and_punctuation_equal":true,"source_token_count":source_tokens.len(),"source_text_sha256":content_hash(original.as_bytes()),"result_text_sha256":content_hash(projected.as_bytes()),"source_nonspace_sha256":content_hash(source_nonspace.as_bytes()),"result_nonspace_sha256":content_hash(result_nonspace.as_bytes()),"service_dispatches":0,"elapsed_ms":start.elapsed().as_millis(),"strict_readiness":strict,"cases":cases,"retained_material":retained});
    if let Some(parent) = Path::new(&args[2]).parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&args[2], serde_json::to_vec_pretty(&result)?)?;
    println!(
        "{}",
        json!({"raw_cues":result["raw_cues"],"local_units":result["local_units"],"coarse_units":result["coarse_units"],"strict_readiness":result["strict_readiness"]["status"],"lexical_coverage_equal":true,"service_dispatches":0,"elapsed_ms":result["elapsed_ms"]})
    );
    Ok(())
}
