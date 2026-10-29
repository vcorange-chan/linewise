#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Shared raw-first validation tests with real SQLite. No model/platform claims.
#[path = "common/asr_fixture.rs"]
mod fixture;
use fixture::{encode, Fixture};
use linewise_bootstrap::asr_chunks::{
    chunk_final_path, collect_stopped_final, ChunkCoordinator, ChunkError,
};
use linewise_core::{cachekey::content_hash, native_stage::NativeStopProof};
use serde_json::json;

#[test]
fn exact_frame_chunks_preserve_raw_then_advance_and_form_a_small_manifest() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    assert!(coordinator.finish(&fixture.key, &state).is_err());
    for index in 0..3 {
        let raw = encode(fixture.wire(index));
        let window = state.next_window().unwrap().unwrap();
        let subtitle = coordinator
            .preserve_and_accept(&fixture.key, &mut state, &window, &raw)
            .unwrap();
        assert_eq!(subtitle.cues[0].start_ms, index * 30_000);
        assert_eq!(subtitle.cues[0].end_ms, index * 30_000 + 500);
        assert_eq!(subtitle.cues[0].id, index << 32);
        assert_eq!(
            fixture
                .stores
                .asr_chunks
                .raw_chunk(&fixture.plan.id().unwrap(), index)
                .unwrap()
                .unwrap()
                .1,
            raw
        );
        assert_eq!(state.cursor().next_index, index + 1);
    }
    assert!(state.next_window().unwrap().is_none());
    let manifest = coordinator.finish(&fixture.key, &state).unwrap();
    assert_eq!(manifest.total_frames, fixture.plan.total_frames);
    assert_eq!(manifest.chunk_count, 3);
    assert!(serde_json::to_vec(&manifest).unwrap().len() < 512);
    assert_eq!(
        coordinator
            .restore(&fixture.plan.id().unwrap())
            .unwrap()
            .cursor(),
        state.cursor()
    );
}

#[test]
fn regional_request_accepts_whispers_same_primary_language_without_changing_raw() {
    let fixture = Fixture::with_language("en-US");
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let raw = encode(fixture.wire(0));
    let subtitle = coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    assert_eq!(subtitle.lang, "en-US");
    assert_eq!(
        fixture
            .stores
            .asr_chunks
            .raw_chunk(&fixture.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap()
            .1,
        raw
    );
}

#[test]
fn raw_saved_cursor_gap_reopens_and_accepts_existing_bytes_without_inference() {
    let fixture = Fixture::new();
    let plan_id = fixture.plan.id().unwrap();
    let initial = fixture.plan.initial_cursor().unwrap();
    let raw = encode(fixture.wire(0));
    fixture
        .stores
        .asr_chunks
        .preserve_raw(
            &fixture.key,
            &plan_id,
            initial.revision,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    let path = fixture.path.clone();
    let key = fixture.key.clone();
    drop(fixture);
    let stores = linewise_storage::SqliteStores::open(path).unwrap();
    let coordinator = ChunkCoordinator::new(stores.asr_chunks.clone());
    let mut state = coordinator.restore(&plan_id).unwrap();
    assert_eq!(state.cursor().next_index, 0);
    let saved = coordinator
        .accept_pending(&key, &mut state)
        .unwrap()
        .unwrap();
    assert_eq!(saved.cues[0].text, "a");
    assert_eq!(state.cursor().next_index, 1);
    assert!(coordinator
        .accept_pending(&key, &mut state)
        .unwrap()
        .is_none());
    assert_eq!(
        stores.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap().1,
        raw
    );
}

#[test]
fn persisted_zero_width_word_chunk_reopens_without_replacing_raw_or_losing_other_cue_words() {
    let fixture = Fixture::new();
    let plan_id = fixture.plan.id().unwrap();
    let mut wire = fixture.wire(0);
    wire["response"]["segments"] = json!([
        {"start":0.0,"end":1.0,"text":"a","words":[{"word":"a","start":0.1,"end":0.7,"probability":0.9}]},
        {"start":1.0,"end":2.0,"text":"b","words":[{"word":"b","start":1.7,"end":1.7,"probability":0.9}]},
        {"start":16.0,"end":17.0,"text":"c","words":[{"word":"c","start":16.1,"end":16.1,"probability":0.9}]}
    ]);
    let raw = encode(wire);
    fixture
        .stores
        .asr_chunks
        .preserve_raw(
            &fixture.key,
            &plan_id,
            0,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    let key = fixture.key.clone();
    let path = fixture.path.clone();
    drop(fixture);
    let stores = linewise_storage::SqliteStores::open(path).unwrap();
    let coordinator = ChunkCoordinator::new(stores.asr_chunks.clone());
    let mut state = coordinator.restore(&plan_id).unwrap();
    let subtitle = coordinator
        .accept_pending(&key, &mut state)
        .unwrap()
        .unwrap();
    assert_eq!(state.cursor().next_index, 1);
    assert_eq!(subtitle.cues[0].words.len(), 1);
    assert!(subtitle.cues[1].words.is_empty());
    assert!(subtitle.cues[2].words.is_empty());
    assert_eq!(subtitle.cues[2].start_ms, 16_000);
    assert_eq!(subtitle.cues[2].end_ms, 17_000);
    assert_eq!(
        stores.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap().1,
        raw
    );
}

#[test]
fn exact_raw_segment_overrun_still_rejects_even_when_all_words_are_dropped() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let mut wire = fixture.wire(0);
    wire["response"]["segments"][0]["end"] = 30.000_001.into();
    wire["response"]["segments"][0]["words"][0]["end"] = 0.0.into();
    let raw = encode(wire);
    assert!(matches!(
        coordinator.preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw
        ),
        Err(ChunkError::Invalid(_))
    ));
    assert_eq!(state.cursor().next_index, 0);
    assert_eq!(
        fixture
            .stores
            .asr_chunks
            .raw_chunk(&fixture.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap()
            .1,
        raw
    );
}

#[test]
fn rounded_word_overrun_is_dropped_but_not_retained_as_exact_frame_evidence() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let mut wire = fixture.wire(0);
    wire["response"]["segments"][0]["end"] = 30.0.into();
    wire["response"]["segments"][0]["words"][0]["end"] = 30.000_001.into();
    let raw = encode(wire);
    let subtitle = coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    assert_eq!(subtitle.cues[0].end_ms, 30_000);
    assert!(subtitle.cues[0].words.is_empty());
    assert_eq!(state.cursor().next_index, 1);
    assert_eq!(
        fixture
            .stores
            .asr_chunks
            .raw_chunk(&fixture.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap()
            .1,
        raw
    );
}

#[test]
fn original_frame_bounds_are_checked_before_empty_markers_are_projected_out() {
    for marker in [6.26, 30.000_001] {
        let fixture = Fixture::new();
        let coordinator = fixture.coordinator();
        let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
        let mut wire = fixture.wire(0);
        wire["response"]["segments"] = json!([
            {"start":0.0,"end":0.5,"text":"a","words":[{"start":0.1,"end":0.4,"word":"a","probability":0.9}]},
            {"start":marker,"end":marker,"text":"","words":[]},
            {"start":8.0,"end":9.0,"text":"b","words":[{"start":8.5,"end":8.5,"word":"b","probability":0.9}]},
            {"start":10.0,"end":11.0,"text":"c","words":[{"start":10.1,"end":10.5,"word":"c","probability":0.9}]}
        ]);
        let raw = encode(wire);
        let result = coordinator.preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw,
        );
        if marker > 30.0 {
            assert!(matches!(
                result,
                Err(ChunkError::Invalid(
                    "ASR evidence exceeds exact chunk frames"
                ))
            ));
            assert_eq!(state.cursor().next_index, 0);
        } else {
            let subtitle = result.unwrap();
            assert_eq!(
                subtitle.cues.iter().map(|cue| cue.id).collect::<Vec<_>>(),
                vec![0, 2, 3]
            );
            assert_eq!(subtitle.cues[0].words.len(), 1);
            assert!(subtitle.cues[1].words.is_empty());
            assert_eq!(subtitle.cues[2].words.len(), 1);
            assert_eq!(state.cursor().next_index, 1);
        }
        assert_eq!(
            fixture
                .stores
                .asr_chunks
                .raw_chunk(&fixture.plan.id().unwrap(), 0)
                .unwrap()
                .unwrap()
                .1,
            raw
        );
    }
}

#[test]
fn parser_rejection_retains_exact_raw_and_does_not_advance_or_replace_it() {
    for bad in [
        "language",
        "frame_overrun",
        "incomplete",
        "wrong_plan",
        "unknown_metadata",
        "partial_whole_task",
        "inner_incomplete",
        "wrong_execution",
        "old_version",
    ] {
        let fixture = Fixture::new();
        let coordinator = fixture.coordinator();
        let plan_id = fixture.plan.id().unwrap();
        let mut state = coordinator.restore(&plan_id).unwrap();
        let mut wire = fixture.wire(0);
        match bad {
            "language" => wire["response"]["language"] = "zh".into(),
            "frame_overrun" => wire["response"]["segments"][0]["end"] = 30.000_001.into(),
            "incomplete" => wire["complete"] = false.into(),
            "wrong_plan" => wire["plan_id"] = content_hash(b"different").into(),
            "unknown_metadata" => wire["stopped"] = true.into(),
            "partial_whole_task" => {
                wire["response"].as_object_mut().unwrap().remove("segments");
                wire["response"]["partial_segments"] = json!([]);
            }
            "inner_incomplete" => wire["response"]["runtime"]["complete"] = false.into(),
            "wrong_execution" => wire["execution"]["generation"] = 999.into(),
            "old_version" => wire["version"] = 1.into(),
            _ => unreachable!(),
        }
        let raw = encode(wire);
        let window = fixture.plan.window(0).unwrap();
        assert!(
            matches!(
                coordinator.preserve_and_accept(&fixture.key, &mut state, &window, &raw),
                Err(ChunkError::Invalid(_))
            ),
            "{bad}"
        );
        assert_eq!(state.cursor().next_index, 0, "{bad}");
        assert_eq!(
            fixture
                .stores
                .asr_chunks
                .raw_chunk(&plan_id, 0)
                .unwrap()
                .unwrap()
                .1,
            raw
        );
        assert!(coordinator
            .accept_pending(&fixture.key, &mut state)
            .is_err());
        let correct = encode(fixture.wire(0));
        assert!(coordinator
            .preserve_and_accept(&fixture.key, &mut state, &window, &correct)
            .is_err());
    }
}

#[test]
fn cancel_keeps_already_completed_chunk_but_is_not_permission_to_start_next() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let job = fixture
        .stores
        .queue
        .get(&fixture.key.request_id)
        .unwrap()
        .unwrap();
    fixture
        .stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    let stage = fixture
        .stores
        .native_stages
        .get(&fixture.key)
        .unwrap()
        .unwrap();
    fixture
        .stores
        .native_stages
        .request_cancel(&fixture.key, stage.revision)
        .unwrap();
    let raw = encode(fixture.wire(0));
    coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    assert_eq!(state.cursor().next_index, 1);
    assert!(
        fixture
            .stores
            .queue
            .get(&fixture.key.request_id)
            .unwrap()
            .unwrap()
            .cancel_requested
    );
    assert!(coordinator.finish(&fixture.key, &state).is_err());
}

#[test]
fn silence_is_a_complete_chunk_and_duplicate_response_fields_are_refused() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let mut wire = fixture.wire(0);
    wire["response"]["segments"] = json!([]);
    let raw = encode(wire);
    assert!(coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw
        )
        .unwrap()
        .cues
        .is_empty());
    let wire = fixture.wire(1);
    let response = r#"{"language":"en","language":"zh","segments":[]}"#;
    let raw=format!("{{\"version\":2,\"plan_id\":{},\"execution\":{},\"window\":{},\"complete\":true,\"response_sha256\":\"{}\",\"response\":{response}}}",wire["plan_id"],wire["execution"],wire["window"],content_hash(response.as_bytes())).into_bytes();
    assert!(coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(1).unwrap(),
            &raw
        )
        .is_err());
    assert_eq!(state.cursor().next_index, 1);
}

#[test]
fn exact_response_bytes_are_checksummed_without_json_reserialization() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let wire = fixture.wire(0);
    let response = "{ \"language\" : \"en\", \"segments\" : [] }";
    let raw=format!("{{\"version\":2,\"plan_id\":{},\"execution\":{},\"window\":{},\"complete\":true,\"response_sha256\":\"{}\",\"response\":{response}}}",wire["plan_id"],wire["execution"],wire["window"],content_hash(response.as_bytes())).into_bytes();
    coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    assert_eq!(
        fixture
            .stores
            .asr_chunks
            .raw_chunk(&fixture.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap()
            .1,
        raw
    );
    let mut bad = fixture.wire(1);
    bad["response_sha256"] = "0".repeat(64).into();
    let raw = serde_json::to_vec(&bad).unwrap();
    assert!(coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(1).unwrap(),
            &raw
        )
        .is_err());
    assert_eq!(state.cursor().next_index, 1);
}

#[test]
fn atomic_final_without_db_receipt_is_collected_only_after_actual_exit_and_keeps_old_source() {
    let fixture = Fixture::new();
    let plan_id = fixture.plan.id().unwrap();
    let window = fixture.plan.window(0).unwrap();
    let stage = fixture
        .stores
        .native_stages
        .get(&fixture.key)
        .unwrap()
        .unwrap();
    let final_path = chunk_final_path(&stage, 0).unwrap();
    let raw = encode(fixture.wire(0));
    std::fs::write(&final_path, &raw).unwrap();
    assert!(collect_stopped_final(
        &*fixture.stores.native_stages,
        &fixture.key,
        &fixture.plan,
        &window
    )
    .is_err());
    let stopped = fixture
        .stores
        .native_stages
        .acknowledge_stop(
            &fixture.key,
            stage.revision,
            &NativeStopProof::after_actual_exit(fixture.key.clone()),
        )
        .unwrap();
    let found = collect_stopped_final(
        &*fixture.stores.native_stages,
        &fixture.key,
        &fixture.plan,
        &window,
    )
    .unwrap()
    .unwrap();
    assert_eq!(found.raw(), raw);
    assert_eq!(found.file().sha256, content_hash(&raw));
    let attempt = final_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("attempt-2");
    std::fs::create_dir(&attempt).unwrap();
    let next = fixture
        .stores
        .native_stages
        .permit(
            &fixture.key.worker,
            &fixture.key.request_id,
            fixture.key.generation,
            &stopped.request,
            "second-session",
            attempt.join("result.json").to_str().unwrap(),
        )
        .unwrap();
    fixture
        .stores
        .native_stages
        .mark_running(&next.key, next.revision)
        .unwrap();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&plan_id).unwrap();
    coordinator
        .preserve_recovered_file(&next.key, &mut state, &found)
        .unwrap();
    let (receipt, saved) = fixture
        .stores
        .asr_chunks
        .raw_chunk(&plan_id, 0)
        .unwrap()
        .unwrap();
    assert_eq!(saved, raw);
    assert_eq!(receipt.execution, fixture.key);
    assert_ne!(receipt.execution, next.key);
    assert_eq!(state.cursor().next_index, 1);
    assert_eq!(std::fs::read(&final_path).unwrap(), raw);
}

#[test]
fn partial_is_ignored_and_a_wrong_execution_final_is_an_error_not_permission_to_reinfer() {
    let fixture = Fixture::new();
    let window = fixture.plan.window(0).unwrap();
    let stage = fixture
        .stores
        .native_stages
        .get(&fixture.key)
        .unwrap()
        .unwrap();
    fixture
        .stores
        .native_stages
        .acknowledge_stop(
            &fixture.key,
            stage.revision,
            &NativeStopProof::after_actual_exit(fixture.key.clone()),
        )
        .unwrap();
    let path = chunk_final_path(&stage, 0).unwrap();
    std::fs::write(path.with_extension("json.part"), b"incomplete").unwrap();
    assert!(collect_stopped_final(
        &*fixture.stores.native_stages,
        &fixture.key,
        &fixture.plan,
        &window
    )
    .unwrap()
    .is_none());
    let mut wire = fixture.wire(0);
    wire["execution"]["generation"] = 999.into();
    let raw = encode(wire);
    std::fs::write(&path, &raw).unwrap();
    assert!(collect_stopped_final(
        &*fixture.stores.native_stages,
        &fixture.key,
        &fixture.plan,
        &window
    )
    .is_err());
    assert_eq!(std::fs::read(path).unwrap(), raw);
    assert!(fixture
        .stores
        .asr_chunks
        .raw_chunk(&fixture.plan.id().unwrap(), 0)
        .unwrap()
        .is_none());
}

fn failed_projection_response() -> serde_json::Value {
    serde_json::from_slice(include_bytes!("common/failed_projection_response.json")).unwrap()
}

#[test]
fn actual_saved_zero_width_segment_pending_reopens_and_preserves_all_raw_receipts() {
    let fixture = Fixture::new();
    let plan_id = fixture.plan.id().unwrap();
    let mut wire = fixture.wire(0);
    wire["response"] = failed_projection_response();
    let raw = encode(wire);
    let receipt = fixture
        .stores
        .asr_chunks
        .preserve_raw(
            &fixture.key,
            &plan_id,
            0,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    let key = fixture.key.clone();
    let plan = fixture.plan.clone();
    let path = fixture.path.clone();
    drop(fixture);
    let stores = linewise_storage::SqliteStores::open(&path).unwrap();
    let coordinator = ChunkCoordinator::new(stores.asr_chunks.clone());
    let mut state = coordinator.restore(&plan_id).unwrap();
    let projected = coordinator
        .accept_pending(&key, &mut state)
        .unwrap()
        .unwrap();
    assert_eq!(state.cursor().next_index, 1);
    assert_eq!(projected.cues.len(), 6);
    assert_eq!(
        (
            projected.cues[0].id,
            projected.cues[0].start_ms,
            projected.cues[0].end_ms
        ),
        (0, 0, 12000)
    );
    assert_eq!(
        projected.cues[0].text,
        " So, fix the registration to it, right? So, okay. I think it's a good time to stop."
    );
    assert!(projected.cues[0].words.is_empty());
    assert_eq!(projected.cues[1].id, 3);
    assert_eq!(
        (projected.cues[1].start_ms, projected.cues[1].end_ms),
        (12000, 15000)
    );
    assert_eq!(projected.cues[1].text, " Um,");
    assert_eq!(projected.cues[5].id, 7);
    for index in 1..3 {
        let wire = json!({"version":2,"plan_id":plan_id,"execution":key,"window":plan.window(index).unwrap(),"complete":true,
            "response":{"language":"en","segments":[{"start":0.0,"end":0.5,"text":"suffix","words":[]}]}});
        coordinator
            .preserve_and_accept(
                &key,
                &mut state,
                &plan.window(index).unwrap(),
                &encode(wire),
            )
            .unwrap();
    }
    let manifest = coordinator.finish(&key, &state).unwrap();
    let decoded: serde_json::Value =
        serde_json::from_slice(&coordinator.decode_manifest_json(&manifest).unwrap()).unwrap();
    assert_eq!(
        decoded["timing_degradations"],
        json!([{"cue_id":0,"code":"asr.zero_width_segment_retained"}])
    );
    assert_eq!(decoded["cues"][6]["id"], json!(1u64 << 32));
    assert_eq!(
        stores.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap(),
        (receipt.clone(), raw.clone())
    );
    let before = coordinator.decode_manifest_json(&manifest).unwrap();
    drop(coordinator);
    drop(stores);
    let reopened = linewise_storage::SqliteStores::open(path).unwrap();
    let after = ChunkCoordinator::new(reopened.asr_chunks.clone())
        .decode_manifest_json(&manifest)
        .unwrap();
    assert_eq!(after, before);
    assert_eq!(
        reopened.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap(),
        (receipt, raw)
    );
}

#[test]
fn failed_projection_only_repairs_zero_text_intervals_with_reliable_original_neighbours() {
    for bad in [
        "negative",
        "overlap",
        "reversed",
        "wrong_index",
        "invalid_utf8",
        "invalid_hex",
        "odd_hex",
        "version",
        "code",
        "incomplete",
        "language",
        "mixed_schema",
        "orphan_leading",
        "orphan_trailing",
        "no_zero",
        "wrong_plan",
        "wrong_execution",
        "wrong_hash",
    ] {
        let fixture = Fixture::new();
        let coordinator = fixture.coordinator();
        let plan_id = fixture.plan.id().unwrap();
        let mut state = coordinator.restore(&plan_id).unwrap();
        let mut wire = fixture.wire(0);
        wire["response"] = failed_projection_response();
        let segments = &mut wire["response"]["failed_projection"]["engine_segments"];
        match bad {
            "negative" => segments[1]["t0_10ms"] = (-1).into(),
            "overrun" => segments[7]["t1_10ms"] = 3001.into(),
            "overlap" => segments[2]["t0_10ms"] = 699.into(),
            "reversed" => segments[1]["t1_10ms"] = 699.into(),
            "wrong_index" => segments[1]["index"] = 99.into(),
            "invalid_utf8" => segments[1]["text_bytes_hex"] = "ff".into(),
            "invalid_hex" => segments[1]["text_bytes_hex"] = "zz".into(),
            "odd_hex" => segments[1]["text_bytes_hex"] = "123".into(),
            "orphan_leading" => {
                *segments = json!([
                {"index":0,"t0_10ms":0,"t1_10ms":0,"text_bytes_hex":"61"},
                {"index":1,"t0_10ms":10,"t1_10ms":20,"text_bytes_hex":"62"}])
            }
            "orphan_trailing" => {
                *segments = json!([
                {"index":0,"t0_10ms":0,"t1_10ms":10,"text_bytes_hex":"61"},
                {"index":1,"t0_10ms":20,"t1_10ms":20,"text_bytes_hex":"62"}])
            }
            "no_zero" => {
                let segments = segments.as_array_mut().unwrap();
                segments.remove(1);
                for (index, segment) in segments.iter_mut().enumerate() {
                    segment["index"] = (index as u64).into();
                }
            }
            "version" => wire["response"]["failed_projection"]["version"] = 2.into(),
            "code" => wire["response"]["failed_projection"]["code"] = "other_failure".into(),
            "incomplete" => wire["response"]["runtime"]["complete"] = false.into(),
            "language" => wire["response"]["language"] = "zh".into(),
            "mixed_schema" => wire["response"]["segments"] = json!([]),
            "wrong_plan" => wire["plan_id"] = content_hash(b"other-plan").into(),
            "wrong_execution" => wire["execution"]["generation"] = 999.into(),
            "wrong_hash" => (),
            _ => unreachable!(),
        }
        let raw = if bad == "wrong_hash" {
            wire["response_sha256"] = "0".repeat(64).into();
            serde_json::to_vec(&wire).unwrap()
        } else {
            encode(wire)
        };
        assert!(
            coordinator
                .preserve_and_accept(
                    &fixture.key,
                    &mut state,
                    &fixture.plan.window(0).unwrap(),
                    &raw
                )
                .is_err(),
            "{bad}"
        );
        assert_eq!(state.cursor().next_index, 0, "{bad}");
        let saved = fixture
            .stores
            .asr_chunks
            .raw_chunk(&plan_id, 0)
            .unwrap()
            .unwrap();
        assert_eq!(saved.1, raw, "{bad}");
        assert!(
            coordinator
                .accept_pending(&fixture.key, &mut state)
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn connected_zero_width_groups_coalesce_and_degradation_ids_keep_the_chunk_offset() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let plan_id = fixture.plan.id().unwrap();
    let mut state = coordinator.restore(&plan_id).unwrap();
    let mut first = fixture.wire(0);
    first["response"]["segments"] = json!([]);
    coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &encode(first),
        )
        .unwrap();
    let mut wire = fixture.wire(1);
    wire["response"] = failed_projection_response();
    wire["response"]["failed_projection"]["engine_segments"] = json!([
        {"index":0,"t0_10ms":0,"t1_10ms":100,"text_bytes_hex":"61"},
        {"index":1,"t0_10ms":100,"t1_10ms":100,"text_bytes_hex":"2062"},
        {"index":2,"t0_10ms":100,"t1_10ms":200,"text_bytes_hex":"2063"},
        {"index":3,"t0_10ms":200,"t1_10ms":200,"text_bytes_hex":"2064"},
        {"index":4,"t0_10ms":200,"t1_10ms":300,"text_bytes_hex":"2065"},
        {"index":5,"t0_10ms":300,"t1_10ms":400,"text_bytes_hex":"2066"}]);
    let subtitle = coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(1).unwrap(),
            &encode(wire),
        )
        .unwrap();
    assert_eq!(subtitle.cues.len(), 2);
    assert_eq!(subtitle.cues[0].text, "a b c d e");
    assert_eq!(
        (
            subtitle.cues[0].id,
            subtitle.cues[0].start_ms,
            subtitle.cues[0].end_ms
        ),
        (1u64 << 32, 30000, 33000)
    );
    assert_eq!(subtitle.cues[1].id, (1u64 << 32) | 5);
    coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(2).unwrap(),
            &encode(fixture.wire(2)),
        )
        .unwrap();
    let manifest = coordinator.finish(&fixture.key, &state).unwrap();
    let decoded: serde_json::Value =
        serde_json::from_slice(&coordinator.decode_manifest_json(&manifest).unwrap()).unwrap();
    assert_eq!(
        decoded["timing_degradations"],
        json!([{"cue_id":1u64<<32,"code":"asr.zero_width_segment_retained"}])
    );
}

#[test]
fn normal_manifest_decoding_preserves_historical_subtitle_json_bytes() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    for index in 0..3 {
        coordinator
            .preserve_and_accept(
                &fixture.key,
                &mut state,
                &fixture.plan.window(index).unwrap(),
                &encode(fixture.wire(index)),
            )
            .unwrap();
    }
    let manifest = coordinator.finish(&fixture.key, &state).unwrap();
    let old = serde_json::to_vec(&coordinator.decode_manifest(&manifest).unwrap()).unwrap();
    assert_eq!(coordinator.decode_manifest_json(&manifest).unwrap(), old);
    assert!(serde_json::from_slice::<serde_json::Value>(&old)
        .unwrap()
        .get("timing_degradations")
        .is_none());
}

#[test]
fn zero_width_punctuation_and_whitespace_keep_their_exact_bytes_in_the_same_reliable_coarse_range()
{
    for (hex, text) in [("2e2e2e", "..."), ("202009", "  \t")] {
        let fixture = Fixture::new();
        let coordinator = fixture.coordinator();
        let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
        let mut wire = fixture.wire(0);
        wire["response"] = failed_projection_response();
        wire["response"]["failed_projection"]["engine_segments"][1]["text_bytes_hex"] = hex.into();
        let raw = encode(wire);
        let projected = coordinator
            .preserve_and_accept(
                &fixture.key,
                &mut state,
                &fixture.plan.window(0).unwrap(),
                &raw,
            )
            .unwrap();
        assert_eq!(
            projected.cues[0].text,
            format!(
                " So, fix the registration to it, right?{text} I think it's a good time to stop."
            )
        );
        assert_eq!(
            (projected.cues[0].start_ms, projected.cues[0].end_ms),
            (0, 12000)
        );
        assert!(projected.cues[0].words.is_empty());
        assert_eq!(
            fixture
                .stores
                .asr_chunks
                .raw_chunk(&fixture.plan.id().unwrap(), 0)
                .unwrap()
                .unwrap()
                .1,
            raw
        );
    }
}


#[test]
fn complete_whisper_overrun_retains_text_in_a_coarse_pcm_window_and_resumes() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let plan_id = fixture.plan.id().unwrap();
    let mut state = coordinator.restore(&plan_id).unwrap();
    let mut wire=fixture.wire(0);
    wire["response"] = json!({"language":"en","runtime":{"complete":true,"cancelled_after_completion":false},
        "failed_projection":{"version":1,"code":"invalid_segment_evidence","engine_segments":[
            {"index":0,"t0_10ms":0,"t1_10ms":700,"text_bytes_hex":"536f2e"},
            {"index":1,"t0_10ms":700,"t1_10ms":700,"text_bytes_hex":"204f6b61793f"},
            {"index":2,"t0_10ms":700,"t1_10ms":2000,"text_bytes_hex":"20506f696e74732e"},
            {"index":3,"t0_10ms":2000,"t1_10ms":3200,"text_bytes_hex":"2052696768743f"}]}});
    let raw=encode(wire);
    let before=state.cursor().clone();
    let subtitle=coordinator.preserve_and_accept(&fixture.key,&mut state,&fixture.plan.window(0).unwrap(),&raw).unwrap();
    assert_eq!(subtitle.cues.len(),1);
    let cue=&subtitle.cues[0];
    assert_eq!(cue.text,"So. Okay? Points. Right?");
    assert_eq!((cue.start_ms,cue.end_ms),(0,30000));
    assert!(cue.end_estimated && cue.words.is_empty());
    assert_eq!(state.cursor().next_index,before.next_index+1);
    assert_eq!(fixture.stores.asr_chunks.raw_chunk(&plan_id,0).unwrap().unwrap().1,raw);
    let restored=coordinator.restore(&plan_id).unwrap();
    assert_eq!(restored.cursor(),state.cursor(),"accepted coarse prefix survives reopening without re-inference");
    assert_eq!(restored.next_window().unwrap().unwrap().index,1);
}
