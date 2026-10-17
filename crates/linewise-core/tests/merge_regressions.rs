use linewise_core::{fold, merge_revisions, sort_for_fold_checked, CourseRevision, PracticeEvent};

fn event() -> PracticeEvent {
    PracticeEvent {
        event_id: "e1".into(),
        device_id: "a".into(),
        local_seq: 1,
        material_id: "m1".into(),
        sentence_id: "s1".into(),
        kind: "review".into(),
        payload: "{}".into(),
        client_ts: 100,
        server_seq: None,
    }
}

#[test]
fn duplicate_event_must_belong_to_the_same_material_and_sentence() {
    for change_material in [true, false] {
        let mut other = event();
        if change_material {
            other.material_id = "m2".into();
        } else {
            other.sentence_id = "s2".into();
        }
        for mut events in [vec![event(), other.clone()], vec![other, event()]] {
            assert!(sort_for_fold_checked(&mut events).is_err());
            assert!(fold(&events).is_err());
        }
    }
    assert!(fold(&vec![event(), event()]).is_ok());
}

fn revision(flag: bool, ts: i64, payload: &str) -> CourseRevision {
    CourseRevision {
        sentence_id: "s1".into(),
        version: 1,
        payload: payload.into(),
        created_at: ts,
        conflict_flag: flag,
    }
}

#[test]
fn revision_merge_is_commutative_associative_and_idempotent() {
    let copies = [
        revision(false, 10, "same"),
        revision(true, 20, "same"),
        revision(false, 30, "different"),
    ];
    for a in &copies {
        for b in &copies {
            for c in &copies {
                let a = std::slice::from_ref(a);
                let b = std::slice::from_ref(b);
                let c = std::slice::from_ref(c);
                let ab = merge_revisions(a, b);
                assert_eq!(ab, merge_revisions(b, a));
                assert_eq!(
                    merge_revisions(&ab, c),
                    merge_revisions(a, &merge_revisions(b, c))
                );
                assert_eq!(merge_revisions(&ab, &ab), ab);
            }
        }
    }
}

#[test]
fn device_canonical_order_is_explicitly_not_chronological_review_order() {
    let mut morning = event();
    morning.event_id = "morning".into();
    morning.client_ts = 10;
    let mut evening = event();
    evening.event_id = "evening".into();
    evening.client_ts = 20;
    evening.local_seq = 2;
    let mut noon = event();
    noon.event_id = "noon".into();
    noon.client_ts = 15;
    noon.device_id = "b".into();
    let events = vec![morning, noon, evening];
    let folded = fold(&events).unwrap();
    assert_eq!(
        folded
            .events
            .iter()
            .map(|e| e.client_ts)
            .collect::<Vec<_>>(),
        vec![10, 20, 15]
    );
    let mut reverse = events;
    reverse.reverse();
    assert_eq!(fold(&reverse).unwrap(), folded);
}
