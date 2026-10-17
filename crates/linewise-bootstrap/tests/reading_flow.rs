#![cfg(feature = "factory-sqlite")]
use linewise_app::{contract::ProcessSubtitleRequest, playback::PlaybackIntent};
use linewise_bootstrap::{assemble, defaults};
use linewise_core::SubtitleFormat;
use linewise_providers::transport::UnconfiguredProvider;
use std::sync::Arc;

#[test]
fn text_without_audio_survives_restart_without_inventing_a_timeline() {
    futures::executor::block_on(async {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/reading-flow")
            .join(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
                    .to_string(),
            );
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("state.sqlite");
        let mut app = assemble(defaults::sqlite(&path, Arc::new(UnconfiguredProvider)).unwrap());
        let text = "Hello, 世界。\n  Keep every space.\r\n";
        let request = ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000081".into(),
            source: text.as_bytes().to_vec(),
            format: SubtitleFormat::Txt,
            language: "zh".into(),
            media_duration_ms: None,
        };
        let result = app.process_subtitle(request.clone(), 100).await.unwrap();
        assert_eq!(app.process_subtitle(request, 101).await.unwrap(), result);
        assert!(app.material(&result.material_id).unwrap().is_none());
        assert!(app.library().unwrap()[0].reading_only);
        let course = app.course(&result.material_id).unwrap();
        assert!(course.reading_only);
        assert!(course.reading_notice.is_some());
        assert_eq!(
            course
                .sentences
                .iter()
                .map(|s| s.raw_text.as_str())
                .collect::<String>(),
            text
        );
        let json = serde_json::to_value(&course).unwrap();
        assert!(json["sentences"][0]["start_ms"].is_null());
        assert!(json["sentences"][0]["end_ms"].is_null());
        assert!(app
            .playback(&result.material_id, PlaybackIntent::Play {})
            .is_err());
        assert!(app
            .save_playback(linewise_app::playback::SavePlaybackRequest {
                request_id: "019a0000-0000-7000-8000-000000000084".into(),
                material_id: result.material_id.clone(),
                sentence_id: course.sentences[0].sentence_id.clone(),
                position_ms: 0,
                mode: linewise_core::playback::PlaybackMode::Continuous,
                pending_mode: None,
                rate: 1.0,
                now_ms: 200,
            })
            .is_err());
        assert!(app
            .submit_dictation(linewise_app::workspace::DictationRequest {
                request_id: "019a0000-0000-7000-8000-000000000082".into(),
                material_id: result.material_id.clone(),
                sentence_id: course.sentences[0].sentence_id.clone(),
                input: "anything".into(),
                composition_active: false,
                now_ms: 200,
            })
            .is_err());
        drop(app);
        let stores = defaults::sqlite(&path, Arc::new(UnconfiguredProvider)).unwrap();
        let mut damaged = stores
            .stores
            .materials
            .get_reading(&result.material_id)
            .unwrap()
            .unwrap();
        damaged.sentences = vec!["Changed text".into()];
        assert!(stores.stores.materials.put_reading(&damaged).is_err());
        let reopened = assemble(stores);
        assert_eq!(
            serde_json::to_value(reopened.course(&result.material_id).unwrap()).unwrap(),
            json
        );
        assert!(reopened.review_queue(1000).unwrap().is_empty());
    });
}
