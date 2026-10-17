use linewise_core::{fold, merge_revisions, sort_for_fold_checked, CourseRevision, PracticeEvent};

fn event() -> PracticeEvent {
    PracticeEvent { event_id: "e1".into(), device_id: "a".into(), local_seq: 1,
        material_id: "m1".into(), sentence_id: "s1".into(), kind: "review".into(),
        payload: "{}".into(), client_ts: 100, server_seq: None }
}

#[test]
fn duplicate_event_must_belong_to_the_same_material_and_sentence() {
    for change_material in [true, false] {
        let mut other = event();
        if change_material { other.material_id = "m2".into(); }
        else { other.sentence_id = "s2".into(); }
        for mut events in [vec![event(), other.clone()], vec![other, event()]] {
            assert!(sort_for_fold_checked(&mut events).is_err());
            assert!(fold(&events).is_err());
        }
    }
    assert!(fold(&vec![event(), event()]).is_ok());
}

fn revision(flag: bool, ts: i64, payload: &str) -> CourseRevision {
    CourseRevision { sentence_id: "s1".into(), version: 1, payload: payload.into(),
        created_at: ts, conflict_flag: flag }
}

#[test]
fn revision_merge_is_commutative_associative_and_idempotent() {
    let copies = [revision(false, 10, "same"), revision(true, 20, "same"),
        revision(false, 30, "different")];
    for a in &copies { for b in &copies { for c in &copies {
        let a = std::slice::from_ref(a);
        let b = std::slice::from_ref(b);
        let c = std::slice::from_ref(c);
        let ab = merge_revisions(a, b);
        assert_eq!(ab, merge_revisions(b, a));
        assert_eq!(merge_revisions(&ab, c), merge_revisions(a, &merge_revisions(b, c)));
        assert_eq!(merge_revisions(&ab, &ab), ab);
    } } }
}
